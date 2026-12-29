use crate::{fixture::*, *};

#[test]
fn full_history_waits_for_the_last_audio_packet_before_expiring_an_idr() -> Result<(), Error> {
    let mix = |i| {
        let mut sample = audio(Source::Game, i, 0);
        sample.track = Track::Mix;
        sample
    };
    let mut replay = Replay::new(Limits::default());
    replay.start(format(1, 3)?.with_mix()?, Policy::new(15, 0)?)?;
    for i in 0..15 {
        replay.push(video(1, i, true))?;
    }
    for i in 0..750 {
        replay.push(audio(Source::Game, i, 0))?;
        replay.push(audio(Source::Microphone, i, 0))?;
        if i < 749 {
            replay.push(mix(i))?;
        }
    }
    replay.push(video(1, 15, true))?;
    let ready = replay.coverage(Save::Video)?;
    assert_eq!(ready.start(), at(0));
    assert_eq!(ready.shortage(), None);
    replay.push(mix(749))?;
    let caught_up = replay.coverage(Save::Video)?;
    assert_eq!((caught_up.start(), caught_up.end()), (at(1), at(16)));
    assert_eq!(replay.usage().records(), 15 + 3 * (750 - 47));
    Ok(())
}

#[test]
fn stalled_audio_cannot_hold_video_beyond_the_alignment_allowance() -> Result<(), Error> {
    let mut replay = Replay::new(Limits::default());
    replay.start(format(1, 1)?, Policy::new(20, 0)?)?;
    replay.push(audio(Source::Game, 0, 0))?;
    for i in 0..20 {
        replay.push(video(1, i, true))?;
    }
    replay.set_history(15)?;
    // A stalled clock cannot keep more than the target plus two seconds.
    // F9 retains its independent AAC unit on the audio clock.
    assert_eq!(replay.usage().records(), 17 + 1);
    replay.push(video(1, 20, true))?;
    assert_eq!(replay.usage().records(), 17 + 1);
    assert!(replay.coverage(Save::Audio(Source::Game)).is_ok());
    Ok(())
}

#[test]
fn warmup_exact_and_between_idrs() -> Result<(), Error> {
    let mut r = live(0)?;
    assert_eq!(r.push(video(1, 1, false)), Err(Error::Waiting));
    assert_eq!(r.state(), State::Buffering);
    for i in 2..130 {
        r.push(video(1, i, true))?;
        if i == 19 {
            let short = r.coverage(Save::Video)?;
            assert_eq!(
                (short.ticks(), short.shortage()),
                (18 * SECOND, Some(Shortage::WarmingUp))
            );
        }
    }
    assert_eq!(r.range(Save::Video, at(130))?.start(), at(10));
    assert_eq!(r.usage().records(), 120);
    for i in 130..183 {
        r.push(video(1, i, true))?;
    }
    let h = Time(183 * SECOND + 4_000_000);
    r.push(Sample::new(
        Key::new(1, 1),
        Track::Video,
        at(183),
        at(183),
        4_000_000,
        IDR,
    ))?;
    let range = r.range(Save::Video, h)?;
    assert_eq!(
        (range.start(), range.end(), range.shortage()),
        (at(63), h, None)
    );
    assert_eq!(r.state(), State::Ready);
    assert_eq!(r.range(Save::Video, at(184)), Err(Error::Waiting));
    Ok(())
}

#[test]
fn tiny_quota_evicts_only_whole_groups_and_never_keeps_an_orphan() -> Result<(), Error> {
    let mut r = Replay::new(Limits::new(17, 4)?);
    r.start(format(1, 0)?, Policy::default())?;
    for i in 0..3 {
        r.push(Sample::new(
            Key::new(1, 1),
            Track::Video,
            at(i),
            at(i),
            SECOND,
            &[0, 0, 0, 4, 0x65, 0xb8, 1, 2],
        ))?;
    }
    let range = r.coverage(Save::Video)?;
    assert_eq!(
        (range.start(), range.shortage()),
        (at(1), Some(Shortage::Capacity))
    );
    assert_eq!(r.usage().bytes(), 16);
    r.push(video(1, 3, false))?;
    assert_eq!(r.coverage(Save::Video)?.start(), at(2));
    r.push(video(1, 4, true))?;
    assert_eq!(r.coverage(Save::Video)?.start(), at(4));
    assert_eq!(r.usage().records(), 1);
    assert_eq!(r.push(video(1, 6, false)), Err(Error::Gap));
    assert_eq!(r.push(video(1, 7, false)), Err(Error::Waiting));
    r.push(video(1, 8, true))?;
    assert_eq!(r.coverage(Save::Video)?.shortage(), Some(Shortage::Gap));
    Ok(())
}

#[test]
fn audio_before_video_yields_only_leading_packets_under_record_pressure() -> Result<(), Error> {
    let mut r = Replay::new(Limits::new(20_000, 705)?);
    r.start(format(1, 4)?, Policy::default())?;
    let discord = Save::Audio(Source::Discord);
    for i in 0..750 {
        r.push(audio(Source::Discord, i, 0))?;
        if i == 374 {
            assert_eq!(r.coverage(discord)?.ticks(), 8 * SECOND);
            assert_eq!(r.coverage(Save::Video), Err(Error::Waiting));
        }
    }
    assert_eq!(
        r.range(Save::Audio(Source::Game), at(16)),
        Err(Error::Disabled)
    );
    assert_eq!(
        r.coverage(discord)?.start(),
        audio(Source::Discord, 45, 0).pts
    );
    for i in 12..16 {
        r.push(video(1, i, true))?;
    }
    assert_eq!(r.coverage(Save::Video)?.start(), at(12));
    assert_eq!(
        r.coverage(discord)?.start(),
        audio(Source::Discord, 49, 0).pts
    );
    Ok(())
}

#[test]
fn stop_beats_both_full_queues_and_late_generations() -> Result<(), Error> {
    let mut r = live(1)?;
    for i in 0..32 {
        r.enqueue(video(1, i, true))?;
    }
    for i in 0..64 {
        r.enqueue(audio(Source::Game, i, 0))?;
    }
    assert_eq!((r.queued(), r.usage().bytes()), (96, 256));
    r.pause();
    assert!(!r.dequeue()?);
    assert_eq!(r.usage(), Usage::default());
    assert_eq!(r.start(format(1, 0)?, Policy::default()), Err(Error::Stale));
    r.start(format(2, 0)?, Policy::default())?;
    r.push(video(2, 0, true))?;
    assert_eq!(r.push(video(1, 1, true)), Err(Error::Stale));
    assert_eq!(r.lost(Key::new(1, 1)), Err(Error::Stale));
    assert_eq!(r.usage().records(), 1);
    assert_eq!(r.push(video(2, 0, true)), Err(Error::Clock));
    assert_eq!(r.state(), State::Faulted);
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn overflow_discontinuity_and_changed_format_cannot_reuse_history() -> Result<(), Error> {
    let mut r = live(1)?;
    for i in 0..32 {
        r.enqueue(video(1, i, true))?;
    }
    assert_eq!(r.enqueue(video(1, 32, true)), Err(Error::QueueFull));
    for i in 0..64 {
        r.enqueue(audio(Source::Game, i, 0))?;
    }
    assert_eq!(r.enqueue(audio(Source::Game, 64, 0)), Err(Error::QueueFull));
    assert_eq!(r.usage(), Usage::default());
    r.push(audio(Source::Game, 0, 0))?;
    assert_eq!(r.push(audio(Source::Game, 2, 0)), Err(Error::Gap));
    assert_eq!(r.usage(), Usage::default());
    r.push(video(1, 0, true))?;
    assert_eq!(
        r.push(Sample::new(
            Key::new(1, 2),
            Track::Video,
            at(1),
            at(1),
            SECOND,
            IDR
        )),
        Err(Error::Format)
    );
    assert_eq!(r.state(), State::Faulted);
    Ok(())
}

#[test]
fn history_and_recovery_limits_use_checked_units() -> Result<(), Error> {
    for (s, g) in [(14, 30), (301, 30), (120, 61)] {
        assert!(Policy::new(s, g).is_err());
    }
    let p = Policy::new(300, 0)?;
    assert_eq!(p.history_ticks(), 300 * SECOND);
    assert_eq!(p.grace_seconds(), 0);
    assert_eq!(
        Policy::default().estimate(10, 1, Limits::default())?,
        120 * SECOND
    );
    let estimate = p.estimate(20, 3, Limits::default())?;
    assert!((724_000_000..725_000_000).contains(&estimate));
    for mbps in [21, 50, 60] {
        let limits = Limits::default();
        assert_eq!(
            p.estimate(mbps, 0, limits)?,
            limits.bytes() as i64 * 8 * SECOND / (i64::from(mbps) * 1_000_000)
        );
    }
    for mbps in [0, 61, u8::MAX] {
        assert_eq!(p.estimate(mbps, 0, Limits::default()), Err(Error::Settings));
    }
    assert!(p.estimate(10, 6, Limits::default()).is_err());
    assert!(
        p.estimate_replay(1, 0, true, 30, Limits::default())
            .is_err()
    );
    assert!(p.estimate_replay(1, 3, true, 0, Limits::default()).is_err());
    assert_eq!(
        p.estimate_replay(1, 3, true, 60, Limits::default())? / SECOND,
        264
    );
    assert_eq!(
        p.estimate_replay(1, 3, true, 30, Limits::default())?,
        300 * SECOND
    );
    assert_eq!(p.estimate(1, 3, Limits::default())?, 300 * SECOND);
    Ok(())
}

#[test]
fn shared_mix_estimate_counts_one_stream_for_the_full_history() -> Result<(), Error> {
    let p = Policy::default();
    let limits = Limits::default();
    // 1 Mb/s video, two originals at 128 kb/s and one shared 160 kb/s mix.
    for (seconds, bytes) in [(5, 885_000), (20, 3_540_000)] {
        assert_eq!(
            p.estimate_replay(1, 2, true, 30, Limits::new(bytes, limits.records())?)?,
            seconds * SECOND
        );
    }
    // 30 video packets/s and 46.875 packets/s per AAC track.
    for (seconds, records) in [(8, 1365), (32, 5460)] {
        assert_eq!(
            p.estimate_replay(1, 2, true, 30, Limits::new(limits.bytes(), records)?)?,
            seconds * SECOND
        );
    }
    Ok(())
}

#[test]
fn evicting_the_open_group_keeps_the_clock_and_reports_broken_dependencies() -> Result<(), Error> {
    let mut r = Replay::new(Limits::new(6, 1)?);
    r.start(format(1, 0)?, Policy::default())?;
    r.push(video(1, 0, true))?;
    assert_eq!(r.push(video(1, 1, false)), Err(Error::Gap));
    assert_eq!(r.last_fault(), Some(Error::Gap));
    r.push(video(1, 2, true))?;
    assert_eq!(r.push(video(1, 2, true)), Err(Error::Clock));
    assert_eq!(r.state(), State::Faulted);
    Ok(())
}

#[test]
fn bounded_malformed_input_and_extreme_clocks_fail_without_reservation() -> Result<(), Error> {
    let mut pool = Pool::new(Limits::new(64, 1)?);
    let format = format(1, 0)?;
    // All 16-bit NAL lengths, with a two-byte slice body available at most.
    // Alternate valid and invalid time spans including both signed endpoints.
    for n in 0..=u16::MAX {
        let [hi, lo] = n.to_be_bytes();
        let data = [0, 0, hi, lo, 0x65, 0xb8];
        let pts = match n % 4 {
            0 => Time(i64::MAX),
            1 => Time(i64::MIN),
            _ => at(0),
        };
        let unit = Sample::new(format.key(), Track::Video, pts, pts, SECOND, &data);
        match pool.store(&format, unit) {
            Ok(packet) => assert!(n == 2 && packet.idr()),
            Err(e) => assert!(n != 2 && matches!(e, Error::Clock | Error::Packet)),
        }
        assert_eq!(pool.usage(), Usage::default());
    }
    let mut r = live(0)?;
    let start = Time(i64::MIN);
    r.push(Sample::new(
        format.key(),
        Track::Video,
        start,
        start,
        1,
        IDR,
    ))?;
    assert_eq!(r.coverage(Save::Video)?.ticks(), 1);
    assert_eq!(r.range(Save::Video, Time(i64::MAX)), Err(Error::Waiting));
    Ok(())
}
