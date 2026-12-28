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
    let dest = point(to.unwrap_or(start))?.0;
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
    for _ in 0..80 {
        let event = app.next()?;
        if let Event::Down(hit) = event {
            assert!(hit.is_some(), "No hit on {start:?}");
        }
        app.action(event)?;
        if matches!(event, Event::Up(_)) || (!dragging && matches!(event, Event::Down(_))) {
            return Ok(());
        }
    }
    Err(Error::Worker)
}

fn tap(app: &mut App, a: Action) -> Result<()> {
    pointer(app, a, None)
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
    click(&mut app, SORT)?;
    click(&mut app, DIRECTION)?;
    click(&mut app, NEXT)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert_eq!(app.page, 1);
    assert_eq!(app.rows[COUNT].path, source);
    assert_eq!(PICTURES.with_borrow(|p| p.iter().flatten().count()), 1);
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
    pointer(&mut app, Action::Start(0), Some(Action::Seek(250_000)))?;
    assert!(session(&app)?.view.edit.start.abs_diff(250_000) < 5_000);
    tap(&mut app, Action::Undo)?;
    assert_eq!(session(&app)?.view.edit.start, 0);
    tap(&mut app, Action::Redo)?;
    assert!(session(&app)?.view.edit.start.abs_diff(250_000) < 5_000);
    tap(&mut app, Action::Seek(3_000_000))?;
    tap(&mut app, Action::Cut)?;
    pointer(&mut app, Action::CutStart(0), Some(Action::Seek(2_500_000)))?;
    pointer(&mut app, Action::CutEnd(0), Some(Action::Seek(3_250_000)))?;
    let (a, b) = session(&app)?.view.edit.cut.ok_or(Error::Worker)?;
    assert!(a.abs_diff(2_500_000) < 5_000 && b.abs_diff(3_250_000) < 5_000);
    // Reproduce exact frame boundaries independently of this monitor's pixels.
    for action in [
        Action::Start(250_000),
        Action::CutStart(2_500_000),
        Action::CutEnd(3_250_000),
    ] {
        app.action(Event::Activate(action))?;
    }
    tap(&mut app, Action::Mode(Mode::Fast))?;
    assert_eq!(session(&app)?.plan()?.intervals[1].start_us, 4_000_000);
    tap(&mut app, Action::Mode(Mode::Precise))?;
    for i in 0..5 {
        tap(&mut app, Action::Mute(i))?;
    }
    assert_eq!(session(&app)?.plan()?.gains, [0; 5]);
    assert_eq!(session(&app)?.view.selected, 5_000_000);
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
    assert_eq!(output.video.len(), 120);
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
    tap(&mut app, Action::Cut)?;
    let plan = session(&app)?.plan()?;
    let intervals = &plan.intervals;
    assert_eq!(intervals.len(), 2);
    tap(&mut app, Action::First)?;
    let play = Instant::now();
    tap(&mut app, Action::Play)?;
    pump(&mut app, |a| {
        a.session.as_ref().is_some_and(|s| s.view.cursor > 0)
    })?;
    eprintln!("Play to first positive clock update: {:?}", play.elapsed());
    pointer(&mut app, Action::Gain(1, 100), Some(Action::Gain(1, 115)))?;
    tap(&mut app, Action::Mute(2))?;
    tap(&mut app, Action::Solo(1))?;
    tap(&mut app, Action::Protect)?;
    assert!(!session(&app)?.view.edit.protect);
    assert_eq!(session(&app)?.plan()?.gains, [0, 115, 0, 0]);
    assert!(session(&app)?.view.playing);
    tap(&mut app, Action::Solo(1))?;
    assert_eq!(session(&app)?.plan()?.gains, [100, 115, 0, 100]);
    let mut last = session(&app)?.view.cursor;
    let mut updates = 0;
    while session(&app)?.view.playing {
        let e = app.next()?;
        app.action(e)?;
        let cursor = session(&app)?.view.cursor;
        assert!(cursor >= last);
        assert!(cursor < intervals[0].end_us || cursor >= intervals[1].start_us);
        assert!(play.elapsed() < Duration::from_secs(15));
        updates += usize::from(cursor != last);
        last = cursor;
    }
    assert_eq!(last, intervals[1].end_us);
    eprintln!(
        "Two ranges {:?} µs, {updates} updates through EOF in {:?}",
        session(&app)?.view.selected,
        play.elapsed()
    );
    assert!(updates > 10);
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
    tap(&mut app, Action::Trim)?;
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
        ("silent.mp4", "testsrc2=s=160x90:r=25:d=1", "libx264"),
        ("sound.wav", "anullsrc=r=44100:cl=mono:d=1", "pcm_s16le"),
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
