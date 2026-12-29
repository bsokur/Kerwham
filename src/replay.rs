//! One coordinator serializes admission, loss recovery and session changes.
use crate::{
    Error, Format, Limits, Policy, Pool, Range, Sample, Save, Source, Time, Track, Usage,
    index::{Index, Packets},
    packet::Admission,
};
use std::sync::Arc;

/// Observed state. Readiness is independent for each save kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// No source is attached.
    Idle,
    /// Accepting data, waiting for playable video and all required audio.
    Buffering,
    /// At least one complete video selection is available.
    Ready,
    /// Immutable history with an exclusive deadline on the coordinator clock.
    Frozen {
        /// Absolute monotonic expiry.
        until: std::time::Duration,
    },
    /// Shutdown has permanently closed intake.
    Stopping,
    /// Privacy stop. Only a new explicit session can resume intake.
    Paused,
    /// Retired after an incompatible format or bad clock.
    Faulted,
}

/// Single mutable owner of the budget, bounded handoff and live index.
/// Call from the coordinator. No method waits for a writer or touches a device.
pub struct Replay {
    pub(crate) pool: Pool,
    pub(crate) format: Option<Arc<Format>>,
    generation: Option<u64>,
    pub(crate) policy: Policy,
    pub(crate) index: Index,
    pub(crate) queue: Packets,
    pub(crate) state: State,
    fault: Option<Error>,
    pub(crate) now: std::time::Duration,
    pub(crate) serial: u64,
    pub(crate) flight: Option<crate::job::Flight>,
}

impl Replay {
    /// Create an idle recorder without allocating any payloads.
    pub fn new(limits: Limits) -> Self {
        Self {
            pool: Pool::new(limits),
            format: None,
            generation: None,
            policy: Policy::default(),
            index: Index::default(),
            queue: Packets::new(),
            state: State::Idle,
            fault: None,
            now: std::time::Duration::ZERO,
            serial: 0,
            flight: None,
        }
    }

    /// Attach a newly approved session. The adapter must revalidate source identities first.
    ///
    /// # Errors
    /// Refuses implicit replacement or reuse of any past generation.
    pub fn start(&mut self, format: Format, policy: Policy) -> Result<(), Error> {
        if self.format.is_some() || self.state == State::Stopping {
            return Err(Error::Busy);
        }
        let generation = format.key().generation();
        if self.generation.is_some_and(|prior| generation <= prior) {
            return Err(Error::Stale);
        }
        self.generation = Some(generation);
        self.policy = policy;
        self.format = Some(Arc::new(format));
        self.fault = None;
        self.state = State::Buffering;
        Ok(())
    }

    /// Change the live replay target in whole seconds. Shrinking immediately
    /// evicts complete old groups. Growing retains future arrivals only. Pending
    /// and sealed saves keep their own selections and charged references.
    ///
    /// # Errors
    /// Returns [Error::Stale] outside a live session or [Error::Settings] for
    /// a target outside 15–300 seconds. A refusal leaves history unchanged.
    pub fn set_history(&mut self, seconds: u16) -> Result<(), Error> {
        if !self.accepting() {
            return Err(Error::Stale);
        }
        let policy = Policy::new(seconds, self.policy.grace_seconds())?;
        if policy.history < self.policy.history {
            self.index
                .trim_history(policy, self.format.as_ref().ok_or(Error::Stale)?);
        }
        self.policy = policy;
        Ok(())
    }

    /// Attach the initial SPS/PPS pair without interrupting independently authorized
    /// audio. A sealed audio-only snapshot keeps its original immutable format.
    ///
    /// # Errors
    /// Rejects stale sessions and faults on malformed or changed configuration.
    pub fn configure_video(&mut self, key: crate::Key, avcc: &[u8]) -> Result<(), Error> {
        let current = self.format.as_ref().ok_or(Error::Stale)?;
        if !self.accepting() || current.key() != key {
            return Err(Error::Stale);
        }
        if !current.avcc().is_empty() {
            return Err(self.invalidate(Error::Format));
        }
        let format = current.configured(avcc).map_err(|e| self.invalidate(e))?;
        self.format = Some(Arc::new(format));
        Ok(())
    }

    /// Name one automatic track before admitting its first application samples.
    /// A slot stays assigned to one application after process exit. Pending
    /// and sealed snapshots keep their own labels and share encoded bytes.
    ///
    /// # Errors
    /// Rejects inactive sessions, fixed slots, invalid or duplicate executable
    /// basenames and any attempt to replace an assigned track.
    pub fn assign_application(&mut self, source: Source, name: &str) -> Result<(), Error> {
        if !self.accepting() {
            return Err(Error::Stale);
        }
        let current = self.format.as_mut().ok_or(Error::Stale)?;
        Arc::make_mut(current).assign_application(source, name)
    }

    /// Immediately clear unsealed history and close intake, even with a full queue.
    pub fn pause(&mut self) {
        self.clear(State::Paused);
    }

    pub(crate) fn clear(&mut self, state: State) {
        if self.state == State::Stopping {
            return;
        }
        self.cancel_pending();
        self.state = state;
        self.format = None;
        self.queue.clear();
        self.index = Index::default();
    }

    /// Current lifecycle phase, with F8 readiness based on common coverage.
    pub fn state(&self) -> State {
        if self.state == State::Buffering && self.coverage(Save::Video).is_ok() {
            State::Ready
        } else {
            self.state
        }
    }
    /// Last discontinuity or refusal requiring recovery, until a new session.
    pub fn last_fault(&self) -> Option<Error> {
        self.fault
    }

    /// Global counters including in-flight and retained writer references.
    pub fn usage(&self) -> Usage {
        self.pool.usage()
    }

    /// Logical bytes in the pending selection or unread by its writer. Repeated
    /// AAC counts once per timestamp here and once per allocation in [Self::usage].
    /// Sampled independently for diagnostics, never a signal to release storage.
    pub fn pinned_bytes(&self) -> usize {
        self.flight
            .as_ref()
            .map_or(0, crate::job::Flight::pinned_bytes)
    }

    /// Current number of charged packets awaiting index admission.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Notify the coordinator that an encoded packet was lost before admission.
    /// Raw capture skips with preserved timing must not use this path.
    ///
    /// # Errors
    /// Rejects stale producers without disturbing the current generation.
    pub fn lost(&mut self, key: crate::Key) -> Result<(), Error> {
        if !self.accepting() || self.format.as_ref().is_none_or(|f| f.key() != key) {
            return Err(Error::Stale);
        }
        self.invalidate(Error::Gap);
        Ok(())
    }

    pub(crate) fn accepting(&self) -> bool {
        self.state == State::Buffering
    }

    fn invalidate(&mut self, error: Error) -> Error {
        match error {
            Error::Pending
            | Error::Stale
            | Error::Disabled
            | Error::Waiting
            | Error::Busy
            | Error::Settings => {
                return error;
            }
            Error::Format | Error::Clock => self.clear(State::Faulted),
            Error::Gap | Error::QueueFull | Error::Bytes | Error::Records | Error::Packet => {
                self.queue.clear();
                self.cancel_pending();
                self.index.reset();
            }
        }
        self.fault = Some(error);
        error
    }

    /// Validate and charge one access unit before copying. At most 32 video and
    /// 64 audio units combined across sources can await dequeue.
    ///
    /// # Errors
    /// Rejects invalid producers or units. Overflow breaks continuity. Neither
    /// queue nor memory pressure can block waiting for a resource to return.
    pub fn enqueue(&mut self, sample: Sample<'_>) -> Result<(), Error> {
        if !self.accepting() {
            return Err(Error::Stale);
        }
        let format = self.format.as_ref().ok_or(Error::Stale)?;
        let mut next = match Admission::checked(format, sample) {
            Ok(next) => next,
            Err(e) => return Err(self.invalidate(e)),
        };
        let video = sample.track == Track::Video;
        let bound = if video { 32 } else { 64 };
        if self
            .queue
            .iter()
            .filter(|p| (p.track() == Track::Video) == video)
            .count()
            >= bound
        {
            return Err(self.invalidate(Error::QueueFull));
        }
        next.share_silence(format, &self.queue, &self.index);
        let needed = next.additional_bytes();
        if self.pool.fits(needed).is_err() {
            // Format validation above checked this exact end for overflow.
            self.index.expire_for(
                sample.track,
                sample.pts,
                Time(sample.pts.0 + sample.duration),
                self.policy,
            );
        }
        while let Err(limit) = self.pool.fits(needed) {
            if !self.index.evict() {
                if let Some(f) = &mut self.flight
                    && self.pool.usage().records() > self.queue.len()
                    && self.pool.fits_with_queue(&next, &self.queue)
                {
                    f.cancel();
                    // Pending pins may have been released synchronously. Never
                    // assume a stalled writer has released a single byte.
                    if self.pool.fits(needed).is_ok() {
                        break;
                    }
                }
                return Err(self.invalidate(limit));
            }
        }
        let packet = self.pool.store_checked(next)?;
        self.queue.push_back(Arc::new(packet));
        Ok(())
    }

    /// Admit the oldest queued packet after rechecking session and format.
    /// A false result means the queue was empty.
    ///
    /// # Errors
    /// Rejects stale work, missing IDRs, gaps and invalid time order.
    pub fn dequeue(&mut self) -> Result<bool, Error> {
        let Some(packet) = self.queue.pop_front() else {
            return Ok(false);
        };
        let format = self.format.as_ref().ok_or(Error::Stale)?;
        if !self.accepting() || format.key() != packet.key() {
            return Err(Error::Stale);
        }
        let pin = self
            .flight
            .as_mut()
            .filter(|f| f.pending().is_some())
            .map(|f| (f, Arc::clone(&packet)));
        match self.index.append(packet, self.policy, format) {
            Ok(()) => {
                if let Some((f, packet)) = pin {
                    f.observe(&packet);
                }
                Ok(true)
            }
            Err(e) => Err(self.invalidate(e)),
        }
    }

    /// Synchronous handoff for an already serialized producer.
    ///
    /// # Errors
    /// Same refusals as [Self::enqueue] and [Self::dequeue]. Drain earlier
    /// queued work before switching to synchronous admission.
    pub fn push(&mut self, sample: Sample<'_>) -> Result<(), Error> {
        if !self.queue.is_empty() {
            return Err(Error::Busy);
        }
        self.enqueue(sample)?;
        self.dequeue().map(|_| ())
    }

    /// Measure the interval currently available at the last common end.
    ///
    /// # Errors
    /// Returns [Error::Waiting] when any required stream lacks a complete interval.
    pub fn coverage(&self, kind: Save) -> Result<Range, Error> {
        let format = self.format.as_ref().ok_or(Error::Waiting)?;
        format.check_save(kind)?;
        let cutoff = self.index.complete(kind, format).ok_or(Error::Waiting)?;
        self.range(kind, cutoff)
    }

    /// Inspect an exclusive cutoff without pinning payloads. Never extends a tail.
    ///
    /// # Errors
    /// Rejects disabled sources and cutoffs without full coverage.
    pub fn range(&self, kind: Save, cutoff: Time) -> Result<Range, Error> {
        self.index.range(
            kind,
            cutoff,
            self.policy,
            self.format.as_ref().ok_or(Error::Waiting)?,
        )
    }
}
