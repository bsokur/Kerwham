//! Measure the full-size workload separately from the short pass/fail smoke
//! test. Independent decoders run only after all timing samples are collected.
use super::*;
use crate::live::endurance::private_working_set;

#[derive(Default)]
pub(super) struct Trace {
    start: Option<(Duration, u64, u64)>,
    samples: Vec<usize>,
    next: Duration,
    retry: Duration,
    before: u64,
    peak: usize,
}

impl Trace {
    pub(super) fn sample(&mut self, elapsed: Duration, s: &Session<'_>) -> Result<(), Error> {
        if elapsed < Duration::from_secs(125) || elapsed < self.next {
            return Ok(());
        }
        self.next = Duration::from_secs(elapsed.as_secs() + 1);
        let bytes = private_working_set()?;
        if self.samples.len() == 60 {
            self.peak = self.peak.max(bytes);
            return Ok(());
        }
        let ticks = crate::desktop::process_sample()?.0;
        let Some((time, cpu, inputs)) = self.start else {
            self.start = Some((elapsed, ticks, s.stats.inputs));
            return Ok(());
        };
        self.samples.push(bytes);
        if self.samples.len() == 60 {
            let seconds = (elapsed - time).as_secs_f64();
            let cores = thread::available_parallelism()?.get();
            let share = (ticks - cpu) as f64 / 100_000.0 / seconds / cores as f64;
            let fps = (s.stats.inputs - inputs) as f64 / seconds;
            self.samples.sort_unstable();
            println!(
                "Standard steady {seconds:.3} s, CPU {share:.4}%, input {fps:.2} fps, private working set p95 {} bytes",
                self.samples[56]
            );
        }
        Ok(())
    }

    pub(super) fn ready(&mut self, elapsed: Duration, s: &Session<'_>) -> Result<bool, Error> {
        if self.samples.len() < 60 || elapsed < self.retry {
            return Ok(false);
        }
        // Allow evicted history to refill after a slow save. Never compare a
        // shorter, capacity-limited save with one covering the full request.
        self.retry = elapsed + Duration::from_secs(1);
        if s.replay.coverage(Save::Video)?.ticks() < 120 * SECOND {
            return Ok(false);
        }
        self.before = crate::desktop::process_sample()?.0;
        Ok(true)
    }

    pub(super) fn receipt(
        &mut self,
        elapsed: Duration,
        index: usize,
        time: Duration,
    ) -> Result<(), Error> {
        let cpu = crate::desktop::process_sample()?.0 - self.before;
        let kind = if index.is_multiple_of(2) {
            "Video"
        } else {
            "Audio"
        };
        self.retry = elapsed + Duration::from_secs(1);
        println!(
            "Standard {kind} {time:?}, process CPU {cpu} ticks, sampled peak so far {} bytes",
            self.peak
        );
        Ok(())
    }
}

#[test]
#[ignore = "long 1080p60 hardware benchmark, 4 GiB temporary space, generated game only"]
fn full_buffer_publication() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let mut times = Timings::default();
    preset(
        Window::silent_qhd()?,
        Quality::Standard,
        ([1920, 1080], 10),
        30,
        &mut times,
        Workload::FullBuffer,
    )?;
    assert_eq!((times.accepted.len(), times.published.len()), (30, 30));
    times.accepted.sort_unstable();
    times.published.sort_unstable();
    let ack = times.accepted[28];
    let receipt = times.published[28];
    println!(
        "Standard 30 full saves, p95 acknowledgment {ack:?}, p95 receipt {receipt:?}, within both targets={}",
        ack <= Duration::from_millis(100) && receipt <= Duration::from_secs(3)
    );
    Ok(())
}
