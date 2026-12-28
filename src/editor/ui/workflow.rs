//! Run only with the pinned local tools and a Windows desktop. All input is
//! generated here. No playback devices or actual gallery files are required.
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
        let id = app.form.next()?;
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
        let event = app.form.next()?;
        app.action(event)?;
        if event == id {
            return Ok(());
        }
    }
    Err(Error::Worker)
}

#[test]
#[ignore = "native editor, generated H.264 and pinned SDK"]
fn page_change_preview_cancel_and_publish() -> Result<()> {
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
    assert_eq!(app.form.read(TRACK)?, "Game");
    assert_eq!(app.form.read(TRACK + 3)?, "App 1 - Talk.exe");
    assert_eq!(app.form.read(TRACK + 4)?, "App 2 - Call.exe");
    app.form.text(GAIN + 3, "25")?;
    app.form.text(GAIN + 4, "80")?;
    let plan = app.plan(app.clip.as_ref().ok_or(Error::Worker)?)?;
    assert_eq!(plan.gains, [100, 100, 100, 25, 80]);
    assert!(fs::remove_file(&source).is_err());
    app.form.text(FROM, "0.25")?;
    app.form.text(CUT_FROM, "2.5")?;
    app.form.text(CUT_TO, "3.25")?;
    click(&mut app, PRECISE)?;
    for i in 0..SOURCES as u16 {
        click(&mut app, ACTIVE + i)?;
    }
    assert_eq!(app.form.read(ACTIVE)?, "Muted");
    assert_eq!(app.form.read(ACTIVE + 4)?, "Muted");
    // SAFETY: borrow our M4A control. All muted forbids audio extraction.
    assert!(!unsafe { IsWindowEnabled(app.form.child(FORMAT + 1)?) }.as_bool());
    click(&mut app, PREVIEW)?;
    // SAFETY: borrow this test form's final source switch during the render.
    assert!(!unsafe { IsWindowEnabled(app.form.child(ACTIVE + 4)?) }.as_bool());
    click(&mut app, CANCEL)?;
    assert!(matches!(
        pump(&mut app, |a| !a.worker.busy()),
        Err(Error::Cancelled)
    ));
    assert_eq!(fs::read_dir(&folder)?.count(), 6);
    // Wait until the real muxer opens its partial destination, cancel
    // from the form, then require the writer slot and staging area back.
    click(&mut app, EXPORT)?;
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
    click(&mut app, CANCEL)?;
    assert!(matches!(
        pump(&mut app, |a| !a.worker.busy()),
        Err(Error::Cancelled)
    ));
    assert_eq!(fs::read_dir(&folder)?.count(), 6);
    assert_eq!(fs::read(&source)?, bytes);
    // Run the muted player through normal EOF too. FFplay can emit a
    // status newline even when the child and the media are both healthy.
    click(&mut app, PREVIEW)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert_eq!(app.form.read(NOTICE)?, "Preview closed.");
    assert_eq!(fs::read_dir(&folder)?.count(), 6);
    click(&mut app, EXPORT)?;
    pump(&mut app, |a| !a.worker.busy())?;
    assert!(app.form.read(NOTICE)?.starts_with("Saved"));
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
    click(&mut direct, FORMAT + 2)?;
    click(&mut direct, EXPORT)?;
    pump(&mut direct, |a| !a.worker.busy())?;
    assert_eq!(gallery::scan(&folder, &Job::default())?.len(), 8);
    assert_eq!(fs::read(&source)?, bytes);
    Ok(())
}
