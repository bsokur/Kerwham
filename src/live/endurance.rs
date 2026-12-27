//! A real-time, opt-in trace. Only the generated child can be recorded.
//! No microphone, desktop Discord, keyboard grabs or media files.
use super::*;
use crate::fixture_window::Window;
use windows::Win32::System::{
    Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE,
        SetThreadExecutionState,
    },
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
    Threading::{GetCurrentProcess, GetProcessHandleCount},
};

pub(super) struct Awake(EXECUTION_STATE);
impl Awake {
    pub(super) fn request() -> Result<Self, Error> {
        // SAFETY: owner-thread request only, no persistent settings. The
        // previous state belongs to this thread and is restored on every exit.
        let old = unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED)
        };
        if old.0 == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        Ok(Self(old))
    }
}
impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: the guard is scoped to the same test thread as request.
        unsafe {
            SetThreadExecutionState(self.0 | ES_CONTINUOUS);
        }
    }
}

fn sample() -> Result<[usize; 4], Error> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let mut handles = 0;
    // SAFETY: process pseudo-handle stays borrowed. The EX structure includes
    // the base fields at offset zero. Both stack outputs live through the call.
    unsafe {
        let current = GetCurrentProcess();
        GetProcessMemoryInfo(current, (&raw mut counters).cast(), counters.cb)?;
        GetProcessHandleCount(current, &mut handles)?;
    }
    Ok([
        counters.PrivateUsage,
        counters.WorkingSetSize,
        handles as usize,
        live_video::LEASES.get() as usize,
    ])
}

fn medians(rows: &[[usize; 4]]) -> [usize; 4] {
    std::array::from_fn(|i| {
        let mut column: Vec<_> = rows.iter().map(|row| row[i]).collect();
        column.sort_unstable();
        let n = column.len();
        column[(n - 1) / 2].midpoint(column[n / 2])
    })
}

#[test]
#[ignore = "two hours of generated WGC motion, temporary keep-awake, no global keys"]
fn two_hour_trace() -> Result<(), Error> {
    if std::env::var_os("KERWHAM_TWO_HOURS").as_deref() != Some(std::ffi::OsStr::new("keep-awake"))
    {
        println!("Skipped long trace. Set KERWHAM_TWO_HOURS=keep-awake to opt in.");
        return Ok(());
    }
    let _awake = Awake::request()?;
    let _mta = crate::initialize()?;
    let child = Window::silent_motion()?;
    let source = child.source()?;
    thread::sleep(Duration::from_millis(750));
    let options = Options::parse(["--history", "15"].into_iter().map(Into::into))?;
    let mut session = Session::with_controls(
        &options,
        std::env::temp_dir(),
        Controls::notifications_only()?,
    )?;
    const N: usize = 7200;
    let mut rows = Vec::with_capacity(N);
    let mut started = None;
    let mut worst = Duration::ZERO;
    let mut low = i64::MAX;
    let mut peak = [0; 2];
    let result = session.record(&source, None, |s| {
        let elapsed = started.get_or_insert_with(Instant::now).elapsed();
        let due = Duration::from_secs(rows.len() as u64 + 1);
        if elapsed < due {
            return Ok(());
        }
        worst = worst.max(elapsed - due);
        let row = sample()?;
        let usage = s.replay.usage();
        peak[0] = peak[0].max(usage.bytes());
        peak[1] = peak[1].max(usage.records());
        let ticks = s.replay.coverage(Save::Video).map_or(0, |r| r.ticks());
        if rows.len() >= 120 {
            low = low.min(ticks);
        }
        rows.push(row);
        println!(
            "Trace {} {} {} {} {} {} {} {}",
            rows.len(),
            row[0],
            row[1],
            row[2],
            row[3],
            usage.bytes(),
            usage.records(),
            ticks
        );
        if rows.len() == N {
            return Err(Error::Cancelled);
        }
        Ok(())
    });
    session.close()?;
    result?;
    assert_eq!(rows.len(), N);
    let first = medians(&rows[120..420]);
    let last = medians(&rows[N - 300..]);
    println!(
        "Resource medians {first:?} -> {last:?}, max lateness {worst:?}, low ticks {low}, peak {peak:?}"
    );
    assert_eq!(session.replay.usage().bytes(), 0);
    assert_eq!(session.replay.usage().records(), 0);
    assert!(session.saved.is_empty());
    assert!(peak[0] <= PAYLOAD && peak[1] <= 65_536);
    assert!(worst < Duration::from_secs(1));
    assert!(low >= 14 * SECOND);
    assert!(last[0] <= first[0] + 10_000_000 && last[1] <= first[1] + 10_000_000);
    assert!(last[2] <= first[2] && last[3] <= first[3]);
    Ok(())
}

#[test]
#[ignore = "ten new synthetic WGC sessions with fresh process and window identities"]
fn reset_trace() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let options = Options::parse(["--history", "15"].into_iter().map(Into::into))?;
    for index in 1..=10 {
        {
            let child = Window::silent_motion()?;
            let source = child.source()?;
            let mut session = Session::with_controls(
                &options,
                std::env::temp_dir(),
                Controls::notifications_only()?,
            )?;
            let mut complete = false;
            let result = session.record(&source, None, |s| {
                if s.start.elapsed() > Duration::from_secs(15) {
                    return Err(Error::Clock);
                }
                if s.replay
                    .coverage(Save::Video)
                    .is_ok_and(|r| r.ticks() >= 2 * SECOND)
                {
                    complete = true;
                    return Err(Error::Cancelled);
                }
                Ok(())
            });
            session.close()?;
            result?;
            assert!(complete);
            assert_eq!(session.replay.usage().records(), 0);
            assert_eq!(session.replay.usage().bytes(), 0);
        }
        thread::sleep(Duration::from_millis(300));
        println!("After reset {index} {:?}", &sample()?[..3]);
    }
    Ok(())
}
