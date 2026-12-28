//! Fixed counters for the current generation. No packet references or
//! names are retained. Build the detailed view only on a desktop request.
use super::{Session, live_video};
use kerwham::{SECOND, Save, Track};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Counters {
    first: Option<i64>,
    last: Option<i64>,
    audio: [Option<i64>; kerwham::Source::ALL.len()],
    frames: u64,
    bytes: u64,
    save: Option<Instant>,
    published: Option<Duration>,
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
            Track::Mix | Track::SoundMix => {} // Diagnostics report input clocks only.
        }
    }
    pub(super) fn restart(&mut self) {
        *self = Self {
            save: self.save,
            published: self.published,
            ..Self::default()
        };
    }
    pub(super) fn accepted(&mut self) {
        self.save = Some(Instant::now());
    }
    pub(super) fn finished(&mut self, published: bool) {
        if let Some(at) = self.save.take()
            && published
        {
            self.published = Some(at.elapsed());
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

#[derive(Clone, Copy)]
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
    pub(crate) last_save: Option<Duration>,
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
            last_save: session.counters.published,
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
        c.finished(false);
        assert!(c.published.is_none());
        c.accepted();
        c.restart();
        c.finished(true);
        assert!(c.published.is_some() && c.rates().is_none());
        assert_eq!(c.offsets(), [None; 5]);
    }
}
