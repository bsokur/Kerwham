//! Fixed counters for the current generation. No packet references or
//! names are retained. Build the detailed view only on a desktop request.
use super::{Session, live_video};
use crate::replay_writer::Stages;
use kerwham::{SECOND, Save, Track};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SaveTiming {
    pub(crate) total: Duration,
    pub(crate) stages: Stages,
}

#[derive(Default)]
pub(super) struct Counters {
    first: Option<i64>,
    last: Option<i64>,
    audio: [Option<i64>; kerwham::Source::ALL.len()],
    frames: u64,
    bytes: u64,
    save: Option<Instant>,
    last_save: Option<SaveTiming>,
    slowest_save: Option<SaveTiming>,
}
impl Counters {
    pub(super) fn observe(&mut self, track: Track, pts: i64, duration: i64, bytes: usize) {
        let end = pts.checked_add(duration);
        match track {
            Track::Video => {
                self.first.get_or_insert(pts);
                self.last = end;
                self.frames = self.frames.saturating_add(1);
                self.bytes = self.bytes.saturating_add(bytes as u64);
            }
            Track::Audio(source) => self.audio[source as usize] = end,
            Track::Mix => {} // Diagnostics report input clocks only.
        }
    }
    pub(super) fn restart(&mut self) {
        *self = Self {
            save: self.save,
            last_save: self.last_save,
            slowest_save: self.slowest_save,
            ..Self::default()
        };
    }
    pub(super) fn accepted(&mut self) {
        self.save = Some(Instant::now());
    }
    pub(super) fn finished(&mut self, stages: Option<Stages>) {
        if let (Some(at), Some(stages)) = (self.save.take(), stages) {
            let timing = SaveTiming {
                total: at.elapsed(),
                stages,
            };
            self.last_save = Some(timing);
            if self.slowest_save.is_none_or(|old| timing.total > old.total) {
                self.slowest_save = Some(timing);
            }
        }
    }
    fn rates(&self) -> Option<(f64, f64)> {
        let span = self.last?.checked_sub(self.first?)?;
        if span <= 0 {
            return None;
        }
        let seconds = span as f64 / SECOND as f64;
        Some((
            self.frames as f64 / seconds,
            self.bytes as f64 * 8.0 / 1_000_000.0 / seconds,
        ))
    }
    fn offsets(&self) -> [Option<i64>; kerwham::Source::ALL.len()] {
        self.audio.map(|end| end?.checked_sub(self.last?))
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Sample {
    pub(crate) system_audio: bool,
    pub(crate) automatic_audio: bool,
    pub(crate) stats: live_video::Stats,
    pub(crate) rates: Option<(f64, f64)>,
    pub(crate) offsets: [Option<i64>; kerwham::Source::ALL.len()],
    pub(crate) total: usize,
    pub(crate) pinned: usize,
    pub(crate) records: usize,
    pub(crate) retained: i64,
    pub(crate) last_save: Option<SaveTiming>,
    pub(crate) slowest_save: Option<SaveTiming>,
    pub(crate) elapsed: Duration,
}

impl Sample {
    pub(super) fn read(session: &Session<'_>) -> Self {
        let usage = session.replay.usage();
        let mut offsets = session.counters.offsets();
        if session.options.automatic {
            for (slot, assigned) in offsets[2..].iter_mut().zip(session.assigned) {
                if !assigned {
                    *slot = None;
                }
            }
        }
        Self {
            system_audio: session.options.system.is_some(),
            automatic_audio: session.options.automatic,
            stats: session.stats,
            rates: session.counters.rates(),
            offsets,
            total: usage.bytes(),
            pinned: session.replay.pinned_bytes(),
            records: usage.records(),
            retained: session
                .replay
                .coverage(Save::Video)
                .map_or(0, |r| r.ticks()),
            last_save: session.counters.last_save,
            slowest_save: session.counters.slowest_save,
            elapsed: session.start.elapsed(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kerwham::Source;

    #[test]
    fn generation_rates_track_offsets_and_only_completed_saves() {
        let mut c = Counters::default();
        assert!(c.rates().is_none());
        for n in 0..30 {
            let t = n * SECOND / 30;
            c.observe(Track::Video, t, (n + 1) * SECOND / 30 - t, 25_000);
        }
        c.observe(Track::Audio(Source::Game), SECOND, 500, 10);
        c.observe(Track::Audio(Source::Discord), SECOND - 1500, 500, 10);
        c.observe(Track::Audio(Source::App2), SECOND + 100, 500, 10);
        assert_eq!(c.offsets(), [Some(500), None, Some(-1000), None, Some(600)]);
        assert_eq!(c.rates(), Some((30., 6.)));
        c.accepted();
        c.finished(None);
        assert!(c.last_save.is_none() && c.slowest_save.is_none());
        c.accepted();
        c.restart();
        c.finished(Some(Stages::default()));
        assert!(c.last_save.is_some() && c.rates().is_none());
        assert_eq!(c.offsets(), [None; 5]);
    }

    #[test]
    fn faster_saves_and_cancellation_preserve_the_slowest_breakdown() {
        let mut c = Counters::default();
        let sync = Duration::from_secs(5);
        c.save = Some(Instant::now() - Duration::from_secs(6));
        c.finished(Some(Stages {
            sync,
            ..Stages::default()
        }));
        c.restart();
        c.accepted();
        c.finished(Some(Stages::default()));
        c.accepted();
        c.finished(None);
        assert_eq!(
            c.last_save.map(|s| s.stages.elapsed()),
            Some(Duration::ZERO)
        );
        assert_eq!(c.slowest_save.map(|s| s.stages.sync), Some(sync));
    }
}
