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
    app.command(RESUME)?;
    assert!(layout::caption(&app.form, NOTICE)?.contains("paused"));
    app.command(RESUME)?;
    assert!(layout::caption(&app.form, NOTICE)?.contains("Watching"));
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
    assert!(enabled(&app.form, APPLY)?);
    app.arm()?;
    assert!(app.watch.is_none());
    fs::remove_file(alias)?;
    app.save_preferences(|_, _, _| false)?;
    assert!(!enabled(&app.form, APPLY)?);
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
    assert!(app.auto_target.is_some() && app.watch.is_none() && enabled(&app.form, EXCLUDE)?);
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

#[test]
#[ignore = "generated game window grows in place, no global keys or private audio"]
fn startup_window_can_grow_without_another_focus_change() -> Result<(), Error> {
    let (_sta, root, mut app) = super::fixture()?;
    let mut game = fixture::GameWindow::launch(&root)?;
    app.fixture = Some(game.identity());
    game.resize(320, 180)?;
    app.set_mode(Detected, |_, _, _| true)?;
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.settling.is_some())?;
    pump_until(&mut app, |a| a.settling.is_none())?;
    assert!(app.worker.is_none() && app.watch.is_some());
    assert_eq!(approvals::foreground(), game.identity().1);
    game.resize(960, 540)?;
    pump_until(&mut app, |a| a.status.video && a.status.audio)?;
    assert_eq!(app.status.size, [960, 540]);
    app.command(START)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    drop(game);
    drop(app);
    fs::remove_file(root.join("settings.v1"))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "generated game process and temporary settings, no capture or foreground required"]
fn only_a_clean_exit_releases_a_pending_game() -> Result<(), Error> {
    let (_sta, root, mut app) = super::fixture()?;
    app.permissions(Detected, Vec::new())?;
    enum End {
        Clean,
        Minimized,
        Abnormal,
        Pause(u16),
        Sleep,
    }
    for end in [
        End::Clean,
        End::Minimized,
        End::Abnormal,
        End::Pause(START),
        End::Pause(RESUME),
        End::Sleep,
    ] {
        let mut game = fixture::GameWindow::spawn(&root, false)?;
        let target = approvals::ReturnTarget::for_exit_test(game.identity())?;
        if matches!(end, End::Minimized) {
            game.minimize(true)?;
            app.wait_for_game(target, false)?;
            app.form.timer(true)?;
            pump_until(&mut app, |a| a.settling.is_some())?;
            pump_until(&mut app, |a| a.settling.is_none())?;
            app.form.timer(false)?;
        } else {
            game.hide()?;
            app.wait_for_exit(target)?;
            assert!(app.detection().contains("close"));
            app.discover()?;
        }
        assert!(enabled(&app.form, RESUME)?);
        assert!(app.waiting_for_game() && app.settling.is_none());
        match end {
            End::Clean => std::thread::sleep(Duration::from_secs(1)),
            End::Minimized => {}
            End::Abnormal => {
                game.terminate()?;
                // A queued Pause behind an exit hint cannot become Resume.
                let pause = app.form.control(RESUME)?;
                // SAFETY: send only fixture-owned, scalar notifications.
                unsafe {
                    SendMessageW(app.form.hwnd, window::INSPECT, None, None);
                    SendMessageW(pause, BM_CLICK, None, None);
                    PostMessageW(Some(app.form.hwnd), window::REOPEN, WPARAM(0), LPARAM(0))?;
                }
            }
            End::Pause(id) => app.command(id)?,
            End::Sleep => {
                // SAFETY: simulate suspend on this fixture's form only.
                unsafe {
                    SendMessageW(app.form.hwnd, WM_POWERBROADCAST, Some(WPARAM(4)), None);
                }
                assert!(matches!(app.next_action()?, Action::Suspend));
                app.suspend()?;
            }
        }
        drop(game);
        if matches!(end, End::Clean | End::Minimized | End::Abnormal) {
            // No further foreground change required. Bound the test with a
            // timer, which does not inspect games while there is no worker.
            app.form.timer(true)?;
            pump_until(&mut app, |a| !a.waiting_for_game())?;
            app.form.timer(false)?;
            if matches!(end, End::Abnormal) {
                // The last clean exit can leave a discovery hint queued.
                // REOPEN bounds this check even if the click was discarded.
                loop {
                    match app.next_action()? {
                        Action::Inspect => app.discover()?,
                        Action::Tick => app.tick()?,
                        Action::Show => break,
                        _ => return Err(Error::Identity),
                    }
                }
            }
        } else {
            app.discover()?;
        }
        assert!(app.worker.is_none() && app.auto_target.is_none());
        assert_eq!(
            app.watch.is_some(),
            matches!(end, End::Clean | End::Minimized)
        );
        app.disarm();
    }
    drop(app);
    fs::remove_file(root.join("settings.v1"))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "generated foreground games only, no global keys or private audio"]
fn slow_exit_and_minimized_exit_wake_detection_without_a_window_event() -> Result<(), Error> {
    let (_sta, root, mut app) = super::fixture()?;
    app.set_mode(Detected, |_, _, _| true)?;
    let mut first = fixture::GameWindow::launch(&root)?;
    app.fixture = Some(first.identity());
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.status.video)?;
    first.hide()?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.waiting_for_game() && app.watch.is_some());
    assert!(!app.status.video && !app.status.audio);

    // The first process is still shutting down. A second eligible game
    // gets focus before it exits and stays in front without another switch.
    let folder = root.join("second");
    fs::create_dir(&folder)?;
    app.form.show();
    let mut second = fixture::GameWindow::launch(&folder)?;
    app.fixture = Some(second.identity());
    app.form.timer(true)?;
    let start = Instant::now();
    pump_until(&mut app, |_| start.elapsed() > Duration::from_secs(1))?;
    assert!(app.waiting_for_game() && app.watch.is_some() && app.worker.is_none());
    drop(first);
    pump_until(&mut app, |a| a.status.video)?;
    assert_eq!(
        app.status.game.as_deref().ok_or(Error::Identity)?.label(),
        second.path().to_str().ok_or(Error::Identity)?
    );

    second.minimize(true)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.waiting_for_game());
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.settling.is_some())?;
    pump_until(&mut app, |a| a.settling.is_none())?;
    drop(second);
    pump_until(&mut app, |a| !a.waiting_for_game())?;
    assert!(app.watch.is_some() && app.worker.is_none());
    app.command(RESUME)?;
    drop(app);
    fs::remove_dir(folder)?;
    fs::remove_file(root.join("settings.v1"))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "foreground generated games on an unlocked desktop, no global keys or private audio"]
fn minimize_returns_only_to_the_same_game_and_pause_wins() -> Result<(), Error> {
    let (_sta, root, mut app) = super::fixture()?;
    let mut game = fixture::GameWindow::launch(&root)?;
    app.fixture = Some(game.identity());
    app.set_mode(Detected, |_, _, _| true)?;
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.status.video && a.status.audio)?;
    let approved = app.status.game.as_deref().ok_or(Error::Identity)?.clone();
    for mode in [Detected, Approved] {
        if mode == Approved {
            app.permissions(Approved, vec![approved.clone()])?;
            app.arm()?;
            app.form.timer(true)?;
            pump_until(&mut app, |a| a.status.video && a.status.audio)?;
        }
        game.minimize(true)?;
        pump_until(&mut app, |a| a.worker.is_none())?;
        assert!(app.waiting_for_game() && app.watch.is_some());
        assert!(!app.status.video && !app.status.audio && app.status.fps == 0);
        assert!(enabled(&app.form, RESUME)?);
        app.form.timer(true)?;
        if mode == Detected {
            // A different, independently eligible game must not take over.
            let folder = root.join("other");
            fs::create_dir(&folder)?;
            let other = fixture::GameWindow::launch(&folder)?;
            assert_eq!(
                approvals::automatic(&app.draft)?
                    .ok_or(Error::Identity)?
                    .fixture(),
                other.identity()
            );
            let start = Instant::now();
            pump_until(&mut app, |a| {
                start.elapsed() > Duration::from_secs(1) && a.settling.is_none()
            })?;
            assert!(app.waiting_for_game() && app.worker.is_none());
            drop(other);
            fs::remove_dir(folder)?;
        }
        game.minimize(false)?;
        pump_until(&mut app, |a| a.status.video && a.status.audio)?;
        assert!(app.watch.is_none() && app.auto_target.is_some());
        assert_eq!(app.status.game.as_deref(), Some(&approved));
        if mode == Detected {
            let start = Instant::now();
            pump_until(&mut app, |a| {
                start.elapsed() > Duration::from_secs(1) && a.status.video
            })?;
            app.command(VIDEO)?;
            pump_until(&mut app, |a| a.status.published == 1 && a.status.video)?;
            fixture::decode_clip(&root)?;
        }
        game.minimize(true)?;
        pump_until(&mut app, |a| a.worker.is_none())?;
        assert!(app.waiting_for_game());
        app.form.timer(true)?;
        game.minimize(false)?;
        pump_until(&mut app, |a| a.settling.is_some())?;
        // Both Pause and clear and Pause automatic detection revoke a
        // pending return, even with another hint or stale timer queued.
        app.command(if mode == Detected { START } else { RESUME })?;
        app.discover()?;
        app.settled()?;
        assert!(app.auto_target.is_none() && app.worker.is_none() && app.watch.is_none());
        eprintln!("{mode:?} restored a fresh replay and honored pause during focus settling.");
    }
    drop(game);
    drop(app);
    fs::remove_file(root.join("settings.v1"))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "generated foreground windows only, no keyboard, microphone or system audio"]
fn focus_change_during_start_waits_for_the_original_game() -> Result<(), Error> {
    let (_sta, root, mut app) = super::fixture()?;
    let mut game = fixture::GameWindow::launch(&root)?;
    app.fixture = Some(game.identity());
    app.set_mode(Detected, |_, _, _| true)?;
    let candidate = approvals::automatic(&app.draft)?.ok_or(Error::Identity)?;
    assert_eq!(candidate.fixture(), game.identity());

    // Change focus between the desktop's successful check and the worker's
    // independent check, without relying on thread scheduling or real games.
    let folder = root.join("second");
    fs::create_dir(&folder)?;
    let other = fixture::GameWindow::launch(&folder)?;
    assert_eq!(
        approvals::automatic(&app.draft)?
            .ok_or(Error::Identity)?
            .fixture(),
        other.identity()
    );
    app.start_or_stop(Some(candidate))?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.waiting_for_game() && app.watch.is_some());
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.settling.is_some())?;
    pump_until(&mut app, |a| a.settling.is_none())?;
    assert!(app.worker.is_none() && !app.status.video && !app.status.audio);
    game.minimize(true)?;
    drop(other);
    fs::remove_dir(folder)?;
    game.minimize(false)?;
    pump_until(&mut app, |a| a.status.video && a.status.audio)?;
    assert_eq!(
        app.status.game.as_deref().ok_or(Error::Identity)?.label(),
        game.path().to_str().ok_or(Error::Identity)?
    );
    app.command(START)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.watch.is_none() && !app.waiting_for_game());
    drop(game);
    drop(app);
    fs::remove_file(root.join("settings.v1"))?;
    fs::remove_dir(root)?;
    Ok(())
}

mod fixture;
