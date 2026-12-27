//! The moving fixture must advance in actual WGC time. Never synthesize missing frames.
use crate::Error;

pub(crate) const SECOND: i64 = 10_000_000;
pub(crate) const END: i64 = 30 * SECOND;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pts(pub(crate) i64);
#[derive(Debug, PartialEq)]
pub(crate) enum Decision {
    Take(Pts),
    Pace,
    End,
}

/// Track consecutive source intervals separately from application pacing.
/// WGC's initial snapshot can predate motion while the picker dismisses.
#[derive(Default)]
pub(crate) struct Cadence {
    initial: bool,
    previous: Option<i64>,
    longest: i64,
    over_25ms: u32,
}
impl Cadence {
    pub(crate) fn update(&mut self, timestamp: i64) -> Result<bool, Error> {
        if timestamp < 0 {
            return Err(Error::Clock);
        }
        if !self.initial {
            self.initial = true;
            return Ok(false);
        }
        if let Some(prior) = self.previous.replace(timestamp) {
            let delta = timestamp - prior;
            if delta <= 0 {
                return Err(Error::Clock);
            }
            self.longest = self.longest.max(delta);
            self.over_25ms += u32::from(delta > 250_000);
        }
        Ok(true)
    }
    pub(crate) fn report(&self) {
        println!(
            "Initial snapshot and cutoff excluded. Max WGC interval={} ticks, intervals over 25 ms={}",
            self.longest, self.over_25ms
        );
    }
}

#[derive(Default)]
pub(crate) struct Clock {
    origin: Option<i64>,
    last: Option<i64>,
    next_slot: i64,
}
impl Clock {
    /// Classify signed QPC timestamps in 100 ns units into nearest 60 Hz slots.
    pub(crate) fn next(&mut self, time: i64) -> Result<Decision, Error> {
        if time < 0 || self.last.is_some_and(|prev| time <= prev) {
            return Err(Error::Clock);
        }
        self.last = Some(time);
        let elapsed = time - *self.origin.get_or_insert(time);
        if elapsed >= END {
            return Ok(Decision::End);
        }
        let slot = (elapsed * 60 + SECOND / 2) / SECOND;
        if slot < self.next_slot || slot >= 1800 {
            return Ok(Decision::Pace);
        }
        self.next_slot = slot + 1;
        Ok(Decision::Take(Pts(elapsed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_snapshot_does_not_stretch_the_first_sample() -> Result<(), Error> {
        let mut cadence = Cadence::default();
        assert!(!cadence.update(0)?);
        assert!(cadence.update(1_501_562)?);
        assert!(cadence.update(1_668_400)?);
        assert_eq!(cadence.longest, 166_838);
        assert_eq!(cadence.over_25ms, 0);
        assert!(cadence.update(1_668_400).is_err());
        Ok(())
    }
    #[test]
    fn preserves_elapsed_time_and_excludes_cutoff() -> Result<(), Error> {
        let mut clock = Clock::default();
        assert_eq!(clock.next(42)?, Decision::Take(Pts(0)));
        assert_eq!(clock.next(2042)?, Decision::Pace);
        assert_eq!(clock.next(SECOND + 42)?, Decision::Take(Pts(SECOND)));
        assert_eq!(clock.next(END + 42)?, Decision::End);
        assert!(matches!(clock.next(0), Err(Error::Clock)));
        Ok(())
    }
    #[test]
    fn caps_high_rate_input_and_checks_extremes() -> Result<(), Error> {
        let mut clock = Clock::default();
        let mut count = 0;
        for i in 0..3600 {
            if matches!(clock.next(i * SECOND / 120)?, Decision::Take(_)) {
                count += 1;
            }
        }
        assert_eq!(count, 1800);
        assert_eq!(clock.next(i64::MAX)?, Decision::End);
        assert!(Clock::default().next(i64::MIN).is_err());
        Ok(())
    }
}
