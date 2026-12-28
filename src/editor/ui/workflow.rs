//! Run only with the pinned local tools and a Windows desktop. All input is
//! generated in the test or copied from the explicit demo fixture. The live
//! transport check opens a muted playback endpoint.
use super::*;
use std::{
    ffi::OsString,
    fs,
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Ok(rows) = fs::read_dir(&self.0) {
            for file in rows.flatten() {
                let _ = fs::remove_file(file.path());
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}
fn pump(app: &mut App, until: impl Fn(&App) -> bool) -> Result<()> {
    app.form.timer(true)?;
    let start = Instant::now();
    while !until(app) {
        if start.elapsed() > Duration::from_secs(40) {
            return Err(Error::Worker);
        }
        let id = app.next()?;
        app.action(id)?;
    }
    Ok(())
}
fn click(app: &mut App, id: u16) -> Result<()> {
    let button = app.form.child(id)?;
    // SAFETY: the test owns this native control and the receiving thread.
    unsafe {
        assert!(IsWindowEnabled(button).as_bool(), "button {id}");
        SendMessageW(button, BM_CLICK, None, None);
    }
    app.form.timer(true)?;
    for _ in 0..64 {
        let event = app.next()?;
        app.action(event)?;
        if event == Event::Command(id) {
            return Ok(());
        }
    }
    Err(Error::Worker)
}

fn session(app: &App) -> Result<&Session> {
    app.session.as_ref().ok_or(Error::Worker)
}

fn pointer(app: &mut App, start: Action, to: Option<Action>) -> Result<()> {
    let (w, h) = app.form.size()?;
    let view = &session(app)?.view;
    let point =
        |a| canvas::center(w, h, view, a).ok_or(Error::Invalid("Expected control is hidden."));
    let (x, y) = point(start)?;
    let cursor = view.cursor;
    // The handles sit outside the timestamp they control. Move by the
    // requested timeline distance, keeping the original grab offset.
    let dest = if start.handle()
        && let Some(Action::Seek(t)) = to
    {
        let from = match start {
            Action::Start(_) => view.edit.start,
            Action::End(_) => view.edit.end,
            Action::CutStart(_) => view.selection.ok_or(Error::Worker)?.0,
            Action::CutEnd(_) => view.selection.ok_or(Error::Worker)?.1,
            _ => return Err(Error::Worker),
        };
        x + point(Action::Seek(t))?.0 - point(Action::Seek(from))?.0
    } else {
        point(to.unwrap_or(start))?.0
    };
    let dragging = start.draggable();
    let send = |msg, x: i32| {
        // SAFETY: queued coordinates only on this test's own live window.
        unsafe {
            PostMessageW(
                Some(app.form.hwnd),
                msg,
                WPARAM(0),
                LPARAM(((y << 16) | x) as isize),
            )
        }
    };
    send(WM_LBUTTONDOWN, x)?;
    if dragging {
        send(WM_MOUSEMOVE, (x + dest) / 2)?;
        send(WM_LBUTTONUP, dest)?;
    }
    let edge = matches!(start, Action::Start(_) | Action::End(_));
    let mut previewed = false;
    for _ in 0..80 {
        let event = app.next()?;
        if let Event::Down(hit) = event {
            assert!(hit.is_some(), "No hit on {start:?}");
        }
        app.action(event)?;
        if edge && matches!(event, Event::Move(_)) {
            let s = session(app)?;
            let (action, t) = s
                .view
                .preview
                .ok_or(Error::Invalid("No live edge preview."))?;
            let plan = s.plan()?;
            assert_eq!(s.view.cursor, cursor);
            assert!(s.view.scrub.is_some());
            match action {
                Action::Start(_) => assert_eq!(t, plan.intervals[0].start_us),
                Action::End(_) => {
                    let interval = plan.intervals.last().ok_or(Error::Worker)?;
                    assert!((interval.start_us..interval.end_us).contains(&t));
                }
                _ => return Err(Error::Worker),
            }
            app.form.paint(&s.view)?;
            previewed = true;
        }
        if matches!(event, Event::Up(_)) || (!dragging && matches!(event, Event::Down(_))) {
            if edge {
                let view = &session(app)?.view;
                assert!(previewed);
                assert!(view.preview.is_none());
                assert_eq!(view.cursor, cursor);
            }
            return Ok(());
        }
    }
    Err(Error::Worker)
}

fn tap(app: &mut App, a: Action) -> Result<()> {
    pointer(app, a, None)
}

fn mark_removal(app: &mut App, start: i64, end: i64) -> Result<()> {
    tap(app, Action::SelectRange)?;
    assert!(session(app)?.view.selection.is_none());
    // Use source times here so zoom and pixel rounding cannot change the
    // expected exported samples. The playback test also uses pointer drags.
    for action in [
        Action::Seek(start),
        Action::In,
        Action::Seek(end),
        Action::Out,
    ] {
        app.action(Event::Activate(action))?;
    }
    assert_eq!(session(app)?.view.selection, Some((start, end)));
    Ok(())
}

fn multiple_removals(app: &mut App) -> Result<()> {
    let earlier = (1_250_000, 1_750_000);
    let later = (2_500_000, 3_250_000);
    let cuts = [earlier, later];
    mark_removal(app, earlier.0, earlier.1)?;
    assert_eq!(session(app)?.view.edit.cuts, [later]);
    assert_eq!(session(app)?.view.selected, 5_000_000);
    tap(app, Action::Remove)?;
    assert_eq!(session(app)?.view.edit.cuts, cuts);
    assert_eq!(session(app)?.view.selected, 4_500_000);
    tap(app, Action::Undo)?;
    assert_eq!(session(app)?.view.edit.cuts, [later]);
    tap(app, Action::Redo)?;
    assert_eq!(session(app)?.view.edit.cuts, cuts);

    // A draft may span existing gaps. Cancel preserves both, while confirming
    // forms one union. Restoring that union's previous state takes one undo.
    mark_removal(app, 1_500_000, 2_750_000)?;
    app.action(Event::Activate(Action::Cancel))?;
    assert_eq!(session(app)?.view.edit.cuts, cuts);
    mark_removal(app, 1_500_000, 2_750_000)?;
    tap(app, Action::Remove)?;
    assert_eq!(session(app)?.view.edit.cuts, [(earlier.0, later.1)]);
    assert_eq!(session(app)?.view.selected, 3_750_000);
    tap(app, Action::Undo)?;
    assert_eq!(session(app)?.view.edit.cuts, cuts);

    tap(app, Action::First)?;
    tap(app, Action::NextCut)?;
    assert_eq!(session(app)?.view.cursor, 1_500_000);
    tap(app, Action::NextCut)?;
    assert_eq!(session(app)?.view.cursor, 2_875_000);
    tap(app, Action::PrevCut)?;
    assert_eq!(session(app)?.view.cursor, 1_500_000);
    tap(app, Action::Seek(2_900_000))?;
    tap(app, Action::Restore)?;
    assert_eq!(session(app)?.view.edit.cuts, [earlier]);
    tap(app, Action::Undo)?;
    tap(app, Action::Reset)?;
    assert!(session(app)?.view.edit.cuts.is_empty());
    assert_eq!(session(app)?.view.selected, 6_000_000);
    tap(app, Action::Undo)?;
    assert_eq!(session(app)?.view.edit.cuts, cuts);

    tap(app, Action::Export)?;
    assert_eq!(session(app)?.view.part, 0);
    tap(app, Action::NextPart)?;
    assert_eq!(session(app)?.view.part, 1);
    tap(app, Action::PrevPart)?;
    assert_eq!(session(app)?.view.part, 0);
    tap(app, Action::Mode(Mode::Fast))?;
    let starts = |plan: Plan| {
        plan.intervals
            .iter()
            .map(|r| r.start_us)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        starts(session(app)?.plan()?),
        [1_000_000, 2_000_000, 4_000_000]
    );
    assert_eq!(session(app)?.view.selected, 2_750_000);
    tap(app, Action::Cancel)?;
    assert_eq!(
        starts(session(app)?.plan()?),
        [250_000, 1_750_000, 3_250_000]
    );
    assert_eq!(session(app)?.view.selected, 4_500_000);
    Ok(())
}

fn zoom_timeline(app: &mut App) -> Result<()> {
    let (w, h) = app.form.size()?;
    let anchor = Action::Seek(2_000_000);
    let view = &session(app)?.view;
    let cursor = view.cursor;
    let edit = view.edit.clone();
    let (x, y) = canvas::center(w, h, view, anchor).ok_or(Error::Worker)?;
    let mut screen = POINT { x, y };
    // SAFETY: translate our stack point for this test's own live window.
    // Wheel messages use screen positions, unlike the local drag coordinates.
    unsafe {
        assert!(ClientToScreen(app.form.hwnd, &mut screen).as_bool());
        for _ in 0..4 {
            PostMessageW(
                Some(app.form.hwnd),
                WM_MOUSEWHEEL,
                WPARAM(30 << 16),
                LPARAM(((screen.y << 16) | i32::from(screen.x as u16)) as isize),
            )?;
        }
    }
    pump(app, |a| {
        a.session
            .as_ref()
            .is_some_and(|s| s.view.viewport.level > 0)
    })?;
    let zoomed = &session(app)?.view;
    let (after, _) = canvas::center(w, h, zoomed, anchor).ok_or(Error::Worker)?;
    assert!(after.abs_diff(x) <= 3);
    tap(app, Action::Fit)?;
    assert_eq!(session(app)?.view.viewport.level, 0);
    tap(app, Action::ZoomIn)?;
    assert!(session(app)?.view.viewport.level > 0);
    let pan = session(app)?.view.viewport.start;
    pointer(app, Action::Pan(pan), Some(Action::Seek(4_500_000)))?;
    assert!(session(app)?.view.viewport.start > pan);
    tap(app, Action::ZoomOut)?;
    assert_eq!(session(app)?.view.viewport.level, 0);
    assert_eq!(session(app)?.view.cursor, cursor);
    assert_eq!(session(app)?.view.edit, edit);
    Ok(())
}

#[test]
#[ignore = "native header controls and system menu on a disposable window"]
fn gallery_and_editor_share_window_controls() -> Result<()> {
    let form = Form::new()?;
    // SAFETY: query only the temporary window and its own native children.
    // All notifications are scalar and handled on this thread.
    unsafe {
        let _ = ShowWindow(form.hwnd, SW_SHOWNOACTIVATE);
        let target = |p: POINT| {
            let location = (u32::from(p.x as u16) | (u32::from(p.y as u16) << 16)) as isize;
            SendMessageW(form.hwnd, WM_NCHITTEST, None, Some(LPARAM(location))).0 as u32
        };
        let mut rect = RECT::default();
        for editing in [false, true, false] {
            form.switch(editing)?;
            GetWindowRect(form.hwnd, &mut rect)?;
            let (w, h) = form.size()?;
            assert_eq!((rect.right - rect.left, rect.bottom - rect.top), (w, h));
            assert!(!GetSystemMenu(form.hwnd, false).is_invalid());
            assert_eq!(
                target(POINT {
                    x: rect.left + w / 3,
                    y: rect.top + h / 30
                }),
                HTCAPTION
            );
            let buttons: &[u16] = if editing {
                &[CLOSE_WINDOW, MINIMIZE_WINDOW]
            } else {
                &[CLOSE_WINDOW, MINIMIZE_WINDOW, FOLDER, REFRESH, SORT]
            };
            for &id in buttons {
                let child = form.child(id)?;
                assert!(IsWindowVisible(child).as_bool());
                let mut button = RECT::default();
                GetWindowRect(child, &mut button)?;
                assert!(button.right <= rect.right && button.top >= rect.top);
                assert_eq!(
                    target(POINT {
                        x: (button.left + button.right) / 2,
                        y: (button.top + button.bottom) / 2
                    }),
                    HTCLIENT
                );
            }
            SendMessageW(form.child(MINIMIZE_WINDOW)?, BM_CLICK, None, None);
            form.timer(true)?;
            let mut minimized = false;
            for _ in 0..24 {
                if form.next(None, None)? == Event::Command(MINIMIZE_WINDOW) {
                    form.minimize(editing);
                    minimized = true;
                    break;
                }
            }
            assert!(minimized && IsIconic(form.hwnd).as_bool());
            let _ = ShowWindow(form.hwnd, SW_RESTORE);
            assert!(!IsIconic(form.hwnd).as_bool());
        }
        SendMessageW(form.child(CLOSE_WINDOW)?, BM_CLICK, None, None);
        for _ in 0..24 {
            if form.next(None, None)? == Event::Command(CLOSE) {
                return Ok(());
            }
        }
    }
    Err(Error::Worker)
}

#[test]
#[ignore = "native Gallery controls with disposable local files"]
fn gallery_search_sort_and_refresh_keep_controls_on_the_right_files() -> Result<()> {
    fn visible(app: &App, id: u16) -> Result<bool> {
        // SAFETY: read only the style of our test window's live child.
        Ok(unsafe { GetWindowLongW(app.form.child(id)?, GWL_STYLE) } as u32 & WS_VISIBLE.0 != 0)
    }
    fn caption(app: &App, id: u16) -> Result<String> {
        let mut text = [0; 512];
        // SAFETY: User32 copies the child label into the bounded stack buffer.
        let n = unsafe { GetWindowTextW(app.form.child(id)?, &mut text) };
        Ok(String::from_utf16_lossy(&text[..n as usize]))
    }
    let folder = std::env::temp_dir().join(format!("Kerwham library {}", std::process::id()));
    fs::create_dir(&folder)?;
    let _scratch = Scratch(folder.clone());
    let mut app = create(folder.clone(), None)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert_eq!(caption(&app, EMPTY)?, "No clips yet");
    assert!(visible(&app, EMPTY)? && !visible(&app, CLEAR)?);
    for n in 1..=7 {
        fs::write(folder.join(format!("Match {n}.wav")), b"metadata only")?;
    }
    fs::write(folder.join("Talk & music.mp3"), b"metadata only")?;
    click(&mut app, REFRESH)?;
    pump(&mut app, |a| !a.worker.busy())?;
    app.order(2)?;
    click(&mut app, AUDIO)?;
    click(&mut app, NEXT)?;
    assert!(caption(&app, OPEN)?.contains("Match 6.wav"));
    assert!(caption(&app, DELETE + 2)?.contains("Talk & music.mp3"));
    assert!(!visible(&app, OPEN + 3)? && !visible(&app, DELETE + 3)?);
    // Refresh preserves the current page when still available.
    click(&mut app, REFRESH)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert_eq!(app.page, 1);
    app.form.text(SEARCH, "Mat")?;
    app.form.text(SEARCH, "  MUSIC ")?;
    pump(&mut app, |a| {
        caption(a, OPEN).is_ok_and(|s| s.contains("Talk & music.mp3"))
    })?;
    assert_eq!(app.page, 0);
    assert!(caption(&app, TITLE)?.contains("1 of 8 clips"));
    assert_eq!(caption(&app, DELETE)?, "Delete Talk & music.mp3");
    assert!(!visible(&app, PAGE)? && !visible(&app, OPEN + 1)?);
    assert!(!app.worker.busy());
    click(&mut app, VIDEO)?;
    assert!(visible(&app, CLEAR)? && visible(&app, EMPTY)?);
    assert_eq!(caption(&app, EMPTY)?, "No matching clips");
    assert!(!visible(&app, OPEN)? && !visible(&app, DELETE)?);
    click(&mut app, CLEAR)?;
    assert_eq!(app.form.query()?, "");
    assert!(visible(&app, OPEN)? && !visible(&app, EMPTY)?);
    app.order(3)?;
    assert_eq!(caption(&app, DELETE)?, "Delete Talk & music.mp3");
    fs::remove_file(folder.join("Talk & music.mp3"))?;
    click(&mut app, NEXT)?;
    for n in 1..=2 {
        fs::remove_file(folder.join(format!("Match {n}.wav")))?;
    }
    click(&mut app, REFRESH)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert_eq!(app.page, 0);
    assert_eq!(caption(&app, DELETE + 4)?, "Delete Match 3.wav");
    assert!(!visible(&app, NEXT)?);
    Ok(())
}

#[test]
#[ignore = "native editor, generated H.264 and pinned SDK"]
fn page_change_drag_mix_cancel_and_publish() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("Kerwham gallery UI {}", std::process::id()));
    fs::create_dir(&folder)?;
    let _scratch = Scratch(folder.clone());
    let source = folder.join("input.mp4");
    let mut args = Vec::from(
        [
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=24:d=6",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo:d=6",
            "-map",
            "0:v:0",
            "-c:v",
            "libx264",
            "-bf",
            "0",
            "-g",
            "24",
            "-sc_threshold",
            "0",
            "-c:a",
            "aac",
            "-disposition:a:0",
            "default",
        ]
        .map(OsString::from),
    );
    for (i, label) in [
        "Playback Mix",
        "Game",
        "Microphone",
        "Discord",
        "App 1 - Talk.exe",
        "App 2 - Call.exe",
    ]
    .into_iter()
    .enumerate()
    {
        args.extend(["-map", "1:a:0"].map(OsString::from));
        args.push(format!("-metadata:s:a:{i}").into());
        args.push(format!("handler_name={label}").into());
    }
    args.push(source.clone().into());
    Job::default().run(Tool::Ffmpeg, &args, 0)?;
    let bytes = fs::read(&source)?;
    for n in 0..5 {
        fs::copy(&source, folder.join(format!("copy-{n}.mp4")))?;
    }
    let mut app = create(folder.clone(), None)?;
    // SAFETY: the test displays just its own top-level window.
    unsafe {
        let _ = ShowWindow(app.form.hwnd, SW_SHOWNOACTIVATE);
    }
    pump(&mut app, |a| a.worker.imaging)?;
    // SAFETY: minimize and restore only this test window.
    unsafe {
        let _ = ShowWindow(app.form.hwnd, SW_SHOWMINNOACTIVE);
    }
    pump(&mut app, |a| a.minimized && !a.worker.busy())?;
    assert_eq!(PICTURES.with_borrow(|p| p.iter().flatten().count()), 0);
    // SAFETY: restore the same live parent window.
    unsafe {
        let _ = ShowWindow(app.form.hwnd, SW_RESTORE);
    }
    pump(&mut app, |a| !a.minimized && a.worker.imaging)?;
    app.order(2)?; // Name A–Z
    click(&mut app, NEXT)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert_eq!(app.page, 1);
    assert_eq!(app.rows[COUNT].path, source);
    assert_eq!(PICTURES.with_borrow(|p| p.iter().flatten().count()), 1);
    let ptr = PICTURES.with_borrow(|p| p[0].as_ref().map(Vec::as_ptr));
    app.form.text(SEARCH, "INPUT")?;
    app.browse(SEARCH)?;
    assert_eq!(app.page, 0);
    assert_eq!(
        PICTURES.with_borrow(|p| p[0].as_ref().map(Vec::as_ptr)),
        ptr
    );
    assert!(!app.worker.busy());
    click(&mut app, OPEN)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert_eq!(
        session(&app)?.view.tracks,
        [
            "Game",
            "Microphone",
            "Discord",
            "App 1 - Talk.exe",
            "App 2 - Call.exe"
        ]
    );
    pointer(&mut app, Action::Gain(3, 100), Some(Action::Gain(3, 25)))?;
    pointer(&mut app, Action::Gain(4, 100), Some(Action::Gain(4, 80)))?;
    assert_eq!(session(&app)?.plan()?.gains, [100, 100, 100, 25, 80]);
    assert!(fs::remove_file(&source).is_err());
    zoom_timeline(&mut app)?;
    pointer(&mut app, Action::Start(0), Some(Action::Seek(250_000)))?;
    assert!(session(&app)?.view.edit.start.abs_diff(250_000) < 5_000);
    tap(&mut app, Action::Undo)?;
    assert_eq!(session(&app)?.view.edit.start, 0);
    tap(&mut app, Action::Redo)?;
    assert!(session(&app)?.view.edit.start.abs_diff(250_000) < 5_000);
    tap(&mut app, Action::Seek(3_000_000))?;
    app.action(Event::Activate(Action::Start(250_000)))?;
    let kept = session(&app)?.view.selected;
    tap(&mut app, Action::SelectRange)?;
    assert!(session(&app)?.view.selection.is_none());
    pointer(
        &mut app,
        Action::Range(3_600_000),
        Some(Action::Range(2_100_000)),
    )?;
    let (a, b) = session(&app)?.view.selection.ok_or(Error::Worker)?;
    assert!(a.abs_diff(2_100_000) < 10_000 && b.abs_diff(3_600_000) < 10_000);
    pointer(&mut app, Action::CutStart(0), Some(Action::Seek(2_500_000)))?;
    pointer(&mut app, Action::CutEnd(0), Some(Action::Seek(3_250_000)))?;
    let (a, b) = session(&app)?.view.selection.ok_or(Error::Worker)?;
    assert!(a.abs_diff(2_500_000) < 10_000 && b.abs_diff(3_250_000) < 10_000);
    assert_eq!(session(&app)?.view.selected, kept);
    assert!(session(&app)?.view.edit.cuts.is_empty());
    // Reproduce exact frame boundaries independently of this monitor's pixels.
    for action in [Action::CutStart(2_500_000), Action::CutEnd(3_250_000)] {
        app.action(Event::Activate(action))?;
    }
    tap(&mut app, Action::Remove)?;
    let removed = [(2_500_000, 3_250_000)];
    assert_eq!(session(&app)?.view.edit.cuts, removed);
    assert_eq!(session(&app)?.view.selected, 5_000_000);
    tap(&mut app, Action::Undo)?;
    assert!(session(&app)?.view.edit.cuts.is_empty());
    assert_eq!(session(&app)?.view.selected, kept);
    tap(&mut app, Action::Redo)?;
    assert_eq!(session(&app)?.view.edit.cuts, removed);
    tap(&mut app, Action::Export)?;
    tap(&mut app, Action::Mode(Mode::Fast))?;
    assert_eq!(session(&app)?.plan()?.intervals[1].start_us, 4_000_000);
    tap(&mut app, Action::Cancel)?;
    assert_eq!(session(&app)?.plan()?.intervals[1].start_us, 3_250_000);
    tap(&mut app, Action::Export)?;
    tap(&mut app, Action::Mode(Mode::Precise))?;
    assert_eq!(session(&app)?.plan()?.intervals[1].start_us, 3_250_000);
    tap(&mut app, Action::Cancel)?;
    multiple_removals(&mut app)?;
    for i in 0..5 {
        tap(&mut app, Action::Mute(i))?;
    }
    assert_eq!(session(&app)?.plan()?.gains, [0; 5]);
    assert_eq!(session(&app)?.view.selected, 4_500_000);
    tap(&mut app, Action::Export)?;
    app.action(Event::Activate(Action::Format(Format::M4a)))?;
    assert!(session(&app)?.plan().is_err());
    app.action(Event::Activate(Action::Format(Format::Mp4)))?;
    tap(&mut app, Action::Cancel)?;
    // Wait until the real muxer opens its partial destination and cancel.
    tap(&mut app, Action::Export)?;
    tap(&mut app, Action::Confirm)?;
    assert!(session(&app)?.view.busy);
    app.action(Event::Activate(Action::Mute(4)))?;
    assert_eq!(session(&app)?.plan()?.gains, [0; 5]);
    let start = Instant::now();
    while !fs::read_dir(&folder)?.flatten().any(|e| {
        e.file_name().to_string_lossy().starts_with(".kerwham-")
            && e.path().join("render.mp4").is_file()
    }) {
        if start.elapsed() > Duration::from_secs(10) {
            return Err(Error::Worker);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    tap(&mut app, Action::Cancel)?;
    assert!(matches!(
        pump(&mut app, |a| !a.worker.busy()),
        Err(Error::Cancelled)
    ));
    assert_eq!(fs::read_dir(&folder)?.count(), 6);
    assert_eq!(fs::read(&source)?, bytes);
    tap(&mut app, Action::Export)?;
    tap(&mut app, Action::Confirm)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert!(session(&app)?.view.message.starts_with("Saved"));
    let files = gallery::scan(&folder, &Job::default())?;
    assert_eq!(files.len(), 7);
    let result = files
        .iter()
        .find(|r| name(&r.path).starts_with("Kerwham-edit-"))
        .ok_or(Error::Worker)?;
    let output = inspect::inspect(&result.path, &Job::default())?;
    assert!(output.audio.is_empty());
    assert_eq!(output.video.len(), 108);
    assert_eq!(output.duration_us, 4_500_000);
    drop(app);
    let mut direct = create(folder.clone(), Some(Entry::load(&source)?))?;
    pump(&mut direct, |a| !a.worker.busy())?;
    tap(&mut direct, Action::Export)?;
    tap(&mut direct, Action::Format(Format::Wav))?;
    tap(&mut direct, Action::Confirm)?;
    pump(&mut direct, |a| !a.worker.busy())?;
    assert_eq!(gallery::scan(&folder, &Job::default())?.len(), 8);
    assert_eq!(fs::read(&source)?, bytes);
    Ok(())
}

// Time the displayed playhead, excluding initial decoder and endpoint startup.
// A gap jump alone is insufficient: the old transport could land on the next
// start immediately and then freeze there until its decoder was ready.
fn check_joins(
    app: &mut App,
    name: &str,
    play: Instant,
    during_play: impl FnOnce(&mut App) -> Result<()>,
) -> Result<()> {
    let ranges = session(app)?.plan()?.intervals;
    assert_eq!(ranges.len(), 3);
    let start = ranges[0].start_us;
    let end = ranges[2].end_us;
    pump(app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.cursor > start)
    })?;
    let clock = Instant::now();
    let first = session(app)?.view.cursor;
    assert!(first < ranges[0].end_us);
    eprintln!(
        "{name} Play to first positive clock update: {:?}",
        play.elapsed()
    );
    during_play(app)?;

    let mut last = first;
    let mut last_wall = 0;
    let mut max_gap = [0; 2];
    let mut max_delay = [0; 2];
    let mut visited = [true, false, false];
    let mut updates = 0;
    while session(app)?.view.playing {
        let e = app.next()?;
        app.action(e)?;
        let wall = clock.elapsed().as_micros() as i64;
        assert!(wall < 15_000_000);
        let cursor = session(app)?.view.cursor;
        assert!(cursor >= last);
        if cursor == last {
            continue;
        }
        if cursor != end {
            let index = ranges
                .iter()
                .position(|r| (r.start_us..r.end_us).contains(&cursor));
            visited[index.ok_or(Error::Invalid("Playback entered an excluded section."))?] = true;
        }
        let gap = wall - last_wall;
        for (i, pair) in ranges.windows(2).enumerate() {
            let (out, back) = (pair[0].end_us, pair[1].start_us);
            // Include updates immediately before and after each boundary.
            if last <= back + 80_000 && cursor >= out - 80_000 {
                let skipped = if last < out && cursor >= back {
                    back - out
                } else {
                    0
                };
                max_gap[i] = max_gap[i].max(gap);
                max_delay[i] = max_delay[i].max(gap - (cursor - last - skipped));
            }
        }
        updates += 1;
        last = cursor;
        last_wall = wall;
    }
    assert_eq!(last, end);
    assert_eq!(visited, [true; 3]);
    let kept = session(app)?.view.selected - (first - start);
    eprintln!(
        "{name} first update to EOF: {last_wall} µs wall, {kept} µs kept, {updates} updates, max join gaps {max_gap:?} µs, excess over clock {max_delay:?} µs"
    );
    if session(app)?.view.video {
        let late = session(app)?.late_joins;
        eprintln!("{name} joins missing a full-quality picture on arrival: {late}");
        assert_eq!(late, 0);
    }
    assert!(updates > 10);
    assert!(max_gap.iter().all(|&gap| (1..=100_000).contains(&gap)));
    assert!(last_wall.abs_diff(kept) <= 100_000);
    Ok(())
}

#[test]
#[ignore = "Sunset Sprint via KERWHAM_EDITOR_SAMPLE, local WASAPI and pinned SDK. Silent output only"]
fn inline_playback_drags_and_live_mix_follow_the_same_clock() -> Result<()> {
    let input = PathBuf::from(std::env::var_os("KERWHAM_EDITOR_SAMPLE").ok_or(Error::Destination)?);
    let folder = std::env::temp_dir().join(format!("Kerwham side mixer {}", std::process::id()));
    fs::create_dir(&folder)?;
    let _scratch = Scratch(folder.clone());
    let sample = folder.join("Kerwham - Sunset Sprint.mp4");
    fs::copy(input, &sample)?;
    let original = fs::read(&sample)?;
    let opening = Instant::now();
    let mut app = create(folder.clone(), Some(Entry::load(&sample)?))?;
    // SAFETY: only display the generated clip in our own test window.
    unsafe {
        let _ = ShowWindow(app.form.hwnd, SW_SHOWNOACTIVATE);
    }
    pump(&mut app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.frame.is_some())
    })?;
    eprintln!(
        "Open through inspection to first inline frame: {:?}",
        opening.elapsed()
    );
    assert_eq!(session(&app)?.view.tracks.len(), 4);
    tap(&mut app, Action::Monitor)?;
    assert!(session(&app)?.view.monitor_muted);
    // A monitor mute never mutes the exported file.
    assert_eq!(session(&app)?.plan()?.gains, [100; 4]);
    pointer(&mut app, Action::End(0), Some(Action::Seek(5_000_000)))?;
    tap(&mut app, Action::Seek(2_500_000))?;
    tap(&mut app, Action::SelectRange)?;
    pointer(
        &mut app,
        Action::Range(2_000_000),
        Some(Action::Range(3_000_000)),
    )?;
    tap(&mut app, Action::Remove)?;
    tap(&mut app, Action::SelectRange)?;
    pointer(
        &mut app,
        Action::Range(4_000_000),
        Some(Action::Range(3_500_000)),
    )?;
    tap(&mut app, Action::Remove)?;
    tap(&mut app, Action::First)?;
    let play = Instant::now();
    tap(&mut app, Action::Play)?;
    check_joins(&mut app, "Mixed", play, |app| {
        pointer(app, Action::Gain(1, 100), Some(Action::Gain(1, 115)))?;
        tap(app, Action::Mute(2))?;
        tap(app, Action::Solo(1))?;
        tap(app, Action::Protect)?;
        assert!(!session(app)?.view.edit.protect);
        assert_eq!(session(app)?.plan()?.gains, [0, 115, 0, 0]);
        assert!(session(app)?.view.playing);
        tap(app, Action::Solo(1))?;
        assert_eq!(session(app)?.plan()?.gains, [100, 115, 0, 100]);
        Ok(())
    })?;
    pump(&mut app, |a| {
        a.session
            .as_ref()
            .is_some_and(|s| s.view.overview.is_some())
    })?;
    tap(&mut app, Action::Play)?;
    pump(&mut app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.cursor > 100_000)
    })?;
    tap(&mut app, Action::Play)?;
    assert!(!session(&app)?.view.playing);
    tap(&mut app, Action::Seek(3_750_000))?;
    tap(&mut app, Action::Restore)?;
    assert_eq!(session(&app)?.view.edit.cuts.len(), 1);
    tap(&mut app, Action::Restore)?;
    assert!(session(&app)?.view.edit.cuts.is_empty());
    // The combined path must also keep up when both decoders seek past
    // their current windows. Each gap spans three seconds (180 pictures).
    tap(&mut app, Action::Reset)?;
    for (start, end) in [(1_000_000, 4_000_000), (5_000_000, 8_000_000)] {
        mark_removal(&mut app, start, end)?;
        tap(&mut app, Action::Remove)?;
    }
    tap(&mut app, Action::First)?;
    let play = Instant::now();
    tap(&mut app, Action::Play)?;
    check_joins(&mut app, "Mixed long cuts", play, |_| Ok(()))?;
    tap(&mut app, Action::Reset)?;
    tap(&mut app, Action::Play)?;
    pointer(&mut app, Action::Seek(0), Some(Action::Seek(3_500_000)))?;
    assert!(session(&app)?.view.playing);
    assert!(session(&app)?.view.cursor.abs_diff(3_500_000) < 15_000);
    tap(&mut app, Action::Gallery)?;
    assert!(app.session.is_none());
    drop(app);
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    assert_eq!(fs::read(&sample)?, original);
    Ok(())
}

#[test]
#[ignore = "generated video-only and audio-only clips, pinned SDK and muted WASAPI"]
fn keyboard_plays_standalone_video_and_audio_to_the_out_point() -> Result<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    fn key(app: &mut App, key: VIRTUAL_KEY) -> Result<()> {
        // SAFETY: target only this test window. No physical keyboard input.
        unsafe {
            PostMessageW(
                Some(app.form.hwnd),
                WM_KEYDOWN,
                WPARAM(usize::from(key.0)),
                LPARAM(1),
            )?;
        }
        for _ in 0..64 {
            let e = app.next()?;
            app.action(e)?;
            if matches!(e, Event::Activate(_) | Event::Nudge(_)) {
                return Ok(());
            }
        }
        Err(Error::Worker)
    }
    let folder = std::env::temp_dir().join(format!("Kerwham keyboard {}", std::process::id()));
    fs::create_dir(&folder)?;
    let _scratch = Scratch(folder.clone());
    for (name, pattern, codec) in [
        ("silent.mp4", "testsrc2=s=160x90:r=25:d=4", "libx264"),
        ("sound.wav", "anullsrc=r=44100:cl=mono:d=4", "pcm_s16le"),
    ] {
        let file = folder.join(name);
        let mut args = Vec::from(
            [
                "-v", "error", "-nostdin", "-n", "-f", "lavfi", "-i", pattern, "-c", codec, "-bf",
                "0",
            ]
            .map(OsString::from),
        );
        args.push(file.clone().into());
        Job::default().run(Tool::Ffmpeg, &args, 0)?;
        let mut app = create(folder.clone(), Some(Entry::load(&file)?))?;
        pump(&mut app, |a| a.session.is_some())?;
        let video = session(&app)?.view.video;
        assert_eq!(video, name == "silent.mp4");
        if !video {
            tap(&mut app, Action::Monitor)?;
            assert!(session(&app)?.view.monitor_muted);
        }
        key(&mut app, VK_RIGHT)?;
        key(&mut app, VK_I)?;
        assert_eq!(
            session(&app)?.view.edit.start,
            if video { 40_000 } else { 10_000 }
        );
        app.action(Event::Activate(Action::Seek(500_000)))?;
        key(&mut app, VK_O)?;
        key(&mut app, VK_HOME)?;
        let end = session(&app)?.plan()?.intervals[0].end_us;
        assert_eq!(end, if video { 480_000 } else { 500_000 });
        key(&mut app, VK_SPACE)?;
        assert!(session(&app)?.view.playing);
        pump(&mut app, |a| {
            a.session.as_ref().is_some_and(|s| !s.view.playing)
        })?;
        assert_eq!(session(&app)?.view.cursor, end);
        assert_eq!(session(&app)?.view.frame.is_some(), video);
        // Cross both the two-second PCM window and the 60-frame video seek
        // threshold, then skip a small gap within the next decode.
        tap(&mut app, Action::Reset)?;
        for (start, end) in [(400_000, 2_920_000), (3_320_000, 3_600_000)] {
            mark_removal(&mut app, start, end)?;
            tap(&mut app, Action::Remove)?;
        }
        key(&mut app, VK_HOME)?;
        let play = Instant::now();
        key(&mut app, VK_SPACE)?;
        check_joins(&mut app, name, play, |_| Ok(()))?;
        pump(&mut app, |a| {
            a.session
                .as_ref()
                .is_some_and(|s| s.view.overview.is_some())
        })?;
        drop(app);
        fs::remove_file(&file)?;
    }
    Ok(())
}

#[test]
#[ignore = "native playhead, pinned SDK and KERWHAM_EDITOR_SAMPLE. No audio output"]
fn scrub_both_directions_without_waiting_for_a_decoder() -> Result<()> {
    let input = PathBuf::from(std::env::var_os("KERWHAM_EDITOR_SAMPLE").ok_or(Error::Destination)?);
    let folder = input.parent().ok_or(Error::Destination)?.to_owned();
    let open = Instant::now();
    let mut app = create(folder, Some(Entry::load(&input)?))?;
    // SAFETY: show only this test's native editor and generated source.
    unsafe {
        let _ = ShowWindow(app.form.hwnd, SW_SHOWNOACTIVATE);
    }
    pump(&mut app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.frame.is_some())
    })?;
    let (w, h) = app.form.size()?;
    let view = &session(&app)?.view;
    let (first, y) = canvas::center(w, h, view, Action::Seek(0)).ok_or(Error::Worker)?;
    let (last, _) = canvas::center(w, h, view, Action::Seek(view.duration)).ok_or(Error::Worker)?;
    let hwnd = app.form.hwnd;
    let post = |message, x: i32| {
        // SAFETY: coordinate-only message for this test's own living window.
        unsafe {
            PostMessageW(
                Some(hwnd),
                message,
                WPARAM(0),
                LPARAM(((y << 16) | x) as isize),
            )
        }
    };
    post(WM_LBUTTONDOWN, first)?;
    pump(&mut app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.scrub.is_some())
    })?;
    let cache = session(&app)?
        .view
        .scrub
        .as_ref()
        .map(Arc::clone)
        .ok_or(Error::Worker)?;
    pump(&mut app, |_| cache.strip().is_some())?;
    eprintln!("Scrub strip ready after open {:?}", open.elapsed());
    pump(&mut app, |_| cache.at(10_000_000).is_some())?;
    eprintln!("Last cached picture ready after open {:?}", open.elapsed());

    let mut elapsed = Vec::new();
    let mut previous = cache.at(0).ok_or(Error::Worker)?.as_ptr();
    for n in (1..=60).chain((0..60).rev()) {
        let x = first + (last - first) * n / 60;
        let now = Instant::now();
        post(WM_MOUSEMOVE, x)?;
        let target = canvas::drag(w, h, x, Action::Seek(0), &session(&app)?.view);
        let Action::Seek(t) = target else {
            return Err(Error::Worker);
        };
        pump(&mut app, |a| {
            a.session.as_ref().is_some_and(|s| s.view.cursor == t)
        })?;
        let view = &session(&app)?.view;
        let current = view
            .scrub
            .as_ref()
            .and_then(|c| c.at(t))
            .ok_or(Error::Worker)?;
        assert_ne!(previous, current.as_ptr());
        assert!(!view.playing);
        app.form.paint(view)?;
        // SAFETY: synchronously finish only the calling thread's GDI operations.
        unsafe {
            let _ = GdiFlush();
        }
        elapsed.push(now.elapsed());
        previous = current.as_ptr();
        app.action(Event::Command(TICK))?;
    }
    elapsed.sort_unstable();
    eprintln!(
        "120 posted moves through GDI flush: median {:?}, p95 {:?}",
        elapsed[60], elapsed[113]
    );
    let old = &session(&app)?
        .view
        .frame
        .as_ref()
        .ok_or(Error::Worker)?
        .pixels;
    let expected = old.clone();
    let release = Instant::now();
    post(WM_LBUTTONUP, first)?;
    pump(&mut app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.scrub.is_none())
    })?;
    let view = &session(&app)?.view;
    assert_eq!(view.cursor, 0);
    assert!(view.frame.as_ref().is_some_and(|f| f.pixels == expected));
    assert!(!view.undo);
    eprintln!("Release to exact preview {:?}", release.elapsed());
    held_edge_and_cancel(&mut app)?;
    Ok(())
}

fn held_edge_and_cancel(app: &mut App) -> Result<()> {
    let (w, h) = app.form.size()?;
    let view = &session(app)?.view;
    let original = view.edit.clone();
    let point = |t| {
        canvas::center(w, h, view, Action::Seek(t))
            .map(|p| p.0)
            .ok_or(Error::Worker)
    };
    let x = point(5_000_000)?;
    let earlier = point(3_000_000)?;
    let at = view.duration;
    app.action(Event::Down(Some(Action::End(at))))?;
    app.action(Event::Move(x))?;
    let target = session(app)?.view.preview.ok_or(Error::Worker)?.1;
    assert!(target < session(app)?.view.edit.end);
    let held = Instant::now();
    pump(app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.scrub.is_none())
    })?;
    let view = &session(app)?.view;
    assert_eq!(view.cursor, 0);
    assert_eq!(view.preview.map(|(_, t)| t), Some(target));
    let pixels = view.frame.as_ref().ok_or(Error::Worker)?.pixels.clone();
    eprintln!("Stationary trim to exact preview {:?}", held.elapsed());
    app.action(Event::Move(earlier))?;
    assert!(session(app)?.view.scrub.is_some());
    app.action(Event::Activate(Action::Cancel))?;
    assert_eq!(session(app)?.view.edit, original);
    assert!(session(app)?.view.preview.is_none());
    assert!(!session(app)?.view.undo);
    app.action(Event::Activate(Action::Seek(target)))?;
    pump(app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.scrub.is_none())
    })?;
    assert!(
        session(app)?
            .view
            .frame
            .as_ref()
            .is_some_and(|f| f.pixels == pixels)
    );
    app.action(Event::Activate(Action::SelectRange))?;
    app.action(Event::Down(Some(Action::Range(1_000_000))))?;
    app.action(Event::Move(earlier))?;
    app.action(Event::Lost)?;
    assert!(session(app)?.view.selection.is_none());
    assert!(!session(app)?.view.undo);
    app.action(Event::Activate(Action::In))?;
    app.action(Event::Activate(Action::Seek(at)))?;
    app.action(Event::Activate(Action::Out))?;
    assert!(matches!(
        app.action(Event::Activate(Action::Remove)),
        Err(Error::Edit(kerwham::edit::EditError::Empty))
    ));
    assert!(session(app)?.view.selection.is_some());
    assert_eq!(session(app)?.view.edit, original);
    assert!(!session(app)?.view.undo);
    app.action(Event::Activate(Action::Cancel))?;
    assert!(!session(app)?.view.selecting);
    Ok(())
}
