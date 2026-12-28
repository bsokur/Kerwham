//! Opt-in tests run on a single interactive thread, with an isolated profile.
//! No actual game, keyboard input, microphone, Discord or user preferences.
mod editor;

use super::*;
use std::{
    fs,
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

fn fixture() -> Result<(Sta, PathBuf, App), Error> {
    // SAFETY: each test thread owns its STA until all form resources drop.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let sta = Sta;
    let root = std::env::temp_dir().join(format!("kerwham-settings-{}", std::process::id()));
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
#[ignore = "native application audio controls, disposable profile and simulated app confirmations"]
fn application_audio_can_be_saved_declined_turned_off_and_removed() -> Result<(), Error> {
    use crate::{
        identity::Application,
        settings::{AppTrack, Permission},
    };
    let (_sta, root, mut app) = fixture()?;
    let path = app.file.clone();
    click(&mut app, APPS)?;
    assert!(!enabled(&app.form, LEVEL_ONE)?);
    assert!(enabled(&app.form, LEVEL_PRESET)?);
    app.draft.apps.discord_volume = 35;
    click(&mut app, MIX_PRESET)?;
    assert!(!app.draft.enabled[2] && app.draft.mix_discord);
    let mut first = AppTrack::selected(Application::fixture("Chat.exe")?);
    first.volume = 55;
    let mut second = AppTrack::selected(Application::fixture("Other.exe")?);
    second.volume = 20;
    app.draft.apps.slots = [Some(first), Some(second)];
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
    assert!(app.draft.apps.active(Source::App2).is_some());
    app.permissions(false, Vec::new())?;
    let contents = fs::read_to_string(&path)?;
    assert!(contents.contains("Chat.exe") && !contents.contains("Other.exe"));
    drop(app);
    let mut reopened = App::create(path.clone(), root.clone())?;
    let selected = reopened
        .draft
        .apps
        .active(Source::App1)
        .ok_or(Error::NoAudio)?;
    assert_eq!(
        (selected.volume, selected.mix, selected.permission),
        (55, true, Permission::Remembered)
    );
    assert!(reopened.draft.apps.slots[1].is_none());
    assert_eq!(reopened.draft.apps.discord_volume, 35);
    assert!(reopened.draft.mix_discord && !reopened.draft.enabled[2]);
    reopened.save_preferences(|_, _, _| {
        prompts += 1;
        false
    })?;
    assert_eq!(prompts, 2);
    let alias = root.join("blocked-write");
    fs::hard_link(&path, &alias)?;
    assert!(reopened.disable_app(0, false).is_err());
    assert!(reopened.draft.apps.active(Source::App1).is_none());
    assert!(reopened.saved.apps.active(Source::App1).is_none() && reopened.watch.is_none());
    fs::remove_file(alias)?;
    reopened.command(APPLY)?;
    let saved = Settings::load(&path, root.clone())?;
    let off = saved.apps.slots[0].as_ref().ok_or(Error::NoAudio)?;
    assert_eq!(
        (off.volume, off.mix, off.permission),
        (55, true, Permission::Off)
    );
    reopened.disable_app(0, true)?;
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
    app.draft.mix_discord = true;
    let mut decisions = 0;
    app.save_preferences(|_, _, _| {
        decisions += 1;
        true
    })?;
    assert_eq!(decisions, 2);
    let game = crate::approvals::Game::decode(r"12|64|72|Game|X:\Games\Fixture.exe")?;
    app.permissions(false, vec![game.clone()])?;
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
    restored.permissions(true, vec![game])?;
    drop(restored);

    let mut missing = App::open_profile(file.clone(), root.clone(), || {
        Ok(vec![("another-id".into(), mic.1.clone())])
    })?;
    assert!(missing.worker.is_none() && missing.watch.is_none());
    assert!(missing.mic.is_none() && missing.draft.enabled[1]);
    assert!(!missing.draft.enabled[2] && missing.draft.mix_discord);
    missing.resolve_microphone(|| Ok(vec![mic.clone()]))?;
    assert_eq!(missing.mic, Some(mic));
    missing.command(MIC)?;
    missing.permissions(false, Vec::new())?;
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
#[ignore = "temporary native settings and tray, simulated Discord consent and a blocked write"]
fn failed_voice_persistence_cannot_restore_revoked_consent() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    app.draft.enabled[2] = true;
    app.save_preferences(|_, _, _| false)?;
    app.permissions(false, Vec::new())?;
    assert!(!Settings::load(&app.file, root.clone())?.enabled[2]);
    assert!(app.draft.enabled[2]);
    let alias = root.join("alias");
    fs::hard_link(&app.file, &alias)?;
    assert!(app.save_preferences(|_, _, _| true).is_err());
    assert!(!app.saved.remembered.discord && !app.draft.remembered.discord);
    fs::remove_file(&alias)?;
    app.save_preferences(|_, _, _| true)?;
    assert!(Settings::load(&app.file, root.clone())?.enabled[2]);
    fs::hard_link(&app.file, &alias)?;
    assert!(app.command(DISCORD).is_err());
    assert!(!app.draft.enabled[2] && !app.saved.remembered.discord);
    assert!(!app.draft.remembered.discord && app.watch.is_none());
    fs::remove_file(alias)?;
    app.permissions(false, Vec::new())?;
    assert!(!Settings::load(&app.file, root.clone())?.enabled[2]);
    fs::remove_file(&app.file)?;
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
}

fn click(app: &mut App, id: u16) -> Result<(), Error> {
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
    click(&mut app, RECORDING)?;
    assert!(!app.draft.mix_discord);
    click(&mut app, MIX_DISCORD)?;
    assert!(app.draft.mix_discord);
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
        match app.form.next()? {
            Action::Tick => app.tick()?,
            Action::Measure => app.diagnostics()?,
            Action::Inspect => app.discover()?,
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
    app.permissions(false, vec![game.clone()])?;
    app.arm()?;
    assert!(app.watch.is_none());
    app.permissions(true, vec![game])?;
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
    assert!(app.automatic_session && app.watch.is_none());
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
#[ignore = "interactive settings, tray and a silent generated WGC source, no global keys"]
fn buttons_save_and_clear_one_selected_session() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    app.worker = Some(Recorder::synthetic(app.draft.clone())?);
    app.form.timer(true)?;
    app.sync()?;
    pump_until(&mut app, |a| a.status.video && a.status.audio)?;
    assert!(!app.status.source.is_empty());
    assert!(enabled(&app.form, GAME)? && enabled(&app.form, APPLY)?);
    assert!(!enabled(&app.form, MIX_DISCORD)?);
    app.command(MIX_DISCORD)?;
    assert!(!app.draft.mix_discord);
    app.form.text(HISTORY, "15")?;
    click(&mut app, APPLY)?;
    pump_until(&mut app, |a| a.status.history == 15)?;
    assert!(app.status.video && !app.file.exists());
    click(&mut app, DIAGNOSTICS)?;
    assert!(app.view.active);
    pump_until(&mut app, |a| a.status.metrics.is_some())?;
    pump_until(&mut app, |a| a.view.has_media())?;
    click(&mut app, EXPORT)?;
    let report = fs::read_dir(&root)?.next().ok_or(Error::Writer)??.path();
    let text = fs::read_to_string(&report)?;
    assert!(text.contains("Encoder queue peak") && text.contains("Game − video"));
    assert!(
        !text.contains(&app.status.source)
            && !text.contains("ffplay")
            && !text.contains(&root.to_string_lossy().to_string())
    );
    fs::remove_file(report)?;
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
    click(&mut app, START)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    assert!(!enabled(&app.form, VIDEO)? && !enabled(&app.form, AUDIO)?);
    assert!(enabled(&app.form, GAME)? && enabled(&app.form, APPLY)?);
    assert!(enabled(&app.form, MIX_DISCORD)?);
    let mut buffer = [0_u16; 256];
    let notice = app.form.control(NOTICE)?;
    // SAFETY: read a test-only child into a bounded stack buffer.
    let len = unsafe { GetWindowTextW(notice, &mut buffer) };
    assert!(String::from_utf16_lossy(&buffer[..len as usize]).starts_with("History cleared."));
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
