//! Only the locally generated child process can pass App's test-mode PID
//! and window guard. Do not use real games or saved preferences here.
use super::*;
use crate::approvals::{self, Exclusion};
use CaptureMode::{Approved, Detected, Manual};

#[test]
#[ignore = "native controls in an isolated profile, no media or private inputs"]
fn mode_consent_and_exclusion_writes_are_independent_of_audio() -> Result<(), Error> {
    let (_sta, root, mut app) = super::fixture()?;
    let file = app.file.clone();
    app.draft.enabled[2] = true;
    app.set_mode(Detected, |_, _, message| {
        assert!(
            message.contains("first launch")
                && message.contains("Discord")
                && message.contains("sign-in")
        );
        false
    })?;
    assert!(!file.exists() && app.watch.is_none() && app.draft.mode == Manual);
    app.set_mode(Approved, |_, _, _| true)?;
    assert!(app.watch.is_none());
    app.set_mode(Detected, |_, _, _| true)?;
    assert!(app.watch.is_some() && app.draft.games.is_empty());
    app.discover()?;
    assert!(app.settling.is_some());
    app.suspend()?;
    app.settled()?;
    assert!(app.settling.is_none() && app.worker.is_none() && app.watch.is_none());
    let rule = Exclusion::decode(r"X:\Games\First.exe")?;
    app.exclude(rule.clone())?;
    app.exclude(rule.clone())?;
    let saved = Settings::load(&file, root.clone())?;
    assert_eq!(saved.mode, Detected);
    assert_eq!(saved.exclusions.len(), 1);
    assert!(!saved.enabled[2] && !saved.remembered.discord && app.draft.enabled[2]);
    drop(app);
    let mut app = App::create(file.clone(), root.clone())?;
    assert!(app.watch.is_some() && app.draft.exclusions.contains(&rule));
    app.allow_again(0)?;
    assert!(Settings::load(&file, root.clone())?.exclusions.is_empty());
    let alias = root.join("alias");
    fs::hard_link(&file, &alias)?;
    assert!(app.exclude(rule.clone()).is_err());
    assert!(app.watch.is_none() && app.worker.is_none());
    assert!(app.rules_unsaved && app.draft.exclusions.contains(&rule));
    app.arm()?;
    assert!(app.watch.is_none());
    fs::remove_file(alias)?;
    app.save_preferences(|_, _, _| false)?;
    assert!(
        !app.rules_unsaved
            && Settings::load(&file, root.clone())?
                .exclusions
                .contains(&rule)
    );
    app.set_mode(Detected, |_, _, _| true)?;
    let alias2 = root.join("blocked");
    fs::hard_link(&file, &alias2)?;
    assert!(app.set_mode(Manual, |_, _, _| false).is_err());
    assert!(app.rules_unsaved && app.draft.mode == Manual);
    fs::remove_file(alias2)?;
    app.save_preferences(|_, _, _| false)?;
    assert!(app.watch.is_none());
    assert_eq!(Settings::load(&file, root.clone())?.mode, Manual);
    drop(app);
    fs::remove_file(file)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "generated game window on an unlocked desktop, temporary profile, no global keys"]
fn first_launch_rearms_on_exit_and_excluding_stops_capture() -> Result<(), Error> {
    let (_sta, root, mut app) = super::fixture()?;
    app.set_mode(Detected, |_, _, _| true)?;
    app.form.timer(true)?;
    // Consume the initial inspection first. Starting must require a real event.
    pump_until(&mut app, |a| a.settling.is_some())?;
    pump_until(&mut app, |a| a.settling.is_none())?;
    let first = fixture::GameWindow::launch(&root)?;
    app.fixture = Some(first.identity());
    assert!(app.draft.games.is_empty());
    pump_until(&mut app, |a| a.status.video)?;
    assert!(app.automatic_session && app.watch.is_none() && enabled(&app.form, EXCLUDE)?);
    assert_eq!(
        app.status.game.as_deref().ok_or(Error::Identity)?.label(),
        first.path().to_str().ok_or(Error::Identity)?
    );
    // Save through the normal desktop command, without registering global keys.
    let started = Instant::now();
    pump_until(&mut app, |a| {
        started.elapsed() >= Duration::from_secs(1) && a.status.video && a.status.audio
    })?;
    app.command(VIDEO)?;
    pump_until(&mut app, |a| a.status.published == 1 && a.status.video)?;
    fixture::decode_clip(&root)?;
    drop(first);
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.watch.is_some() && !app.status.video);
    let second = fixture::GameWindow::launch(&root)?;
    app.fixture = Some(second.identity());
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.status.video)?;
    let candidate = approvals::automatic(&app.draft)?.ok_or(Error::Identity)?;
    let exclusion = Exclusion::selected(second.path())?;
    app.exclude(exclusion)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(!app.status.video && !app.status.audio && app.watch.is_none());
    let saved = Settings::load(&app.file, root.clone())?;
    assert!(candidate.bind(&saved).is_err());
    assert!(approvals::automatic(&saved)?.is_none());
    app.command(RESUME)?;
    app.discover()?;
    app.settled()?;
    assert!(app.worker.is_none());
    drop(second);
    // A fresh executable at the same path is still excluded.
    let mut third = fixture::GameWindow::launch(&root)?;
    app.fixture = Some(third.identity());
    assert!(approvals::automatic(&saved)?.is_none());
    app.allow_again(0)?;
    assert!(approvals::automatic(&app.draft)?.is_some());
    app.discover()?;
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.status.video)?;
    app.command(START)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.watch.is_none() && !app.status.video);
    app.command(RESUME)?;
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.status.video)?;
    third.terminate()?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.watch.is_none() && !app.status.video && !app.status.frozen);
    drop(third);
    drop(app);
    fs::remove_file(root.join("settings.v1"))?;
    fs::remove_dir(root)?;
    Ok(())
}
mod fixture;
