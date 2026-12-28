use crate::{fixture::*, *};
use std::{
    sync::{Arc, Barrier},
    thread,
    time::Duration,
};

const ZERO: Duration = Duration::ZERO;
const KEY: Key = Key::new(1, 1);

fn drain(mut job: Job) {
    while job.front().is_some() {
        job.advance();
    }
    job.finish();
}

fn check(r: &mut Replay, id: u64, result: Outcome) -> Result<(), Error> {
    let receipt = r.take_receipt().ok_or(Error::Waiting)?;
    assert_eq!((receipt.id(), receipt.outcome()), (id, result));
    assert!(r.take_receipt().is_none());
    Ok(())
}

fn mix(unit: i64) -> Sample<'static> {
    let mut sample = audio(Source::Game, unit, 0);
    sample.track = Track::Mix;
    sample.bytes = &[4];
    sample
}

#[test]
fn application_slots_keep_their_labels_and_clocks_across_video_start_and_freeze()
-> Result<(), Error> {
    for name in [
        "",
        "a",
        "app.exe\n",
        "x/y.exe",
        "x\\y.exe",
        "D:foo.exe",
        &format!("{}.exe", "a".repeat(77)),
    ] {
        assert!(format(1, 0)?.with_application(Source::App1, name).is_err());
    }
    let config = Format::awaiting_video(KEY, [1920, 1080], [Some([0x11, 0x90]); 3])?
        .with_application(Source::App1, "Team.exe")?
        .with_application(Source::App2, "通信.EXE")?
        .with_mix()?;
    assert_eq!(Source::from_label("App 3 - bad.exe"), None);
    assert_eq!(Source::from_label("Playback Mix"), None);
    let mut replay = Replay::new(Limits::default());
    replay.start(config, Policy::default())?;
    replay.configure_video(KEY, AVC)?;
    replay.push(video(1, 0, true))?;
    for i in 0..47 {
        for s in Source::ALL {
            replay.push(audio(s, i, 0))?;
        }
        replay.push(mix(i))?;
    }
    replay.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    for kind in [Save::Video, Save::Audio(Source::App2), Save::SoundMix] {
        let id = replay.request(kind, at(1), ZERO)?;
        let job = replay.seal(ZERO)?;
        assert_eq!(job.format().label(Source::App2), "App 2 - 通信.EXE");
        for s in Source::ALL {
            assert_eq!(Source::from_label(job.format().label(s)), Some(s));
            assert_eq!(
                job.track_info(Track::Audio(s)).is_some(),
                kind == Save::Video || kind == Save::Audio(s)
            );
        }
        assert_eq!(
            job.track_info(Track::Mix).is_some(),
            matches!(kind, Save::Video | Save::SoundMix)
        );
        drain(job);
        check(&mut replay, id, Outcome::Drained)?;
    }
    Ok(())
}

#[test]
fn automatic_slots_are_single_use_and_exclude_other_modes() -> Result<(), Error> {
    assert!(format(1, 2)?.with_automatic().is_err());
    assert!(format(1, 1)?.with_system_audio()?.with_automatic().is_err());
    assert!(
        format(1, 1)?
            .with_application(Source::App1, "one.exe")?
            .with_automatic()
            .is_err()
    );
    let config = format(1, 1)?.with_automatic()?.with_mix()?;
    assert!(
        config
            .clone()
            .with_application(Source::App1, "one.exe")
            .is_err()
    );
    assert!(config.clone().with_system_audio().is_err());
    assert!(config.clone().with_automatic().is_err());
    let mut replay = live(7)?;
    let slot = Source::Discord;
    assert_eq!(
        replay.assign_application(slot, "one.exe"),
        Err(Error::Disabled)
    );
    replay.pause();
    assert_eq!(
        replay.assign_application(slot, "one.exe"),
        Err(Error::Stale)
    );
    let mut replay = Replay::new(Limits::default());
    replay.start(config, Policy::default())?;
    for fixed in [Source::Game, Source::Microphone] {
        assert_eq!(
            replay.assign_application(fixed, "one.exe"),
            Err(Error::Disabled)
        );
    }
    for name in [
        "",
        ".exe",
        " x.exe",
        r"folder\app.exe",
        "url:app.exe",
        "line\n.exe",
        "foo\u{2066}.exe",
        "app.dll",
        &format!("{}.exe", "é".repeat(39)),
    ] {
        assert_eq!(replay.assign_application(slot, name), Err(Error::Format));
    }
    for source in Source::AUTOMATIC {
        assert_eq!(
            replay.request(Save::Audio(source), at(1), ZERO),
            Err(Error::Disabled)
        );
    }
    replay.assign_application(slot, "BrÖwser.exe")?;
    assert_eq!(
        replay.assign_application(slot, "other.exe"),
        Err(Error::Format)
    );
    assert_eq!(
        replay.assign_application(Source::App1, "bröwser.EXE"),
        Err(Error::Format)
    );
    replay.assign_application(Source::App1, "other.exe")?;
    Ok(())
}

#[test]
fn two_minutes_of_reserved_aac_keep_every_timestamp_and_one_cycle_per_lane() -> Result<(), Error> {
    const CYCLE: [&[u8]; 3] = [&[1; 341], &[2; 341], &[3; 342]];
    let mut replay = Replay::new(Limits::new(3 * 1024, 16_875)?);
    replay.start(format(1, 1)?.with_automatic()?, Policy::new(120, 0)?)?;
    for i in 0..5625 {
        for source in Source::AUTOMATIC {
            let mut sample = audio(source, i, 0);
            sample.bytes = CYCLE[i as usize % 3];
            replay.push(sample)?;
        }
    }
    assert_eq!(replay.usage().records(), 16_875);
    assert_eq!(replay.usage().bytes(), 3072);
    let slot = Source::App1;
    replay.assign_application(slot, "Browser.exe")?;
    let id = replay.request(Save::Audio(slot), at(120), ZERO)?;
    let mut job = replay.seal(ZERO)?;
    replay.pause();
    assert_eq!(replay.usage().bytes(), 1024);
    assert_eq!(replay.usage().records(), 5625);
    assert_eq!(job.payload_bytes(), 1_920_000);
    assert_eq!(replay.pinned_bytes(), job.payload_bytes());
    for i in 0..5625 {
        let view = job.front().ok_or(Error::Waiting)?;
        assert_eq!(view.pts(), audio(slot, i, 0).pts);
        assert_eq!(view.end(), audio(slot, i + 1, 0).pts);
        assert_eq!(view.bytes(), CYCLE[i as usize % 3]);
        job.advance();
    }
    job.finish();
    check(&mut replay, id, Outcome::Drained)?;
    assert_eq!(replay.usage(), Usage::default());
    Ok(())
}

#[test]
fn queued_silence_keeps_record_limits_and_stops_sharing_after_assignment() -> Result<(), Error> {
    let slot = Source::App2;
    let mut replay = Replay::new(Limits::new(1, 2)?);
    replay.start(format(1, 1)?.with_automatic()?, Policy::default())?;
    replay.enqueue(audio(slot, 0, 0))?;
    replay.enqueue(audio(slot, 1, 0))?;
    assert_eq!(replay.usage().bytes(), 1);
    assert_eq!(replay.enqueue(audio(slot, 2, 0)), Err(Error::Records));
    assert_eq!(replay.usage(), Usage::default());
    replay.push(audio(slot, 0, 0))?;
    replay.assign_application(slot, "Player.exe")?;
    replay.push(audio(slot, 1, 0))?;
    // Even matching bytes on a now assigned source need their own budget.
    assert_eq!(replay.usage().records(), 1);
    assert_eq!(
        replay.index.last(Track::Audio(slot)),
        Some(audio(slot, 2, 0).pts)
    );
    Ok(())
}

#[test]
fn pressure_counts_repeated_queued_bytes_once_before_cancelling_a_pending_save() -> Result<(), Error>
{
    let mut replay = Replay::new(Limits::new(3, 6)?);
    replay.start(format(1, 1)?.with_automatic()?, Policy::default())?;
    replay.push(audio(Source::Game, 0, 0))?;
    let id = replay.request(Save::Audio(Source::Game), at(1), ZERO)?;
    for i in 0..3 {
        replay.enqueue(audio(Source::App1, i, 0))?;
    }
    let mut other = audio(Source::App2, 0, 0);
    other.bytes = &[2, 3];
    replay.enqueue(other)?;
    check(&mut replay, id, Outcome::Cancelled)?;
    assert_eq!(replay.usage().bytes(), 3);
    assert_eq!(replay.queued(), 4);
    while replay.dequeue()? {}
    replay.pause();
    assert_eq!(replay.usage(), Usage::default());
    Ok(())
}

#[test]
fn automatic_labels_latch_at_request_and_keep_earlier_silence() -> Result<(), Error> {
    let config = Format::awaiting_video(KEY, [1920, 1080], [Some([0x11, 0x90]); 3])?
        .with_automatic()?
        .with_mix()?;
    let mut replay = Replay::new(Limits::default());
    replay.start(config, Policy::default())?;
    replay.assign_application(Source::Discord, "chrome.exe")?;
    replay.configure_video(KEY, AVC)?;
    replay.push(video(1, 0, true))?;
    let block = |r: &mut Replay, i| -> Result<(), Error> {
        for source in Source::ALL {
            r.push(audio(source, i, 0))?;
        }
        r.push(mix(i))
    };
    for i in 0..24 {
        block(&mut replay, i)?;
    }
    let id = replay.request(Save::Video, at(1), ZERO)?;
    assert!(matches!(replay.seal(ZERO), Err(Error::Pending)));
    replay.assign_application(Source::App1, "Chat.exe")?;
    for i in 24..47 {
        block(&mut replay, i)?;
    }
    let job = replay.seal(ZERO)?;
    replay.assign_application(Source::App2, "Player.exe")?;
    assert_eq!(job.format().label(Source::Discord), "Auto 1 - chrome.exe");
    assert_eq!(job.track_info(Track::Mix), Some((at(0), 46)));
    for source in Source::APPS {
        assert_eq!(job.format().audio(source), None);
        assert_eq!(job.format().label(source), "");
        assert_eq!(job.track_info(Track::Audio(source)), None);
    }
    assert_eq!(job.payload_bytes(), IDR.len() + 4 * 46);
    drain(job);
    check(&mut replay, id, Outcome::Drained)?;

    replay.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    assert_eq!(
        replay.assign_application(Source::App1, "new.exe"),
        Err(Error::Stale)
    );
    for kind in [Save::Video, Save::SoundMix] {
        let id = replay.request(kind, at(1), ZERO)?;
        let job = replay.seal(ZERO)?;
        for (source, label) in Source::AUTOMATIC.into_iter().zip([
            "Auto 1 - chrome.exe",
            "Auto 2 - Chat.exe",
            "Auto 3 - Player.exe",
        ]) {
            assert_eq!(job.format().label(source), label);
            assert_eq!(Source::from_label(label), Some(source));
            assert_eq!(
                job.track_info(Track::Audio(source)),
                (kind == Save::Video).then_some((at(0), 46))
            );
        }
        assert!(job.track_info(Track::Mix).is_some());
        drain(job);
        check(&mut replay, id, Outcome::Drained)?;
    }
    Ok(())
}

#[test]
fn pending_f9_precedes_video_start_and_frozen_f8_omits_reserved_slots() -> Result<(), Error> {
    let config = Format::awaiting_video(KEY, [1280, 720], [Some([0x11, 0x90]), None, None])?
        .with_automatic()?
        .with_mix()?;
    let mut replay = Replay::new(Limits::default());
    replay.start(config, Policy::default())?;
    replay.push(mix(0))?;
    let id = replay.request(Save::SoundMix, at(1), ZERO)?;
    replay.configure_video(KEY, AVC)?;
    replay.assign_application(Source::App2, "chrome.exe")?;
    replay.push(video(1, 0, true))?;
    for i in 0..47 {
        for s in [Source::Game, Source::Discord, Source::App1, Source::App2] {
            replay.push(audio(s, i, 0))?;
        }
        if i > 0 {
            replay.push(mix(i))?;
        }
    }
    let job = replay.seal(ZERO)?;
    assert!(job.format().avcc().is_empty());
    assert_eq!(job.format().label(Source::App2), "");
    assert_eq!(job.track_info(Track::Mix), Some((at(0), 46)));
    assert_eq!(job.payload_bytes(), 46);
    drain(job);
    check(&mut replay, id, Outcome::Drained)?;

    replay.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    let id = replay.request(Save::Video, at(90), ZERO)?;
    let job = replay.seal(ZERO)?;
    assert_eq!(job.format().avcc(), AVC);
    assert_eq!(job.format().label(Source::App2), "Auto 3 - chrome.exe");
    assert_eq!(
        job.track_info(Track::Audio(Source::App2)),
        Some((at(0), 46))
    );
    assert_eq!(job.track_info(Track::Audio(Source::Discord)), None);
    assert_eq!(job.track_info(Track::Audio(Source::App1)), None);
    assert_eq!(job.payload_bytes(), IDR.len() + 3 * 46);
    drain(job);
    check(&mut replay, id, Outcome::Drained)
}

#[test]
fn f9_cannot_substitute_an_original_for_a_missing_playback_mix() -> Result<(), Error> {
    let mut r = live(3)?;
    r.push(audio(Source::Game, 0, 0))?;
    assert_eq!(r.push(mix(0)), Err(Error::Disabled));
    assert_eq!(r.coverage(Save::SoundMix), Err(Error::Disabled));
    assert_eq!(r.request(Save::SoundMix, at(1), ZERO), Err(Error::Disabled));
    assert_eq!(r.usage().records(), 1);
    Ok(())
}

#[test]
fn sound_mix_has_its_own_warmup_cutoff_and_crash_history() -> Result<(), Error> {
    let mut r = Replay::new(Limits::default());
    let config = Format::awaiting_video(KEY, [1280, 720], [Some([0x11, 0x90]); 3])?.with_mix()?;
    r.start(config, Policy::default())?;
    assert_eq!(r.request(Save::SoundMix, at(1), ZERO), Err(Error::Waiting));
    r.push(mix(0))?;
    let id = r.request(Save::SoundMix, Time(640_001), ZERO)?;
    assert!(!r.needs_heartbeat());
    assert!(matches!(r.seal(ZERO), Err(Error::Pending)));
    for i in 1..4 {
        r.push(mix(i))?;
    }
    let job = r.seal(ZERO)?;
    assert_eq!(job.range().shortage(), Some(Shortage::WarmingUp));
    assert_eq!(job.range().end(), Time(640_000));
    assert_eq!(job.payload_bytes(), 3);
    drain(job);
    check(&mut r, id, Outcome::Drained)?;
    r.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    let id = r.request(Save::SoundMix, at(30), ZERO)?;
    let job = r.seal(ZERO)?;
    assert_eq!(job.track_info(Track::Mix), Some((at(0), 4)));
    assert_eq!(job.range(), r.coverage(Save::SoundMix)?);
    drain(job);
    check(&mut r, id, Outcome::Drained)
}

#[test]
fn both_saves_reuse_the_same_mix_and_replay_window() -> Result<(), Error> {
    // 32 IDRs and exactly 1,500 packets per track. The budget has no
    // headroom for a duplicate stream or a writer copy.
    let limit = 32 + 3 * 1500;
    let mut r = Replay::new(Limits::new(32 * IDR.len() + 3 * 1500, limit)?);
    r.start(format(1, 3)?.with_mix()?, Policy::new(32, 30)?)?;
    for second in 0..32 {
        r.push(video(1, second, true))?;
    }
    for i in 0..1500 {
        r.push(audio(Source::Game, i, 0))?;
        r.push(audio(Source::Microphone, i, 0))?;
    }
    let id = r.request(Save::Video, at(32), ZERO)?;
    for i in 0..1500 {
        r.push(mix(i))?;
    }
    let full = r.usage();
    assert_eq!(full.records(), limit);
    let mut video = r.seal(ZERO)?;
    let range = video.range();
    assert_eq!(range.ticks(), 32 * SECOND);
    assert_eq!(range.shortage(), None);
    let mut mix_packets = Vec::new();
    while let Some(v) = video.front() {
        if v.track() == Track::Mix {
            mix_packets.push((v.pts(), v.bytes().as_ptr()));
        }
        video.advance();
    }
    video.finish();
    check(&mut r, id, Outcome::Drained)?;
    assert_eq!(mix_packets.len(), 1500);
    assert_eq!(r.usage(), full);

    r.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    let id = r.request(Save::SoundMix, at(99), ZERO)?;
    let mut audio = r.seal(ZERO)?;
    assert_eq!(audio.range(), range);
    assert_eq!(audio.track_info(Track::Mix), Some((at(0), 1500)));
    assert_eq!(audio.payload_bytes(), 1500);
    assert_eq!(r.usage(), full);
    for expected in mix_packets {
        let v = audio.front().ok_or(Error::Waiting)?;
        assert_eq!(v.track(), Track::Mix);
        assert_eq!((v.pts(), v.bytes().as_ptr()), expected);
        audio.advance();
    }
    assert!(audio.front().is_none());
    audio.finish();
    check(&mut r, id, Outcome::Drained)
}

#[test]
fn f9_history_resizes_before_video_without_changing_pending_or_sealed_jobs() -> Result<(), Error> {
    let mut r = Replay::new(Limits::default());
    let config =
        Format::awaiting_video(KEY, [1280, 720], [Some([0x11, 0x90]), None, None])?.with_mix()?;
    r.start(config, Policy::new(32, 30)?)?;
    for i in 0..1499 {
        r.push(mix(i))?;
    }
    let id = r.request(Save::SoundMix, at(32), ZERO)?;
    r.set_history(24)?;
    assert_eq!(r.coverage(Save::SoundMix)?.ticks(), 24 * SECOND);
    r.push(mix(1499))?;
    let job = r.seal(ZERO)?;
    r.set_history(15)?;
    assert_eq!(job.range().ticks(), 32 * SECOND);
    assert_eq!(job.range().shortage(), None);
    assert_eq!(r.usage().records(), 1500);
    drain(job);
    check(&mut r, id, Outcome::Drained)?;
    assert_eq!(r.usage().records(), 703);
    let shortened = r.coverage(Save::SoundMix)?;
    assert_eq!(shortened.shortage(), Some(Shortage::PacketBoundary));
    assert_eq!(shortened.start(), mix(797).pts);
    r.set_history(300)?;
    for i in 1500..1875 {
        r.push(mix(i))?;
    }
    let grown = r.coverage(Save::SoundMix)?;
    assert_eq!(grown.start(), shortened.start());
    assert_eq!(grown.end(), at(40));
    assert_eq!(grown.shortage(), Some(Shortage::WarmingUp));
    Ok(())
}

#[test]
fn maximum_f9_history_omits_only_the_incomplete_tail_packet() -> Result<(), Error> {
    let mut r = Replay::new(Limits::default());
    r.start(format(1, 1)?.with_mix()?, Policy::new(300, 30)?)?;
    // An exact 300-second request ends halfway through packet 14,063.
    for i in 0..14_062 {
        r.push(mix(i))?;
    }
    let id = r.request(Save::SoundMix, at(300), ZERO)?;
    assert!(matches!(r.seal(ZERO), Err(Error::Pending)));
    r.push(mix(14_062))?;
    let job = r.seal(ZERO)?;
    assert_eq!(job.track_info(Track::Mix), Some((at(0), 14_062)));
    assert_eq!(job.range().end(), mix(14_062).pts);
    assert_eq!(job.range().shortage(), Some(Shortage::PacketBoundary));
    drain(job);
    check(&mut r, id, Outcome::Drained)
}

#[test]
fn sound_mix_yields_pins_to_pressure_and_cancels_on_pause() -> Result<(), Error> {
    let mut r = Replay::new(Limits::new(2, 2)?);
    r.start(format(1, 3)?.with_mix()?, Policy::default())?;
    r.push(mix(0))?;
    let id = r.request(Save::SoundMix, at(1), ZERO)?;
    r.push(mix(1))?;
    assert_eq!(r.pinned_bytes(), 2);
    r.push(mix(2))?;
    check(&mut r, id, Outcome::Cancelled)?;
    assert_eq!(
        r.coverage(Save::SoundMix)?.shortage(),
        Some(Shortage::Capacity)
    );
    let id = r.request(Save::SoundMix, at(1), ZERO)?;
    r.pause();
    check(&mut r, id, Outcome::Cancelled)?;
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn mix_is_required_only_when_declared_and_f8_waits_for_its_tail() -> Result<(), Error> {
    assert!(matches!(format(1, 0)?.with_mix(), Err(Error::Format)));
    assert!(format(1, 4)?.with_mix()?.has_mix());
    let mut legacy = live(7)?;
    assert_eq!(legacy.push(mix(0)), Err(Error::Disabled));
    assert_eq!(legacy.usage(), Usage::default());

    let mut r = Replay::new(Limits::default());
    let format = Format::awaiting_video(KEY, [1920, 1080], [Some([0x11, 0x90]); 3])?.with_mix()?;
    r.start(format, Policy::default())?;
    r.configure_video(KEY, AVC)?;
    r.push(video(1, 0, true))?;
    for i in 0..47 {
        for source in Source::BASE {
            r.push(audio(source, i, 0))?;
        }
    }
    assert_eq!(r.state(), State::Buffering);
    let id = r.request(Save::Video, at(1), ZERO)?;
    for i in 0..46 {
        r.push(mix(i))?;
    }
    assert!(matches!(r.seal(ZERO), Err(Error::Pending)));
    assert_eq!(r.range(Save::Video, at(1)), Err(Error::Waiting));
    r.push(mix(46))?;
    let job = r.seal(ZERO)?;
    assert!(job.format().has_mix());
    assert_eq!(job.track_info(Track::Mix), Some((at(0), 46)));
    for source in Source::BASE {
        assert_eq!(job.track_info(Track::Audio(source)), Some((at(0), 46)));
    }
    assert_eq!(job.payload_bytes(), IDR.len() + 4 * 46);
    r.pause();
    assert_eq!(r.usage().bytes(), job.payload_bytes());
    assert_eq!(r.usage().records(), 1 + 4 * 46);
    drain(job);
    check(&mut r, id, Outcome::Drained)?;
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn frozen_mix_limits_both_saves_even_when_originals_have_longer_tails() -> Result<(), Error> {
    let mut r = Replay::new(Limits::default());
    r.start(format(1, 3)?.with_mix()?, Policy::default())?;
    r.push(video(1, 0, true))?;
    for i in 0..6 {
        r.push(audio(Source::Game, i, 0))?;
        r.push(audio(Source::Microphone, i, 0))?;
        if i < 3 {
            r.push(mix(i))?;
        }
    }
    r.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    for kind in [Save::Video, Save::SoundMix] {
        let id = r.request(kind, at(9), ZERO)?;
        let job = r.seal(ZERO)?;
        assert_eq!(job.range().end(), Time(640_000));
        assert_eq!(job.track_info(Track::Mix), Some((at(0), 3)));
        if kind == Save::SoundMix {
            assert_eq!(job.payload_bytes(), 3);
        }
        drain(job);
        check(&mut r, id, Outcome::Drained)?;
    }
    Ok(())
}

#[test]
fn pressure_before_video_keeps_current_playback_packets() -> Result<(), Error> {
    let mut r = Replay::new(Limits::new(4, 4)?);
    r.start(format(1, 3)?.with_mix()?, Policy::default())?;
    for i in 0..2 {
        r.push(audio(Source::Game, i, 0))?;
        r.push(audio(Source::Microphone, i, 0))?;
        r.push(mix(i))?;
    }
    assert_eq!(r.coverage(Save::SoundMix)?.start(), at(0));
    assert_eq!(r.usage().records(), 4);
    Ok(())
}

#[test]
fn live_history_trims_complete_groups_and_audio_then_grows_forward() -> Result<(), Error> {
    let mut r = Replay::new(Limits::default());
    assert_eq!(r.set_history(15), Err(Error::Stale));
    r.start(format(1, 1)?, Policy::new(120, 7)?)?;
    for i in 0..32 {
        r.push(video(1, i, i % 2 == 0))?;
    }
    for i in 0..1500 {
        r.push(audio(Source::Game, i, 0))?;
    }
    assert_eq!(r.coverage(Save::Audio(Source::Game))?.ticks(), 32 * SECOND);
    for bad in [14, 301] {
        assert_eq!(r.set_history(bad), Err(Error::Settings));
        assert_eq!(r.usage().records(), 1532);
    }
    // The requested boundary at 17 s is dependent. Keep the IDR at 16 s.
    r.set_history(15)?;
    assert_eq!(r.usage().records(), 16 + 750);
    assert_eq!(r.coverage(Save::Video)?.start(), at(16));
    assert_eq!(r.coverage(Save::Video)?.shortage(), None);
    let sound = r.coverage(Save::Audio(Source::Game))?;
    assert_eq!(sound.start(), audio(Source::Game, 797, 0).pts);
    assert_eq!(sound.shortage(), Some(Shortage::PacketBoundary));
    r.set_history(300)?;
    assert_eq!(r.coverage(Save::Video)?.start(), at(16));
    assert_eq!(
        r.coverage(Save::Video)?.shortage(),
        Some(Shortage::WarmingUp)
    );
    for i in 32..40 {
        r.push(video(1, i, i % 2 == 0))?;
    }
    for i in 1500..1875 {
        r.push(audio(Source::Game, i, 0))?;
    }
    let retained = r.coverage(Save::Video)?;
    assert_eq!(retained.ticks(), 24 * SECOND);
    r.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    assert_eq!(r.set_history(15), Err(Error::Stale));
    assert_eq!(r.coverage(Save::Video)?, retained);
    assert_eq!(r.deadline(), Some(Duration::from_secs(7)));
    r.pause();
    assert_eq!(r.set_history(15), Err(Error::Stale));
    Ok(())
}

#[test]
fn live_history_changes_leave_pending_and_sealed_ranges_pinned() -> Result<(), Error> {
    let mut r = live(0)?;
    for i in 0..32 {
        r.push(video(1, i, true))?;
    }
    let cutoff = Time(32 * SECOND + 1);
    let id = r.request(Save::Video, cutoff, ZERO)?;
    r.set_history(20)?;
    assert_eq!(r.coverage(Save::Video)?.start(), at(12));
    assert_eq!(r.usage().records(), 32);
    r.push(video(1, 32, true))?;
    let job = r.seal(ZERO)?;
    r.set_history(15)?;
    assert_eq!(r.coverage(Save::Video)?.start(), at(18));
    assert_eq!(r.usage().records(), 33);
    assert!(!job.cancelled());
    assert_eq!((job.range().start(), job.range().end()), (at(0), cutoff));
    drain(job);
    check(&mut r, id, Outcome::Drained)?;
    assert_eq!(r.usage().records(), 15);
    Ok(())
}

#[test]
fn all_masks_preserve_offsets_and_interleave_without_outside_packets() -> Result<(), Error> {
    for mask in 0..8 {
        let mut r = live(mask)?;
        r.push(video(1, 0, true))?;
        r.push(video(1, 1, false))?;
        for s in Source::BASE {
            if mask & (1 << s as u8) != 0 {
                for i in 0..100 {
                    r.push(audio(s, i, 90_000 - 213_333))?;
                }
            }
        }
        let h = Time(SECOND + 123_000);
        let id = r.request(Save::Video, h, ZERO)?;
        assert_eq!(
            r.request(Save::Audio(Source::Game), h, ZERO),
            Err(Error::Busy)
        );
        let mut job = r.seal(ZERO)?;
        assert_eq!(job.range(), r.range(Save::Video, h)?);
        assert_eq!(job.format().key(), KEY);
        assert!(job.front().is_some_and(|v| v.idr()));
        let mut prior = at(0);
        let mut counts = [0; 4];
        while let Some(v) = job.front() {
            let slot = v.track().slot();
            assert!(v.pts() >= prior && v.pts() < h && v.end() <= h && v.end() > v.pts());
            prior = v.pts();
            if slot == 0 && counts[slot] == 1 {
                assert_eq!(v.end(), h);
            }
            if slot != 0 {
                if counts[slot] == 0 {
                    assert_eq!(v.pts(), Time(90_000));
                }
                assert_eq!(v.bytes(), [slot as u8]);
                assert!(matches!(v.end().0 - v.pts().0, 213_333 | 213_334));
            }
            counts[slot] += 1;
            job.advance();
        }
        assert_eq!(counts[0], 2);
        for s in Source::BASE {
            assert_eq!(
                counts[s as usize + 1],
                if mask & (1 << s as u8) != 0 { 47 } else { 0 }
            );
        }
        job.finish();
        check(&mut r, id, Outcome::Drained)?;
    }
    Ok(())
}

#[test]
fn exact_cutoff_excludes_the_next_idr_and_early_audio_only_is_independent() -> Result<(), Error> {
    let mut r = live(5)?;
    for i in 0..375 {
        r.push(audio(Source::Discord, i, -8 * SECOND))?;
    }
    let kind = Save::Audio(Source::Discord);
    assert_eq!(r.request(Save::Video, at(0), ZERO), Err(Error::Waiting));
    let id = r.request(kind, at(0), ZERO)?;
    let mut j = r.seal(ZERO)?;
    assert_eq!(j.kind(), kind);
    assert_eq!(j.range().ticks(), 8 * SECOND);
    let mut n = 0;
    while let Some(v) = j.front() {
        assert_eq!(v.track(), Track::Audio(Source::Discord));
        n += 1;
        j.advance();
    }
    assert_eq!(n, 375);
    j.finish();
    check(&mut r, id, Outcome::Drained)?;
    let mut r = live(0)?;
    for i in 0..3 {
        r.push(video(1, i, true))?;
    }
    r.request(Save::Video, at(2), ZERO)?;
    let mut j = r.seal(ZERO)?;
    for i in 0..2 {
        assert_eq!(j.front().ok_or(Error::Waiting)?.pts(), at(i));
        j.advance();
    }
    assert!(j.front().is_none());
    Ok(())
}

#[test]
fn catching_up_pins_original_start_and_cannot_wait_for_a_keyframe() -> Result<(), Error> {
    let mut r = live(0)?;
    for i in 0..120 {
        r.push(video(1, i, true))?;
    }
    let cutoff = Time(120 * SECOND + 1);
    let id = r.request(Save::Video, cutoff, ZERO)?;
    assert!(r.needs_heartbeat());
    assert!(matches!(r.seal(ZERO), Err(Error::Pending)));
    r.push(video(1, 120, true))?;
    assert_eq!(r.coverage(Save::Video)?.start(), at(1));
    let j = r.seal(Duration::from_millis(499))?;
    assert_eq!(j.range().start(), at(0));
    assert_eq!(j.range().end(), cutoff);
    assert_eq!(r.usage().records(), 121);
    drain(j);
    check(&mut r, id, Outcome::Drained)?;
    assert_eq!(r.usage().records(), 120);
    let now = Duration::from_secs(1);
    assert_eq!(r.request(Save::Video, at(122), now), Err(Error::Waiting));
    let id = r.request_static(at(122), now)?;
    assert!(r.needs_heartbeat());
    let deadline = Duration::from_millis(1500);
    assert_eq!(r.deadline(), Some(deadline));
    assert!(r.seal(deadline).is_err());
    check(&mut r, id, Outcome::TimedOut)?;
    Ok(())
}

#[test]
fn required_audio_must_arrive_and_have_at_least_one_whole_unit() -> Result<(), Error> {
    let mut r = live(1)?;
    r.push(video(1, 0, true))?;
    let id = r.request(Save::Video, at(1), ZERO)?;
    assert!(matches!(r.seal(ZERO), Err(Error::Pending)));
    for i in 0..47 {
        r.push(audio(Source::Game, i, 0))?;
    }
    drain(r.seal(ZERO)?);
    check(&mut r, id, Outcome::Drained)?;
    assert_eq!(r.request(Save::Video, Time(10), ZERO), Err(Error::Waiting));
    assert_eq!(
        r.request(Save::Audio(Source::Discord), at(1), ZERO),
        Err(Error::Disabled)
    );
    let id = r.request(Save::Video, at(1), ZERO)?;
    r.lost(KEY)?;
    assert!(r.seal(ZERO).is_err());
    check(&mut r, id, Outcome::Cancelled)?;
    Ok(())
}

#[test]
fn privacy_before_seal_cancels_but_after_seal_cannot_change_the_snapshot() -> Result<(), Error> {
    let mut r = live(0)?;
    r.push(video(1, 0, true))?;
    let id = r.request(Save::Video, at(1), ZERO)?;
    r.pause();
    assert!(r.seal(ZERO).is_err());
    check(&mut r, id, Outcome::Cancelled)?;
    assert_eq!(r.usage(), Usage::default());
    r.start(format(2, 0)?, Policy::default())?;
    r.push(video(2, 0, true))?;
    let id = r.request(Save::Video, at(1), ZERO)?;
    let job = r.seal(ZERO)?;
    r.pause();
    r.start(format(3, 7)?, Policy::default())?;
    r.push(video(3, 0, true))?;
    assert_eq!(job.format().key().generation(), 2);
    assert!(job.format().audio(Source::Game).is_none());
    assert_eq!(job.front().ok_or(Error::Waiting)?.bytes(), IDR);
    assert_eq!(r.usage().records(), 2);
    drain(job);
    check(&mut r, id, Outcome::Drained)?;
    assert_eq!(r.usage().records(), 1);
    Ok(())
}

#[test]
fn crash_uses_independent_ends_and_never_renews_grace() -> Result<(), Error> {
    let mut r = live(1)?;
    r.push(video(1, 0, true))?;
    for i in 0..375 {
        r.push(audio(Source::Game, i, 0))?;
    }
    let first = r.request(Save::Video, at(1), ZERO)?;
    let j = r.seal(ZERO)?;
    r.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    let until = Duration::from_secs(30);
    assert_eq!(r.state(), State::Frozen { until });
    assert_eq!(r.push(video(1, 1, true)), Err(Error::Stale));
    assert_eq!(r.start(format(2, 0)?, Policy::default()), Err(Error::Busy));
    assert_eq!(
        r.exit(KEY, Exit::ConfirmedCrash, Duration::from_secs(1)),
        Err(Error::Stale)
    );
    assert_eq!(r.deadline(), Some(until));
    drain(j);
    check(&mut r, first, Outcome::Drained)?;
    let before = until - Duration::from_millis(1);
    for (kind, end) in [(Save::Video, at(1)), (Save::Audio(Source::Game), at(8))] {
        let id = r.request(kind, at(1000), before)?;
        let j = r.seal(before)?;
        assert_eq!(j.range().end(), end);
        drain(j);
        check(&mut r, id, Outcome::Drained)?;
    }
    let id = r.request(Save::Video, at(0), before)?;
    assert_eq!(r.deadline(), Some(until));
    assert!(r.seal(until).is_err());
    check(&mut r, id, Outcome::Cancelled)?;
    assert_eq!(r.state(), State::Idle);
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn frozen_privacy_normal_exit_and_zero_grace_fail_closed() -> Result<(), Error> {
    for (grace, exit) in [
        (0, Exit::ConfirmedCrash),
        (60, Exit::Discard),
        (60, Exit::ConfirmedCrash),
    ] {
        let mut r = Replay::new(Limits::default());
        r.start(format(1, 0)?, Policy::new(15, grace)?)?;
        r.push(video(1, 0, true))?;
        let id = r.request(Save::Video, at(1), ZERO)?;
        r.exit(KEY, exit, ZERO)?;
        check(&mut r, id, Outcome::Cancelled)?;
        if grace == 60 && exit == Exit::ConfirmedCrash {
            assert_eq!(r.deadline(), Some(Duration::from_secs(60)));
            r.tick(Duration::from_secs(48))?;
            r.pause();
            assert_eq!(r.state(), State::Paused);
        } else {
            assert_eq!(r.state(), State::Idle);
        }
        assert_eq!(r.usage(), Usage::default());
        assert_eq!(r.push(video(1, 1, true)), Err(Error::Stale));
        assert!(
            r.request(Save::Video, at(1), Duration::from_secs(50))
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn stalled_writer_keeps_charges_and_cancellation_cannot_credit_borrowed_bytes() -> Result<(), Error>
{
    let mut r = Replay::new(Limits::new(17, 4)?);
    r.start(format(1, 0)?, Policy::default())?;
    let frame = |t| {
        Sample::new(
            KEY,
            Track::Video,
            at(t),
            at(t),
            SECOND,
            &[0, 0, 0, 4, 0x65, 0xb8, 1, 2],
        )
    };
    r.push(frame(0))?;
    r.push(frame(1))?;
    let id = r.request(Save::Video, at(2), ZERO)?;
    let job = r.seal(ZERO)?;
    let barrier = Arc::new(Barrier::new(2));
    let gate = Arc::clone(&barrier);
    let writer = thread::spawn(move || {
        let view = job.front();
        gate.wait();
        gate.wait();
        let held = view.map(|v| v.bytes().len());
        (held, job.cancelled())
    });
    barrier.wait();
    let result = r.push(frame(2));
    let held = r.usage();
    let busy = r.request(Save::Video, at(2), ZERO);
    barrier.wait();
    let seen = writer.join().map_err(|_| Error::Gap)?;
    assert_eq!(seen, (Some(8), true));
    assert_eq!(result, Err(Error::Bytes));
    assert_eq!(held.bytes(), 16);
    assert_eq!(busy, Err(Error::Busy));
    check(&mut r, id, Outcome::Cancelled)?;
    assert_eq!(r.usage(), Usage::default());
    r.push(frame(3))?;
    assert_eq!(r.coverage(Save::Video)?.start(), at(3));
    Ok(())
}

#[test]
fn expired_audio_yields_a_slot_before_video_and_shortening_reasons_stay_latched()
-> Result<(), Error> {
    let mut r = Replay::new(Limits::new(709, 704)?);
    r.start(format(1, 1)?, Policy::new(15, 30)?)?;
    r.push(video(1, 14, true))?;
    for i in 0..704 {
        r.push(audio(Source::Game, i, 0))?;
    }
    assert_eq!(r.coverage(Save::Video)?.start(), at(14));
    r.request(Save::Video, at(15), ZERO)?;
    r.push(video(1, 15, true))?;
    assert_eq!(r.seal(ZERO)?.range().shortage(), Some(Shortage::WarmingUp));

    let mut r = Replay::new(Limits::new(702, 702)?);
    r.start(format(1, 1)?, Policy::default())?;
    for i in 0..703 {
        r.push(audio(Source::Game, i, 0))?;
    }
    assert_eq!(
        r.coverage(Save::Audio(Source::Game))?.shortage(),
        Some(Shortage::Capacity)
    );
    r.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    assert_eq!(
        r.request(Save::Audio(Source::Discord), at(0), ZERO),
        Err(Error::Disabled)
    );
    r.dismiss();
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn an_impossible_admission_cannot_cancel_an_unrelated_drained_writer() -> Result<(), Error> {
    let mut r = Replay::new(Limits::new(6, 1)?);
    r.start(format(1, 0)?, Policy::default())?;
    r.push(video(1, 0, true))?;
    let id = r.request(Save::Video, at(1), ZERO)?;
    let mut job = r.seal(ZERO)?;
    job.advance();
    r.pause();
    r.start(format(2, 0)?, Policy::default())?;
    assert_eq!(
        r.push(Sample::new(
            Key::new(2, 1),
            Track::Video,
            at(0),
            at(0),
            SECOND,
            &[0, 0, 0, 4, 0x65, 0xb8, 1, 2]
        )),
        Err(Error::Bytes)
    );
    assert!(!job.cancelled());
    job.finish();
    check(&mut r, id, Outcome::Drained)
}

#[test]
fn shutdown_is_final_and_expiry_cannot_revoke_an_already_sealed_save() -> Result<(), Error> {
    let mut r = live(0)?;
    r.push(video(1, 0, true))?;
    r.exit(KEY, Exit::ConfirmedCrash, ZERO)?;
    let now = Duration::from_secs(29);
    let id = r.request(Save::Video, at(30), now)?;
    let job = r.seal(now)?;
    r.tick(Duration::from_secs(30))?;
    assert_eq!(r.state(), State::Idle);
    assert_eq!(r.usage().bytes(), 6);
    drain(job);
    check(&mut r, id, Outcome::Drained)?;
    r.start(format(2, 0)?, Policy::default())?;
    r.push(video(2, 0, true))?;
    let now = Duration::from_secs(31);
    let id = r.request(Save::Video, at(1), now)?;
    let job = r.seal(now)?;
    r.shutdown();
    r.pause();
    assert!(job.cancelled());
    assert_eq!(r.state(), State::Stopping);
    assert_eq!(r.start(format(3, 0)?, Policy::default()), Err(Error::Busy));
    drop(job);
    check(&mut r, id, Outcome::Cancelled)?;
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn static_heartbeat_closes_the_tail_and_long_audio_saves_use_whole_units() -> Result<(), Error> {
    let mut r = live(1)?;
    let mut unit = 0;
    for t in 0..180 {
        if t == 179 {
            r.request_static(at(180), ZERO)?;
            assert!(r.needs_heartbeat());
        }
        r.push(video(1, t, true))?;
        while unit * 1024 * SECOND / 48_000 < (t + 1) * SECOND {
            r.push(audio(Source::Game, unit, 0))?;
            unit += 1;
        }
    }
    let job = r.seal(Duration::from_millis(10))?;
    // The old start remains latched while finalizing video and audio.
    assert_eq!((job.range().start(), job.range().end()), (at(60), at(180)));
    let id = job.id();
    drain(job);
    check(&mut r, id, Outcome::Drained)?;
    let now = Duration::from_millis(20);
    let id = r.request(Save::Audio(Source::Game), at(180), now)?;
    let mut job = r.seal(now)?;
    let bounds = job.range();
    assert!(bounds.start() >= at(60) && bounds.end() <= at(180));
    assert_eq!(bounds.shortage(), Some(Shortage::PacketBoundary));
    let mut audio = 0;
    while let Some(v) = job.front() {
        assert_eq!(v.track(), Track::Audio(Source::Game));
        assert!(v.pts() >= at(60) && v.end() <= at(180));
        audio += 1;
        job.advance();
    }
    assert_eq!(audio, 5624);
    job.finish();
    check(&mut r, id, Outcome::Drained)
}

#[test]
fn failed_clocks_and_explicit_cancellation_do_not_leave_a_pending_slot() -> Result<(), Error> {
    let mut r = live(0)?;
    r.push(video(1, 0, true))?;
    let now = Duration::from_secs(1);
    let id = r.request(Save::Video, at(1), now)?;
    r.cancel(id + 1);
    assert!(r.take_receipt().is_none());
    r.cancel(id);
    check(&mut r, id, Outcome::Cancelled)?;
    let id = r.request(Save::Video, at(1), now)?;
    assert_eq!(r.tick(ZERO), Err(Error::Clock));
    check(&mut r, id, Outcome::Cancelled)?;
    assert_eq!(r.state(), State::Faulted);
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn audio_can_seal_while_the_first_hardware_idr_is_pending() -> Result<(), Error> {
    let mut r = Replay::new(Limits::default());
    r.start(
        Format::awaiting_video(KEY, [1920, 1080], [Some([0x11, 0x90]), None, None])?,
        Policy::default(),
    )?;
    assert_eq!(r.push(video(1, 0, true)), Err(Error::Waiting));
    for i in 0..47 {
        r.push(audio(Source::Game, i, 0))?;
    }
    let id = r.request(Save::Audio(Source::Game), at(1), ZERO)?;
    let job = r.seal(ZERO)?;
    assert_eq!(
        job.track_info(Track::Audio(Source::Game)),
        Some((at(0), 46))
    );
    assert_eq!(job.track_info(Track::Video), None);
    r.configure_video(KEY, AVC)?;
    r.push(video(1, 0, true))?;
    assert!(job.format().avcc().is_empty());
    drain(job);
    check(&mut r, id, Outcome::Drained)?;
    assert_eq!(r.state(), State::Ready);
    assert_eq!(r.configure_video(KEY, AVC), Err(Error::Format));
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn cancellation_and_publication_have_one_winner() -> Result<(), Error> {
    for before in [true, false] {
        let mut r = live(0)?;
        r.push(video(1, 0, true))?;
        let id = r.request(Save::Video, at(1), ZERO)?;
        let mut job = r.seal(ZERO)?;
        assert!(!job.begin_publication());
        job.advance();
        let barrier = Arc::new(Barrier::new(2));
        let gate = Arc::clone(&barrier);
        let writer = thread::spawn(move || {
            if before {
                gate.wait();
            }
            let won = job.begin_publication();
            if !before {
                gate.wait();
            }
            let again = job.begin_publication();
            job.finish();
            (won, again)
        });
        if before {
            r.cancel(id);
        }
        barrier.wait();
        if !before {
            r.shutdown();
        }
        assert_eq!(writer.join().map_err(|_| Error::Gap)?, (!before, false));
        check(
            &mut r,
            id,
            if before {
                Outcome::Cancelled
            } else {
                Outcome::Drained
            },
        )?;
    }
    Ok(())
}
