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
                let shown = owner == page && window::visible_in_mode(id, system);
                assert_eq!(
                    IsWindowVisible(child).as_bool(),
                    shown,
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
                        | APP_GAME..=LEVEL_TWO | AUDIO_MODE
                );
                if shown && interactive {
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

fn caption(form: &Form, id: u16) -> Result<String, Error> {
    let mut label = [0u16; 512];
    // SAFETY: read a live child on the test STA into a bounded stack buffer.
    let n = unsafe { GetWindowTextW(form.control(id)?, &mut label) };
    Ok(String::from_utf16_lossy(&label[..n as usize]))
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
    app.command(ADVANCED)?;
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
    fs::remove_file(&app.file)?;
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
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
fn automatic_sound_menu_groups_apps_without_granting_a_microphone() -> Result<(), Error> {
    let mut draft = Settings::defaults(std::env::temp_dir());
    draft.automatic = true;
    draft.enabled = [false; 3];
    assert_eq!(sound_label(&draft), "Game + Apps");
    let mut edits = [0, 2].into_iter();
    let result = choose_sound(&draft, |labels, checks| {
        assert_eq!(labels, ["Game", "Apps"]);
        assert!(checks[1]);
        Ok(edits.next())
    })?
    .ok_or(Error::NoAudio)?;
    apply_sound(&mut draft, result);
    assert_eq!(draft.sound_sources(), [false, false, true, true, true]);
    assert_eq!(sound_label(&draft), "Apps");
    draft.enabled[1] = true;
    let mut edits = [1, 0, 3].into_iter();
    let result = choose_sound(&draft, |labels, _| {
        assert_eq!(labels, ["Game", "Microphone", "Apps"]);
        Ok(edits.next())
    })?
    .ok_or(Error::NoAudio)?;
    apply_sound(&mut draft, result);
    assert_eq!(sound_label(&draft), "All sources");
    assert_eq!(draft.automatic_chosen, [true; 3]);
    assert_eq!(draft.chosen, [true, false, false, false, false]);
    assert_eq!(draft.system_chosen, [true, false]);
    assert_eq!(draft.enabled, [false, true, false]);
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
    assert_eq!(caption(&app.form, TRACK)?, "F9 audio sources   Game + Apps");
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
    fs::remove_file(alias)?;
    app.command(APPLY)?;
    assert!(Settings::load(&path, root.clone())?.individual());
    drop(app);
    fs::remove_file(path)?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "native mixer, scripted confirmations and fixture audio endpoints only"]
fn system_mode_switching_preserves_app_scopes_and_independent_sound_choices() -> Result<(), Error> {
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
    app.draft.chosen = [false, false, true, false, true];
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
    assert!(caption(&app.form, SYSTEM_MIX)?.contains("F9 audio sources"));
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
    assert_eq!(
        caption(&app.form, TRACK)?,
        "F9 audio sources   System audio"
    );
    let mut clicks = [1, 2].into_iter();
    let selected = choose_sound(&app.draft, |names, checked| {
        assert_eq!(names, ["System audio", "Microphone"]);
        assert!(checked[0]);
        Ok(clicks.next())
    })?
    .ok_or(Error::NoAudio)?;
    apply_sound(&mut app.draft, selected);
    assert_eq!(app.draft.system_chosen, [true, true]);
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
    assert_eq!(saved.system_chosen, [true; 2]);
    assert_eq!(saved.audio.system.volume, 152);
    assert_eq!(saved.audio.game.volume, 62);
    app.command(DISCORD)?;
    assert_eq!(app.page, MIXER);
    app.set_output(None, |_, _, _| false)?;
    check_page(&app.form, MIXER, false)?;
    assert_eq!(app.form.number(LEVEL_GAME)?, 62);
    assert_eq!(app.form.number(LEVEL_TWO)?, 82);
    assert_eq!(app.draft.sound_sources(), [false, false, true, false, true]);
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
