//! Exercise the Settings timer, tray and actual threaded recorder over two
//! hours. The worker can only see its own silent test pattern. No hotkeys,
//! real profile, files to publish, microphone or other applications.
use super::*;
use crate::live::endurance::{Awake, medians, process_memory};

#[test]
#[ignore = "two hours of desktop replay with temporary keep-awake and a test tray icon"]
fn two_hour_desktop_trace() -> Result<(), Error> {
    if std::env::var("KERWHAM_DESKTOP_TRACE").as_deref() != Ok("keep-awake") {
        println!("Skipped desktop trace. Set KERWHAM_DESKTOP_TRACE=keep-awake to opt in.");
        return Ok(());
    }
    let _awake = Awake::request()?;
    desktop_trace(7200, 120, 300)
}

#[test]
#[ignore = "45 seconds of desktop replay with a test tray and silent generated motion"]
fn desktop_trace_smoke() -> Result<(), Error> {
    desktop_trace(45, 15, 10)
}

fn desktop_trace(samples: usize, history: u16, window: usize) -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    // SAFETY: only hide this fixture's form. Its tray and STA stay alive
    // throughout recording. Do not route user commands to the test worker.
    unsafe {
        let _ = ShowWindow(app.form.hwnd, SW_HIDE);
    }
    assert!(app.tray.available());
    assert_eq!(app.draft.enabled, [true, false, false]);
    app.draft.history = history;
    app.worker = Some(Recorder::synthetic(app.draft.clone())?);
    app.form.timer(true)?;
    app.sync()?;
    pump_until(&mut app, |a| a.status.video && a.status.audio)?;
    assert_eq!(app.status.history, history);
    let mut rows = Vec::with_capacity(samples);
    let start = Instant::now();
    let mut previous = Duration::ZERO;
    let mut low = i64::MAX;
    let mut worst = Duration::ZERO;
    let warmup = usize::from(history) + 5;
    assert!(samples >= warmup + 2 * window);
    app.worker.as_ref().ok_or(Error::Device)?.sample(true);
    while rows.len() < samples {
        match app.form.next()? {
            Action::Tick => app.tick()?,
            Action::Restore => app.tray.restore()?,
            _ => return Err(Error::Cancelled),
        }
        let worker = app.worker.as_ref().ok_or(Error::Device)?;
        let Some(late) = start
            .elapsed()
            .checked_sub(Duration::from_secs(rows.len() as u64 + 1))
        else {
            continue;
        };
        worst = worst.max(late);
        let snapshot = app.status.metrics.ok_or(Error::Clock)?;
        worker.sample(true);
        assert!(snapshot.elapsed > previous);
        previous = snapshot.elapsed;
        assert!(snapshot.total <= crate::live::PAYLOAD && snapshot.records <= 65_536);
        assert_eq!(snapshot.pinned, 0);
        assert!(!app.status.frozen && app.status.published == 0);
        if rows.len() >= warmup {
            low = low.min(snapshot.retained);
        }
        let row = process_memory()?;
        rows.push(row);
        println!(
            "Desktop {} {} {} {} {} {} {} {} {} {}",
            rows.len(),
            row[0],
            row[1],
            row[2],
            snapshot.total,
            snapshot.records,
            snapshot.retained,
            snapshot.stats.inputs,
            snapshot.stats.skips,
            snapshot.stats.peak
        );
    }
    app.command(QUIT)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.quitting && !app.status.video && !app.status.audio);
    drop(app);
    fs::remove_dir(root)?;
    let first = medians(&rows[warmup..warmup + window]);
    let last = medians(&rows[samples - window..]);
    println!("Desktop medians {first:?} -> {last:?}, max lateness {worst:?}, low ticks {low}");
    assert!(worst < Duration::from_secs(1));
    assert!(low >= (i64::from(history) - 1) * kerwham::SECOND);
    // Use the same memory limits as manual replay. Only the full trace
    // allows native handle pools to settle for two minutes before comparison.
    assert!(last[0] <= first[0] + 10_000_000 && last[1] <= first[1] + 10_000_000);
    if samples == 7200 {
        assert!(last[2] <= first[2]);
    }
    Ok(())
}
