//! Opt-in tests run on a single interactive thread, with an isolated profile.
//! No actual game, keyboard input, microphone, Discord or user preferences.
mod detected;
mod editor;
mod endurance;
mod layout;

use super::*;
use std::{
    fs,
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

pub(super) fn fixture() -> Result<(Sta, PathBuf, App), Error> {
    // SAFETY: each test thread owns its STA until all form resources drop.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let sta = Sta;
    // Windows can reuse the PID of a previous, interrupted fixture.
    let root = std::env::temp_dir().join(format!(
        "kerwham-settings-{}-{}",
        std::process::id(),
        crate::qpc()?
    ));
    fs::create_dir(&root)?;
    let app = App::create(root.join("settings.v1"), root.clone())?;
    app.form.show();
    Ok((sta, root, app))
}

fn enabled(form: &Form, id: u16) -> Result<bool, Error> {
    let c = form.control(id)?;
    // SAFETY: borrowed live control on this STA.
    Ok(unsafe { IsWindowEnabled(c) }.as_bool())
}

#[test]
#[ignore = "native Advanced dropdown with a disposable profile and local keyboard messages"]
fn clip_verification_selects_saves_and_reopens() -> Result<(), Error> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_DOWN, VK_RETURN, VK_UP};

    fn choose(app: &mut App, direction: VIRTUAL_KEY) -> Result<(), Error> {
        let owner = app.form.hwnd.0 as isize;
        std::thread::scope(|scope| {
            let input = scope.spawn(move || -> Result<(), Error> {
                let owner = HWND(owner as *mut _);
                let start = Instant::now();
                // SAFETY: the fixture owns the parent until this scope joins.
                // Post only scalar messages to its own visible child list.
                unsafe {
                    loop {
                        if let Ok(list) = GetDlgItem(Some(owner), i32::from(window::choices::ID))
                            && IsWindowVisible(list).as_bool()
                        {
                            for key in [direction, VK_RETURN] {
                                PostMessageW(
                                    Some(list),
                                    WM_KEYDOWN,
                                    WPARAM(key.0.into()),
                                    LPARAM(0),
                                )?;
                            }
                            return Ok(());
                        }
                        if start.elapsed() > Duration::from_secs(3) {
                            PostMessageW(Some(owner), window::REOPEN, WPARAM(0), LPARAM(0))?;
                            return Err(Error::Clock);
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            });
            click(app, VERIFICATION)?;
            input.join().map_err(|_| Error::Device)?
        })
    }

    let (_sta, root, mut app) = fixture()?;
    let file = app.file.clone();
    click(&mut app, ADVANCED)?;
    assert_eq!(
        layout::caption(&app.form, VERIFICATION)?,
        "Clip verification    Fast"
    );
    assert!(!enabled(&app.form, APPLY)?);
    choose(&mut app, VK_DOWN)?;
    assert_eq!(app.draft.verification, ClipVerification::Full);
    assert!(enabled(&app.form, APPLY)?);
    choose(&mut app, VK_UP)?;
    assert!(!enabled(&app.form, APPLY)?);
    choose(&mut app, VK_DOWN)?;
    click(&mut app, APPLY)?;
    assert_eq!(layout::caption(&app.form, APPLY)?, "Saved");
    drop(app);
    let mut app = App::create(file.clone(), root.clone())?;
    app.form.show();
    click(&mut app, ADVANCED)?;
    assert_eq!(
        layout::caption(&app.form, VERIFICATION)?,
        "Clip verification    Full"
    );
    assert!(!enabled(&app.form, APPLY)?);
    choose(&mut app, VK_UP)?;
    click(&mut app, APPLY)?;
    assert_eq!(
        Settings::load(&file, root.clone())?.verification,
        ClipVerification::Fast
    );
    drop(app);
    fs::remove_file(file)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native Settings controls and a disposable local profile"]
fn save_settings_tracks_edits_reverts_and_successful_writes() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let file = app.file.clone();
    assert!(!enabled(&app.form, APPLY)?);
    // Enter in a numeric field can dispatch APPLY without clicking the button.
    app.command(APPLY)?;
    assert_eq!(layout::caption(&app.form, APPLY)?, "Save settings");
    assert!(!file.exists());
    click(&mut app, ADVANCED)?;
    assert!(!enabled(&app.form, APPLY)?);
    click(&mut app, ADAPTIVE)?;
    assert!(enabled(&app.form, APPLY)?);
    click(&mut app, ADAPTIVE)?;
    assert!(!enabled(&app.form, APPLY)?);

    click(&mut app, RECORDING)?;
    app.form.text(HISTORY, "45")?;
    pump_until(&mut app, |a| a.draft.history == 45)?;
    assert!(enabled(&app.form, APPLY)?);
    click(&mut app, MIXER)?;
    app.form.text(LEVEL_GAME, "70")?;
    pump_until(&mut app, |a| a.draft.audio.game.volume == 70)?;
    app.form.text(HISTORY, "120")?;
    app.command(HISTORY)?;
    assert!(enabled(&app.form, APPLY)?);
    app.form.text(LEVEL_GAME, "100")?;
    app.command(LEVEL_GAME)?;
    assert!(!enabled(&app.form, APPLY)?);
    assert!(!file.exists());

    click(&mut app, MIX_GAME)?;
    click(&mut app, APPLY)?;
    assert!(!enabled(&app.form, APPLY)?);
    assert_eq!(layout::caption(&app.form, APPLY)?, "Saved");
    pump_until(&mut app, |a| {
        layout::caption(&a.form, APPLY).is_ok_and(|label| label == "Save settings")
    })?;
    assert!(!enabled(&app.form, APPLY)?);
    assert_eq!(Settings::load(&file, root.clone())?, app.draft);
    drop(app);
    let mut app = App::create(file.clone(), root.clone())?;
    assert!(!enabled(&app.form, APPLY)?);
    let alias = root.join("blocked");
    fs::hard_link(&file, &alias)?;
    app.command(APPLY)?;
    app.command(CHIME)?;
    assert!(app.command(APPLY).is_err());
    assert!(enabled(&app.form, APPLY)?);
    assert_eq!(layout::caption(&app.form, APPLY)?, "Save settings");
    fs::remove_file(alias)?;
    app.command(APPLY)?;
    assert!(!enabled(&app.form, APPLY)?);
    assert_eq!(layout::caption(&app.form, APPLY)?, "Saved");
    app.command(CHIME)?;
    assert_eq!(layout::caption(&app.form, APPLY)?, "Save settings");
    assert!(enabled(&app.form, APPLY)?);
    drop(app);
    fs::remove_file(file)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native mixer controls with a disposable profile, no input devices"]
fn audio_mixer_saves_exact_levels_without_granting_capture() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let path = app.file.clone();
    click(&mut app, MIXER)?;
    for id in [LEVEL_GAME, LEVEL_MIC, LEVEL_PRESET] {
        assert_eq!(app.form.number(id)?, 100);
    }
    for invalid in ["", "201", "999"] {
        app.form.text(LEVEL_MIC, invalid)?;
        assert!(app.command(APPLY).is_err());
        assert!(!path.exists());
    }
    app.form.text(LEVEL_MIC, "200")?;
    app.form.text(LEVEL_GAME, "0")?;
    app.form.text(LEVEL_PRESET, "137")?;
    click(&mut app, MIX_GAME)?;
    click(&mut app, MIX_MIC)?;
    click(&mut app, MIX_PRESET)?;
    assert_eq!(app.draft.enabled, [true, false, false]);
    click(&mut app, APP_GAME)?;
    assert_eq!(app.draft.enabled, [false; 3]);
    click(&mut app, RECORDING)?;
    click(&mut app, GAME)?;
    click(&mut app, APPLY)?;
    drop(app);

    let reopened = App::create(path.clone(), root.clone())?;
    assert_eq!(reopened.draft.enabled, [true, false, false]);
    let audio = &reopened.draft.audio;
    assert!(!audio.game.mix && !audio.microphone.mix && audio.discord.mix);
    assert_eq!(reopened.form.number(LEVEL_GAME)?, 0);
    assert_eq!(reopened.form.number(LEVEL_MIC)?, 200);
    assert_eq!(reopened.form.number(LEVEL_PRESET)?, 137);
    drop(reopened);
    fs::remove_file(path)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native application audio controls, disposable profile and simulated app confirmations"]
fn application_audio_can_be_saved_declined_turned_off_and_removed() -> Result<(), Error> {
    use crate::{
        identity::Application,
        settings::{AppTrack, Permission},
    };
    let (_sta, root, mut app) = fixture()?;
    let path = app.file.clone();
    click(&mut app, MIXER)?;
    assert!(!enabled(&app.form, LEVEL_ONE)?);
    assert!(enabled(&app.form, LEVEL_PRESET)?);
    app.form.text(LEVEL_PRESET, "35")?;
    click(&mut app, MIX_PRESET)?;
    assert!(!app.draft.enabled[2] && app.draft.audio.discord.mix);
    let first = AppTrack::selected(Application::fixture("Chat.exe")?);
    let second = AppTrack::selected(Application::fixture("Other.exe")?);
    app.draft.audio.slots = [Some(first), Some(second)];
    app.form.text(LEVEL_ONE, "155")?;
    app.form.text(LEVEL_TWO, "20")?;
    app.preferences()?;
    assert!(enabled(&app.form, LEVEL_ONE)? && enabled(&app.form, LEVEL_TWO)?);
    click(&mut app, MIX_ONE)?;
    let mut prompts = 0;
    app.save_preferences(|_, title, text| {
        assert_eq!(title, "Remember application audio?");
        assert!(text.contains("approved games") && text.contains("Windows sign-in"));
        prompts += 1;
        text.contains("Chat.exe")
    })?;
    assert_eq!(prompts, 2);
    assert!(app.draft.audio.active(Source::App2).is_some());
    app.permissions(CaptureMode::Manual, Vec::new())?;
    let contents = fs::read_to_string(&path)?;
    assert!(contents.contains("Chat.exe") && !contents.contains("Other.exe"));
    drop(app);
    let mut reopened = App::create(path.clone(), root.clone())?;
    let selected = reopened
        .draft
        .audio
        .active(Source::App1)
        .ok_or(Error::NoAudio)?;
    assert_eq!(
        (selected.volume, selected.mix, selected.permission),
        (155, true, Permission::Remembered)
    );
    assert_eq!(reopened.form.number(LEVEL_ONE)?, 155);
    assert!(reopened.draft.audio.slots[1].is_none());
    assert_eq!(reopened.draft.audio.discord.volume, 35);
    assert!(reopened.draft.audio.discord.mix && !reopened.draft.enabled[2]);
    reopened.save_preferences(|_, _, _| {
        prompts += 1;
        false
    })?;
    assert_eq!(prompts, 2);
    let alias = root.join("blocked-write");
    fs::hard_link(&path, &alias)?;
    assert!(reopened.disable_app(0, false).is_err());
    assert!(enabled(&reopened.form, APPLY)?);
    assert!(reopened.draft.audio.active(Source::App1).is_none());
    assert!(reopened.saved.audio.active(Source::App1).is_none() && reopened.watch.is_none());
    fs::remove_file(&alias)?;
    reopened.command(APPLY)?;
    assert!(!enabled(&reopened.form, APPLY)?);
    let saved = Settings::load(&path, root.clone())?;
    let off = saved.audio.slots[0].as_ref().ok_or(Error::NoAudio)?;
    assert_eq!(
        (off.volume, off.mix, off.permission),
        (155, true, Permission::Off)
    );
    fs::hard_link(&path, &alias)?;
    assert!(reopened.disable_app(0, true).is_err());
    assert!(!enabled(&reopened.form, LEVEL_ONE)?);
    assert!(reopened.form.number(LEVEL_ONE).is_err());
    fs::remove_file(alias)?;
    reopened.command(APPLY)?;
    assert!(!fs::read_to_string(&path)?.contains("Chat.exe"));
    drop(reopened);
    fs::remove_file(path)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "temporary native settings and tray, simulated microphone list and confirmations only"]
fn saved_voice_permissions_reopen_and_revoke_without_devices() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let file = app.file.clone();
    let mic = ("fixture-id".to_owned(), "Fixture headset".to_owned());
    app.mic = Some(mic.clone());
    app.draft.enabled = [true; 3];
    app.draft.audio.discord.mix = true;
    let mut decisions = 0;
    app.save_preferences(|_, _, _| {
        decisions += 1;
        true
    })?;
    assert_eq!(decisions, 2);
    let game = crate::approvals::Game::decode(r"12|64|72|Game|X:\Games\Fixture.exe")?;
    app.permissions(CaptureMode::Manual, vec![game.clone()])?;
    drop(app);

    let mut restored = App::open_profile(file.clone(), root.clone(), || {
        Ok(vec![("another-id".into(), mic.1.clone()), mic.clone()])
    })?;
    assert_eq!(restored.mic, Some(mic.clone()));
    assert_eq!(restored.draft.enabled, [true; 3]);
    assert!(restored.worker.is_none() && restored.watch.is_none());
    restored.save_preferences(|_, _, _| {
        decisions += 1;
        false
    })?;
    assert_eq!(decisions, 2);
    restored.command(DISCORD)?;
    // Writing the game list again must not bring Discord back.
    restored.permissions(CaptureMode::Approved, vec![game])?;
    drop(restored);

    let mut missing = App::open_profile(file.clone(), root.clone(), || {
        Ok(vec![("another-id".into(), mic.1.clone())])
    })?;
    assert!(missing.worker.is_none() && missing.waiting_for_audio());
    assert!(missing.mic.is_none() && missing.draft.enabled[1]);
    assert!(!missing.draft.enabled[2] && missing.draft.audio.discord.mix);
    missing.retry_saved_audio(|| Err(Error::NoAudio), || Ok(vec![mic.clone()]))?;
    assert!(matches!(missing.watch, Some(games::GameWatch::Windows(_))));
    missing.suspend()?;
    assert_eq!(missing.mic, Some(mic));
    missing.command(MIC)?;
    missing.permissions(CaptureMode::Manual, Vec::new())?;
    drop(missing);
    let mut lookups = 0;
    let last = App::open_profile(file.clone(), root.clone(), || {
        lookups += 1;
        Err(Error::NoAudio)
    })?;
    assert_eq!(lookups, 0);
    assert_eq!(last.draft.enabled, [true, false, false]);
    drop(last);
    fs::remove_file(file)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "temporary profile, native timer and simulated output and mic IDs, no recording"]
fn saved_audio_wait_rearms_detection_only_with_both_original_ids() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let file = app.file.clone();
    let original = ("output-A".to_owned(), "Headset".to_owned());
    let mic = ("mic-A".to_owned(), "Headset".to_owned());
    let other = ("output-B".to_owned(), original.1.clone());
    app.set_output(Some(original.clone()), |_, _, _| true)?;
    app.mic = Some(mic.clone());
    app.draft.enabled[1] = true;
    app.save_preferences(|_, _, _| true)?;
    app.permissions(CaptureMode::Detected, Vec::new())?;
    drop(app);
    for pause in [true, false] {
        let mut app = App::open_with_outputs(
            file.clone(),
            root.clone(),
            || Ok(vec![("mic-B".into(), mic.1.clone())]),
            || Ok(vec![other.clone()]),
        )?;
        assert!(app.waiting_for_audio() && app.worker.is_none());
        assert!(app.mic.is_none() && app.output_name.is_none());
        app.discover()?;
        assert!(app.settling.is_none());
        app.retry_saved_audio(|| Ok(vec![other.clone(), original.clone()]), || Ok(vec![]))?;
        assert!(app.waiting_for_audio() && app.mic.is_none());
        app.retry_saved_audio(|| Ok(vec![other.clone()]), || Ok(vec![mic.clone()]))?;
        assert!(app.waiting_for_audio() && app.output_name.is_none());
        if pause {
            app.command(RESUME)?;
        }
        app.retry_saved_audio(|| Ok(vec![original.clone()]), || Ok(vec![mic.clone()]))?;
        if pause {
            app.settled()?;
        }
        assert_eq!(
            matches!(app.watch, Some(games::GameWatch::Windows(_))),
            !pause
        );
        assert!(!app.waiting_for_audio() && app.worker.is_none());
        app.suspend()?;
    }
    fs::remove_file(file)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "temporary native settings and tray, simulated Discord consent and a blocked write"]
fn failed_voice_persistence_cannot_restore_revoked_consent() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    app.draft.enabled[2] = true;
    app.save_preferences(|_, _, _| false)?;
    assert!(enabled(&app.form, APPLY)?);
    assert_eq!(layout::caption(&app.form, APPLY)?, "Save settings");
    app.permissions(CaptureMode::Manual, Vec::new())?;
    assert!(!Settings::load(&app.file, root.clone())?.enabled[2]);
    assert!(app.draft.enabled[2]);
    let alias = root.join("alias");
    fs::hard_link(&app.file, &alias)?;
    assert!(app.save_preferences(|_, _, _| true).is_err());
    assert!(!app.saved.remembered.discord && !app.draft.remembered.discord);
    fs::remove_file(&alias)?;
    app.save_preferences(|_, _, _| true)?;
    assert!(Settings::load(&app.file, root.clone())?.enabled[2]);
    assert!(!enabled(&app.form, APPLY)?);
    fs::hard_link(&app.file, &alias)?;
    assert!(app.command(DISCORD).is_err());
    assert!(enabled(&app.form, APPLY)?);
    assert!(!app.draft.enabled[2] && !app.saved.remembered.discord);
    assert!(!app.draft.remembered.discord && app.watch.is_none());
    fs::remove_file(alias)?;
    app.permissions(CaptureMode::Manual, Vec::new())?;
    assert!(!Settings::load(&app.file, root.clone())?.enabled[2]);
    assert!(!enabled(&app.form, APPLY)?);
    fs::remove_file(&app.file)?;
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
}

pub(super) fn click(app: &mut App, id: u16) -> Result<(), Error> {
    assert!(enabled(&app.form, id)?);
    let c = app.form.control(id)?;
    // SAFETY: send a normal button click only to our private test control.
    unsafe {
        SendMessageW(c, BM_CLICK, None, None);
    }
    app.form.timer(true)?;
    for _ in 0..16 {
        if let Action::Command(command) = app.form.next()? {
            app.command(command)?;
            if command == id {
                return Ok(());
            }
        }
    }
    Err(Error::Clock)
}

#[test]
#[ignore = "opens native settings and a temporary tray icon on an interactive desktop"]
fn tray_roundtrip_and_local_settings() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let hwnd = app.form.hwnd;
    assert!(app.worker.is_none());
    assert!(!enabled(&app.form, AUDIO)? && !enabled(&app.form, VIDEO)?);
    app.form.text(HISTORY, "14")?;
    assert!(app.command(APPLY).is_err());
    assert!(!app.file.exists());
    app.form.text(HISTORY, "300")?;
    app.form.text(GRACE, "0")?;
    click(&mut app, STORAGE)?;
    pump_until(&mut app, |a| a.scan.is_none())?;
    app.form.text(LIMIT, "2")?;
    click(&mut app, CHIME)?;
    assert!(app.draft.chime);
    click(&mut app, ADVANCED)?;
    click(&mut app, ADAPTIVE)?;
    assert!(app.draft.adaptive);
    click(&mut app, DISPLAY_GPU)?;
    assert!(app.draft.display_gpu && !app.saved.display_gpu);
    click(&mut app, RECORDING)?;
    app.change(DISPLAY_GPU)?;
    assert!(app.draft.display_gpu);
    assert!(!app.draft.audio.discord.mix);
    click(&mut app, MIX_DISCORD)?;
    assert!(app.draft.audio.discord.mix);
    assert_eq!(app.draft.enabled, [true, false, false]);
    click(&mut app, GAME)?;
    assert_eq!(app.draft.enabled, [false; 3]);
    click(&mut app, APPLY)?;
    assert_eq!(Settings::load(&app.file, root.clone())?, app.draft);
    assert_eq!(app.draft.limit_bytes(), Some(2 * crate::storage::GIB));
    app.tray.restore()?;
    // SAFETY: synthesize our own close plus v4 keyboard select, solely for
    // this form. No Explorer restart or global input is required.
    unsafe {
        SendMessageW(hwnd, WM_CLOSE, None, None);
        assert!(!IsWindowVisible(hwnd).as_bool());
        SendMessageW(
            hwnd,
            tray::CALLBACK,
            None,
            Some(LPARAM(
                (1 << 16) | (Shell::NIN_SELECT | Shell::NINF_KEY) as isize,
            )),
        );
    }
    assert!(matches!(app.form.next()?, Action::Hide));
    assert!(matches!(app.form.next()?, Action::Show));
    app.form.show();
    // SAFETY: this form remains owned until the explicit drop below.
    assert!(unsafe { IsWindowVisible(hwnd) }.as_bool());
    assert!(app.worker.is_none());
    app.command(QUIT)?;
    assert!(app.quitting);
    drop(app);
    // SAFETY: IsWindow can check the retired handle without dereferencing it.
    assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
    fs::remove_file(root.join("settings.v1"))?;
    fs::remove_dir(root)?;
    Ok(())
}

fn pump_until(app: &mut App, condition: impl Fn(&App) -> bool) -> Result<(), Error> {
    let start = Instant::now();
    while !condition(app) {
        if start.elapsed() > Duration::from_secs(15) {
            return Err(Error::Clock);
        }
        match app.next_action()? {
            Action::Tick => app.tick()?,
            Action::Measure => app.diagnostics()?,
            Action::Inspect => app.discover()?,
            Action::Settled => app.settled()?,
            Action::Command(id) => app.command(id)?,
            _ => return Err(Error::Cancelled),
        }
    }
    Ok(())
}

#[test]
#[ignore = "automatic selection of a silent generated FFplay window in an isolated profile"]
fn automatic_capture_revalidates_revokes_and_stays_paused() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let child = crate::fixture_window::Window::silent_motion()?;
    let source = child.source()?;
    app.fixture = Some((source.pid(), source.window_id()));
    let game = crate::approvals::Game::selected(&source)?;
    app.permissions(CaptureMode::Manual, vec![game.clone()])?;
    app.arm()?;
    assert!(app.watch.is_none());
    app.permissions(CaptureMode::Approved, vec![game])?;
    app.arm()?;
    assert!(app.watch.is_some());
    assert!(app.detection().starts_with("Watching"));
    app.command(RESUME)?;
    assert!(app.watch.is_none() && app.detection().contains("paused"));
    app.command(RESUME)?;
    assert!(app.watch.is_some());
    // SAFETY: dispatch into our own form as a nested shell dialog would.
    unsafe {
        SendMessageW(app.form.hwnd, window::INSPECT, None, None);
        SendMessageW(app.form.hwnd, WM_POWERBROADCAST, Some(WPARAM(4)), None);
    }
    assert!(matches!(app.form.next()?, Action::Suspend));
    app.suspend()?;
    app.discover()?;
    assert!(app.worker.is_none());
    app.arm()?;
    app.form.timer(true)?;
    pump_until(&mut app, |a| a.status.video && a.status.audio)?;
    assert!(app.auto_target.is_some() && app.watch.is_none());
    app.revoke(0)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(app.watch.is_none() && app.status.game.is_none());
    assert!(Settings::load(&app.file, root.clone())?.games.is_empty());
    app.discover()?;
    assert!(app.worker.is_none());
    drop(app);
    drop(child);
    fs::remove_file(root.join("settings.v1"))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native Settings, a silent generated WGC source and a blocked profile write"]
fn live_replay_length_retries_only_its_own_change() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let mut expected = app.saved.clone();
    expected.save(&app.file)?;
    let alias = root.join("blocked");
    fs::hard_link(&app.file, &alias)?;
    app.command(CHIME)?;
    assert_ne!(app.draft.chime, expected.chime);
    app.worker = Some(Recorder::synthetic(app.draft.clone())?);
    app.form.timer(true)?;
    app.sync()?;
    pump_until(&mut app, |a| a.status.video)?;

    app.form.text(HISTORY, "60")?;
    pump_until(&mut app, |a| a.draft.history == 60)?;
    assert!(click(&mut app, APPLY).is_err());
    assert_eq!(layout::caption(&app.form, APPLY)?, "Save replay length");
    pump_until(&mut app, |a| a.status.history == 60)?;
    app.command(HISTORY)?;
    assert!(enabled(&app.form, APPLY)?);
    assert_eq!(app.saved, expected);
    fs::remove_file(alias)?;
    assert_eq!(Settings::load(&app.file, root.clone())?, expected);

    click(&mut app, APPLY)?;
    assert!(!enabled(&app.form, APPLY)?);
    assert_eq!(layout::caption(&app.form, APPLY)?, "Saved");
    pump_until(&mut app, |a| {
        layout::caption(&a.form, APPLY).is_ok_and(|label| label == "Save replay length")
    })?;
    assert!(!enabled(&app.form, APPLY)?);
    expected.history = 60;
    assert_eq!(Settings::load(&app.file, root.clone())?, expected);
    assert_eq!(app.saved, expected);
    click(&mut app, START)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(enabled(&app.form, APPLY)?);
    app.command(CHIME)?;
    assert!(!enabled(&app.form, APPLY)?);
    fs::remove_file(&app.file)?;
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "interactive settings, tray and a silent generated WGC source, no global keys"]
fn buttons_save_and_clear_one_selected_session() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    // Start with a session length different from the saved default.
    app.form.text(HISTORY, "45")?;
    app.command(HISTORY)?;
    app.worker = Some(Recorder::synthetic(app.draft.clone())?);
    app.form.timer(true)?;
    app.sync()?;
    assert_eq!(layout::caption(&app.form, APPLY)?, "Save replay length");
    assert!(!enabled(&app.form, VERIFICATION)?);
    assert!(!enabled(&app.form, APPLY)?);
    pump_until(&mut app, |a| a.status.video && a.status.audio)?;
    assert!(!app.status.source.is_empty());
    assert_eq!(app.status.history, 45);
    assert!(enabled(&app.form, GAME)? && !enabled(&app.form, APPLY)?);
    let notice = layout::caption(&app.form, NOTICE)?;
    app.command(APPLY)?;
    assert_eq!(layout::caption(&app.form, NOTICE)?, notice);
    assert!(!app.file.exists());
    assert!(!enabled(&app.form, MIX_DISCORD)?);
    assert!(enabled(&app.form, APP_GAME)? && !enabled(&app.form, APP_ONE)?);
    for id in [
        MIX_GAME,
        MIX_MIC,
        MIX_PRESET,
        LEVEL_GAME,
        LEVEL_MIC,
        LEVEL_PRESET,
    ] {
        assert!(!enabled(&app.form, id)?);
    }
    app.command(MIX_GAME)?;
    assert!(app.draft.audio.game.mix);
    app.command(MIX_DISCORD)?;
    assert!(!app.draft.audio.discord.mix);
    for (length, active) in [("14", false), ("300", true), ("301", false), ("45", false)] {
        app.form.text(HISTORY, length)?;
        app.command(HISTORY)?;
        assert_eq!(enabled(&app.form, APPLY)?, active);
    }
    app.form.text(HISTORY, "15")?;
    pump_until(&mut app, |a| a.draft.history == 15)?;
    click(&mut app, APPLY)?;
    assert!(!enabled(&app.form, APPLY)?);
    assert_eq!(Settings::load(&app.file, root.clone())?.history, 15);
    // Rechecking before the next recorder snapshot must not re-enable the button.
    app.command(HISTORY)?;
    assert!(!enabled(&app.form, APPLY)?);
    assert_eq!(layout::caption(&app.form, APPLY)?, "Saved");
    pump_until(&mut app, |a| a.status.history == 15)?;
    assert!(!enabled(&app.form, APPLY)?);
    app.form.text(HISTORY, "120")?;
    app.command(HISTORY)?;
    assert!(enabled(&app.form, APPLY)?);
    assert_eq!(layout::caption(&app.form, APPLY)?, "Save replay length");
    app.form.text(HISTORY, "15")?;
    app.command(HISTORY)?;
    assert!(!enabled(&app.form, APPLY)?);
    assert!(app.status.video);
    click(&mut app, DIAGNOSTICS)?;
    assert!(app.view.active);
    pump_until(&mut app, |a| a.status.metrics.is_some())?;
    pump_until(&mut app, |a| a.view.has_media())?;
    click(&mut app, EXPORT)?;
    let read_report = || -> Result<String, Error> {
        let report = fs::read_dir(&root)?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "txt"))
            .ok_or(Error::Writer)?;
        let text = fs::read_to_string(&report)?;
        fs::remove_file(report)?;
        Ok(text)
    };
    let text = read_report()?;
    assert!(text.contains("Encoder queue peak") && text.contains("Game − video"));
    assert!(
        !text.contains(&app.status.source)
            && !text.contains("ffplay")
            && !text.contains(&root.to_string_lossy().to_string())
    );
    click(&mut app, RECORDING)?;
    assert!(!app.view.active);
    for (id, ext) in [(VIDEO, ".mp4"), (AUDIO, ".m4a")] {
        click(&mut app, id)?;
        pump_until(&mut app, |a| {
            a.status.notice.contains(ext) && a.status.video && a.status.audio
        })?;
        assert!(app.status.notice.starts_with("Saved "));
        assert_eq!(app.status.published, if id == VIDEO { 1 } else { 2 });
    }
    // These saves completed while the page was hidden. On reopening, the
    // report must include the current recording's timings and no clip names.
    click(&mut app, DIAGNOSTICS)?;
    pump_until(&mut app, |a| {
        a.status.metrics.is_some_and(|m| m.last_save.is_some())
    })?;
    click(&mut app, EXPORT)?;
    let text = read_report()?;
    assert!(text.contains("Last save (ms)") && text.contains("Slowest save (ms)"));
    assert!(text.contains("sync=") && text.contains("verify="));
    assert!(!text.contains(".mp4") && !text.contains(".m4a"));
    click(&mut app, RECORDING)?;
    click(&mut app, START)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(!enabled(&app.form, VIDEO)? && !enabled(&app.form, AUDIO)?);
    assert_eq!(layout::caption(&app.form, APPLY)?, "Save settings");
    assert!(enabled(&app.form, GAME)? && !enabled(&app.form, APPLY)?);
    assert!(enabled(&app.form, VERIFICATION)?);
    assert!(enabled(&app.form, MIX_DISCORD)?);
    assert!(enabled(&app.form, MIX_GAME)? && enabled(&app.form, LEVEL_GAME)?);
    let mut buffer = [0_u16; 256];
    let notice = app.form.control(NOTICE)?;
    // SAFETY: read a test-only child into a bounded stack buffer.
    let len = unsafe { GetWindowTextW(notice, &mut buffer) };
    assert!(String::from_utf16_lossy(&buffer[..len as usize]).starts_with("History cleared."));
    assert_eq!(Settings::load(&app.file, root.clone())?, app.draft);
    fs::remove_file(&app.file)?;
    drop(app);
    let files = fs::read_dir(&root)?.collect::<Result<Vec<_>, _>>()?;
    assert_eq!(files.len(), 2);
    for f in files {
        assert!(f.file_name().to_string_lossy().starts_with("Kerwham-"));
        assert!(f.metadata()?.len() > 0);
        fs::remove_file(f.path())?;
    }
    fs::remove_dir(root)?;
    Ok(())
}
