//! The last group alone accepts dependent frames. Audio uses independent deques.
use crate::{Error, Format, Packet, Policy, Range, SECOND, Save, Shortage, Time, Track};
use std::{collections::VecDeque, sync::Arc};

pub(crate) type Packets = VecDeque<Arc<Packet>>;

pub(crate) struct Group {
    pub start: Time,
    pub frames: Vec<Arc<Packet>>,
}

#[derive(Default)]
pub(crate) struct Index {
    pub video: VecDeque<Group>,
    pub audio: [Packets; Track::AUDIO_COUNT],
    // Admission order must survive even eviction of the entire open group.
    expected: [Option<Time>; Track::COUNT],
    pressure: bool,
    gap: bool,
}

impl Index {
    pub fn reset(&mut self) {
        *self = Self {
            gap: true,
            ..Self::default()
        };
    }

    pub fn last(&self, track: Track) -> Option<Time> {
        match track {
            Track::Video => self.video.back()?.frames.last(),
            Track::Audio(_) | Track::Mix | Track::SoundMix => self.audio[track.slot() - 1].back(),
        }
        .map(|p| p.end())
    }

    pub fn append(&mut self, packet: Arc<Packet>, policy: Policy) -> Result<(), Error> {
        let pts = packet.pts();
        let end = packet.end();
        let slot = packet.track().slot();
        if let Some(last) = self.expected[slot] {
            if pts < last {
                return Err(Error::Clock);
            }
            if pts > last {
                return Err(Error::Gap);
            }
        }
        match packet.track() {
            Track::Video => {
                if packet.idr() {
                    self.video.push_back(Group {
                        start: pts,
                        frames: Vec::new(),
                    });
                }
                let group = self
                    .video
                    .back_mut()
                    .ok_or(if self.expected[slot].is_some() {
                        Error::Gap
                    } else {
                        Error::Waiting
                    })?;
                if end.0.abs_diff(group.start.0) > (2 * SECOND) as u64 {
                    return Err(Error::Gap);
                }
                group.frames.push(packet);
                self.trim_video(end, policy);
            }
            Track::Audio(_) | Track::Mix | Track::SoundMix => {
                self.audio[slot - 1].push_back(packet)
            }
        }
        self.expected[slot] = Some(end);
        self.trim_audio();
        Ok(())
    }

    pub fn shrink_history(&mut self, policy: Policy) {
        if let Some(end) = self.last(Track::Video) {
            self.trim_video(end, policy);
            self.trim_audio();
        }
    }

    // Keep the independent group containing the requested boundary. A policy
    // change follows the same rule as normal expiry, without marking pressure.
    fn trim_video(&mut self, end: Time, policy: Policy) {
        let target = Time(end.0.saturating_sub(policy.history));
        while self
            .video
            .get(1)
            .is_some_and(|second| second.start <= target)
        {
            self.video.pop_front();
        }
    }

    // Under pressure, expire old audio against the validated incoming end
    // before reclaiming a video group. Do not advance other source clocks.
    pub fn expire_for(&mut self, track: Track, pts: Time, end: Time) {
        if self.expected[track.slot()] != Some(pts) {
            return;
        }
        if track != Track::Video {
            let q = &mut self.audio[track.slot() - 1];
            Self::trim(q, end, self.video.front());
        }
    }

    fn trim_audio(&mut self) {
        for track in &mut self.audio {
            let Some(last) = track.back() else { continue };
            Self::trim(track, last.end(), self.video.front());
        }
    }

    fn trim(track: &mut Packets, end: Time, video: Option<&Group>) {
        let audio_floor = Time(end.0.saturating_sub(Policy::SOUND_HISTORY));
        // Originals can precede the earliest IDR for F9. Only streams
        // included in F8 need to reach further back when video is longer.
        let floor = if track.front().is_some_and(|p| p.track() == Track::SoundMix) {
            audio_floor
        } else {
            video.map_or(audio_floor, |g| g.start.min(audio_floor))
        };
        while track.front().is_some_and(|p| p.pts() < floor) {
            track.pop_front();
        }
    }

    /// Drop one whole group and its expired audio before sacrificing F9 history.
    pub fn evict(&mut self) -> bool {
        self.pressure = true;
        if self.video.pop_front().is_some() {
            self.trim_audio();
            return true;
        }
        // No IDR remains. A playback mix cannot satisfy any F9 request.
        if self.audio[Track::Mix.slot() - 1].pop_front().is_some() {
            return true;
        }
        if let Some(track) = self
            .audio
            .iter_mut()
            .filter(|q| !q.is_empty())
            .min_by_key(|q| q.front().map(|p| p.pts()))
        {
            track.pop_front();
            return true;
        }
        false
    }

    pub fn complete(&self, kind: Save, format: &Format) -> Option<Time> {
        match kind.sound_track() {
            Some(track) => self.last(track),
            None => {
                let mut end = self.last(Track::Video)?;
                for track in format.audio_tracks(kind) {
                    end = end.min(self.last(track)?);
                }
                Some(end)
            }
        }
    }

    pub fn start(
        &self,
        kind: Save,
        cutoff: Time,
        policy: Policy,
        format: &Format,
    ) -> Result<Time, Error> {
        format.check_save(kind)?;
        match kind.sound_track() {
            None => {
                let target = Time(cutoff.0.saturating_sub(policy.history));
                let earliest = Time(target.0.saturating_sub(2 * SECOND));
                let pos = self.video.partition_point(|g| g.start <= target);
                let before = pos.checked_sub(1).and_then(|i| self.video.get(i));
                before
                    .filter(|g| g.start >= earliest)
                    .or_else(|| self.video.get(pos))
                    .filter(|g| g.start < cutoff)
                    .map(|g| g.start)
                    .ok_or(Error::Waiting)
            }
            Some(chosen) => {
                let floor = Time(cutoff.0.saturating_sub(Policy::SOUND_HISTORY));
                let track = &self.audio[chosen.slot() - 1];
                track
                    .get(track.partition_point(|p| p.pts() < floor))
                    .filter(|p| p.end() <= cutoff)
                    .map(|p| p.pts())
                    .ok_or(Error::Waiting)
            }
        }
    }

    pub fn range(
        &self,
        kind: Save,
        cutoff: Time,
        policy: Policy,
        format: &Format,
    ) -> Result<Range, Error> {
        let start = self.start(kind, cutoff, policy, format)?;
        if self.complete(kind, format).is_none_or(|end| end < cutoff) {
            return Err(Error::Waiting);
        }
        let end = match kind.sound_track() {
            None => {
                for t in format.audio_tracks(kind) {
                    let track = &self.audio[t.slot() - 1];
                    if track
                        .get(track.partition_point(|p| p.pts() < start))
                        .is_none_or(|p| p.end() > cutoff)
                    {
                        return Err(Error::Waiting);
                    }
                }
                cutoff
            }
            Some(chosen) => {
                let track = &self.audio[chosen.slot() - 1];
                let n = track.partition_point(|p| p.end() <= cutoff);
                let last = n
                    .checked_sub(1)
                    .and_then(|i| track.get(i))
                    .ok_or(Error::Waiting)?;
                last.end()
            }
        };
        Ok(Range {
            start,
            end,
            shortage: self.shortage(start, cutoff, policy, kind),
        })
    }

    pub fn shortage(
        &self,
        start: Time,
        cutoff: Time,
        policy: Policy,
        kind: Save,
    ) -> Option<Shortage> {
        let target = match kind {
            Save::Video => policy.history,
            Save::Audio(_) | Save::SoundMix => Policy::SOUND_HISTORY,
        };
        let length = cutoff.0.abs_diff(start.0);
        if length >= target as u64 && kind == Save::Video {
            return None;
        }
        Some(
            if kind != Save::Video && (target as u64).saturating_sub(length) < 213_334 {
                Shortage::PacketBoundary
            } else if self.pressure {
                Shortage::Capacity
            } else if self.gap {
                Shortage::Gap
            } else {
                Shortage::WarmingUp
            },
        )
    }
}
