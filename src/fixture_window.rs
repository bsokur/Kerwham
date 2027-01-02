//! Opt-in integration tests only. Launch one synthetic child and bind WGC
//! exclusively to its verified window. No desktop or arbitrary HWND fallback.
use crate::{Error, picker, stop};
use std::{
    env,
    io::{self, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows::{
    Graphics::Capture::GraphicsCaptureItem,
    Win32::{
        Foundation::{HANDLE, HWND, WAIT_TIMEOUT},
        System::{
            Threading::{CREATE_NO_WINDOW, WaitForSingleObject},
            WinRT::Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, IsWindowVisible},
    },
    core::{HSTRING, factory},
};

pub(crate) struct Window {
    child: Child,
    handle: HWND,
}

impl Window {
    pub(crate) fn start(still: bool) -> Result<Self, Error> {
        let graph = if still {
            "color=c=0x185534:s=960x540:r=1/600[out0];anullsrc=r=48000:cl=stereo[out1]"
        } else {
            "testsrc2=s=960x540:r=60[out0];sine=f=997:r=48000[out1]"
        };
        Self::spawn(graph)
    }

    pub(crate) fn silent_motion() -> Result<Self, Error> {
        Self::spawn("testsrc2=s=320x180:r=60[out0];anullsrc=r=48000:cl=stereo[out1]")
    }

    pub(crate) fn silent_qhd() -> Result<Self, Error> {
        // Keep only the right edge of the generated window on the primary display.
        Self::spawn_at(
            "testsrc2=s=320x180:r=60[out0];anullsrc=r=48000:cl=stereo[out1]",
            &["-left", "-2240", "-x", "2560", "-y", "1440"],
        )
    }

    pub(crate) fn output_marker() -> Result<Self, Error> {
        // Use a 48 kHz marker and a lightweight picture. At the fixture's
        // 2% player volume this is about -40 dBFS before endpoint effects.
        Self::spawn(
            "color=c=black:s=160x90:r=10[out0];aevalsrc='0.5*sin(2*PI*997*t)':s=48000[out1]",
        )
    }

    pub(crate) fn marker_window() -> Result<Self, Error> {
        // Flash and a quiet 100 ms, 997 Hz pulse every five seconds.
        Self::spawn(
            "color=c=black:s=320x180:r=30,drawbox=c=white:t=fill:enable='lt(mod(t,5),0.1)'[out0];aevalsrc='if(lt(mod(t,5),0.1),0.125*sin(2*PI*997*t),0)':s=48000[out1]",
        )
    }

    fn spawn(graph: &str) -> Result<Self, Error> {
        Self::spawn_at(graph, &["-left", "8"])
    }

    fn spawn_at(graph: &str, placement: &[&str]) -> Result<Self, Error> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let title = format!(
            "Kerwham-M2-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let root = env::var_os("KERWHAM_FFMPEG")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::other("Set the FFmpeg SDK root for the window test"))?;
        let child = Command::new(root.join("bin").join("ffplay.exe"))
            .creation_flags(CREATE_NO_WINDOW.0)
            .env("SDL_RENDER_DRIVER", "direct3d11")
            .env("SDL_RENDER_VSYNC", "1")
            .args(placement)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-noborder",
                "-top",
                if graph.contains("drawbox") {
                    "240"
                } else {
                    "32"
                },
                "-window_title",
                &title,
                "-volume",
                "2",
                "-f",
                "lavfi",
                "-i",
                graph,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?;
        Self::from_child(child, &title)
    }

    pub(crate) fn from_child(child: Child, title: &str) -> Result<Self, Error> {
        let mut window = Self {
            child,
            handle: HWND::default(),
        };
        let title = HSTRING::from(title);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if stop::cancelled() {
                return Err(Error::Cancelled);
            }
            if window.child.try_wait()?.is_some() {
                break;
            }
            // SAFETY: borrowed null-terminated title for a synchronous lookup.
            // The handle is only a candidate until the process check succeeds.
            if let Ok(hwnd) = unsafe { FindWindowW(None, &title) } {
                window.handle = hwnd;
                if window.owns_window() {
                    return Ok(window);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(picker::Error::SourceLost.into())
    }

    pub(crate) fn command(&mut self, action: u8) -> Result<(), Error> {
        self.child
            .stdin
            .as_mut()
            .ok_or(Error::Identity)?
            .write_all(&[action])?;
        Ok(())
    }

    fn owns_window(&self) -> bool {
        let mut pid = 0;
        // SAFETY: borrowed HWND and an exclusive PID slot. The child owns its
        // original process handle. The zero-time wait rejects PID recycling.
        unsafe {
            GetWindowThreadProcessId(self.handle, Some(&mut pid)) != 0
                && pid == self.child.id()
                && IsWindowVisible(self.handle).as_bool()
                && WaitForSingleObject(HANDLE(self.child.as_raw_handle()), 0) == WAIT_TIMEOUT
        }
    }

    pub(crate) fn source(&self) -> Result<picker::Source, Error> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        if !self.owns_window() {
            return Err(picker::Error::SourceLost.into());
        }
        // SAFETY: only the child's verified borrowed HWND is supplied on this
        // WinRT thread. The owned item is revalidated before any session starts.
        let item = unsafe { interop.CreateForWindow(self.handle)? };
        let source = picker::Source::bind(item)?;
        if source.pid() != self.child.id() || !self.owns_window() {
            return Err(picker::Error::SourceLost.into());
        }
        Ok(source)
    }

    pub(crate) fn minimize(&self) -> Result<(), Error> {
        self.show(windows::Win32::UI::WindowsAndMessaging::SW_MINIMIZE)
    }

    pub(crate) fn hide(&self) -> Result<(), Error> {
        self.show(windows::Win32::UI::WindowsAndMessaging::SW_HIDE)
    }

    fn show(
        &self,
        command: windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD,
    ) -> Result<(), Error> {
        use windows::Win32::UI::WindowsAndMessaging::ShowWindowAsync;
        if !self.owns_window() {
            return Err(picker::Error::SourceLost.into());
        }
        // SAFETY: only change visibility of the verified, live synthetic child.
        if !unsafe { ShowWindowAsync(self.handle, command) }.as_bool() {
            return Err(picker::Error::SourceLost.into());
        }
        Ok(())
    }

    pub(crate) fn stop(&mut self) -> Result<(), Error> {
        if self.child.try_wait()?.is_none() {
            self.child.kill()?;
        }
        self.child.wait()?;
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if self.stop().is_err() {
            let _ = writeln!(io::stderr(), "Kerwham test child cleanup failed");
        }
    }
}
