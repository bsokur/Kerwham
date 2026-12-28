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
