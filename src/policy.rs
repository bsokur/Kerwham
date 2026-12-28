//! Time and capacity policy. Coverage is measured from finalized packets.

use crate::{Error, SECOND, Source, Time, Track};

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
    /// Largest supported target video bitrate in decimal megabits per second.
    pub const MAX_VIDEO_MBPS: u8 = 60;
    /// AAC-LC bitrate of each independent input, in bits per second.
    pub const SOURCE_BPS: u32 = 128_000;
    /// Bitrate of the shared playback mix in bits per second.
    pub const MIX_BPS: u32 = 160_000;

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

    /// Estimated retained time for source tracks alone at 60 fps in 100 ns ticks.
    ///
    /// # Errors
    /// Accepts 1–60 decimal Mb/s of video and up to five AAC sources.
    pub fn estimate(self, mbps: u8, tracks: u8, limits: crate::Limits) -> Result<i64, Error> {
        self.estimate_replay(mbps, tracks, false, 60, limits)
    }

    /// Estimate history from both payload and packet limits in 100 ns ticks.
    /// Count the optional mix separately from the original sources. Pinned
    /// packets, IDR alignment and actual frame rates can change retention.
    ///
    /// # Errors
    /// Accepts 1–60 decimal Mb/s at 30 or 60 fps, up to five original sources
    /// and a playback mix if at least one source is recorded.
    pub fn estimate_replay(
        self,
        mbps: u8,
        sources: u8,
        mix: bool,
        fps: u32,
        limits: crate::Limits,
    ) -> Result<i64, Error> {
        if !(1..=Self::MAX_VIDEO_MBPS).contains(&mbps)
            || usize::from(sources) > Source::ALL.len()
            || (mix && sources == 0)
            || !matches!(fps, 30 | 60)
        {
            return Err(Error::Settings);
        }
        let tracks = sources + u8::from(mix);
        let audio = u32::from(sources) * Self::SOURCE_BPS + u32::from(mix) * Self::MIX_BPS;
        let bps = i64::from(mbps) * 1_000_000 + i64::from(audio);
        // Both shortcuts read the same AAC packets. Charge the mix once.
        let bytes = limits.bytes() as i64 * 8 * SECOND / bps;
        // One video packet per frame, one AAC packet per 1,024 sample frames.
        let packets = limits.records() as i64 * 1024 * SECOND
            / (i64::from(fps) * 1024 + i64::from(tracks) * 48_000);
        Ok(self.history.min(bytes).min(packets))
    }
}

/// Video and sound saves compete for a single writer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Save {
    /// H.264 plus enabled originals and the optional playback mix.
    Video,
    /// One enabled AAC stream, e.g. an unmodified source used for playback.
    Audio(Source),
    /// The shared playback mix alone, using the same history target as video.
    SoundMix,
}

impl Save {
    /// F9 consumes one encoded stream even when several inputs are selected.
    pub(crate) fn sound_track(self) -> Option<Track> {
        match self {
            Self::Video => None,
            Self::Audio(source) => Some(Track::Audio(source)),
            Self::SoundMix => Some(Track::Mix),
        }
    }

    pub(crate) fn includes(self, track: Track) -> bool {
        self.sound_track().is_none_or(|chosen| track == chosen)
    }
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
    start: Time,
    end: Time,
    shortage: Option<Shortage>,
}
impl Range {
    pub(crate) fn finalized(
        start: Time,
        end: Time,
        cutoff: Time,
        shortage: Option<Shortage>,
    ) -> Self {
        // A pending audio selection can start exactly on the requested
        // boundary yet lose a partial AAC packet when its tail arrives.
        Self {
            start,
            end,
            shortage: shortage.or((end < cutoff).then_some(Shortage::PacketBoundary)),
        }
    }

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
