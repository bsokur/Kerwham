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
            Track::Audio(_) | Track::Mix => self.audio[track.slot() - 1].back(),
        }
        .map(|p| p.end())
    }

    pub fn append(
        &mut self,
        packet: Arc<Packet>,
        policy: Policy,
        format: &Format,
    ) -> Result<(), Error> {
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
            }
            Track::Audio(_) | Track::Mix => self.audio[slot - 1].push_back(packet),
        }
        self.expected[slot] = Some(end);
        self.trim_history(policy, format);
        Ok(())
    }

    pub fn trim_history(&mut self, policy: Policy, format: &Format) {
        if let Some(end) = self.last(Track::Video) {
            self.trim_video(end, policy, format);
        }
        // Audio may be available while the very first IDR is still pending.
        self.trim_audio(policy);
    }

    // Only inspect the other clocks when a group can expire. The mix may
    // finish a few packets after video. Keep the IDR needed at the last
    // common end until audio catches up, even between video arrivals.
    fn trim_video(&mut self, end: Time, policy: Policy, format: &Format) {
        let target = Time(end.0.saturating_sub(policy.history));
        if self.video.get(1).is_none_or(|g| g.start > target) {
            return;
        }
        let common = self.complete(Save::Video, format).unwrap_or(end);
        let boundary = Time(common.0.saturating_sub(policy.history));
        // A stalled source cannot extend retention beyond the two-second
        // alignment allowance. Capacity eviction always takes precedence.
        let oldest = Time(target.0.saturating_sub(2 * SECOND));
        while let Some(next) = self.video.get(1) {
            if next.start > target || (next.start > boundary && self.video[0].start >= oldest) {
                break;
            }
            self.video.pop_front();
        }
    }

    // Under pressure, expire old audio against the validated incoming end
    // before reclaiming a video group. Do not advance other source clocks.
    pub fn expire_for(&mut self, track: Track, pts: Time, end: Time, policy: Policy) {
        if self.expected[track.slot()] != Some(pts) {
            return;
        }
        if track != Track::Video {
            let q = &mut self.audio[track.slot() - 1];
            Self::trim(q, end, policy, self.video.front());
        }
    }

    fn trim_audio(&mut self, policy: Policy) {
        for track in &mut self.audio {
            let Some(last) = track.back() else { continue };
            Self::trim(track, last.end(), policy, self.video.front());
        }
    }

    fn trim(track: &mut Packets, end: Time, policy: Policy, video: Option<&Group>) {
        // F9 can begin before video. F8 may need the tail of an extra GOP.
        let audio_floor = Time(end.0.saturating_sub(policy.history));
        let floor = video.map_or(audio_floor, |g| g.start.min(audio_floor));
        Self::trim_before(track, floor);
    }

    fn trim_before(track: &mut Packets, floor: Time) {
        while track.front().is_some_and(|p| p.pts() < floor) {
            track.pop_front();
        }
    }

    /// Reclaim leading audio before sacrificing a playable group. When a
    /// group must go, drop its audio too so both saves share the budget.
    pub fn evict(&mut self) -> bool {
        self.pressure = true;
        if let Some((track, first)) = self
            .audio
            .iter_mut()
            .filter_map(|q| {
                let pts = q.front()?.pts();
                Some((q, pts))
            })
            .min_by_key(|(_, pts)| *pts)
            && self.video.front().is_none_or(|group| first < group.start)
        {
            track.pop_front();
            return true;
        }
        if self.video.pop_front().is_none() {
            return false;
        }
        if let Some(group) = self.video.front() {
            for track in &mut self.audio {
                Self::trim_before(track, group.start);
            }
        }
        true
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
        let target = Time(cutoff.0.saturating_sub(policy.history));
        match kind.sound_track() {
            None => {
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
                let track = &self.audio[chosen.slot() - 1];
                track
                    .get(track.partition_point(|p| p.pts() < target))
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
        Ok(Range::finalized(
            start,
            end,
            cutoff,
            self.shortage(start, cutoff, policy, kind),
        ))
    }

    pub fn shortage(
        &self,
        start: Time,
        cutoff: Time,
        policy: Policy,
        kind: Save,
    ) -> Option<Shortage> {
        let target = policy.history;
        let length = cutoff.0.abs_diff(start.0);
        if length >= target as u64 {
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
