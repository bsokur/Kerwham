//! The moving fixture must advance in actual WGC time. Never synthesize missing frames.
use crate::Error;
pub(crate) use kerwham::SECOND;
use std::time::Duration;

/// Timing stops use deltas in 100 ns units. Never report a device ID,
/// an absolute capture time or a sample from the affected input.
#[derive(Debug)]
pub(crate) enum Fault {
    AudioAge(i64),
    AudioSequence,
    AudioDrift(i64),
    AudioStall,
    VideoLead(i64),
    VideoStall(i64),
    VideoSequence,
    VideoRewind(i64),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AudioAge(age) => write!(
                f,
                "Audio packet age outside the capture window ({age} ticks)"
            ),
            Self::AudioSequence => f.write_str("Invalid or non-increasing audio packet"),
            Self::AudioDrift(delta) => write!(f, "Audio drift exceeded 40 ms ({delta} ticks)"),
            Self::AudioStall => f.write_str("No audio packet for over 500 ms"),
            Self::VideoLead(delta) => write!(
                f,
                "Window frame more than two periods ahead ({delta} ticks)"
            ),
            Self::VideoStall(delta) => write!(
                f,
                "Window frame progress outside the two-second limit ({delta} ticks)"
            ),
            Self::VideoSequence => f.write_str("Invalid window timestamp"),
            Self::VideoRewind(delta) => write!(f, "Window time moved back by {delta} ticks"),
        }
    }
}

/// High-water mark of raw WGC timestamps, independent of encoder pacing
/// and static resubmissions. Only a newer frame may replace the GPU image.
pub(crate) fn newer_frame(pts: i64, observed: Option<i64>) -> bool {
    pts >= 0 && observed.is_none_or(|prior| pts > prior)
}

pub(crate) const END: i64 = 30 * SECOND;
const FPS: i64 = 60;

/// Allow up to one frame period for the next input credit, in stop-aware steps.
pub(crate) fn credit_backoff(elapsed: Duration, credited: bool) -> Option<Duration> {
    const PERIOD: Duration = Duration::from_nanos(1_000_000_000 / FPS as u64);
    if credited || elapsed >= PERIOD {
        return None;
    }
    Some(Duration::from_millis(1).min(PERIOD - elapsed))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pts(pub(crate) i64);
#[derive(Debug, PartialEq)]
pub(crate) enum Decision {
    Snapshot,
    Take(Pts),
    Pace,
    End,
}

/// Measure the WGC stream before pacing, excluding the startup snapshot and cutoff.
#[derive(Default)]
pub(crate) struct Clock {
    snapshot_seen: bool,
    origin: Option<i64>,
    previous: Option<i64>,
    longest: i64,
    over_25ms: u32,
    due: i64,
    selected: i64,
}
impl Clock {
    /// Start the file at the first frame the encoder can actually accept.
    pub(crate) fn retry_origin(&mut self) {
        self.origin = None;
        self.due = 0;
        self.selected = 0;
    }

    pub(crate) fn next(&mut self, timestamp: i64) -> Result<Decision, Error> {
        if timestamp < 0 || self.previous.is_some_and(|last| timestamp <= last) {
            return Err(Error::Clock);
        }
        // The initial snapshot can predate motion while the picker dismisses.
        if !self.snapshot_seen {
            self.snapshot_seen = true;
            return Ok(Decision::Snapshot);
        }
        let elapsed = timestamp - *self.origin.get_or_insert(timestamp);
        if elapsed >= END {
            return Ok(Decision::End);
        }
        if let Some(prior) = self.previous.replace(timestamp) {
            let delta = timestamp - prior;
            self.longest = self.longest.max(delta);
            self.over_25ms += u32::from(delta > 250_000);
        }
        // Scale the bounded elapsed time instead of rounding a 1/60 s period.
        // Allow half a frame of early jitter. A late frame shifts the deadline
        // forward so clock drift cannot push two good updates into one slot.
        // A stall never banks credit for a subsequent burst.
        let now = elapsed * FPS;
        if now + SECOND / 2 < self.due || self.selected >= END * FPS / SECOND {
            return Ok(Decision::Pace);
        }
        self.due = self.due.max(now) + SECOND;
        self.selected += 1;
        Ok(Decision::Take(Pts(elapsed)))
    }

    pub(crate) fn report(&self) {
        if let Some(origin) = self.origin {
            println!("WGC origin={origin} (QPC in 100 ns ticks)");
        }
        println!(
            "Initial snapshot and cutoff excluded. Max WGC interval={} ticks, intervals over 25 ms={}",
            self.longest, self.over_25ms
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credit_wait_stops_at_credit_or_one_frame() {
        let ms = Duration::from_millis;
        assert_eq!(credit_backoff(ms(0), false), Some(ms(1)));
        assert_eq!(credit_backoff(ms(3), true), None);
        assert_eq!(
            credit_backoff(ms(16), false),
            Some(Duration::from_nanos(666_666))
        );
        assert_eq!(credit_backoff(ms(17), false), None);
    }

    fn after_snapshot() -> Result<Clock, Error> {
        let mut clock = Clock::default();
        assert_eq!(clock.next(0)?, Decision::Snapshot);
        Ok(clock)
    }

    #[test]
    fn startup_snapshot_does_not_stretch_the_first_sample() -> Result<(), Error> {
        let mut clock = after_snapshot()?;
        assert_eq!(clock.next(1_501_562)?, Decision::Take(Pts(0)));
        assert_eq!(clock.next(1_668_400)?, Decision::Take(Pts(166_838)));
        assert!(clock.next(1_668_400).is_err());
        assert_eq!(clock.next(END + 1_501_562)?, Decision::End);
        assert_eq!(clock.longest, 166_838);
        assert_eq!(clock.over_25ms, 0);
        Ok(())
    }
    #[test]
    fn first_capacity_skip_restarts_pts_without_skipping_another_snapshot() -> Result<(), Error> {
        let mut clock = after_snapshot()?;
        assert_eq!(clock.next(10)?, Decision::Take(Pts(0)));
        clock.retry_origin();
        assert_eq!(clock.next(160_000)?, Decision::Take(Pts(0)));
        assert_eq!(clock.origin, Some(160_000));
        Ok(())
    }
    #[test]
    fn preserves_elapsed_time_and_excludes_cutoff() -> Result<(), Error> {
        let mut clock = after_snapshot()?;
        assert_eq!(clock.next(42)?, Decision::Take(Pts(0)));
        assert_eq!(clock.next(2042)?, Decision::Pace);
        assert_eq!(clock.next(SECOND + 42)?, Decision::Take(Pts(SECOND)));
        assert_eq!(clock.next(END + 42)?, Decision::End);
        assert!(matches!(clock.next(0), Err(Error::Clock)));
        Ok(())
    }
    #[test]
    fn retains_jittered_5994_hz_without_quantizing_pts() -> Result<(), Error> {
        let mut clock = after_snapshot()?;
        for i in 0..1799 {
            let jitter = match i {
                0 => 0,
                n if n % 2 == 0 => 1_000,
                _ => -1_000,
            };
            let timestamp = i * 10_010_000 / 60 + jitter;
            assert_eq!(clock.next(timestamp)?, Decision::Take(Pts(timestamp)));
        }
        assert_eq!(clock.next(END)?, Decision::End);
        Ok(())
    }

    #[test]
    fn a_gap_does_not_admit_a_burst() -> Result<(), Error> {
        let mut clock = after_snapshot()?;
        assert_eq!(clock.next(0)?, Decision::Take(Pts(0)));
        assert_eq!(clock.next(SECOND)?, Decision::Take(Pts(SECOND)));
        for i in 1..100 {
            assert_eq!(clock.next(SECOND + i)?, Decision::Pace);
        }
        Ok(())
    }

    #[test]
    fn caps_high_rate_input_and_checks_extremes() -> Result<(), Error> {
        for rate in [60, 120, 144, 240] {
            let mut clock = after_snapshot()?;
            let mut count = 0;
            for i in 0..30 * rate {
                if matches!(clock.next(i * SECOND / rate)?, Decision::Take(_)) {
                    count += 1;
                }
            }
            assert_eq!(count, 1800);
            assert_eq!(clock.next(i64::MAX)?, Decision::End);
        }
        assert!(Clock::default().next(i64::MIN).is_err());
        Ok(())
    }
}
