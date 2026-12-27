//! Time and capacity policy. Coverage is measured from finalized packets.

use crate::{Error, SECOND, Source, Time};

/// The requested history and the recovery window after a confirmed crash.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub(crate) history: i64,
    pub(crate) grace: u8,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            history: 120 * SECOND,
            grace: 30,
        }
    }
}
impl Policy {
    /// Choose history and crash grace in whole seconds. Zero grace disables freezing.
    ///
    /// # Errors
    /// Accepts 15–300 seconds of history and 0–60 seconds of grace.
    pub fn new(seconds: u16, grace: u8) -> Result<Self, Error> {
        if !(15..=300).contains(&seconds) || grace > 60 {
            return Err(Error::Settings);
        }
        Ok(Self {
            history: i64::from(seconds) * SECOND,
            grace,
        })
    }
    /// Requested replay duration in 100 ns ticks, before retention limits.
    pub fn history_ticks(self) -> i64 {
        self.history
    }

    /// Maximum time frozen history can remain available, in seconds.
    pub fn grace_seconds(self) -> u8 {
        self.grace
    }

    /// Estimated retained time in 100 ns ticks, before metadata, other owners and IDR alignment.
    ///
    /// # Errors
    /// Accepts 1–20 decimal Mb/s of video and at most three AAC tracks.
    pub fn estimate(self, mbps: u8, tracks: u8, limits: crate::Limits) -> Result<i64, Error> {
        if !(1..=20).contains(&mbps) || tracks > 3 {
            return Err(Error::Settings);
        }
        let bps = i64::from(mbps) * 1_000_000 + i64::from(tracks) * 128_000;
        Ok(self.history.min(limits.bytes() as i64 * 8 * SECOND / bps))
    }
}

/// The two operations compete for a single writer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Save {
    /// H.264 plus every enabled track.
    Video,
    /// Up to 15 seconds of one enabled AAC source.
    Audio(Source),
}

/// Why the actual interval falls short of the requested interval.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shortage {
    /// The session is still warming up.
    WarmingUp,
    /// A quota forced early eviction.
    Capacity,
    /// History restarted after encoded packet loss.
    Gap,
    /// Only whole AAC access units are eligible.
    PacketBoundary,
}

/// A nonempty half-open clip interval on the original session timeline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Range {
    pub(crate) start: Time,
    pub(crate) end: Time,
    pub(crate) shortage: Option<Shortage>,
}
impl Range {
    /// Common presentation origin for all selected streams.
    pub fn start(self) -> Time {
        self.start
    }
    /// Exclusive end, never beyond the request cutoff.
    pub fn end(self) -> Time {
        self.end
    }
    /// Actual length in 100 ns ticks.
    pub fn ticks(self) -> i64 {
        self.end.0 - self.start.0
    }
    /// Cause of shortening, if any.
    pub fn shortage(self) -> Option<Shortage> {
        self.shortage
    }
}
