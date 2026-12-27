//! Continuous replay on the capture MTA. The coordinator sees absolute
//! 100 ns QPC timestamps, while the hardware encoder starts its clock at zero.
use crate::{
    Error,
    capture::{self, Mode},
    encoder::Packet,
    picker::Source,
    timing::{SECOND, credit_backoff},
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[cfg(test)]
thread_local! {
    pub(crate) static LEASES: Cell<u32> = const {Cell::new(0)};
}

const QUIET: i64 = SECOND / 10;
const POLL: Duration = Duration::from_millis(1);

// The compositor can deliver a frame before its scheduled presentation.
// Keep at most that one owned image for up to two nominal frame periods.
fn scheduled(pts: i64, now: i64) -> Result<bool, Error> {
    if pts.saturating_sub(now) > SECOND / 30 {
        return Err(Error::Clock);
    }
    Ok(pts > now)
}

struct Cadence {
    started: i64,
    origin: Option<i64>,
    observed: Option<i64>,
    arrival: Option<i64>,
    last: Option<i64>,
    due: i128,
}

impl Cadence {
    fn new(started: i64) -> Self {
        Self {
            started,
            origin: None,
            observed: None,
            arrival: None,
            last: None,
            due: 0,
        }
    }

    fn check_progress(&self, now: i64) -> Result<(), Error> {
        let since = self.last.unwrap_or(self.started);
        if since < 0 || now < since || now - since > 2 * SECOND {
            return Err(Error::Clock);
        }
        Ok(())
    }

    fn update(&mut self, pts: i64, now: i64) -> Result<bool, Error> {
        if pts < 0 || pts > now || self.observed.is_some_and(|prior| pts <= prior) {
            return Err(Error::Clock);
        }
        self.arrival = Some(now);
        self.observed = Some(pts);
        // An initial WGC snapshot can predate the session. Keep the owned
        // pixels for a validated static heartbeat but never backdate capture.
        // A real update in flight across a heartbeat can also predate it.
        if pts < self.started || self.last.is_some_and(|last| pts <= last) {
            return Ok(false);
        }
        // As in M0, allow half a frame of jitter and never bank unused credit.
        Ok(i128::from(pts) * 60 + i128::from(SECOND / 2) >= self.due)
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
        self.due = self.due.max(i128::from(pts) * 60) + i128::from(SECOND);
        Ok(pts - *self.origin.get_or_insert(pts))
    }

    fn absolute(&self, pts: i64) -> Result<i64, Error> {
        self.origin
            .and_then(|origin| origin.checked_add(pts))
            .ok_or(Error::Clock)
    }
}

/// Call the coordinator on each pass and once per encoded packet. Returning
/// false stops capture and flushes outstanding encoder work. The coordinator
/// can request a static heartbeat by setting the absolute exclusive cutoff.
pub(crate) fn run(
    source: &Source,
    step: impl FnMut(Option<Packet>) -> Result<bool, Error>,
    heartbeat: &Cell<Option<i64>>,
    still: &Cell<bool>,
) -> Result<(), Error> {
    let (capture, mut converter, mut encoder) = capture::setup(source)?;
    let mut accepted = 0_u64;
    let mut paced = 0_u64;
    let mut pressure = 0_u64;
    let mut repeats = 0_u64;
    let result = capture.stream(source, Mode::Replay, |pool, gate| {
        // Own the input closure inside the pump. Every return path stops
        // WASAPI before WGC retirement or waiting for the encoder to close.
        let mut step = step;
        let mut clock = Cadence::new(crate::qpc()?);
        let mut sent: Option<Instant> = None;
        let mut deferred = None;
        #[cfg(test)]
        let mut next_sample = 0;
        loop {
            capture::check(gate)?;
            source.check()?;
            let time = crate::qpc()?;
            #[cfg(test)]
            if time >= next_sample {
                LEASES.set(encoder.leased()?);
                next_sample = time.saturating_add(SECOND);
            }
            still.set(
                deferred.is_none()
                    && clock
                        .arrival
                        .is_some_and(|at| time.saturating_sub(at) >= QUIET),
            );
            if !step(None)? {
                return Ok(());
            }
            if let Some(mut packet) = encoder.poll()? {
                capture::check(gate)?;
                packet.pts = clock.absolute(packet.pts)?;
                if !step(Some(packet))? {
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
                None => capture::remember_next(source, pool, gate, capture.size, &mut converter)?,
            };
            let now = crate::qpc()?;
            clock.check_progress(now)?;
            if let Some(pts) = update {
                if scheduled(pts, now)? {
                    deferred = Some(pts);
                    std::thread::sleep(POLL);
                    continue;
                }
                if !clock.update(pts, now)? {
                    paced += 1;
                    continue;
                }
            } else if !clock.heartbeat(now, heartbeat.get()) {
                std::thread::sleep(POLL);
                continue;
            } else {
                // An empty pool alone is insufficient. Revalidate the original
                // visible window, process handle, SDR output and exact dimensions.
                source.adapter()?;
                if source.item().Size()? != capture.size {
                    return Err(Error::Size);
                }
            }
            let Some(input) = encoder.acquire()? else {
                if update.is_some() {
                    pressure += 1;
                }
                std::thread::sleep(POLL);
                continue;
            };
            converter.convert(input.texture(), input.subresource())?;
            source.check()?;
            capture::check(gate)?;
            let pts = if let Some(pts) = update {
                encoder.submit(input, clock.submit(pts)?)?;
                pts
            } else {
                let pts = crate::qpc()?;
                encoder.heartbeat(input, clock.submit(pts)?)?;
                repeats += 1;
                pts
            };
            if heartbeat.get().is_some_and(|h| pts >= h) {
                heartbeat.set(None);
            }
            accepted += 1;
            sent = Some(Instant::now());
        }
    });
    let peak = encoder.peak();
    // No more callbacks, WGC frames or coordinator handoffs. Never submit the
    // cached image after the stop decision or deliver a late transform output.
    let closed = encoder.close();
    println!(
        "Replay video inputs={accepted} static heartbeats={repeats} paced={paced} capacity skips={pressure} peak NV12={peak}"
    );
    result.and(closed.map_err(Error::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_compositor_delivery_preserves_scheduled_pts() -> Result<(), Error> {
        let mut clock = Cadence::new(SECOND);
        let pts = SECOND + 51_852;
        assert!(scheduled(pts, SECOND)?);
        assert!(!scheduled(pts, pts)?);
        assert!(clock.update(pts, pts)?);
        assert_eq!(clock.submit(pts)?, 0);
        assert_eq!(clock.absolute(0)?, pts);
        assert!(scheduled(i64::MAX, SECOND).is_err());
        Ok(())
    }

    #[test]
    fn long_running_clock_preserves_wgc_time_and_limits_rate() -> Result<(), Error> {
        let start = 98_765_432_100;
        let mut clock = Cadence::new(start);
        let mut frames = 0;
        for i in 0..120 * 180 {
            let pts = start + i * SECOND / 120;
            if clock.update(pts, pts + 100)? {
                let relative = clock.submit(pts)?;
                assert_eq!(clock.absolute(relative)?, pts);
                frames += 1;
            }
        }
        assert_eq!(frames, 60 * 180);
        assert!(clock.update(start, start).is_err());
        assert!(clock.absolute(i64::MAX).is_err());
        Ok(())
    }

    #[test]
    fn heartbeat_requires_an_image_and_quiet_input() -> Result<(), Error> {
        let mut clock = Cadence::new(SECOND);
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
        let mut clock = Cadence::new(0);
        assert!(clock.update(0, 0)?);
        clock.submit(0)?;
        clock.submit(SECOND)?;
        assert!(!clock.update(SECOND - 1, SECOND + 10)?);
        assert!(!clock.heartbeat(SECOND + 11, Some(SECOND + 5)));
        assert!(clock.update(SECOND + SECOND / 60, SECOND + QUIET)?);
        assert!(clock.check_progress(3 * SECOND + 1).is_err());
        assert!(clock.update(4 * SECOND, 3 * SECOND).is_err());
        Ok(())
    }
}
