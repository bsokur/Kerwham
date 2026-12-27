//! Exercise the actual sibling executable without pointing it at the user's
//! gallery. This test only sends messages to windows owned by its own child.
use super::*;
use std::{path::Path, process::Child};

struct Gallery(Child);
impl Gallery {
    fn form(&self) -> Option<HWND> {
        let mut after = None;
        // SAFETY: only inspect borrowed top-level handles of the registered
        // editor class. The child process handle keeps its PID unique.
        unsafe {
            while let Ok(hwnd) = FindWindowExW(None, after, w!("Kerwham.Editor.1"), None) {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
                if pid == self.0.id() {
                    return Some(hwnd);
                }
                after = Some(hwnd);
            }
        }
        None
    }
    fn child(&self, id: i32) -> Option<HWND> {
        // SAFETY: borrow a control from our disposable child. A recycled
        // handle in another process fails the PID check.
        unsafe {
            let target = GetDlgItem(Some(self.form()?), id).ok()?;
            let mut pid = 0;
            GetWindowThreadProcessId(target, Some(&raw mut pid));
            (pid == self.0.id()).then_some(target)
        }
    }
    fn read(&self, id: i32) -> Option<String> {
        let child = self.child(id)?;
        let mut text = [0u16; 256];
        let mut count = 0;
        // SAFETY: WM_GETTEXT is marshalled by User32. Both out buffers
        // remain on this thread through the bounded synchronous request.
        unsafe {
            if SendMessageTimeoutW(
                child,
                WM_GETTEXT,
                WPARAM(text.len()),
                LPARAM(text.as_mut_ptr() as isize),
                SMTO_ABORTIFHUNG,
                500,
                Some(&raw mut count),
            )
            .0 == 0
            {
                return None;
            }
        }
        Some(String::from_utf16_lossy(text.get(..count)?))
    }
    fn press(&self, id: i32) -> Result<(), Error> {
        let child = self.child(id).ok_or(Error::Device)?;
        // SAFETY: scalar-only click to a child control of our own fixture.
        unsafe {
            PostMessageW(Some(child), BM_CLICK, WPARAM(0), LPARAM(0))?;
        }
        Ok(())
    }
    fn wait(&self, app: &mut App, id: i32, prefix: &str) -> Result<(), Error> {
        let result = pump_until(app, |_| {
            self.read(id).is_some_and(|s| s.starts_with(prefix))
        });
        if result.is_err() {
            eprintln!(
                "Timed out waiting for {prefix}. Editor status {:?}",
                self.read(4)
            );
        }
        result
    }
    fn close(&mut self, app: &mut App) -> Result<(), Error> {
        let hwnd = self.form().ok_or(Error::Device)?;
        // SAFETY: ask only the owned editor to close, never a user instance.
        unsafe {
            PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))?;
        }
        pump_until(app, |_| self.form().is_none())?;
        for _ in 0..100 {
            if let Some(exit) = self.0.try_wait()? {
                assert!(exit.success());
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(Error::Clock)
    }
}
impl Drop for Gallery {
    fn drop(&mut self) {
        if let Some(hwnd) = self.form() {
            // SAFETY: graceful failure cleanup for this test's window only.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

#[test]
fn missing_sibling_never_searches_the_clip_folder() -> Result<(), Error> {
    let dir = std::env::temp_dir().join(format!("Kerwham fallback {}", std::process::id()));
    fs::create_dir(&dir)?;
    let clips = dir.join("Clips & more");
    fs::create_dir(&clips)?;
    let fake = clips.join("kerwham-editor.exe");
    fs::write(&fake, b"not executable")?;
    assert!(
        matches!(folders::launch_editor(&dir,&clips),Err(Error::Io(e)) if e.kind()==std::io::ErrorKind::NotFound)
    );
    fs::remove_file(fake)?;
    fs::remove_dir(clips)?;
    fs::remove_dir(dir)?;
    Ok(())
}

fn profile(exe: &Path) -> Result<&Path, Error> {
    exe.ancestors()
        .find(|p| p.ends_with("release"))
        .ok_or(Error::Device)
}

#[test]
#[ignore = "close Kerwham first. Uses a temporary tray, an empty folder and both release binaries"]
fn second_launch_and_gallery_close_leave_recording_idle() -> Result<(), Error> {
    let _first = instance()?.ok_or(Error::Device)?;
    let (_sta, root, mut app) = fixture()?;
    let exe = std::env::current_exe()?;
    let bin = profile(&exe)?;
    // The named instance is held until the second process exits. It can
    // only post REOPEN. The first instance uses the disposable profile.
    let second = std::process::Command::new(bin.join("kerwham.exe"))
        .arg("--m3")
        .status()?;
    assert!(second.success());
    app.form.timer(true)?;
    // Setting the initial edit fields queues EN_CHANGE before REOPEN.
    // Process those messages exactly as the normal UI loop would.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match app.form.next()? {
            Action::Show => break,
            Action::Command(id) => app.command(id)?,
            Action::Tick => app.tick()?,
            _ => return Err(Error::Cancelled),
        }
        if Instant::now() >= deadline {
            return Err(Error::Clock);
        }
    }
    assert!(app.worker.is_none() && app.watch.is_none() && app.scan.is_none());
    let mut gallery = Gallery(folders::launch_editor(bin, &root)?);
    gallery.wait(&mut app, 4, "Suspiciously quiet")?;
    gallery.close(&mut app)?;
    drop(gallery);
    let (start, before) = diagnostics::process()?;
    let clock = Instant::now();
    pump_until(&mut app, |_| clock.elapsed() >= Duration::from_secs(2))?;
    let (end, after) = diagnostics::process()?;
    eprintln!(
        "Idle {:?}, process CPU {} ticks (100 ns), private bytes {before} -> {after}",
        clock.elapsed(),
        end.saturating_sub(start)
    );
    assert!(app.worker.is_none() && app.watch.is_none() && app.scan.is_none());
    assert!(!app.status.video && !app.status.audio && app.status.metrics.is_none());
    assert!(fs::read_dir(&root)?.next().is_none());
    drop(app);
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
#[ignore = "build both release binaries first. Uses generated silent WGC and an isolated gallery"]
fn replay_continues_while_editing_a_fresh_save() -> Result<(), Error> {
    let (_sta, root, mut app) = fixture()?;
    app.worker = Some(Recorder::synthetic(app.draft.clone())?);
    app.form.timer(true)?;
    app.sync()?;
    pump_until(&mut app, |a| a.status.video && a.status.audio)?;
    let mut gallery = Gallery(folders::launch_editor(
        profile(&std::env::current_exe()?)?,
        &root,
    )?);
    gallery.wait(&mut app, 4, "Suspiciously quiet")?;
    click(&mut app, VIDEO)?;
    pump_until(&mut app, |a| a.status.published == 1 && a.status.video)?;
    let original = fs::read_dir(&root)?.next().ok_or(Error::Writer)??.path();
    assert_eq!(original.extension().and_then(|s| s.to_str()), Some("mp4"));
    let bytes = fs::read(&original)?;
    gallery.press(10)?; // Refresh
    gallery.wait(&mut app, 30, "Kerwham-")?;
    gallery.press(50)?; // Edit first row
    gallery.wait(&mut app, 105, "Keep")?;
    gallery.press(156)?; // Export copy
    gallery.wait(&mut app, 4, "Saved")?;
    assert_eq!(fs::read(&original)?, bytes);
    assert!(app.status.audio && app.status.video);
    gallery.close(&mut app)?;
    click(&mut app, AUDIO)?;
    pump_until(&mut app, |a| a.status.published == 2 && a.status.video)?;
    click(&mut app, START)?;
    pump_until(&mut app, |a| a.worker.is_none())?;
    drop(app);
    let files = fs::read_dir(&root)?.collect::<Result<Vec<_>, _>>()?;
    assert_eq!(files.len(), 3);
    assert!(
        files
            .iter()
            .any(|f| f.file_name().to_string_lossy().starts_with("Kerwham-edit-"))
    );
    for file in files {
        assert!(file.metadata()?.len() > 0);
        fs::remove_file(file.path())?;
    }
    fs::remove_dir(root)?;
    Ok(())
}
