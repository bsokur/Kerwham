//! Explicit coordinator events. Monotonic elapsed time controls deadlines,
//! while each requested cutoff is expressed on the independent media timeline.
use crate::{
    Error, Job, Key, Outcome, Range, Receipt, Replay, SECOND, Save, Source, State, Time, Track,
    job::{Flight, Pending, Selection},
};
use std::time::Duration;

/// The platform classifies termination only after rechecking process identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Exit {
    /// Normal exit, ambiguous disappearance or dismissal.
    Discard,
    /// A terminated process handle plus independent evidence of abnormal termination.
    ConfirmedCrash,
}

impl Replay {
    /// Service the next deadline even when no packets arrive. Call before
    /// processing other coordinator events. Request, exit and seal do this internally.
    ///
    /// # Errors
    /// A backwards monotonic reading clears history and fails closed.
    pub fn tick(&mut self, now: Duration) -> Result<(), Error> {
        if now < self.now {
            self.clear(State::Faulted);
            return Err(Error::Clock);
        }
        self.now = now;
        if let State::Frozen { until } = self.state
            && now >= until
        {
            self.clear(State::Idle);
        }
        if let Some(f) = &mut self.flight
            && f.pending().is_some_and(|p| now >= p.deadline)
        {
            f.cancel_pending(Outcome::TimedOut);
        }
        Ok(())
    }

    /// Earliest absolute monotonic time at which [Self::tick] must run.
    pub fn deadline(&self) -> Option<Duration> {
        let pending = self
            .flight
            .as_ref()
            .and_then(Flight::pending)
            .map(|p| p.deadline);
        if let State::Frozen { until } = self.state {
            Some(pending.map_or(until, |d| d.min(until)))
        } else {
            pending
        }
    }

    /// Stop input and drop queued packets. Freeze only confirmed crashes with
    /// usable media. Frozen cutoffs derive from the immutable finalized index.
    ///
    /// # Errors
    /// Stale or duplicate exits cannot replace a session or extend its deadline.
    /// Invalid monotonic readings or overflow retire the session.
    pub fn exit(&mut self, key: Key, reason: Exit, now: Duration) -> Result<(), Error> {
        if !self.accepting() || self.format.as_ref().is_none_or(|f| f.key() != key) {
            return Err(Error::Stale);
        }
        self.tick(now)?;
        self.cancel_pending();
        self.queue.clear();
        if reason == Exit::ConfirmedCrash
            && self.policy.grace > 0
            && (self.coverage(Save::Video).is_ok()
                || Source::ALL
                    .into_iter()
                    .any(|s| self.coverage(Save::Audio(s)).is_ok()))
        {
            let Some(until) = now.checked_add(Duration::from_secs(u64::from(self.policy.grace)))
            else {
                self.clear(State::Faulted);
                return Err(Error::Clock);
            };
            self.state = State::Frozen { until };
        } else {
            self.clear(State::Idle);
        }
        Ok(())
    }

    /// Discard frozen history without accepting a new session on its behalf.
    pub fn dismiss(&mut self) {
        if matches!(self.state, State::Frozen { .. }) {
            self.clear(State::Idle);
        }
    }

    /// Close intake permanently and signal any writer without revoking its bytes.
    pub fn shutdown(&mut self) {
        self.clear(State::Stopping);
        if let Some(f) = &mut self.flight {
            f.cancel();
        }
    }

    /// Latch a half-open selection and pin existing references. For a frozen
    /// session the last eligible track end replaces the caller's cutoff.
    /// Use [Self::seal] to transfer the job and [Self::take_receipt] to retire it.
    ///
    /// # Errors
    /// Returns Busy for any outstanding request, Waiting for unavailable media,
    /// Disabled for an unapproved track or Clock on an invalid deadline.
    pub fn request(&mut self, kind: Save, cutoff: Time, now: Duration) -> Result<u64, Error> {
        self.latch(kind, cutoff, now, false)
    }

    /// Request F8 for a verified visible static source. The caller must arrange
    /// a heartbeat if [Self::needs_heartbeat] is true. Never invent a sample here.
    ///
    /// # Errors
    /// Same checks as [Self::request], allowing a static tail to catch up.
    pub fn request_static(&mut self, cutoff: Time, now: Duration) -> Result<u64, Error> {
        self.latch(Save::Video, cutoff, now, true)
    }

    fn latch(
        &mut self,
        kind: Save,
        cutoff: Time,
        now: Duration,
        still: bool,
    ) -> Result<u64, Error> {
        self.tick(now)?;
        if self.flight.is_some() {
            return Err(Error::Busy);
        }
        let format = self.format.as_ref().ok_or(Error::Waiting)?;
        let cutoff = if matches!(self.state, State::Frozen { .. }) {
            self.coverage(kind)?.end()
        } else {
            if kind == Save::Video
                && !still
                && self
                    .index
                    .last(Track::Video)
                    .is_none_or(|t| cutoff.0.saturating_sub(t.0) > SECOND / 4)
            {
                return Err(Error::Waiting);
            }
            cutoff
        };
        let start = self.index.start(kind, cutoff, self.policy, format)?;
        let deadline = now
            .checked_add(Duration::from_millis(500))
            .ok_or(Error::Clock)?;
        let mut pending = Pending {
            kind,
            cutoff,
            start,
            deadline,
            selection: Selection::default(),
            shortage: self.index.shortage(start, cutoff, self.policy, kind),
        };
        if kind == Save::Video {
            for group in self
                .index
                .video
                .iter()
                .filter(|g| g.start >= start && g.start < cutoff)
            {
                for p in &group.frames {
                    pending.observe(p);
                }
            }
        }
        for t in format.audio_tracks() {
            if matches!(kind, Save::Audio(chosen) if Track::Audio(chosen) != t) {
                continue;
            }
            let track = &self.index.audio[t.slot() - 1];
            let first = track.partition_point(|p| p.end() < start);
            for p in track.range(first..) {
                pending.observe(p);
                if p.end() >= cutoff {
                    break;
                }
            }
        }
        // A fully received interval with zero eligible packets cannot become
        // usable by waiting longer. Frozen requests never wait for fresh input.
        match pending.end(format) {
            Ok(_) => {}
            Err(Error::Pending) if self.accepting() => {}
            Err(e) => return Err(e),
        }
        self.serial = self.serial.checked_add(1).ok_or(Error::Clock)?;
        self.flight = Some(Flight::new(self.serial, format.key(), pending));
        Ok(self.serial)
    }

    /// Whether a pending video selection still needs a finalized tail.
    /// Resubmit only a separately verified static source.
    pub fn needs_heartbeat(&self) -> bool {
        self.flight
            .as_ref()
            .and_then(Flight::pending)
            .is_some_and(Pending::needs_video)
    }

    /// Move the snapshot to a single consumer. Retry Pending before the deadline.
    ///
    /// # Errors
    /// Expiry, discontinuity or privacy stop cancels the pending request.
    /// A completed interval missing a required track fails without a job.
    pub fn seal(&mut self, now: Duration) -> Result<Job, Error> {
        self.tick(now)?;
        let format = self.format.as_ref().ok_or(Error::Waiting)?;
        let f = self.flight.as_mut().ok_or(Error::Waiting)?;
        let p = f.pending().ok_or(Error::Busy)?;
        let end = match p.end(format) {
            Ok(end) => end,
            Err(Error::Pending) => return Err(Error::Pending),
            Err(e) => {
                f.cancel_pending(Outcome::Failed);
                return Err(e);
            }
        };
        let range = Range {
            start: p.start,
            end,
            shortage: p.shortage,
        };
        f.seal(format, range)
    }

    pub(crate) fn cancel_pending(&mut self) {
        if let Some(f) = &mut self.flight {
            f.cancel_pending(Outcome::Cancelled);
        }
    }

    /// Request cancellation only for the matching ID. The writer releases
    /// its own references. Completed results remain final.
    pub fn cancel(&mut self, id: u64) {
        if let Some(f) = &mut self.flight
            && f.id == id
        {
            f.cancel();
        }
    }

    /// Nonblocking, exactly-once collection. Keeps the single slot occupied until read.
    pub fn take_receipt(&mut self) -> Option<Receipt> {
        let receipt = self.flight.as_ref()?.receipt()?;
        self.flight = None;
        Some(receipt)
    }
}
