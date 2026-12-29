//! Reproducible synthetic memory traces. Only the integration-test executable
//! can opt into the diagnostic allocator. The library remains entirely safe Rust.
#[cfg(feature = "allocation-trace")]
#[path = "../src/allocations.rs"]
mod allocations;

use kerwham::*;
use std::time::{Duration, Instant};

const AVCC: &[u8] = &[
    1, 100, 0, 42, 255, 225, 0, 5, 103, 100, 0, 42, 128, 1, 0, 2, 104, 192,
];
const KEY: Key = Key::new(1, 1);
const LIMIT: usize = 176 * 1024 * 1024;

fn replay(tracks: usize) -> Result<Replay, Error> {
    let mut r = Replay::new(Limits::default());
    let audio = std::array::from_fn(|i| (i < tracks).then_some([0x11, 0x90]));
    r.start(
        Format::new(KEY, [1920, 1080], AVCC, audio)?,
        Policy::new(300, 30)?,
    )?;
    Ok(r)
}

fn submit(r: &mut Replay, track: Track, start: i64, end: i64, data: &[u8]) -> Result<(), Error> {
    r.push(Sample::new(
        KEY,
        track,
        Time(start),
        Time(start),
        end - start,
        data,
    ))
}

fn mark(stage: &str, r: &Replay) {
    println!(
        "{stage} bytes={} records={}",
        r.usage().bytes(),
        r.usage().records()
    );
    #[cfg(feature = "allocation-trace")]
    allocations::mark(stage);
}

#[test]
fn automatic_silence_allocations() -> Result<(), Error> {
    // Isolate the reserved lanes from video and the mix for paired traces.
    // Three distinct payloads model one 64 ms cycle at 128 kb/s per slot.
    const CYCLE: [&[u8]; 3] = [&[1; 341], &[2; 341], &[3; 342]];
    let format = Format::new(KEY, [1920, 1080], AVCC, [Some([0x11, 0x90]), None, None])?;
    let mut r = Replay::new(Limits::default());
    r.start(format.with_automatic()?, Policy::new(120, 0)?)?;
    mark("empty", &r);
    let tick = |n: i64| n * 1024 * SECOND / 48_000;
    for n in 0..5625 {
        for source in Source::AUTOMATIC {
            submit(
                &mut r,
                Track::Audio(source),
                tick(n),
                tick(n + 1),
                CYCLE[n as usize % 3],
            )?;
        }
    }
    mark("reserved", &r);
    assert_eq!(r.usage().records(), 16_875);
    for source in Source::AUTOMATIC {
        r.assign_application(source, &format!("slot{}.exe", source as usize))?;
        assert_eq!(r.coverage(Save::Audio(source))?.ticks(), 120 * SECOND);
    }
    r.pause();
    mark("cleared", &r);
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

// Exact byte rate at 60 fps by cumulative byte counts, with one IDR per second.
fn video_bytes(frame: &mut [u8], rate: i64, i: i64) -> Result<&[u8], Error> {
    let len = ((i + 1) * rate / 60 - i * rate / 60) as usize;
    frame[..4].copy_from_slice(
        &u32::try_from(len - 4)
            .map_err(|_| Error::Packet)?
            .to_be_bytes(),
    );
    frame[4..6].copy_from_slice(if i % 60 == 0 {
        &[0x65, 0xb8]
    } else {
        &[0x41, 0xe0]
    });
    Ok(&frame[..len])
}

#[test]
fn rolling_history_keeps_two_minutes_with_delayed_game_mic_and_mix() -> Result<(), Error> {
    let mut replay = Replay::new(Limits::default());
    let format = Format::new(
        KEY,
        [1920, 1080],
        AVCC,
        [Some([0x11, 0x90]), Some([0x11, 0x90]), None],
    )?;
    replay.start(format.with_mix()?, Policy::new(120, 30)?)?;
    // Finalize AAC at different times, with the derived mix up to 62 ms
    // behind video. Timestamps describe the original synchronized samples.
    let tracks = [
        (Track::Audio(Source::Game), 128, 10),
        (Track::Audio(Source::Microphone), 128, 20),
        (Track::Mix, 160, 40),
    ];
    let mut units = [0_i64; 3];
    let mut frame = [0x31; 20_834];
    let audio = [0x42; 427];
    let tick = |i: i64| i * 1024 * SECOND / 48_000;
    let mut minimum = i64::MAX;
    let mut peak = 0;
    for i in 0..185 * 60 {
        let start = i * SECOND / 60;
        let end = (i + 1) * SECOND / 60;
        let bytes = video_bytes(&mut frame, 1_250_000, i)?;
        submit(&mut replay, Track::Video, start, end, bytes)?;
        peak = peak.max(replay.usage().bytes());
        if start >= 125 * SECOND {
            minimum = minimum.min(replay.coverage(Save::Video)?.ticks());
        }
        for ((track, kbps, delay), unit) in tracks.into_iter().zip(&mut units) {
            while tick(*unit + 1) <= end - delay * SECOND / 1000 {
                let bytes = |i: i64| i * kbps * 8 / 3;
                let len = (bytes(*unit + 1) - bytes(*unit)) as usize;
                submit(
                    &mut replay,
                    track,
                    tick(*unit),
                    tick(*unit + 1),
                    &audio[..len],
                )?;
                peak = peak.max(replay.usage().bytes());
                *unit += 1;
            }
        }
    }
    println!("Minimum complete history {minimum} ticks, peak {peak} bytes");
    assert!(minimum >= 120 * SECOND);
    // Two minutes plus at most two seconds for keyframe alignment.
    assert!(peak <= 122 * (1_250_000 + 16_000 * 2 + 20_000));
    assert_eq!(replay.last_fault(), None);
    replay.pause();
    assert_eq!(replay.usage(), Usage::default());
    Ok(())
}

#[test]
fn long_replay() -> Result<(), Error> {
    let mut r = replay(3)?;
    let mut frame = vec![0x31; 41_667];
    let audio = [0x42; 342];
    let mut units = 0;
    let mut copied = 0;
    let mut peak = 0;
    let mut peak_records = 0;
    let tick = |unit: i64| unit * 1024 * SECOND / 48_000;
    mark("idle", &r);
    let begin = Instant::now();
    for i in 0..18_000_i64 {
        let start = i * SECOND / 60;
        let end = (i + 1) * SECOND / 60;
        let bytes = video_bytes(&mut frame, 2_500_000, i)?;
        submit(&mut r, Track::Video, start, end, bytes)?;
        copied += bytes.len();
        peak = peak.max(r.usage().bytes());
        while tick(units) < end {
            let a = tick(units);
            let b = tick(units + 1);
            let size = ((units + 1) * 1024 / 3 - units * 1024 / 3) as usize;
            for s in Source::BASE {
                submit(&mut r, Track::Audio(s), a, b, &audio[..size])?;
                copied += size;
                peak = peak.max(r.usage().bytes());
            }
            units += 1;
        }
        peak_records = peak_records.max(r.usage().records());
        assert!(peak <= LIMIT && peak_records <= 65_536);
        if i == 5_999 {
            mark("100s", &r);
        }
        if i == 11_999 {
            mark("200s", &r);
        }
    }
    let recording = begin.elapsed();
    mark("300s", &r);
    assert_eq!(units, 14_063);
    assert_eq!(r.last_fault(), None);
    let cutoff = Time(300 * SECOND);
    let before = r.usage();
    let seal = Instant::now();
    let id = r.request(Save::Video, cutoff, Duration::ZERO)?;
    let mut j = r.seal(Duration::ZERO)?;
    let elapsed = seal.elapsed();
    mark("sealed", &r);
    assert_eq!(r.usage(), before);
    let range = j.range();
    assert_eq!(range.start(), Time(228 * SECOND));
    assert_eq!(range.end(), cutoff);
    assert_eq!(range.shortage(), Some(Shortage::Capacity));
    let mut counts = [0; 5];
    let mut pts = range.start();
    let mut pinned = 0;
    r.pause();
    mark("writer only", &r);
    let held = r.usage().bytes();
    while let Some(v) = j.front() {
        assert!(v.pts() >= pts && v.end() <= cutoff && v.end() > v.pts());
        pts = v.pts();
        let slot = match v.track() {
            Track::Video => 0,
            Track::Audio(s) => 1 + s as usize,
            Track::Mix => 4,
        };
        counts[slot] += 1;
        pinned += v.bytes().len();
        j.advance();
        assert_eq!(r.usage().bytes(), held - pinned);
    }
    j.finish();
    assert_eq!(
        r.take_receipt().map(|x| (x.id(), x.outcome())),
        Some((id, Outcome::Drained))
    );
    assert_eq!(counts, [4320, 3374, 3374, 3374, 0]);
    assert_eq!(r.usage(), Usage::default());
    mark("released", &r);
    println!(
        "peak={peak} peak_records={peak_records} copied={copied} counts={counts:?} replay={recording:?} latch_and_seal={elapsed:?}"
    );
    Ok(())
}

#[test]
fn three_sources_and_mix_hit_record_limit_before_payload_limit() -> Result<(), Error> {
    record_limit_with_mix(&Source::BASE, 36, 12_374, 65_336)
}

#[test]
fn five_originals_and_mix_share_one_record_budget() -> Result<(), Error> {
    record_limit_with_mix(&Source::ALL, 108, 8_999, 65_514)
}

fn record_limit_with_mix(
    sources: &[Source],
    start: i64,
    units: usize,
    pinned: usize,
) -> Result<(), Error> {
    let mut r = Replay::new(Limits::default());
    let mut format = Format::new(KEY, [1920, 1080], AVCC, [Some([0x11, 0x90]); 3])?.with_mix()?;
    if sources == Source::ALL {
        format = format
            .with_application(Source::App1, "Calls.exe")?
            .with_application(Source::App2, "Talk.exe")?;
    }
    let policy = Policy::new(300, 30)?;
    r.start(format, policy)?;
    // Tiny synthetic packets isolate the record ceiling. One IDR per second.
    let mut unit = 0;
    let tick = |u: i64| u * 1024 * SECOND / 48_000;
    for i in 0..18_000_i64 {
        let frame = if i % 60 == 0 {
            [0, 0, 0, 2, 0x65, 0xb8]
        } else {
            [0, 0, 0, 2, 0x41, 0xe0]
        };
        let end = (i + 1) * SECOND / 60;
        submit(&mut r, Track::Video, i * SECOND / 60, end, &frame)?;
        while tick(unit) < end {
            let start = tick(unit);
            unit += 1;
            for &s in sources {
                submit(&mut r, Track::Audio(s), start, tick(unit), &[1])?;
            }
            submit(&mut r, Track::Mix, start, tick(unit), &[2])?;
        }
        assert!(r.usage().records() <= 65_536);
    }
    let range = r.coverage(Save::Video)?;
    assert_eq!(range.shortage(), Some(Shortage::Capacity));
    assert_eq!(range.start(), Time(start * SECOND));
    assert_eq!(range.end(), Time(300 * SECOND));
    let estimate = policy.estimate_replay(1, sources.len() as u8, true, 60, Limits::default())?;
    assert_eq!(estimate / SECOND, range.ticks() / SECOND);
    assert!(r.usage().bytes() < 1_000_000);
    let sound = r.range(Save::SoundMix, range.end())?;
    assert_eq!(sound.shortage(), Some(Shortage::Capacity));
    assert!(sound.start() >= range.start() && sound.start().0 - range.start().0 < 213_334);
    assert!(sound.end() <= range.end() && range.end().0 - sound.end().0 < 213_334);
    let before = r.usage();
    r.request(Save::SoundMix, range.end(), Duration::ZERO)?;
    let mut audio = r.seal(Duration::ZERO)?;
    assert_eq!(audio.range(), sound);
    assert_eq!(audio.payload_bytes(), units);
    assert_eq!(r.usage(), before);
    while let Some(v) = audio.front() {
        assert_eq!(v.track(), Track::Mix);
        audio.advance();
    }
    audio.finish();
    assert_eq!(
        r.take_receipt().map(|r| r.outcome()),
        Some(Outcome::Drained)
    );
    r.request(Save::Video, range.end(), Duration::ZERO)?;
    let job = r.seal(Duration::ZERO)?;
    for &s in sources {
        assert_eq!(job.track_info(Track::Audio(s)), job.track_info(Track::Mix));
    }
    assert_eq!(job.track_info(Track::Mix), Some((sound.start(), units)));
    r.pause();
    assert_eq!(r.usage().records(), pinned);
    drop(job);
    assert_eq!(r.usage(), Usage::default());
    Ok(())
}

#[test]
fn both_production_ceilings_are_exact_and_pinned() -> Result<(), Error> {
    for (size, n, reason) in [
        (6, 65_536, Error::Records),
        (4 * 1024 * 1024, 44, Error::Bytes),
    ] {
        let mut r = replay(0)?;
        let mut frame = vec![1; size];
        frame[..4].copy_from_slice(
            &u32::try_from(size - 4)
                .map_err(|_| Error::Packet)?
                .to_be_bytes(),
        );
        frame[4..6].copy_from_slice(&[0x65, 0xb8]);
        for i in 0..n {
            submit(&mut r, Track::Video, i, i + 1, &frame)?;
        }
        let full = r.usage();
        assert_eq!(
            (full.bytes(), full.records()),
            (size * n as usize, n as usize)
        );
        r.request(Save::Video, Time(n), Duration::ZERO)?;
        let job = r.seal(Duration::ZERO)?;
        assert_eq!(submit(&mut r, Track::Video, n, n + 1, &frame), Err(reason));
        assert!(job.cancelled());
        assert_eq!(r.usage(), full);
        drop(job);
        assert_eq!(
            r.take_receipt().map(|x| x.outcome()),
            Some(Outcome::Cancelled)
        );
        assert_eq!(r.usage(), Usage::default());
    }
    Ok(())
}
