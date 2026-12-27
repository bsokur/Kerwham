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
