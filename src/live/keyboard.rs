//! Interactive test. No keyboard injection or general input monitoring.
use super::*;
use crate::fixture_window::Window;
use std::{env, fs};

#[test]
#[ignore = "interactive test only. Hold F8 once, wait and hold F9 once"]
fn physical_shortcuts() -> Result<(), Error> {
    if env::var_os("KERWHAM_PHYSICAL_KEYS").as_deref() != Some(std::ffi::OsStr::new("ready")) {
        println!("Skipped physical keys. Run only with a tester present.");
        return Ok(());
    }
    let _mta = crate::initialize()?;
    let _awake = super::endurance::Awake::request()?;
    let child = Window::silent_motion()?;
    let source = child.source()?;
    let options = Options::parse(["--history", "15"].into_iter().map(Into::into))?;
    let dir = env::temp_dir().join(format!("kerwham-keys-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut session = Session::new(&options, dir.clone())?;
    let mut ready = None;
    let mut finished = None;
    let mut timeout = false;
    let result = session.record(&source, None, |s| {
        if s.start.elapsed() > Duration::from_secs(210) {
            timeout = true;
            return Err(Error::Cancelled);
        }
        if ready.is_none() && s.replay.state() == State::Ready {
            println!("Keyboard test ready. Hold F8 once for 2 s, release, wait 10 s, then hold F9 once for 2 s.");
            ready = Some(Instant::now());
        }
        if s.saved.len() >= 2
            && finished.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(4)
        {
            return Err(Error::Cancelled);
        }
        Ok(())
    });
    session.close()?;
    for name in &session.saved {
        fs::remove_file(dir.join(name))?;
    }
    fs::remove_dir(&dir)?;
    result?;
    println!(
        "OS hotkey message to acknowledgement {:?}, busy {}, saves {}",
        session.acknowledged,
        session.busy,
        session.saved.len()
    );
    assert!(!timeout);
    assert_eq!(session.saved.len(), 2);
    assert_eq!(session.busy, 0);
    assert_eq!(session.acknowledged.len(), 2);
    assert!(session.saved[0].ends_with(".mp4"));
    assert!(session.saved[1].ends_with(".m4a"));
    assert!(
        session
            .acknowledged
            .iter()
            .all(|t| *t <= Duration::from_millis(100))
    );
    Ok(())
}
