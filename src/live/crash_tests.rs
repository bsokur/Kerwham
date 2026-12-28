//! Real WGC and Application Error event checks. Only the opt-in child faults.
//! Shortcut messages go to the recorder's own test window.
use super::*;
use crate::fixture_window::Window;
use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

pub(super) fn launch(exe: &Path) -> Result<Window, Error> {
    let child = Command::new(exe)
        .arg("--owned-m2-fixture")
        .env_clear()
        .env(
            "SystemRoot",
            env::var_os("SystemRoot").ok_or(Error::Identity)?,
        )
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let title = format!("Kerwham M2 fault fixture {}", child.id());
    Window::from_child(child, &title)
}

fn trial(exe: &Path, action: u8, grace: u8) -> Result<(), Error> {
    let mut child = launch(exe)?;
    let source = child.source()?;
    let process = Process::open(source.pid())?;
    let flags = format!("--video-key F6 --audio-key F7 --grace {grace}");
    let opts = Options::parse(flags.split_whitespace().map(OsString::from))?;
    let dir = env::temp_dir().join(format!("kerwham-fault-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut session = Session::new(&opts, dir.clone())?;
    let mut sent = None;
    let mut deadline = None;
    let mut late = false;
    let mut replacement = None;
    let mut frozen_usage = None;
    let outcome = session.record(&source, None, |s| {
        if let State::Frozen { until } = s.replay.state() {
            let budget = s.replay.usage();
            let usage = (budget.bytes(), budget.records());
            assert_eq!(usage, *frozen_usage.get_or_insert(usage));
            if deadline.is_none() {
                println!(
                    "Crash to frozen {:?}.",
                    sent.map(|start: Instant| start.elapsed())
                );
                assert!(process.exited()?);
                assert!(process.crash_confirmed());
                deadline = Some(until);
                // A second instance of the same binary cannot take over.
                replacement = Some(launch(exe)?);
                s.controls.press(false)?;
            }
            assert_eq!(deadline, Some(until));
            let remaining = until.saturating_sub(s.start.elapsed());
            if !late && s.saved.len() == 1 && remaining <= Duration::from_millis(200) {
                println!("Late audio save, {remaining:?} remaining");
                s.controls.press(true)?;
                late = true;
            }
        } else if sent.is_none() && s.replay.state() == State::Ready {
            sent = Some(Instant::now());
            child.command(action)?;
        }
        Ok(())
    });
    let final_state = session.replay.state();
    session.close()?;
    let usage = session.replay.usage();
    outcome?;
    assert_eq!(final_state, State::Idle);
    assert!(sent.is_some());
    assert_eq!((usage.bytes(), usage.records()), (0, 0));
    let freeze = action == b'F' && grace > 0;
    assert_eq!(deadline.is_some(), freeze);
    if let Some(until) = deadline {
        assert!(session.start.elapsed() >= until);
        assert!(late);
        assert_eq!(session.saved.len(), 2);
        assert!(session.saved[0].ends_with(".mp4"));
        assert!(session.saved[1].ends_with(".m4a"));
    } else {
        assert!(session.saved.is_empty());
        // A window can close a few ticks before its process signals.
        let wait = Instant::now();
        while !process.exited()? && wait.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(process.exited()?);
        assert_eq!(process.crash_confirmed(), action == b'F');
    }
    assert_eq!(fs::read_dir(&dir)?.count(), session.saved.len());
    println!(
        "Exit {} grace {grace}s frozen {freeze}, saves {}, retained 0",
        char::from(action),
        session.saved.len()
    );
    for name in session.saved {
        fs::remove_file(dir.join(name))?;
    }
    fs::remove_dir(dir)?;
    drop(replacement);
    Ok(())
}

#[test]
#[ignore = "uses local Windows Error Reporting on a dedicated disposable child and registers F6/F7"]
fn actual_crash_recovery() -> Result<(), Error> {
    let Some(exe) = env::var_os("KERWHAM_M2_FAULT").map(PathBuf::from) else {
        println!("No disposable fault fixture supplied. Crash test skipped.");
        return Ok(());
    };
    if !exe.is_absolute() || !exe.is_file() {
        return Err(Error::Identity);
    }
    let _mta = crate::initialize()?;
    for (action, grace) in [(b'C', 30), (b'A', 30), (b'F', 0), (b'F', 30), (b'F', 60)] {
        trial(&exe, action, grace)?;
    }
    Ok(())
}
