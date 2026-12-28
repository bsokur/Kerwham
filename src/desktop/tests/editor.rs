//! Exercise the actual sibling executable without pointing it at the user's
//! gallery. This test only sends messages to windows owned by its own child.
use super::*;
use std::{path::Path, process::Child};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_TAB};

// Gallery exposes native controls. The editor canvas receives its own
// keyboard messages, with no child windows for the timeline or Export.
const CAPTION: i32 = 0;
const EDITOR_NOTICE: i32 = 4;
const REFRESH: i32 = 10;
const EMPTY: i32 = 19;
const FIRST_ROW: i32 = 50;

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
        let target = if id == CAPTION {
            self.form()?
        } else {
            self.child(id)?
        };
        let mut text = [0u16; 256];
        let mut count = 0;
        // SAFETY: WM_GETTEXT is marshalled by User32. Both out buffers
        // remain on this thread through the bounded synchronous request.
        unsafe {
            if SendMessageTimeoutW(
                target,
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
    fn export_copy(&self, app: &mut App, dir: &Path) -> Result<(), Error> {
        self.wait(app, CAPTION, "Kerwham · Editor")?;
        let hwnd = self.form().ok_or(Error::Device)?;
        // With a new clip, Undo and Redo are unavailable. Tab through
        // Gallery to Export, open the panel and accept the Precise MP4.
        for key in [VK_TAB, VK_TAB, VK_RETURN, VK_RETURN] {
            // SAFETY: send scalar events only to the verified child PID's
            // editor. Never inject global keyboard input or change focus.
            unsafe {
                PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(key.0.into()), LPARAM(0))?;
            }
        }
        // Check publication in the disposable directory. The canvas paints
        // progress and success text itself, so WM_GETTEXT cannot read it.
        pump_until(app, |_| {
            fs::read_dir(dir).is_ok_and(|entries| {
                entries.flatten().any(|entry| {
                    let file = entry.file_name();
                    let name = file.to_string_lossy();
                    name.starts_with("Kerwham-edit-") && name.ends_with(".mp4")
                })
            })
        })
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
                self.read(EDITOR_NOTICE)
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

fn private_working_set() -> Result<usize, Error> {
    use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: current-process pseudo-handle is borrowed. EX2 begins with
    // the base layout, and the exclusive output covers the entire buffer.
    unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), counters.cb)?;
    }
    if counters.PrivateWorkingSetSize == 0 {
        return Err(Error::Device);
    }
    Ok(counters.PrivateWorkingSetSize)
}

fn idle_minute(app: &mut App) -> Result<(), Error> {
    // SAFETY: this fixture owns the settings HWND. Hide it for the
    // tray-idle measurement after the disposable Gallery has exited.
    unsafe {
        let _ = ShowWindow(app.form.hwnd, SW_HIDE);
    }
    // Retire the fixture's 150 ms poll. One timer wakes the STA solely to
    // sample resources. A real diagnostic refresh would change the workload.
    app.form.timer(false)?;
    app.form.diagnostics_timer(true)?;
    let mut samples = [0; 60];
    let (start, _) = diagnostics::process()?;
    let clock = Instant::now();
    for bytes in &mut samples {
        loop {
            match app.form.next()? {
                Action::Measure => break,
                Action::Restore => app.tray.restore()?,
                Action::Hide => continue,
                // A previously queued poll can survive KillTimer.
                Action::Tick if clock.elapsed() < Duration::from_secs(65) => continue,
                _ => return Err(Error::Cancelled),
            }
        }
        assert!(app.worker.is_none() && app.watch.is_none() && app.scan.is_none());
        assert!(!app.view.active && app.status.metrics.is_none());
        *bytes = private_working_set()?;
    }
    let seconds = clock.elapsed().as_secs_f64();
    let (end, _) = diagnostics::process()?;
    app.form.diagnostics_timer(false)?;
    let cores = std::thread::available_parallelism()?.get();
    let cpu = (end - start) as f64 / 100_000.0 / seconds / cores as f64;
    samples.sort_unstable();
    eprintln!(
        "Idle {seconds:.2} s, CPU {cpu:.4}%, private working set p95 {} bytes, peak {} bytes",
        samples[56], samples[59]
    );
    assert!((59.0..65.0).contains(&seconds));
    Ok(())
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
    gallery.wait(&mut app, EMPTY, "No clips yet")?;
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
    if std::env::var("KERWHAM_IDLE_SECONDS").as_deref() == Ok("60") {
        idle_minute(&mut app)?;
    }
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
    gallery.wait(&mut app, EMPTY, "No clips yet")?;
    click(&mut app, VIDEO)?;
    pump_until(&mut app, |a| a.status.published == 1 && a.status.video)?;
    let original = fs::read_dir(&root)?.next().ok_or(Error::Writer)??.path();
    assert_eq!(original.extension().and_then(|s| s.to_str()), Some("mp4"));
    let bytes = fs::read(&original)?;
    gallery.press(REFRESH)?;
    let label = format!(
        "Edit {},",
        original.file_name().ok_or(Error::Device)?.to_string_lossy()
    );
    gallery.wait(&mut app, FIRST_ROW, &label)?;
    gallery.press(FIRST_ROW)?;
    gallery.export_copy(&mut app, &root)?;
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
