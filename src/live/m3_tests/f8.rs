//! Paired recorder measurements without interleaved F9 requests. The QHD
//! generator and independent file decoders run outside the measured process.
use super::*;
use crate::live::endurance::private_working_set;

#[derive(Default)]
pub(super) struct Trace {
    before: live_video::Stats,
    ticks: u64,
    peak: usize,
    next: Duration,
    retry: Duration,
    steady_start: Option<Duration>,
    measured: bool,
}

impl Trace {
    fn begin(&mut self, elapsed: Duration, s: &Session<'_>) -> Result<(), Error> {
        self.before = s.stats;
        self.peak = private_working_set()?;
        self.next = elapsed + Duration::from_millis(250);
        self.ticks = crate::desktop::process_sample()?.0;
        Ok(())
    }

    fn report(&self, phase: &str, wall: Duration, s: &Session<'_>) -> Result<(), Error> {
        let cpu = (crate::desktop::process_sample()?.0 - self.ticks) as f64 / 10_000_000.;
        let seconds = wall.as_secs_f64();
        let cores = thread::available_parallelism()?.get();
        let share = 100. * cpu / seconds / cores as f64;
        let frames = s.stats.inputs - self.before.inputs;
        println!(
            "{phase} wall={seconds:.4}s process_cpu={cpu:.4}s share={share:.4}% logical_cpus={cores} private_working_set_peak={} inputs={frames} fps={:.2} skips={} repeats={} stale={} paced={}",
            self.peak.max(private_working_set()?),
            frames as f64 / seconds,
            s.stats.skips - self.before.skips,
            s.stats.repeats - self.before.repeats,
            s.stats.stale - self.before.stale,
            s.stats.paced - self.before.paced,
        );
        Ok(())
    }

    pub(super) fn sample(&mut self, elapsed: Duration, s: &Session<'_>) -> Result<(), Error> {
        if elapsed.as_secs() <= u64::from(s.history) {
            return Ok(());
        }
        let Some(start) = self.steady_start else {
            self.begin(elapsed, s)?;
            self.steady_start = Some(elapsed);
            return Ok(());
        };
        if elapsed >= self.next {
            self.peak = self.peak.max(private_working_set()?);
            self.next = elapsed + Duration::from_millis(250);
        }
        if !self.measured && elapsed - start >= Duration::from_secs(15) {
            self.report("Steady", elapsed - start, s)?;
            self.measured = true;
        }
        Ok(())
    }

    pub(super) fn ready(&mut self, elapsed: Duration, s: &Session<'_>) -> Result<bool, Error> {
        if !self.measured || elapsed < self.retry {
            return Ok(false);
        }
        // A previous save can temporarily evict old groups. Wait for the
        // requested duration to be playable before measuring another save.
        self.retry = elapsed + Duration::from_secs(1);
        if s.replay.coverage(Save::Video)?.ticks() < s.options.policy.history_ticks() {
            return Ok(false);
        }
        self.begin(elapsed, s)?;
        Ok(true)
    }

    pub(super) fn receipt(
        &mut self,
        elapsed: Duration,
        s: &Session<'_>,
        latency: Duration,
    ) -> Result<(), Error> {
        self.report("F8", latency, s)?;
        self.retry = elapsed + Duration::from_secs(1);
        Ok(())
    }
}

fn measure(seconds: u16, count: usize) -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let mut times = Timings::default();
    preset(
        Window::silent_qhd()?,
        Quality::Standard,
        ([1920, 1080], 10),
        count,
        &mut times,
        Workload::F8(seconds),
    )?;
    println!(
        "{seconds} s F8 acknowledgment {:?} receipt {:?}",
        times.accepted, times.published
    );
    Ok(())
}

#[test]
#[ignore = "three 15 s F8 saves at 1080p60, generated game only"]
fn short_history() -> Result<(), Error> {
    measure(15, 3)
}

#[test]
#[ignore = "two 120 s F8 saves at 1080p60, generated game only"]
fn long_history() -> Result<(), Error> {
    measure(120, 2)
}
