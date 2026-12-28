//! The coordinator retains one slot until its receipt is taken. A writer can
//! outlive the session, but it never needs a reference back to the coordinator.
use crate::{Error, Format, Key, Packet, Range, Save, Time, Track, index::Packets};
use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicUsize, Ordering},
    mpsc::{self, Receiver, SyncSender, TryRecvError},
};
use std::time::Duration;

// One atomic decision. Cancellation can win up to the first attempted move.
// Once publishing, only the operating system's move result can decide the outcome.
const OPEN: u8 = 0;
const CANCELLED: u8 = 1;
const PUBLISHING: u8 = 2;

/// Terminal result of a core selection. File verification and publication are
/// separate responsibilities of the native writer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Every selected unit was consumed and the writer explicitly finished.
    Drained,
    /// Privacy, expiry, pressure or an explicit cancellation won before completion.
    Cancelled,
    /// The consumer failed, dropped the job or finished with unread units.
    Failed,
    /// Required media did not catch up before the deadline.
    TimedOut,
}

/// The sole terminal event for one accepted request.
#[derive(Debug)]
pub struct Receipt {
    id: u64,
    key: Key,
    kind: Save,
    outcome: Outcome,
    range: Option<Range>,
}
impl Receipt {
    /// Request number, never reused by this coordinator.
    pub fn id(&self) -> u64 {
        self.id
    }
    /// Original media identity even if the current session changed.
    pub fn key(&self) -> Key {
        self.key
    }
    /// Original selection.
    pub fn kind(&self) -> Save {
        self.kind
    }
    /// Final core result.
    pub fn outcome(&self) -> Outcome {
        self.outcome
    }
    /// Selected interval if the request reached seal.
    pub fn range(&self) -> Option<Range> {
        self.range
    }
}

/// Borrowed view valid until the writer advances the job.
pub struct View<'a> {
    packet: &'a Packet,
    end: Time,
}
impl View<'_> {
    /// Source stream. The video track sorts first on a tie.
    pub fn track(&self) -> Track {
        self.packet.track()
    }
    /// Original presentation and decode time. Subtract the job origin for muxing.
    pub fn pts(&self) -> Time {
        self.packet.pts()
    }
    /// Final exclusive end, clipping only the final video duration.
    pub fn end(&self) -> Time {
        self.end
    }
    /// Whether the encoded unit starts an independent AVC group.
    pub fn idr(&self) -> bool {
        self.packet.idr()
    }
    /// Access the original charged bytes without copying.
    pub fn bytes(&self) -> &[u8] {
        self.packet.bytes()
    }
}

#[derive(Default)]
pub(crate) struct Selection {
    packets: [Packets; Track::COUNT],
    covered: [bool; Track::COUNT],
    bytes: usize,
}

pub(crate) struct Pending {
    pub kind: Save,
    // A discovery after the key press must not change the selected streams
    // while the writer is waiting for the last few packets.
    pub format: Arc<Format>,
    pub cutoff: Time,
    pub start: Time,
    pub deadline: Duration,
    pub shortage: Option<crate::Shortage>,
    pub selection: Selection,
}

impl Pending {
    /// Observe finalized samples before time eviction can remove their index
    /// references. No packet can enter a second queue in the same snapshot.
    pub fn observe(&mut self, packet: &Arc<Packet>) {
        if !self.kind.includes(packet.track())
            || matches!(packet.track(), Track::Audio(source) if self.format.audio(source).is_none())
        {
            return;
        }
        let slot = packet.track().slot();
        self.selection.covered[slot] |= packet.end() >= self.cutoff;
        if packet.pts() >= self.start
            && packet.pts() < self.cutoff
            && (slot == 0 || packet.end() <= self.cutoff)
        {
            // Storage needs every timestamp, even for a repeated payload.
            // At most the pool byte cap plus 65,536 x 8 KiB of repeated AAC.
            self.selection.bytes += packet.bytes().len();
            self.selection.packets[slot].push_back(Arc::clone(packet));
        }
    }

    pub fn needs_video(&self) -> bool {
        self.kind == Save::Video && !self.selection.covered[0]
    }

    pub fn end(&self) -> Result<Time, Error> {
        let complete = |slot: usize| {
            if !self.selection.covered[slot] {
                return Err(Error::Pending);
            }
            self.selection.packets[slot]
                .back()
                .map(|p| p.end())
                .ok_or(Error::Waiting)
        };
        match self.kind.sound_track() {
            Some(track) => complete(track.slot()),
            None => {
                complete(0)?;
                for track in self.format.audio_tracks(self.kind) {
                    complete(track.slot())?;
                }
                Ok(self.cutoff)
            }
        }
    }
}

// Share the existing cancellation allocation with a diagnostic counter.
// Only the writer changes the count. It grants no ownership or quota.
struct WriterState {
    gate: AtomicU8,
    bytes: AtomicUsize,
}

/// A non-cloneable, ordered snapshot. Move it to a single writer. Dropping it
/// releases all unread references and reports failure unless cancelled.
#[must_use]
pub struct Job {
    id: u64,
    kind: Save,
    format: Arc<Format>,
    range: Range,
    packets: [Packets; Track::COUNT],
    writer: Arc<WriterState>,
    result: SyncSender<Outcome>,
    finished: bool,
}
impl Job {
    /// Original request number.
    pub fn id(&self) -> u64 {
        self.id
    }
    /// Which streams the writer must include.
    pub fn kind(&self) -> Save {
        self.kind
    }
    /// Original immutable codec configuration, independent of session changes.
    pub fn format(&self) -> &Format {
        &self.format
    }
    /// Common origin and effective end.
    pub fn range(&self) -> Range {
        self.range
    }
    /// Cooperative stop signal. A blocked writer keeps its permits until release.
    pub fn cancelled(&self) -> bool {
        self.writer.gate.load(Ordering::SeqCst) == CANCELLED
    }
    /// Bytes in unread packets, excluding container metadata. Before writing,
    /// this is a lower bound on the space required for a direct MP4 or M4A mux.
    pub fn payload_bytes(&self) -> usize {
        self.writer.bytes.load(Ordering::Relaxed)
    }
    /// First unread presentation timestamp and remaining packet count for one
    /// selected track. Query before advancing when constructing container metadata.
    pub fn track_info(&self, track: Track) -> Option<(Time, usize)> {
        let packets = &self.packets[track.slot()];
        Some((packets.front()?.pts(), packets.len()))
    }

    /// Reserve the one publication attempt after draining and verifying the temp.
    /// Returns false on cancellation, a repeated attempt or any unread packet.
    /// After success, report the actual result, even if shutdown intervenes.
    pub fn begin_publication(&self) -> bool {
        self.front().is_none()
            && self
                .writer
                .gate
                .compare_exchange(OPEN, PUBLISHING, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
    }

    /// Borrow the earliest unread unit. Ties use video, source, then mix order.
    pub fn front(&self) -> Option<View<'_>> {
        let packet = self
            .packets
            .iter()
            .filter_map(|q| q.front())
            .min_by_key(|p| p.pts())?;
        Some(View {
            packet,
            end: packet.end().min(self.range.end()),
        })
    }
    /// Release this writer's handle after its final use. Does nothing when empty.
    pub fn advance(&mut self) {
        if let Some(view) = self.front() {
            let slot = view.track().slot();
            let bytes = view.bytes().len();
            self.packets[slot].pop_front();
            self.writer.bytes.fetch_sub(bytes, Ordering::Relaxed);
        }
    }
    /// Close the consumer. Unread packets or a previous cancellation exclude success.
    pub fn finish(mut self) {
        self.finished = self.front().is_none();
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        for q in &mut self.packets {
            q.clear();
        }
        self.writer.bytes.store(0, Ordering::Relaxed);
        let outcome = if self.cancelled() {
            Outcome::Cancelled
        } else if self.finished {
            Outcome::Drained
        } else {
            Outcome::Failed
        };
        // One sender and one terminal send into a single slot. The coordinator
        // can have already exited. Destruction must never wait for it.
        let _ = self.result.try_send(outcome);
    }
}

enum Phase {
    // One allocation per accepted save. Keep the per-track selection out of
    // the idle coordinator and move its packet queues into the sealed job.
    Pending(Box<Pending>),
    Writing {
        writer: Arc<WriterState>,
        result: Receiver<Outcome>,
    },
    Done(Outcome),
}

pub(crate) struct Flight {
    pub id: u64,
    key: Key,
    kind: Save,
    range: Option<Range>,
    phase: Phase,
}
impl Flight {
    pub fn new(id: u64, key: Key, pending: Pending) -> Self {
        Self {
            id,
            key,
            kind: pending.kind,
            range: None,
            phase: Phase::Pending(Box::new(pending)),
        }
    }
    pub fn pending(&self) -> Option<&Pending> {
        if let Phase::Pending(p) = &self.phase {
            Some(p)
        } else {
            None
        }
    }
    pub fn observe(&mut self, packet: &Arc<Packet>) {
        if let Phase::Pending(p) = &mut self.phase {
            p.observe(packet);
        }
    }
    pub fn pinned_bytes(&self) -> usize {
        match &self.phase {
            Phase::Pending(p) => p.selection.bytes,
            Phase::Writing { writer, .. } => writer.bytes.load(Ordering::Relaxed),
            Phase::Done(_) => 0,
        }
    }
    pub fn cancel_pending(&mut self, outcome: Outcome) {
        if self.pending().is_some() {
            self.phase = Phase::Done(outcome);
        }
    }
    pub fn cancel(&mut self) {
        self.cancel_pending(Outcome::Cancelled);
        if let Phase::Writing { writer, .. } = &self.phase {
            let _ =
                writer
                    .gate
                    .compare_exchange(OPEN, CANCELLED, Ordering::SeqCst, Ordering::SeqCst);
        }
    }
    pub fn seal(&mut self, range: Range) -> Result<Job, Error> {
        let Phase::Pending(p) = &mut self.phase else {
            return Err(Error::Busy);
        };
        let packets = std::mem::take(&mut p.selection.packets);
        let (tx, rx) = mpsc::sync_channel(1);
        let writer = Arc::new(WriterState {
            gate: AtomicU8::new(OPEN),
            bytes: AtomicUsize::new(p.selection.bytes),
        });
        let job = Job {
            id: self.id,
            kind: self.kind,
            format: Arc::clone(&p.format),
            range,
            packets,
            writer: Arc::clone(&writer),
            result: tx,
            finished: false,
        };
        self.range = Some(range);
        self.phase = Phase::Writing { writer, result: rx };
        Ok(job)
    }

    pub fn receipt(&self) -> Option<Receipt> {
        let outcome = match &self.phase {
            Phase::Pending(_) => return None,
            Phase::Writing { result, .. } => match result.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Outcome::Failed,
            },
            Phase::Done(value) => *value,
        };
        Some(Receipt {
            id: self.id,
            key: self.key,
            kind: self.kind,
            outcome,
            range: self.range,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Source,
        fixture::{audio, live},
    };

    #[test]
    fn pending_and_sealed_bytes_follow_packet_release_without_recharging() -> Result<(), Error> {
        let mut replay = live(1)?;
        for i in 0..3 {
            replay.push(audio(Source::Game, i, 0))?;
        }
        let total = replay.usage().bytes();
        assert_eq!(replay.pinned_bytes(), 0);
        replay.request(Save::Audio(Source::Game), Time(640_000), Duration::ZERO)?;
        assert_eq!(replay.pinned_bytes(), total);
        let mut job = replay.seal(Duration::ZERO)?;
        assert_eq!(job.payload_bytes(), total);
        assert_eq!(replay.usage().bytes(), total);
        job.advance();
        assert_eq!(job.payload_bytes(), total - 1);
        assert_eq!(replay.pinned_bytes(), total - 1);
        replay.pause();
        assert_eq!(replay.usage().bytes(), total - 1);
        drop(job);
        assert_eq!(replay.pinned_bytes(), 0);
        assert_eq!(replay.usage().bytes(), 0);
        Ok(())
    }
}
