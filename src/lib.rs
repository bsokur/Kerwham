//! Portable, single-coordinator replay engine. No devices, file I/O or implicit clock.
//! Build with `--no-default-features` to omit the native diagnostic and SDK.
//!
//! Times share a signed session origin. Payloads use one pool per recorder.
//!
//! ```
//! use kerwham::{Time, SECOND, Limits, Pool};
//! let pool = Pool::new(Limits::default());
//! assert_eq!(pool.usage().bytes(), 0);
//! assert_eq!(Time::from_counter(3, 2)?, Time(SECOND + SECOND / 2));
//! # Ok::<(), kerwham::Error>(())
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod avc_sample;
#[cfg(test)]
mod fixture;
mod index;
#[cfg(test)]
mod index_tests;
mod job;
mod packet;
#[cfg(test)]
mod save_tests;
mod saves;
pub use job::{Job, Outcome, Receipt, View};
pub use saves::Exit;
mod policy;
mod replay;
pub use packet::{Format, Key, Limits, Packet, Pool, Sample, Source, Track, Usage};
pub use policy::{Policy, Range, Save, Shortage};
pub use replay::{Replay, State};

/// Signed session ticks in one second.
pub const SECOND: i64 = 10_000_000;

/// A point on the shared media timeline in 100 ns ticks.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Time(pub i64);

impl Time {
    /// Scale a signed counter delta, truncating toward zero.
    ///
    /// # Errors
    /// Rejects zero frequency or a result outside the signed timeline.
    pub fn from_counter(delta: i64, frequency: u64) -> Result<Self, Error> {
        let ticks = (i128::from(delta) * i128::from(SECOND))
            .checked_div(i128::from(frequency))
            .ok_or(Error::Clock)?;
        i64::try_from(ticks).map(Self).map_err(|_| Error::Clock)
    }
}

/// Typed refusals. No variant implies that a file was published.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// A required complete stream or independent start is missing.
    Waiting,
    /// A packet was lost, exceeded the maximum GOP length or broke continuity.
    Gap,
    /// The bounded handoff overflowed and invalidated dependent history.
    QueueFull,
    /// Explicitly end the current session or drain queued packets first.
    Busy,
    /// A pending save is still catching up to its immutable cutoff.
    Pending,
    /// Invalid policy or quota.
    Settings,
    /// Invalid timestamps, duration or arithmetic overflow.
    Clock,
    /// Unsupported configuration or incompatible encoded format.
    Format,
    /// Malformed or oversized access unit.
    Packet,
    /// The source is absent from the authorized set.
    Disabled,
    /// The generation is no longer active.
    Stale,
    /// Encoded byte capacity is exhausted.
    Bytes,
    /// Unique packet capacity is exhausted.
    Records,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Replay refused ({self:?})")
    }
}
impl std::error::Error for Error {}
