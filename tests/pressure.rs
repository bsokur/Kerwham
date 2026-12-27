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
        // Exact 20 Mb/s and 128 kb/s per source by cumulative byte counts.
        let len = ((i + 1) * 2_500_000 / 60 - i * 2_500_000 / 60) as usize;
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
        submit(&mut r, Track::Video, start, end, &frame[..len])?;
        copied += len;
        peak = peak.max(r.usage().bytes());
        while tick(units) < end {
            let a = tick(units);
            let b = tick(units + 1);
            let size = ((units + 1) * 1024 / 3 - units * 1024 / 3) as usize;
            for s in Source::ALL {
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
    let mut counts = [0; 4];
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
    assert_eq!(counts, [4320, 3374, 3374, 3374]);
    assert_eq!(r.usage(), Usage::default());
    mark("released", &r);
    println!(
        "peak={peak} peak_records={peak_records} copied={copied} counts={counts:?} replay={recording:?} latch_and_seal={elapsed:?}"
    );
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
