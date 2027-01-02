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

fn check_page(form: &Form, page: u16, system: bool) -> Result<(), Error> {
    let mut controls = TABS.to_vec();
    controls.extend([
        START,
        VIDEO,
        AUDIO,
        MINIMIZE_SETTINGS,
        CLOSE_SETTINGS,
        BROWSE,
        OPEN,
        GALLERY,
        APPLY,
    ]);
    let mut labels = Vec::new();
    let mut bounds = Vec::<(u16, RECT)>::new();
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
                let shown = owner == page && window::visible_in_mode(id, system);
                assert_eq!(
                    IsWindowVisible(child).as_bool(),
                    shown,
                    "page {page}, control {id}"
                );
                let interactive = matches!(
                    id,
                    HISTORY..=MIC
                        | MIX_DISCORD
                        | LIMIT..=RESCAN
                        | PRESET..=ADAPTIVE
                        | DISPLAY_GPU
                        | VERIFICATION
                        | SIGN_IN..=RESUME
                        | EXCLUDE | EXCLUSIONS
                        | EXPORT
                        | APP_GAME..=LEVEL_TWO | AUDIO_MODE
                );
                if shown && interactive {
                    controls.push(id);
                } else if shown {
                    labels.push(id);
                }
            }
        }
        let mut order = Vec::new();
        let mut item = GetNextDlgTabItem(form.hwnd, None, false)?;
        while !order.contains(&item) {
            order.push(item);
            item = GetNextDlgTabItem(form.hwnd, Some(item), false)?;
        }
        if page == ADVANCED {
            assert_eq!(
                GetNextDlgTabItem(form.hwnd, Some(form.control(DISPLAY_GPU)?), false)?,
                form.control(VERIFICATION)?
            );
        }
        for id in controls.into_iter().chain(labels.iter().copied()) {
            let child = form.control(id)?;
            assert!(IsWindowVisible(child).as_bool(), "hidden {id} on {page}");
            assert_eq!(
                order.contains(&child),
                !labels.contains(&id) && IsWindowEnabled(child).as_bool(),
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
            for (other, s) in &bounds {
                assert!(
                    r.left >= s.right
                        || r.right <= s.left
                        || r.top >= s.bottom
                        || r.bottom <= s.top,
                    "controls {other} and {id} overlap on {page}"
                );
            }
            bounds.push((id, r));
        }
    }
    Ok(())
}

#[test]
#[ignore = "native integrated header, private Settings profile and temporary tray icon"]
fn integrated_header_drags_only_on_background_and_restores_from_tray() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let hwnd = app.form.hwnd;
    let hit = |x: i32, y: i32| {
        let screen = LPARAM(((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize);
        // SAFETY: a synchronous hit test carries packed coordinates only.
        unsafe { SendMessageW(hwnd, WM_NCHITTEST, None, Some(screen)).0 as u32 }
    };
    for action in [CLOSE_SETTINGS, MINIMIZE_SETTINGS] {
        // SAFETY: query only the live fixture and its own child windows.
        unsafe {
            let mut outer = RECT::default();
            let mut client = RECT::default();
            let mut origin = POINT::default();
            GetWindowRect(hwnd, &mut outer)?;
            GetClientRect(hwnd, &mut client)?;
            assert!(ClientToScreen(hwnd, &mut origin).as_bool());
            assert_eq!((origin.x, origin.y), (outer.left, outer.top));
            assert_eq!(outer.bottom - outer.top, client.bottom);
            assert_eq!(outer.right - outer.left, client.right);
            assert!(!GetSystemMenu(hwnd, false).is_invalid());
            let dpi = (client.right * 96 + WIDTH / 2) / WIDTH;
            let at = |x, y| hit(origin.x + scale(x, dpi), origin.y + scale(y, dpi));
            assert_eq!(at(100, 35), HTCAPTION);
            assert_eq!(at(730, 7), HTCAPTION);
            assert_eq!(at(100, 90), HTCLIENT);
            for id in [VIDEO, AUDIO, START, MINIMIZE_SETTINGS, CLOSE_SETTINGS] {
                let mut r = RECT::default();
                GetWindowRect(app.form.control(id)?, &mut r)?;
                assert_eq!(
                    hit((r.left + r.right) / 2, (r.top + r.bottom) / 2),
                    HTCLIENT
                );
            }
        }
        click(&mut app, action)?;
        // SAFETY: both commands must leave this STA's form alive and hidden.
        assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
        assert!(matches!(app.form.next()?, Action::Hide));
        assert!(!app.quitting && app.worker.is_none());
        app.form.show();
        // SAFETY: the parent is still owned by the fixture.
        assert!(unsafe { IsWindowVisible(hwnd) }.as_bool());
    }
    drop(app);
    fs::remove_dir(root)?;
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
        app.form.page(MIXER, false)?;
        assert_eq!(GetFocus(), app.form.control(MIXER)?);
    }
    for page in TABS.into_iter().chain(TABS.into_iter().rev()) {
        app.form.page(page, false)?;
        check_page(&app.form, page, false)?;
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

pub(super) fn caption(form: &Form, id: u16) -> Result<String, Error> {
    let mut label = [0u16; 512];
    // SAFETY: read a live child on the test STA into a bounded stack buffer.
    let n = unsafe { GetWindowTextW(form.control(id)?, &mut label) };
    Ok(String::from_utf16_lossy(&label[..n as usize]))
}

#[test]
fn video_dropdown_marks_the_effective_value_and_preserves_preset_identity() {
    let selected = |id, quality| current_video_choice(id, quality, &video_choices(id, quality).1);
    for (preset, indices) in [
        (Quality::Standard, [0, 2, 1, 0]),
        (Quality::Economy, [1, 1, 0, 0]),
    ] {
        let fields = [PRESET, HEIGHT_CHOICE, FPS, BITRATE];
        assert_eq!(fields.map(|id| selected(id, preset)), indices.map(Some));
        let custom = video_choices(PRESET, preset).1[2];
        assert_eq!(selected(PRESET, custom), Some(2));
    }
    let manual = video_choices(BITRATE, Quality::Standard).1[21];
    assert_eq!(selected(BITRATE, manual), Some(21));
}

#[test]
fn video_menus_keep_auto_or_manual_bitrate_across_size_and_rate_changes() {
    let standard = Quality::default();
    assert_eq!(standard.resolution(), Resolution::P1080);
    assert_eq!(standard.fps(), 60);
    assert_eq!(standard.bitrate(), Bitrate::Auto);
    let (labels, sizes) = video_choices(HEIGHT_CHOICE, standard);
    assert_eq!(labels, ["Native", "720p", "1080p", "1440p", "4K"]);
    for (request, size) in sizes.iter().zip(Resolution::ALL) {
        assert_eq!(request.resolution(), size);
        assert_eq!(request.fps(), 60);
        assert_eq!(request.bitrate(), Bitrate::Auto);
        assert!(request.valid());
    }
    let (labels, rates) = video_choices(BITRATE, sizes[4]);
    assert_eq!(labels[0], "Auto");
    assert_eq!(labels[20], "20 Mb/s");
    assert_eq!(labels[21], "25 Mb/s");
    assert!(rates.iter().all(|q| q.valid()));
    let manual = rates[rates.len() - 1];
    assert_eq!(manual.bitrate(), Bitrate::Manual(60));
    let slow = video_choices(FPS, manual).1[0];
    assert_eq!(slow.fps(), 30);
    assert_eq!(slow.resolution(), Resolution::P2160);
    let native = video_choices(HEIGHT_CHOICE, slow).1[0];
    assert_eq!(native.bitrate(), Bitrate::Manual(60));
    assert_eq!(native.resolution(), Resolution::Native);
    assert_eq!(native.fps(), 30);
    let auto = video_choices(BITRATE, native).1[0];
    assert_eq!(auto.bitrate(), Bitrate::Auto);
    assert_eq!(auto.resolution(), Resolution::Native);
    assert_eq!(auto.fps(), 30);
    assert_eq!(
        video_choices(PRESET, native).1,
        [standard, Quality::Economy, native]
    );
}

#[test]
#[ignore = "isolated native Settings controls with simulated video targets"]
fn video_settings_show_the_ceiling_then_the_live_target() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    app.command(DISPLAY_GPU)?;
    assert!(!app.draft.display_gpu);
    app.command(ADVANCED)?;
    assert_eq!(caption(&app.form, DISPLAY_GPU)?, "Use display GPU    Off");
    app.form.enable(DISPLAY_GPU, false)?;
    app.command(DISPLAY_GPU)?;
    assert!(!app.draft.display_gpu);
    app.form.enable(DISPLAY_GPU, true)?;
    click(&mut app, DISPLAY_GPU)?;
    assert_eq!(caption(&app.form, DISPLAY_GPU)?, "Use display GPU    On");
    assert_eq!(caption(&app.form, HEIGHT_CHOICE)?, "Size    1080p");
    assert!(caption(&app.form, BITRATE)?.contains("Auto"));
    app.draft.quality = video_choices(HEIGHT_CHOICE, app.draft.quality).1[0];
    app.preferences()?;
    assert_eq!(caption(&app.form, HEIGHT_CHOICE)?, "Size    Native");
    let cap = caption(&app.form, PREVIEW)?;
    assert!(cap.contains("45 Mb/s"));
    app.status.fps = 60;
    app.status.mbps = 10;
    app.estimate()?;
    assert!(caption(&app.form, PREVIEW)?.contains("10 Mb/s"));
    assert_eq!(caption(&app.form, PREVIEW)?, caption(&app.form, ESTIMATE)?);
    app.sync()?;
    assert_eq!(caption(&app.form, PREVIEW)?, cap);
    app.command(APPLY)?;
    let restored = Settings::load(&app.file, root.clone())?;
    assert_eq!(restored.quality, app.draft.quality);
    assert!(restored.display_gpu);
    fs::remove_file(&app.file)?;
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native recording controls and a disposable profile, no devices"]
fn shared_mix_hint_follows_the_shortcuts_and_does_not_grant_inputs() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    app.draft.video_key = 7;
    app.draft.audio_key = 6;
    app.preferences()?;
    assert_eq!(
        caption(&app.form, SHARED_MIX)?,
        "F7 and F6 share the mix and replay length."
    );
    assert_eq!(caption(&app.form, AUDIO)?, "Save sound   F6");
    // SAFETY: query our own live native label on the fixture STA.
    let style = unsafe { GetWindowLongPtrW(app.form.control(SHARED_MIX)?, GWL_STYLE) };
    assert_eq!(style & WS_TABSTOP.0 as isize, 0);
    click(&mut app, GAME)?;
    assert_eq!(caption(&app.form, AUDIO)?, "Sound off");
    assert!(caption(&app.form, SHARED_MIX)?.contains("Video only"));
    assert_eq!(app.draft.recording_sources(), [false; 5]);
    assert!(!app.file.exists() && app.worker.is_none());
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native profile with scripted prompts and simulated app names, no audio"]
fn automatic_tracks_are_scoped_and_disclose_reserved_app_slots() -> Result<(), Error> {
    use crate::{identity::Application, settings::AppTrack};
    let (_sta, root, mut app) = fixture()?;
    let path = app.file.clone();
    app.command(MIXER)?;
    app.draft.enabled = [false, true, true];
    app.mic = Some(("test-mic".into(), "Fixture mic".into()));
    app.draft.audio.slots[0] = Some(AppTrack::selected(Application::fixture("Other.exe")?));
    app.form.text(LEVEL_ONE, "87")?;
    app.form.text(LEVEL_GAME, "60")?;
    app.set_automatic(|_, title, body| {
        assert_eq!(title, "Record apps automatically?");
        for warning in [
            "browser tabs",
            "calls",
            "three",
            "automatic game",
            "all playback devices",
            "executable names",
        ] {
            assert!(body.contains(warning));
        }
        false
    })?;
    assert!(app.draft.individual() && !path.exists());
    app.set_automatic(|_, _, _| true)?;
    check_page(&app.form, MIXER, true)?;
    for id in [
        APP_GAME,
        GAME,
        MIX_DISCORD,
        APP_DISCORD,
        MIX_PRESET,
        LEVEL_PRESET,
        APP_ONE,
        MIX_ONE,
        LEVEL_ONE,
    ] {
        assert!(!enabled(&app.form, id)?);
        app.command(id)?;
    }
    assert_eq!(app.draft.enabled, [false, true, true]);
    assert_eq!(app.form.number(LEVEL_GAME)?, 60);
    assert_eq!(
        caption(&app.form, AUDIO_MODE)?,
        "Audio mode   Automatic tracks"
    );
    assert!(caption(&app.form, SHARED_MIX)?.contains("F8 and F9"));
    assert!(caption(&app.form, SYSTEM_SCOPE)?.contains("3 separate"));
    assert!(caption(&app.form, SYSTEM_MIX)?.contains("until recording stops"));
    let status = Status {
        automatic_apps: vec!["Chrome.exe".into(), "Chat.exe".into(), "Audio.exe".into()],
        automatic_full: true,
        ..Status::default()
    };
    app.automatic_summary(&status)?;
    let names = live_names(&app.draft, &status);
    assert!(names.contains("3/3") && names.contains("skipped") && !names.contains(".exe"));
    let summary = caption(&app.form, SYSTEM_SCOPE)?;
    assert!(
        summary.contains("skipped")
            && summary.contains("Chrome.exe")
            && summary.contains("Audio.exe")
    );
    app.command(RECORDING)?;
    check_page(&app.form, RECORDING, true)?;
    app.command(DISCORD)?;
    assert_eq!(app.page, MIXER);
    app.permissions(CaptureMode::Manual, vec![])?;
    assert!(Settings::load(&path, root.clone())?.individual());
    let mut prompts = Vec::new();
    app.save_preferences(|_, title, _| {
        prompts.push(title.to_owned());
        false
    })?;
    assert_eq!(
        prompts,
        ["Remember this microphone?", "Remember automatic tracks?"]
    );
    assert!(app.draft.automatic && Settings::load(&path, root.clone())?.individual());
    app.save_preferences(|_, title, body| {
        assert!(body.contains("Windows sign-in"));
        title == "Remember automatic tracks?"
    })?;
    let saved = Settings::load(&path, root.clone())?;
    assert!(saved.automatic && !saved.enabled[1] && !saved.enabled[2]);
    assert!(saved.audio.slots[0].is_none() && saved.system.is_none());
    let text = fs::read_to_string(&path)?;
    assert!(!text.contains(".exe") && !text.contains("test-mic"));
    app.set_output(Some(("id".into(), "Headset".into())), |_, _, _| false)?;
    assert!(app.draft.automatic && app.saved.automatic);
    app.set_output(Some(("id".into(), "Headset".into())), |_, _, _| true)?;
    assert!(Settings::load(&path, root.clone())?.individual());
    assert!(caption(&app.form, SYSTEM_SCOPE)?.contains("share one track"));
    app.save_preferences(|_, title, _| title == "Remember all system audio?")?;
    assert!(Settings::load(&path, root.clone())?.system.is_some());
    app.set_automatic(|_, _, _| true)?;
    assert!(app.draft.automatic && app.draft.system.is_none());
    assert!(Settings::load(&path, root.clone())?.individual());
    app.set_output(None, |_, _, _| unreachable!())?;
    check_page(&app.form, MIXER, false)?;
    assert!(app.draft.individual());
    assert_eq!(app.draft.enabled, [false, true, true]);
    assert_eq!(app.form.number(LEVEL_ONE)?, 87);
    drop(app);
    fs::remove_file(path)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "disposable Settings window and blocked profile write, no user devices"]
fn automatic_track_revocation_disarms_even_when_disk_is_blocked() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    let path = app.file.clone();
    app.set_automatic(|_, _, _| true)?;
    app.save_preferences(|_, _, _| true)?;
    drop(app);
    let mut app = App::open_with_outputs(
        path.clone(),
        root.clone(),
        || unreachable!(),
        || unreachable!(),
    )?;
    assert!(app.draft.automatic && app.saved.automatic);
    let alias = root.join("blocked-write");
    fs::hard_link(&path, &alias)?;
    app.form.text(LEVEL_GAME, "")?;
    assert!(app.set_output(None, |_, _, _| unreachable!()).is_err());
    assert!(app.draft.individual() && app.saved.individual() && app.watch.is_none());
    assert!(enabled(&app.form, APPLY)?);
    fs::remove_file(alias)?;
    app.command(APPLY)?;
    assert!(!enabled(&app.form, APPLY)?);
    assert!(Settings::load(&path, root.clone())?.individual());
    drop(app);
    fs::remove_file(path)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native mixer, scripted confirmations and fixture audio endpoints only"]
fn system_mode_switching_preserves_app_scopes_and_mix_levels() -> Result<(), Error> {
    use crate::{identity::Application, settings::AppTrack};
    let (_sta, root, mut app) = fixture()?;
    let path = app.file.clone();
    let output = ("speaker-id".to_owned(), "Fixture speakers".to_owned());
    app.command(MIXER)?;
    app.form.text(LEVEL_GAME, "62")?;
    app.mic = Some(("mic-id".into(), "Fixture mic".into()));
    app.draft.enabled = [true; 3];
    app.draft.audio.slots[1] = Some(AppTrack::selected(Application::fixture("Chat.exe")?));
    app.form.text(LEVEL_TWO, "82")?;
    app.set_output(Some(output.clone()), |_, title, prompt| {
        assert_eq!(title, "Record all system audio?");
        assert!(prompt.contains("automatic") && prompt.contains("browser tabs"));
        assert!(prompt.contains("Fixture speakers") && !prompt.contains("speaker-id"));
        false
    })?;
    assert!(app.draft.system.is_none() && !path.exists());
    app.set_output(Some(output.clone()), |_, _, _| true)?;
    check_page(&app.form, MIXER, true)?;
    assert_eq!(
        caption(&app.form, AUDIO_MODE)?,
        "Audio mode   All system audio"
    );
    assert_eq!(caption(&app.form, APP_GAME)?, "Output   Fixture speakers");
    assert!(caption(&app.form, SYSTEM_MIX)?.contains("F8 and F9"));
    assert_eq!(enabled_names(&app.draft), "System audio  +  Microphone");
    for id in [
        APP_DISCORD,
        MIX_PRESET,
        LEVEL_PRESET,
        APP_TWO,
        MIX_TWO,
        LEVEL_TWO,
    ] {
        assert!(!enabled(&app.form, id)?);
    }
    assert_eq!(app.form.number(LEVEL_GAME)?, 100);
    app.form.text(LEVEL_GAME, "152")?;
    app.command(MIX_GAME)?;
    assert!(!app.draft.audio.system.mix && app.draft.audio.game.mix);
    app.command(RECORDING)?;
    check_page(&app.form, RECORDING, true)?;
    assert_eq!(caption(&app.form, GAME)?, "System audio");
    assert!(caption(&app.form, SHARED_MIX)?.contains("F8 and F9"));
    app.permissions(CaptureMode::Manual, vec![])?;
    assert!(Settings::load(&path, root.clone())?.system.is_none());
    let mut prompts = Vec::new();
    app.save_preferences(|_, title, _| {
        prompts.push(title.to_owned());
        title == "Remember this microphone?"
    })?;
    assert_eq!(
        prompts,
        ["Remember this microphone?", "Remember all system audio?"]
    );
    let saved = Settings::load(&path, root.clone())?;
    assert!(saved.system.is_none() && !saved.enabled[2] && saved.audio.slots[1].is_none());
    assert!(app.draft.system.is_some());
    app.save_preferences(|_, title, prompt| {
        assert_eq!(title, "Remember all system audio?");
        assert!(prompt.contains("Windows sign-in") && !prompt.contains("speaker-id"));
        true
    })?;
    let saved = Settings::load(&path, root.clone())?;
    assert_eq!(saved.system.as_ref(), Some(&output.0));
    // A launch-only Discord and app selection are hidden in this mode.
    assert!(!enabled(&app.form, APPLY)?);
    assert!(!saved.audio.system.mix && saved.audio.game.mix);
    assert_eq!(saved.audio.system.volume, 152);
    assert_eq!(saved.audio.game.volume, 62);
    app.command(DISCORD)?;
    assert_eq!(app.page, MIXER);
    app.set_output(None, |_, _, _| false)?;
    check_page(&app.form, MIXER, false)?;
    assert!(enabled(&app.form, APPLY)?);
    assert_eq!(app.form.number(LEVEL_GAME)?, 62);
    assert_eq!(app.form.number(LEVEL_TWO)?, 82);
    assert_eq!(
        app.draft.recording_sources(),
        [true, true, true, false, true]
    );
    assert!(Settings::load(&path, root.clone())?.system.is_none());
    drop(app);
    fs::remove_file(path)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "temporary profile, fixture outputs and blocked write, no personal inputs"]
fn system_output_requires_exact_match_and_revocation_survives_a_blocked_write() -> Result<(), Error>
{
    let (_sta, root, mut app) = fixture()?;
    let path = app.file.clone();
    let original = ("endpoint-a".to_owned(), "Headphones".to_owned());
    let other = ("endpoint-b".to_owned(), original.1.clone());
    app.set_output(Some(original.clone()), |_, _, _| true)?;
    app.save_preferences(|_, _, _| true)?;
    drop(app);
    let mut app = App::open_with_outputs(
        path.clone(),
        root.clone(),
        || Err(Error::NoAudio),
        || Ok(vec![other.clone()]),
    )?;
    assert!(app.watch.is_none() && app.worker.is_none() && app.output_name.is_none());
    assert!(caption(&app.form, NOTICE)?.contains("unavailable"));
    assert!(
        app.resolve_output(|| Ok(vec![original.clone(), original.clone()]))
            .is_err()
    );
    app.resolve_output(|| Ok(vec![other.clone(), original.clone()]))?;
    assert_eq!(app.output_name.as_ref(), Some(&original.1));
    app.save_preferences(|_, _, _| unreachable!())?;
    app.set_output(Some(other.clone()), |_, _, _| true)?;
    assert!(Settings::load(&path, root.clone())?.system.is_none());
    app.save_preferences(|_, _, _| true)?;
    let alias = root.join("blocked-write");
    fs::hard_link(&path, &alias)?;
    app.form.text(LEVEL_GAME, "")?;
    assert!(app.set_output(None, |_, _, _| false).is_err());
    assert!(app.draft.system.is_none() && app.saved.system.is_none() && app.watch.is_none());
    fs::remove_file(alias)?;
    app.command(APPLY)?;
    assert!(Settings::load(&path, root.clone())?.system.is_none());
    drop(app);
    fs::remove_file(path)?;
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
