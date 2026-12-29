//! Continuous replay on the capture MTA. The coordinator sees absolute
//! 100 ns QPC timestamps, while the hardware encoder starts its clock at zero.
use crate::{
    Error,
    capture::{self, Mode},
    encoder::Packet,
    picker::Source,
    quality::Profile,
    timing::{Fault, SECOND, credit_backoff, newer_frame},
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[cfg(test)]
thread_local! {
    pub(crate) static LEASES: Cell<u32> = const {Cell::new(0)};
    pub(crate) static HOLD_SLOTS: Cell<bool> = const {Cell::new(false)};
    pub(crate) static PRESSURE_RESULT: Cell<(u64, bool)> = const {Cell::new((0, false))};
}

const QUIET: i64 = SECOND / 10;
// A frame or a notification-window message interrupts the wait. Bound the
// fallback below one nominal WASAPI packet for local audio, MFT output,
// desktop commands, cancellation and the static-window heartbeat.
const SERVICE_MS: u32 = 8;

// The compositor can deliver a frame before its scheduled presentation.
// Keep at most that one owned image for up to two nominal frame periods.
fn presentation_delay(pts: i64, now: i64, fps: u32) -> Result<Option<Duration>, Error> {
    let lead = pts.saturating_sub(now);
    if lead > 2 * SECOND / i64::from(fps) {
        return Err(Error::ReplayTiming(Fault::VideoLead(lead)));
    }
    if lead <= 0 {
        return Ok(None);
    }
    // At most two seconds of positive 100 ns ticks, even at 1 fps.
    Ok(Some(
        Duration::from_nanos(lead as u64 * 100).min(Duration::from_millis(u64::from(SERVICE_MS))),
    ))
}

// Direct conversion already queued the GPU work and released the WGC frame.
// In the 60 Hz display path, let presentation finish before waking the
// encode queue. Derive one deadline from the original PTS so retries cannot
// accumulate delays. Late frames, static refreshes and BGRA stay immediate.
fn display_delay(pts: i64, now: i64, prepared: bool, fps: u32) -> Option<Duration> {
    const OFFSET: i64 = 4 * SECOND / 1000;
    // A frame arriving early has one deadline. Do not wake at the PTS
    // just to sleep again for the remaining display offset.
    let remaining = pts.saturating_add(OFFSET).saturating_sub(now);
    (prepared && fps == 60 && remaining > 0).then(|| {
        let ticks = remaining.min(i64::from(SERVICE_MS) * SECOND / 1000);
        Duration::from_nanos(ticks as u64 * 100)
    })
}

// Count eligible raw updates only. Pacing drops and static heartbeats
// are not failed attempts to submit a new image.
#[derive(Default)]
struct Pressure {
    interval: i64,
    accepted: u64,
    skipped: u64,
    previous_high: bool,
    notified: bool,
}

impl Pressure {
    fn advance(&mut self, elapsed: i64, accepted: u64, skipped: u64) -> bool {
        let interval = elapsed / (5 * SECOND);
        if self.notified || interval <= self.interval {
            return false;
        }
        let sent = u128::from(accepted - self.accepted);
        let lost = u128::from(skipped - self.skipped);
        let high = interval == self.interval + 1 && lost * 20 > sent + lost;
        self.notified = self.previous_high && high;
        self.previous_high = high;
        self.interval = interval;
        self.accepted = accepted;
        self.skipped = skipped;
        self.notified
    }
}

struct Cadence {
    started: i64,
    fps: u32,
    origin: Option<i64>,
    observed: Option<i64>,
    stale_since: Option<i64>,
    arrival: Option<i64>,
    last: Option<i64>,
    due: i128,
}

impl Cadence {
    fn new(started: i64, fps: u32) -> Self {
        Self {
            started,
            fps,
            origin: None,
            observed: None,
            stale_since: None,
            arrival: None,
            last: None,
            due: 0,
        }
    }

    fn check_progress(&self, now: i64) -> Result<(), Error> {
        let since = self.last.unwrap_or(self.started);
        if since < 0 || now < since || now - since > 2 * SECOND {
            return Err(Error::ReplayTiming(Fault::VideoStall(
                now.saturating_sub(since),
            )));
        }
        Ok(())
    }

    fn update(&mut self, pts: i64, now: i64) -> Result<bool, Error> {
        if pts < 0 || pts > now || self.arrival.is_some_and(|at| now < at) {
            return Err(Error::ReplayTiming(Fault::VideoSequence));
        }
        if !newer_frame(pts, self.observed) {
            // Reject a clock jump. A duplicate or a short inversion within
            // the same two-period window as early delivery can be discarded.
            let rewind = self.observed.ok_or(Error::Clock)? - pts;
            // Subtracting two tick-quantized timestamps can round up.
            let fps = i64::from(self.fps);
            if rewind > (2 * SECOND + fps - 1) / fps {
                return Err(Error::ReplayTiming(Fault::VideoRewind(rewind)));
            }
            // Activity isn't progress. Don't let duplicate bursts trigger
            // a static resubmission, or sparse ones hide a frozen clock.
            let stalled = now - *self.stale_since.get_or_insert(now);
            if stalled > 2 * SECOND {
                return Err(Error::ReplayTiming(Fault::VideoStall(stalled)));
            }
            self.arrival = Some(now);
            return Ok(false);
        }
        self.stale_since = None;
        self.arrival = Some(now);
        self.observed = Some(pts);
        Ok(self.eligible(pts))
    }

    fn eligible(&self, pts: i64) -> bool {
        // An initial WGC snapshot can predate the session. Keep the owned
        // pixels for a validated static heartbeat but never backdate capture.
        // A real update in flight across a heartbeat can also predate it.
        if pts < self.started || self.last.is_some_and(|last| pts <= last) {
            return false;
        }
        // Preserve the original half-60 Hz jitter allowance at either rate.
        // Half a 30 Hz period could admit two adjacent 60 Hz source frames.
        // Round down to whole QPC ticks and never bank unused credit.
        let earliest = i128::from(pts) + i128::from(SECOND / 120);
        earliest * i128::from(self.fps) >= self.due
    }

    fn heartbeat(&self, now: i64, request: Option<i64>) -> bool {
        if self.arrival.is_none_or(|at| now - at < QUIET) {
            return false;
        }
        let Some(last) = self.last else {
            return true;
        };
        now - last >= SECOND || request.is_some_and(|h| last < h && h <= now)
    }

    fn submit(&mut self, pts: i64) -> Result<i64, Error> {
        self.check_progress(pts)?;
        self.last = Some(pts);
        self.due = self.due.max(i128::from(pts) * i128::from(self.fps)) + i128::from(SECOND);
        Ok(pts - *self.origin.get_or_insert(pts))
    }

    fn absolute(&self, pts: i64) -> Result<i64, Error> {
        self.origin
            .and_then(|origin| origin.checked_add(pts))
            .ok_or(Error::Clock)
    }
}

/// Per-generation cumulative counters. Inputs include repeated static images.
/// Pacing drops never count toward the sustained overload signal.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Stats {
    /// Only Media Foundation encoders have a registered transform CLSID.
    pub(crate) encoder: Option<windows::core::GUID>,
    pub(crate) size: [u16; 2],
    pub(crate) mbps: u32,
    pub(crate) queue_peak: usize,
    pub(crate) inputs: u64,
    pub(crate) repeats: u64,
    pub(crate) paced: u64,
    pub(crate) stale: u64,
    pub(crate) skips: u64,
    pub(crate) peak: u32,
    pub(crate) overloaded: bool,
}

/// Call the coordinator on each pass and once per encoded packet. Returning
/// false stops capture and flushes outstanding encoder work. The coordinator
/// can request a static heartbeat by setting the absolute exclusive cutoff.
pub(crate) fn run(
    source: &Source,
    quality: Profile,
    display_gpu: bool,
    step: impl FnMut(Option<&Packet>, Stats) -> Result<bool, Error>,
    heartbeat: &Cell<Option<i64>>,
    still: &Cell<bool>,
) -> Result<(), Error> {
    let (capture, mut converter, mut encoder) = capture::setup(source, quality, display_gpu)?;
    let mut stats = Stats {
        encoder: encoder.clsid(),
        size: quality.size(),
        mbps: quality.mbps(),
        ..Stats::default()
    };
    let mut load = Pressure::default();
    let result = capture.stream(source, Mode::Replay, |pool, gate| {
        // Own the input closure inside the pump. Every return path stops
        // WASAPI before WGC retirement or waiting for the encoder to close.
        let mut step = step;
        let mut compressed = Packet::default();
        let mut clock = Cadence::new(crate::qpc()?, quality.fps());
        let mut sent: Option<Instant> = None;
        let mut deferred = None;
        let mut picture = capture::Picture::default();
        #[cfg(test)]
        let mut next_sample = 0;
        #[cfg(test)]
        let mut stall: Option<(Instant, Vec<_>)> = None;
        loop {
            capture::check(gate)?;
            source.check()?;
            let time = crate::qpc()?;
            #[cfg(test)]
            {
                if stall.as_ref().is_some_and(|(until, _)| Instant::now() >= *until) {
                    stall = None;
                }
                if HOLD_SLOTS.get() && stall.is_none() && encoder.leased()? == 0 {
                    let held = encoder.hold_free_slots()?;
                    HOLD_SLOTS.set(false);
                    stall = Some((Instant::now() + Duration::from_millis(420), held));
                }
            }
            if load.advance(time - clock.started, stats.inputs - stats.repeats, stats.skips) {
                stats.overloaded = true;
                eprintln!("Encoder busy. More than 5% of eligible frames skipped in each of the last two 5 s intervals.");
            }
            stats.peak = encoder.peak();
            stats.queue_peak = stats.queue_peak.max(encoder.queued());
            #[cfg(test)]
            if !display_gpu && time >= next_sample {
                LEASES.set(encoder.leased()?);
                next_sample = time.saturating_add(SECOND);
            }
            still.set(
                deferred.is_none()
                    && clock
                        .arrival
                        .is_some_and(|at| time.saturating_sub(at) >= QUIET),
            );
            if !step(None, stats)? {
                return Ok(());
            }
            if let Some(packet) = encoder.poll_into(&mut compressed)? {
                capture::check(gate)?;
                packet.pts = clock.absolute(packet.pts)?;
                if !step(Some(packet), stats)? {
                    return Ok(());
                }
                continue;
            }
            if let Some(at) = sent {
                if let Some(delay) = credit_backoff(at.elapsed(), encoder.has_input_credit()) {
                    std::thread::sleep(delay);
                    continue;
                }
                sent = None;
            }
            let update = match deferred.take() {
                Some(pts) => Some(pts),
                None => capture::remember_next(
                    source, pool, gate, capture.size,
                    |pts, texture| picture.remember(&mut encoder, &mut converter, texture, clock.eligible(pts)),
                    clock.observed,
                )?,
            };
            let now = crate::qpc()?;
            clock.check_progress(now)?;
            if let Some(pts) = update {
                let presentation = presentation_delay(pts, now, clock.fps)?;
                if let Some(delay) = display_delay(pts, now, picture.prepared(), clock.fps).or(presentation) {
                    deferred = Some(pts);
                    // A new image cannot replace this one until presentation.
                    std::thread::sleep(delay);
                    continue;
                }
                // One prepared picture may overlap a compact GPU submission.
                // Do not advance cadence until the previous result is polled.
                // The normal WGC wait remains interruptible when no frame is due.
                if newer_frame(pts, clock.observed) && clock.eligible(pts)
                    && matches!(&encoder, capture::Encoder::Display(d) if d.waiting_for_output())
                {
                    deferred = Some(pts);
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                if !clock.update(pts, now)? {
                    if clock.stale_since.is_some() {
                        stats.stale += 1;
                    } else {
                        stats.paced += 1;
                    }
                    continue;
                }
            } else if !clock.heartbeat(now, heartbeat.get()) {
                gate.wait(SERVICE_MS)?;
                continue;
            } else {
                // An empty pool alone is insufficient. Revalidate the original
                // visible window, process handle, SDR output and exact dimensions.
                source.adapter()?;
                if source.item().Size()? != capture.size {
                    return Err(Error::Size);
                }
            }
            let Some(input) = picture.input(&mut encoder, &mut converter)? else {
                if update.is_some() {
                    stats.skips += 1;
                }
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            source.check()?;
            capture::check(gate)?;
            let pts = if let Some(pts) = update {
                encoder.submit(input, clock.submit(pts)?)?;
                pts
            } else {
                let pts = crate::qpc()?;
                encoder.heartbeat(input, clock.submit(pts)?)?;
                stats.repeats += 1;
                pts
            };
            if heartbeat.get().is_some_and(|h| pts >= h) {
                heartbeat.set(None);
            }
            stats.inputs += 1;
            sent = Some(Instant::now());
        }
    });
    #[cfg(test)]
    PRESSURE_RESULT.set((stats.skips, load.notified));
    let peak = encoder.peak();
    // No more callbacks, WGC frames or coordinator handoffs. Never submit the
    // cached image after the stop decision or deliver a late transform output.
    let closed = encoder.close();
    println!(
        "Replay video inputs={} static heartbeats={} paced={} capacity skips={} peak NV12={peak} stale={}",
        stats.inputs, stats.repeats, stats.paced, stats.skips, stats.stale
    );
    capture::retired(result, closed.map_err(Error::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overload_requires_two_consecutive_full_intervals_above_five_percent() {
        let mut load = Pressure::default();
        let step = 5 * SECOND;
        assert!(!load.advance(step, 95, 5)); // exactly five percent
        assert!(!load.advance(2 * step, 189, 11));
        assert!(!load.advance(3 * step, 189, 11)); // quiet
        assert!(!load.advance(4 * step, 283, 17));
        assert!(!load.advance(5 * step - 1, 377, 23));
        assert!(load.advance(5 * step, 377, 23));
        assert!(!load.advance(6 * step, 471, 29));
    }

    #[test]
    fn display_submission_uses_one_deadline_and_keeps_source_time() -> Result<(), Error> {
        let pts = SECOND;
        let mut clock = Cadence::new(pts, 60);
        assert_eq!(
            display_delay(pts, pts, true, 60),
            Some(Duration::from_millis(4))
        );
        assert_eq!(
            display_delay(pts, pts + 35_000, true, 60),
            Some(Duration::from_micros(500))
        );
        assert_eq!(
            display_delay(pts, pts - 20_000, true, 60),
            Some(Duration::from_millis(6))
        );
        assert_eq!(
            display_delay(pts, pts - 100_000, true, 60),
            Some(Duration::from_millis(8))
        );
        for now in [pts + 40_000, pts + SECOND, i64::MAX] {
            assert_eq!(display_delay(pts, now, true, 60), None);
        }
        assert_eq!(display_delay(pts, pts, true, 30), None);
        assert_eq!(display_delay(pts, pts, false, 60), None);
        assert!(!clock.eligible(pts - 1));
        assert!(clock.eligible(pts));
        assert!(clock.update(pts, pts + 40_000)?);
        let encoded = clock.submit(pts)?;
        assert_eq!(clock.absolute(encoded)?, pts);
        assert!(!clock.eligible(pts + 10_000));
        assert!(clock.eligible(pts + SECOND / 60));
        Ok(())
    }

    #[test]
    fn early_compositor_delivery_preserves_scheduled_pts() -> Result<(), Error> {
        let mut clock = Cadence::new(SECOND, 60);
        let pts = SECOND + 51_852;
        assert_eq!(
            presentation_delay(pts, SECOND, clock.fps)?,
            Some(Duration::from_nanos(5_185_200))
        );
        assert_eq!(
            presentation_delay(SECOND + SECOND / 60, SECOND, clock.fps)?,
            Some(Duration::from_millis(8))
        );
        assert_eq!(presentation_delay(pts, pts, clock.fps)?, None);
        assert!(clock.update(pts, pts)?);
        assert_eq!(clock.submit(pts)?, 0);
        assert_eq!(clock.absolute(0)?, pts);
        assert!(matches!(
            presentation_delay(i64::MAX, SECOND, clock.fps),
            Err(Error::ReplayTiming(Fault::VideoLead(_)))
        ));
        assert!(!clock.update(pts, pts)?);
        Ok(())
    }

    #[test]
    fn duplicate_snapshot_and_late_frames_do_not_replace_the_latest_image() -> Result<(), Error> {
        for fps in [30, 60] {
            let mut clock = Cadence::new(SECOND, fps);
            let period = SECOND / i64::from(fps);
            let snapshot = SECOND - period;
            assert!(newer_frame(snapshot, clock.observed));
            assert!(!clock.update(snapshot, SECOND)?);
            assert!(!newer_frame(snapshot, clock.observed));
            assert!(!clock.update(snapshot, SECOND + 1)?);
            let first = SECOND + period;
            assert!(clock.update(first, first)?);
            assert_eq!(clock.submit(first)?, 0);
            let due = clock.due;
            let limit = if fps == 60 { 333_334 } else { 666_667 };
            for pts in [first, first - 1, first - period, first - limit] {
                assert!(!newer_frame(pts, clock.observed));
                assert!(!clock.update(pts, first + 1)?);
                assert_eq!(clock.observed, Some(first));
                assert_eq!(clock.last, Some(first));
                assert_eq!(clock.due, due);
            }
            assert!(matches!(
                clock.update(first - limit - 1, first + 1),
                Err(Error::ReplayTiming(Fault::VideoRewind(_)))
            ));
            let next = first + period;
            assert!(newer_frame(next, clock.observed));
            assert!(clock.update(next, next)?);
            assert_eq!(clock.submit(next)?, period);
            assert!(clock.stale_since.is_none());
        }
        Ok(())
    }

    #[test]
    fn bad_clock_and_repeated_stale_input_still_stop() -> Result<(), Error> {
        let mut clock = Cadence::new(SECOND, 60);
        assert!(!newer_frame(-1, None));
        assert!(clock.update(-1, SECOND).is_err());
        assert!(clock.update(SECOND, SECOND)?);
        clock.submit(SECOND)?;
        assert!(matches!(
            clock.update(SECOND - SECOND / 10, SECOND),
            Err(Error::ReplayTiming(Fault::VideoRewind(_)))
        ));
        for now in [SECOND, 2 * SECOND, 3 * SECOND] {
            assert!(!clock.update(SECOND, now)?);
            assert!(!clock.heartbeat(now, Some(now)));
        }
        assert!(clock.check_progress(3 * SECOND + 1).is_err());
        Ok(())
    }

    #[test]
    fn static_heartbeats_cannot_hide_sparse_duplicates() -> Result<(), Error> {
        let mut clock = Cadence::new(SECOND, 60);
        assert!(clock.update(SECOND, SECOND)?);
        clock.submit(SECOND)?;
        assert!(!clock.update(SECOND, SECOND + 1)?);
        for now in [2 * SECOND, 3 * SECOND] {
            assert!(clock.heartbeat(now, None));
            clock.submit(now)?;
            assert!(!clock.update(SECOND, now + 1)?);
        }
        // The encoder advanced, but the source clock stayed frozen.
        clock.check_progress(3 * SECOND + 2)?;
        assert!(matches!(
            clock.update(SECOND, 3 * SECOND + 2),
            Err(Error::ReplayTiming(Fault::VideoStall(_)))
        ));
        Ok(())
    }

    #[test]
    fn economy_selects_every_second_image_on_a_sixty_hertz_display() -> Result<(), Error> {
        let mut clock = Cadence::new(0, 30);
        for i in 0..600 {
            // Real 59.94 Hz input has a slightly longer period than 60 Hz.
            let pts = i * 10_010_000 / 60;
            assert_eq!(clock.update(pts, pts)?, i % 2 == 0);
            if i % 2 == 0 {
                clock.submit(pts)?;
            }
        }
        Ok(())
    }

    #[test]
    fn long_running_clock_preserves_wgc_time_and_limits_rate() -> Result<(), Error> {
        let start = 98_765_432_100;
        for fps in [30, 60] {
            let mut clock = Cadence::new(start, fps);
            let mut frames = 0;
            for i in 0..120 * 180 {
                let pts = start + i * SECOND / 120;
                if clock.update(pts, pts + 100)? {
                    let relative = clock.submit(pts)?;
                    assert_eq!(clock.absolute(relative)?, pts);
                    frames += 1;
                }
            }
            assert_eq!(frames, fps * 180);
            assert!(clock.update(start, start).is_err());
            assert!(clock.absolute(i64::MAX).is_err());
        }
        Ok(())
    }

    #[test]
    fn heartbeat_requires_an_image_and_quiet_input() -> Result<(), Error> {
        let mut clock = Cadence::new(SECOND, 60);
        assert!(!clock.heartbeat(2 * SECOND, Some(SECOND)));
        assert!(!clock.update(0, SECOND)?);
        let first = SECOND + QUIET;
        assert!(!clock.heartbeat(first - 1, Some(SECOND)));
        assert!(clock.heartbeat(first, None));
        assert_eq!(clock.submit(first)?, 0);
        assert!(!clock.heartbeat(first + QUIET, None));
        assert!(!clock.heartbeat(first + QUIET, Some(first)));
        assert!(clock.heartbeat(first + QUIET, Some(first + 1)));
        for i in 1..=180 {
            let now = first + i * SECOND;
            assert!(clock.heartbeat(now, None));
            assert_eq!(clock.submit(now)?, i * SECOND);
        }
        Ok(())
    }

    #[test]
    fn late_update_cannot_rewind_a_static_heartbeat() -> Result<(), Error> {
        let mut clock = Cadence::new(0, 60);
        assert!(clock.update(0, 0)?);
        clock.submit(0)?;
        clock.submit(SECOND)?;
        assert!(!clock.update(SECOND - 1, SECOND + 10)?);
        assert!(!clock.heartbeat(SECOND + 11, Some(SECOND + 5)));
        assert!(clock.update(SECOND + SECOND / 60, SECOND + QUIET)?);
        assert!(matches!(
            clock.check_progress(3 * SECOND + 1),
            Err(Error::ReplayTiming(Fault::VideoStall(_)))
        ));
        assert!(clock.update(4 * SECOND, 3 * SECOND).is_err());
        Ok(())
    }
}
