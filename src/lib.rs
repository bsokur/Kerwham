//! Portable replay engine and clip editing rules. No devices, file I/O or implicit clock.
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
//!
//! A writer takes a sealed selection by value. This example uses the synthetic
//! prefixes from the index tests. They illustrate framing only.
//!
//! ```
//! use kerwham::{Format, Key, Limits, Outcome, Policy, Replay, Sample, Save, Time, Track, SECOND};
//! use std::time::Duration;
//!
//! let key = Key::new(1, 1);
//! let avcc = &[1,100,0,42,255,225,0,5,103,100,0,42,128,1,0,2,104,192];
//! let mut replay = Replay::new(Limits::default());
//! replay.start(Format::new(key, [1920, 1080], avcc, [None; 3])?, Policy::default())?;
//! let idr = &[0,0,0,2,0x65,0xb8];
//! replay.push(Sample::new(key, Track::Video, Time(0), Time(0), SECOND, idr))?;
//! let now = Duration::from_secs(1);
//! let id = replay.request(Save::Video, Time(SECOND), now)?;
//! let mut job = replay.seal(now)?;
//! replay.pause();
//! assert_eq!(replay.usage().bytes(), idr.len());
//! while let Some(view) = job.front() {
//!     assert!(view.idr());
//!     job.advance();
//! }
//! job.finish();
//! let receipt = replay.take_receipt().map(|r| (r.id(), r.outcome()));
//! assert_eq!(receipt, Some((id, Outcome::Drained)));
//! assert_eq!(replay.usage().bytes(), 0);
//! # Ok::<(), kerwham::Error>(())
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod avc_sample;
pub mod edit;
#[cfg(test)]
mod fixture;
mod index;
#[cfg(test)]
mod index_tests;
mod job;
mod packet;
mod policy;
mod replay;
#[cfg(test)]
mod save_tests;
mod saves;

pub use job::{Job, Outcome, Receipt, View};
pub use packet::{Format, Key, Limits, Packet, Pool, Sample, Source, Track, Usage};
pub use policy::{Policy, Range, Save, Shortage};
pub use replay::{Replay, State};
pub use saves::Exit;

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
