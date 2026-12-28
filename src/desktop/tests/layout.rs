//! The native children provide the hit targets and the Windows tab order.
//! Exercise the real layout without opening the picker or starting a recorder.
use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;

const TABS: [u16; 6] = [RECORDING, MIXER, STORAGE, ADVANCED, GAMES, DIAGNOSTICS];

#[test]
fn page_shortcuts_cycle_in_display_order() {
    for (index, page) in TABS.into_iter().enumerate() {
        let next = TABS[(index + 1) % TABS.len()];
        assert_eq!(window::adjacent_page(page, false), next);
        assert_eq!(window::adjacent_page(next, true), page);
    }
}

fn check_page(form: &Form, page: u16) -> Result<(), Error> {
    let mut controls = TABS.to_vec();
    controls.extend([START, VIDEO, AUDIO, BROWSE, OPEN, GALLERY, APPLY]);
    let mut buttons = Vec::<(u16, RECT)>::new();
    let mut origin = POINT::default();
    let mut client = RECT::default();
    // SAFETY: inspect only the test's live parent and its children. All
    // rectangles are stack-owned and all handles stay on the owning STA.
    unsafe {
        GetClientRect(form.hwnd, &mut client)?;
        assert!(ClientToScreen(form.hwnd, &mut origin).as_bool());
        for &(owner, children) in PAGES {
            for &id in children {
                let child = form.control(id)?;
                assert_eq!(
                    IsWindowVisible(child).as_bool(),
                    owner == page,
                    "page {page}, control {id}"
                );
                let interactive = matches!(
                    id,
                    HISTORY..=TRACK
                        | MIX_DISCORD
                        | LIMIT..=RESCAN
                        | PRESET..=ADAPTIVE
                        | SIGN_IN..=RESUME
                        | EXCLUDE | EXCLUSIONS
                        | EXPORT
                        | APP_GAME..=LEVEL_TWO
                );
                if owner == page && interactive {
                    controls.push(id);
                }
            }
        }
        let mut order = Vec::new();
        let mut item = GetNextDlgTabItem(form.hwnd, None, false)?;
        while !order.contains(&item) {
            order.push(item);
            item = GetNextDlgTabItem(form.hwnd, Some(item), false)?;
        }
        for id in controls {
            let child = form.control(id)?;
            assert!(IsWindowVisible(child).as_bool(), "hidden {id} on {page}");
            assert_eq!(
                order.contains(&child),
                IsWindowEnabled(child).as_bool(),
                "tab stop {id} on {page}"
            );
            let mut r = RECT::default();
            GetWindowRect(child, &mut r)?;
            assert!(
                r.left < r.right
                    && r.top < r.bottom
                    && r.left >= origin.x
                    && r.top >= origin.y
                    && r.right <= origin.x + client.right
                    && r.bottom <= origin.y + client.bottom,
                "control {id} outside page {page}"
            );
            for (other, s) in &buttons {
                assert!(
                    r.left >= s.right
                        || r.right <= s.left
                        || r.top >= s.bottom
                        || r.bottom <= s.top,
                    "controls {other} and {id} overlap on {page}"
                );
            }
            buttons.push((id, r));
        }
    }
    Ok(())
}

#[test]
#[ignore = "native Settings pages and keyboard traversal in a disposable profile"]
fn all_pages_keep_their_controls_and_unsaved_values() -> Result<(), Error> {
    let (_sta, root, app) = fixture()?;
    let hwnd = app.form.hwnd;
    let edits = [
        (HISTORY, 59),
        (GRACE, 12),
        (LIMIT, 33),
        (LEVEL_GAME, 175),
        (LEVEL_MIC, 0),
    ];
    for (id, value) in edits {
        app.form.text(id, &value.to_string())?;
    }
    // Click in the padding above the native edit, then leave this page.
    // The new tab must get focus instead of a now-hidden text control.
    let history = app.form.control(HISTORY)?;
    let mut origin = POINT::default();
    // SAFETY: all coordinates and messages stay within the test window.
    unsafe {
        assert!(ClientToScreen(history, &mut origin).as_bool());
        assert!(ScreenToClient(hwnd, &mut origin).as_bool());
        let position = LPARAM((((origin.y - 2) << 16) | (origin.x + 3)) as isize);
        SendMessageW(hwnd, WM_LBUTTONDOWN, None, Some(position));
        assert_eq!(GetFocus(), history);
        app.form.page(MIXER)?;
        assert_eq!(GetFocus(), app.form.control(MIXER)?);
    }
    for page in TABS.into_iter().chain(TABS.into_iter().rev()) {
        app.form.page(page)?;
        check_page(&app.form, page)?;
    }
    for (id, value) in edits {
        assert_eq!(app.form.number(id)?, value);
    }
    assert!(!app.file.exists() && app.worker.is_none());
    drop(app);
    // SAFETY: IsWindow checks the retired handle without dereferencing it.
    assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
    fs::remove_dir(root)?;
    Ok(())
}

fn caption(form: &Form, id: u16) -> Result<String, Error> {
    let mut label = [0u16; 512];
    // SAFETY: read a live child on the test STA into a bounded stack buffer.
    let n = unsafe { GetWindowTextW(form.control(id)?, &mut label) };
    Ok(String::from_utf16_lossy(&label[..n as usize]))
}

#[test]
fn audio_source_menu_keeps_the_correct_ids_when_tracks_are_hidden() -> Result<(), Error> {
    use crate::{
        identity::Application,
        settings::{AppTrack, Permission},
    };
    let mut settings = Settings::defaults(std::env::temp_dir());
    let mut off = AppTrack::selected(Application::fixture("Hidden.exe")?);
    off.permission = Permission::Off;
    off.mix = true;
    let mut on = AppTrack::selected(Application::fixture("Chat.exe")?);
    on.volume = 0;
    settings.audio.slots = [Some(off), Some(on)];
    settings.enabled = [false, true, true];
    let sources = enabled_sources(&settings);
    assert_eq!(
        sources
            .clone()
            .map(|s| apps::name(&settings, s))
            .collect::<Vec<_>>(),
        ["Microphone", "Discord", "Chat.exe"]
    );
    assert_eq!(sources.clone().nth(2), Some(Source::App2));
    let mut edits = [0, 2, 3].into_iter();
    let selection = choose_sound(&settings, |labels, checks| {
        assert_eq!(labels, ["Microphone", "Discord", "Chat.exe"]);
        let row = edits.next();
        if row == Some(3) {
            assert_eq!(checks, [true, false, true]);
        }
        Ok(row)
    })?
    .ok_or(Error::NoAudio)?;
    assert_eq!(selection, [false, true, false, false, true]);
    settings.chosen = selection;
    let mut cancel = [2, 0].into_iter();
    assert_eq!(choose_sound(&settings, |_, _| Ok(cancel.next()))?, None);
    assert_eq!(settings.chosen, selection);
    settings.enabled = [false; 3];
    settings.audio.slots[1] = None;
    assert!(enabled_sources(&settings).next().is_none());
    assert_eq!(choose_sound(&settings, |_, _| Err(Error::NoAudio))?, None);
    Ok(())
}

#[test]
#[ignore = "native audio source control with a disposable profile and simulated tracks"]
fn audio_source_follows_the_key_and_never_switches_inputs_implicitly() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    assert_eq!(caption(&app.form, TRACK)?, "F9 audio sources   Game");
    app.command(APP_GAME)?;
    app.sync()?;
    assert!(!enabled(&app.form, TRACK)?);
    assert_eq!(
        caption(&app.form, TRACK)?,
        "F9 audio sources   No tracks enabled"
    );
    app.draft.enabled[2] = true;
    app.draft.audio_key = 6;
    app.preferences()?;
    assert!(enabled(&app.form, TRACK)?);
    assert_eq!(
        caption(&app.form, TRACK)?,
        "F6 audio sources   Choose a track"
    );
    assert_eq!(caption(&app.form, AUDIO)?, "Sound off");
    assert_eq!(app.draft.chosen, [true, false, false, false, false]);
    app.command(GAME)?;
    assert_eq!(caption(&app.form, TRACK)?, "F6 audio sources   Game");
    // Clear Game, select Discord, restore Game, then commit both.
    let mut edits = [0, 1, 0, 2].into_iter();
    app.draft.chosen = choose_sound(&app.draft, |labels, checks| {
        assert_eq!(labels, ["Game", "Discord"]);
        let popup = Popup::new(labels, Some(checks))?;
        // SAFETY: query the test's own live, unshared menu on its STA.
        unsafe {
            assert_eq!(GetMenuItemCount(Some(popup.0)), 5);
            for (row, &checked) in checks.iter().enumerate() {
                let state = GetMenuState(popup.0, row as u32, MF_BYPOSITION);
                assert_ne!(state, u32::MAX);
                assert_eq!(state & MF_CHECKED.0 != 0, checked);
            }
            let done = GetMenuState(popup.0, 3, MF_BYPOSITION);
            assert_ne!(done, u32::MAX);
            assert_eq!(done & MF_GRAYED.0 == 0, checks.contains(&true));
        }
        Ok(edits.next())
    })?
    .ok_or(Error::NoAudio)?;
    app.preferences()?;
    assert_eq!(
        caption(&app.form, TRACK)?,
        "F6 audio sources   Game + Discord"
    );
    assert_eq!(caption(&app.form, AUDIO)?, "Save sound   F6");
    assert!(!app.file.exists() && app.worker.is_none());
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native Settings, simulated microphone and temporary preferences"]
fn microphone_action_matches_permission_on_both_pages() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let check = |app: &App, action: &str| -> Result<(), Error> {
        let mic = caption(&app.form, MIC)?;
        assert_eq!(mic, caption(&app.form, APP_MIC)?);
        assert!(mic.starts_with(action), "{mic}");
        Ok(())
    };
    check(&app, "Microphone   Off")?;
    app.mic = Some(("test-id".into(), "Test   microphone with spaces".into()));
    app.draft.enabled[1] = true;
    app.preferences()?;
    check(&app, "Turn off mic   Test")?;
    app.save_preferences(|_, _, _| true)?;
    check(&app, "Forget mic   Test")?;
    app.mic = None;
    app.preferences()?;
    check(&app, "Forget mic   Unavailable")?;
    app.command(APP_MIC)?;
    check(&app, "Microphone   Off")?;
    assert!(app.saved.remembered.mic_id.is_none() && app.worker.is_none());
    fs::remove_file(&app.file)?;
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
}
