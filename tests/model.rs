//! Compare the live index to a small exhaustive search over possible starts.
//! Each event number tags a distinct payload, including across session resets.
#![forbid(unsafe_code)]

use kerwham::*;
use std::{collections::BTreeMap, time::Duration};

const AVCC: &[u8] = &[
    1, 100, 0, 42, 255, 225, 0, 5, 103, 100, 0, 42, 128, 1, 0, 2, 104, 192,
];

#[derive(Clone)]
struct Frame {
    event: u8,
    at: Time,
    idr: bool,
    bytes: Vec<u8>,
}

impl Frame {
    fn new(event: u8, at: Time, idr: bool, size: u8) -> Self {
        let mut bytes = vec![event; usize::from(size)];
        bytes[..4].copy_from_slice(&[0, 0, 0, size - 4]);
        let header = if idr { [0x65, 0xb8] } else { [0x41, 0xe0] };
        bytes[4..6].copy_from_slice(&header);
        Self {
            event,
            at,
            idr,
            bytes,
        }
    }

    fn sample(&self, key: Key) -> Sample<'_> {
        Sample::new(key, Track::Video, self.at, self.at, SECOND, &self.bytes)
    }
}

struct Writer {
    id: u64,
    key: Key,
    job: Job,
    pinned: Vec<Frame>,
    cancelled: bool,
}

impl Writer {
    fn check(&self) {
        assert_eq!(self.job.format().key(), self.key);
        assert_eq!(self.job.cancelled(), self.cancelled);
        if !self.cancelled {
            let next = self.job.front();
            if let Some(v) = &next {
                assert_eq!(v.track(), Track::Video);
                assert_eq!(v.end(), Time(v.pts().0 + SECOND));
            }
            assert_eq!(
                next.as_ref().map(|v| (v.pts(), v.idr(), v.bytes())),
                self.pinned
                    .first()
                    .map(|p| (p.at, p.idr, p.bytes.as_slice()))
            );
        }
    }

    fn consume_one(&mut self) {
        self.check();
        if !self.cancelled && !self.pinned.is_empty() {
            self.pinned.remove(0);
            self.job.advance();
        }
    }

    fn close(mut self, replay: &mut Replay, fail: bool) {
        self.check();
        let expected = if fail || self.cancelled {
            drop(self.job);
            if self.cancelled {
                Outcome::Cancelled
            } else {
                Outcome::Failed
            }
        } else {
            while !self.pinned.is_empty() {
                self.consume_one();
            }
            self.check();
            self.job.finish();
            Outcome::Drained
        };
        let receipt = replay
            .take_receipt()
            .map(|r| (r.id(), r.key(), r.outcome()));
        assert_eq!(receipt, Some((self.id, self.key, expected)));
        assert!(replay.take_receipt().is_none());
    }
}

fn union(live: &[Frame], writer: Option<&Writer>) -> (usize, usize) {
    let pinned = writer.into_iter().flat_map(|w| &w.pinned);
    let records: BTreeMap<_, _> = live
        .iter()
        .chain(pinned)
        .map(|p| (p.event, p.bytes.len()))
        .collect();
    (records.values().sum(), records.len())
}

fn session(replay: &mut Replay, generation: u64) -> Result<Key, Error> {
    let key = Key::new(generation, 1);
    let format = Format::new(key, [1920, 1080], AVCC, [None; 3])?;
    replay.start(format, Policy::new(15, 30)?)?;
    Ok(key)
}

fn trace(seed: u64) -> Result<(), Error> {
    // Vary the limiting resource. Under tight limits every frame is an
    // independent group. Roomier traces vary GOP lengths between 1 and 2 s.
    let (bytes, records) = match seed % 3 {
        0 => (48 + seed as usize % 70, 32),
        1 => (1024, 2 + seed as usize % 7),
        _ => (1024, 48),
    };
    let mut replay = Replay::new(Limits::new(bytes, records)?);
    let mut generation = 1;
    let mut key = session(&mut replay, generation)?;
    let mut live = Vec::<Frame>::new();
    let mut writer: Option<Writer> = None;
    let mut h = 0;
    let mut state = seed;
    for event in 1..=128_u8 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let roll = (state >> 32) as u32;
        let now = Duration::from_millis(event.into());
        match roll % 100 {
            0..=2 => {
                replay.pause();
                live.clear();
                generation += 1;
                key = session(&mut replay, generation)?;
                h = 0;
            }
            3..=9 if generation > 1 => {
                let old = Key::new(generation - 1, 1);
                let late = Frame::new(event, Time(h), true, 8);
                assert!(matches!(replay.push(late.sample(old)), Err(Error::Stale)));
            }
            10..=20 if writer.is_some() => {
                assert!(matches!(
                    replay.request(Save::Video, Time(h), now),
                    Err(Error::Busy)
                ));
            }
            10..=20 if !live.is_empty() => {
                let id = replay.request(Save::Video, Time(h), now)?;
                let job = replay.seal(now)?;
                assert_eq!(job.range().start(), live[0].at);
                assert_eq!(job.range().end(), Time(h));
                writer = Some(Writer {
                    id,
                    key,
                    job,
                    pinned: live.clone(),
                    cancelled: false,
                });
            }
            21..=26 if let Some(w) = writer.take() => w.close(&mut replay, roll.is_multiple_of(2)),
            27..=35 if let Some(w) = &mut writer => w.consume_one(),
            _ => {
                let idr = records < 48 || roll & 256 != 0 || !live.last().is_some_and(|f| f.idr);
                let frame = Frame::new(event, Time(h), idr, 7 + (roll >> 16) as u8 % 18);
                let admitted = replay.push(frame.sample(key));
                live.push(frame);
                h += SECOND;
                // Try every playable suffix, preferring the longest that fits
                // and allowing one GOP of pre-roll for the requested window.
                let earliest = live
                    .iter()
                    .rposition(|f| f.idr && f.at.0 <= h - 15 * SECOND)
                    .unwrap_or(0);
                let start = (earliest..live.len()).find(|&i| {
                    let (b, n) = union(&live[i..], writer.as_ref());
                    live[i].idr && b <= bytes && n <= records
                });
                if let Some(i) = start {
                    assert_eq!(admitted, Ok(()), "seed {seed}, event {event}");
                    live.drain(..i);
                } else {
                    assert!(
                        matches!(admitted, Err(Error::Bytes | Error::Records)),
                        "seed {seed}, event {event}"
                    );
                    live.clear();
                    if let Some(w) = &mut writer {
                        w.cancelled = true;
                    }
                }
            }
        }
        if let Some(w) = &writer {
            w.check();
        }
        let usage = replay.usage();
        let expected = union(&live, writer.as_ref());
        assert_eq!(
            (usage.bytes(), usage.records()),
            expected,
            "seed {seed}, event {event}"
        );
        assert!(expected.0 <= bytes && expected.1 <= records);
        assert_eq!(replay.state() == State::Ready, !live.is_empty());
        assert_eq!(
            replay
                .range(Save::Video, Time(h))
                .map(|r| (r.start(), r.end())),
            live.first().map(|p| (p.at, Time(h))).ok_or(Error::Waiting),
            "seed {seed}, event {event}"
        );
    }
    replay.pause();
    if let Some(w) = writer {
        w.close(&mut replay, false);
    }
    assert_eq!((replay.usage().bytes(), replay.usage().records()), (0, 0));
    Ok(())
}

#[test]
fn generated_replay_matches_exhaustive_suffix_model() {
    for seed in 1..=256 {
        assert_eq!(trace(seed), Ok(()), "seed {seed}");
    }
}
