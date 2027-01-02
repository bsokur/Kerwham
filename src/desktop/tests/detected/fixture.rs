//! A separate test process with the class and layout of a packaged game.
//! Its only window shows a generated pattern. No desktop input is simulated.
use super::*;
use std::{
    env,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
};
use windows::Win32::System::{
    LibraryLoader::GetModuleHandleW,
    Threading::{
        CREATE_NO_WINDOW, CreateEventW, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, SetEvent,
        WaitForSingleObject,
    },
};
use windows::core::Owned;

const CHILD: &str = "KERWHAM_DETECTED_GAME_FIXTURE";
const CLASS: PCWSTR = w!("UnrealWindow");

pub(super) fn decode_clip(root: &Path) -> Result<(), Error> {
    let ffmpeg = env::var_os("KERWHAM_FFMPEG")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Error::Identity)?
        .join("bin")
        .join("ffmpeg.exe");
    let mut clips = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.file_type()?.is_file() && name.starts_with("Kerwham-") && name.ends_with(".mp4") {
            clips.push(entry.path());
        }
    }
    assert_eq!(clips.len(), 1);
    let clip = clips.pop().ok_or(Error::Writer)?;
    let status = Command::new(ffmpeg)
        .creation_flags(CREATE_NO_WINDOW.0)
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(&clip)
        .args(["-map", "0:v:0", "-map", "0:a:0", "-f", "null", "-"])
        .status();
    fs::remove_file(clip)?;
    assert!(status?.success());
    eprintln!("Decoded generated MP4 video and game audio.");
    Ok(())
}

struct Image(PathBuf);
impl Drop for Image {
    fn drop(&mut self) {
        // Created exclusively under the disposable profile. Never recursively
        // remove files or touch the parent profile itself.
        let _ = fs::remove_file(&self.0);
        for dir in self.0.ancestors().skip(1).take(3) {
            let _ = fs::remove_dir(dir);
        }
    }
}

pub(super) struct GameWindow {
    child: Child,
    hwnd: HWND,
    stop: Owned<HANDLE>,
    image: Image,
}

impl GameWindow {
    pub(super) fn launch(root: &Path) -> Result<Self, Error> {
        Self::spawn(root, true)
    }

    pub(super) fn spawn(root: &Path, foreground: bool) -> Result<Self, Error> {
        let project = root.join("KerwhamDemo");
        fs::create_dir(&project)?;
        let bin = project.join("Binaries").join("Win64");
        let image = Image(bin.join("KerwhamDemo-Win64-Shipping.exe"));
        fs::create_dir_all(&bin)?;
        fs::copy(env::current_exe()?, &image.0)?;
        let name = format!(
            r"Local\Kerwham-GameFixture-{}-{}",
            std::process::id(),
            crate::qpc()?
        );
        // SAFETY: the name is borrowed for creation. The event is owned
        // locally. The child receives its name, never an inherited handle.
        let stop = unsafe { Owned::new(CreateEventW(None, true, false, &HSTRING::from(&name))?) };
        let child = Command::new(&image.0)
            .creation_flags(CREATE_NO_WINDOW.0)
            .args([
                "--ignored",
                "--exact",
                "desktop::tests::detected::fixture::generated_game_window",
            ])
            .env(CHILD, &name)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?;
        let mut game = Self {
            child,
            hwnd: HWND::default(),
            stop,
            image,
        };
        // SAFETY: restrict the optional foreground grant to our live child.
        // Windows can refuse. Never attempt to force focus with input.
        unsafe {
            let _ = AllowSetForegroundWindow(game.child.id());
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) && game.child.try_wait()?.is_none() {
            let mut pid = 0;
            // SAFETY: compare only the owner PID of the borrowed candidate
            // handle. The pinned child must still be alive after the check.
            unsafe {
                let hwnd = if foreground {
                    GetForegroundWindow()
                } else {
                    FindWindowW(CLASS, w!("Kerwham generated game")).unwrap_or_default()
                };
                if !hwnd.is_invalid()
                    && GetWindowThreadProcessId(hwnd, Some(&mut pid)) != 0
                    && pid == game.child.id()
                    && IsWindowVisible(hwnd).as_bool()
                    && game.child.try_wait()?.is_none()
                {
                    game.hwnd = hwnd;
                    return Ok(game);
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        Err(Error::Settings(
            "The generated game did not receive foreground focus.",
        ))
    }

    pub(super) fn identity(&self) -> (u32, usize) {
        (self.child.id(), self.hwnd.0.addr())
    }

    pub(super) fn hide(&mut self) -> Result<(), Error> {
        self.show(SW_HIDE, |hwnd| {
            // SAFETY: read only the visibility of the generated child.
            !unsafe { IsWindowVisible(hwnd) }.as_bool()
        })
    }

    pub(super) fn minimize(&mut self, minimized: bool) -> Result<(), Error> {
        let command = if minimized { SW_MINIMIZE } else { SW_RESTORE };
        self.show(command, |hwnd| {
            // SAFETY: read only scalar state for the generated child HWND.
            (unsafe { IsIconic(hwnd).as_bool() } == minimized)
                && (minimized || approvals::foreground() == hwnd.0.addr())
        })
    }

    fn verified_window(&mut self) -> Result<HWND, Error> {
        let mut pid = 0;
        // SAFETY: check the window owner against our pinned live child.
        unsafe {
            if GetWindowThreadProcessId(self.hwnd, Some(&mut pid)) == 0
                || pid != self.child.id()
                || self.child.try_wait()?.is_some()
            {
                return Err(Error::Identity);
            }
        }
        Ok(self.hwnd)
    }

    pub(super) fn resize(&mut self, width: i32, height: i32) -> Result<(), Error> {
        let hwnd = self.verified_window()?;
        // SAFETY: resize only the generated popup without changing focus.
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }

    fn show(
        &mut self,
        command: SHOW_WINDOW_CMD,
        ready: impl Fn(HWND) -> bool,
    ) -> Result<(), Error> {
        let hwnd = self.verified_window()?;
        // SAFETY: only request a visibility change on the generated window.
        if !unsafe { ShowWindowAsync(hwnd, command) }.as_bool() {
            return Err(Error::Identity);
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) && self.child.try_wait()?.is_none() {
            if ready(self.hwnd) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(20));
        }
        Err(Error::Settings(
            "Generated window did not change visibility.",
        ))
    }

    pub(super) fn path(&self) -> &Path {
        &self.image.0
    }

    pub(super) fn terminate(&mut self) -> Result<(), Error> {
        // Only our spawned fixture, using its owned handle. No PID lookup.
        self.child.kill()?;
        assert!(!self.child.wait()?.success());
        Ok(())
    }
}

impl Drop for GameWindow {
    fn drop(&mut self) {
        // SAFETY: signal only the fixture event, then wait on the borrowed
        // child process handle. Never send a message to a recyclable HWND.
        let exited = unsafe {
            let _ = SetEvent(*self.stop);
            WaitForSingleObject(HANDLE(self.child.as_raw_handle()), 2000) == WAIT_OBJECT_0
        };
        if !exited {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: USER32 owns the parameters until the synchronous return.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[test]
#[ignore = "only the generated child of the detected-game fixture"]
fn generated_game_window() -> Result<(), Error> {
    let Ok(name) = env::var(CHILD) else {
        return Ok(());
    };
    // SAFETY: the scoped stop handle owns one read-only event reference.
    // The class and window are local to this child and created on this
    // thread. Their procedure has static lifetime and no Rust state.
    unsafe {
        let stop = Owned::new(OpenEventW(
            SYNCHRONIZATION_SYNCHRONIZE,
            false,
            &HSTRING::from(name),
        )?);
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            hInstance: module,
            lpszClassName: CLASS,
            lpfnWndProc: Some(procedure),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Native::from_thread().into());
        }
        let result = (|| -> Result<(), Error> {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!("Kerwham generated game"),
                WS_POPUP | WS_VISIBLE,
                24,
                24,
                960,
                540,
                None,
                None,
                Some(module),
                None,
            )?;
            let _ = SetForegroundWindow(hwnd);
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(30)
                && WaitForSingleObject(*stop, 20) == WAIT_TIMEOUT
            {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                    if !IsWindow(Some(hwnd)).as_bool() {
                        return Ok(());
                    }
                }
                // SAFETY: paint only this thread's synthetic surface. The
                // borrowed DC is released before the next message dispatch.
                let dc = GetDC(Some(hwnd));
                if !dc.is_invalid() {
                    let x = (started.elapsed().as_millis() % 880) as i32;
                    let _ = PatBlt(dc, 0, 0, 960, 540, BLACKNESS);
                    let _ = PatBlt(dc, x, 0, 80, 540, WHITENESS);
                    ReleaseDC(Some(hwnd), dc);
                }
            }
            DestroyWindow(hwnd)?;
            Ok(())
        })();
        UnregisterClassW(CLASS, Some(module))?;
        result
    }
}
