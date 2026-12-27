//! Pick on a fresh STA. Only the agile capture item, DXGI factory, process
//! handle and opaque identity values travel to the recording thread.
use std::ffi::c_void;
use std::fmt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::{
    Graphics::Capture::{GraphicsCaptureItem, GraphicsCapturePicker, GraphicsCaptureSession},
    Win32::{
        Foundation::{HANDLE, HWND, WAIT_FAILED, WAIT_TIMEOUT},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Dxgi::{
                Common::DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, CreateDXGIFactory1,
                DXGI_ERROR_NOT_FOUND, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput6,
            },
            Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow},
        },
        System::{
            Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
            WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize},
        },
        UI::{
            Shell::IInitializeWithWindow,
            WindowsAndMessaging::{
                DispatchMessageW, GetWindowDisplayAffinity, GetWindowThreadProcessId, IsIconic,
                IsWindowVisible, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
                PeekMessageW, QS_ALLINPUT, TranslateMessage, WM_QUIT,
            },
        },
    },
    core::{Error as Native, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface},
};

#[derive(Debug)]
pub(crate) enum Error {
    Unsupported,
    WindowOnly(Native),
    SourceLost,
    ItemClosed,
    ProcessExited,
    Hidden,
    Minimized,
    Cloaked,
    Changed,
    Protected,
    Display,
    Native(Native),
}

impl From<Native> for Error {
    fn from(value: Native) -> Self {
        Self::Native(value)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("Windows Graphics Capture unavailable on this system"),
            Self::WindowOnly(_) => {
                f.write_str("select a single window on Windows 11 with window identity support")
            }
            Self::SourceLost => {
                f.write_str("source unavailable or changed. Restore the original window and retry")
            }
            Self::ItemClosed => f.write_str("Windows closed the capture item"),
            Self::ProcessExited => f.write_str("the selected process exited"),
            Self::Hidden => f.write_str("the selected window was hidden"),
            Self::Minimized => f.write_str("the selected window was minimized"),
            Self::Cloaked => f.write_str("Windows cloaked the selected window"),
            Self::Changed => f.write_str("the selected window identity or display changed"),
            Self::Protected => f.write_str("protected window. Choose a non-sensitive test window"),
            Self::Display => {
                f.write_str("select a window on one local SDR display and keep it there")
            }
            Self::Native(err) => write!(f, "Windows source check failed ({:?})", err.code()),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::WindowOnly(err) | Self::Native(err) => Some(err),
            _ => None,
        }
    }
}

// Windows SDK 10.0.26100.0 windows.graphics.capture.interop.h.
// windows 0.62.2 projects only the factory interface, which cannot
// authenticate an item selected by the user.
#[repr(transparent)]
#[derive(Clone)]
struct WindowItem(IUnknown);

#[repr(C)]
struct WindowVtable {
    base: IUnknown_Vtbl,
    get_window: unsafe extern "system" fn(*mut c_void, *mut HWND) -> HRESULT,
}

// SAFETY: IWindowGraphicsCaptureItemInterop has the SDK IID and exactly
// one slot after IUnknown. The transparent inner owner supplies AddRef/Release.
unsafe impl Interface for WindowItem {
    type Vtable = WindowVtable;
    const IID: GUID = GUID::from_u128(0x38e4c48b_94e6_4c44_9cfa_968193316c0c);
}

fn window(item: &GraphicsCaptureItem) -> Result<HWND, Error> {
    let interop = item.cast::<WindowItem>().map_err(Error::WindowOnly)?;
    let mut handle = HWND::default();
    // SAFETY: local interface reference pins the object's vtable on this
    // initialized thread. The exclusive output receives a borrowed HWND.
    unsafe { (interop.vtable().get_window)(interop.as_raw(), &mut handle).ok() }
        .map_err(Error::WindowOnly)?;
    if handle.is_invalid() {
        return Err(Error::SourceLost);
    }
    Ok(handle)
}

#[derive(PartialEq)]
struct Identity {
    window: usize,
    thread: u32,
    pid: u32,
    monitor: usize,
}

impl Identity {
    fn read(item: &GraphicsCaptureItem) -> Result<Self, Error> {
        let hwnd = window(item)?;
        let mut pid = 0;
        let mut cloaked = 0_u32;
        let mut affinity = 0;
        // SAFETY: these APIs validate a borrowed window handle and copy
        // scalars to exclusive local DWORDs during each synchronous call.
        // No window or monitor ownership passes to the caller.
        unsafe {
            let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if thread == 0 || pid == 0 {
                return Err(Error::SourceLost);
            }
            if IsIconic(hwnd).as_bool() {
                return Err(Error::Minimized);
            }
            if !IsWindowVisible(hwnd).as_bool() {
                return Err(Error::Hidden);
            }
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4)?;
            if cloaked != 0 {
                return Err(Error::Cloaked);
            }
            // Not every surface supports this advisory query. WGC retains
            // enforcement even when affinity is unavailable.
            if GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok() && affinity != 0 {
                return Err(Error::Protected);
            }
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
            if monitor.is_invalid() {
                // The window can disappear between the identity check and
                // the monitor query. Retain Display for a live visible HWND.
                if GetWindowThreadProcessId(hwnd, None) == 0 || !IsWindowVisible(hwnd).as_bool() {
                    return Err(Error::SourceLost);
                }
                return Err(Error::Display);
            }
            Ok(Self {
                window: hwnd.0.addr(),
                thread,
                pid,
                monitor: monitor.0.addr(),
            })
        }
    }
}

/// Keeps the picker item itself and a handle to the original process
/// instance. A recycled PID cannot unsignal that process handle.
pub(crate) struct Source {
    item: GraphicsCaptureItem,
    id: Identity,
    process: OwnedHandle,
    factory: IDXGIFactory1,
}

impl Source {
    pub(crate) fn window_id(&self) -> usize {
        self.id.window
    }

    pub(crate) fn pid(&self) -> u32 {
        self.id.pid
    }

    pub(crate) fn bind(item: GraphicsCaptureItem) -> Result<Self, Error> {
        let id = Identity::read(&item)?;
        // SAFETY: request only wait access. OpenProcess returns a fresh,
        // non-inheritable kernel handle on success. Transfer it immediately
        // to OwnedHandle for one CloseHandle on either thread.
        let process = unsafe {
            OwnedHandle::from_raw_handle(OpenProcess(PROCESS_SYNCHRONIZE, false, id.pid)?.0)
        };
        // SAFETY: the typed DXGI constructor returns one owned, free-threaded
        // factory reference. Rust releases it after the final use.
        let factory = unsafe { CreateDXGIFactory1()? };
        let source = Self {
            item,
            id,
            process,
            factory,
        };
        source.check()?;
        Ok(source)
    }

    pub(crate) fn item(&self) -> &GraphicsCaptureItem {
        &self.item
    }

    /// Reject losing the selected window, process or display before taking
    /// any more frames. Never construct another item from a recycled HWND.
    pub(crate) fn check(&self) -> Result<(), Error> {
        // SAFETY: self owns the synchronizable handle and DXGI factory
        // for these nonblocking queries. No application locks are held.
        unsafe {
            match WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 0) {
                WAIT_TIMEOUT => {}
                WAIT_FAILED => return Err(Native::from_thread().into()),
                _ => return Err(Error::ProcessExited),
            }
            if !self.factory.IsCurrent().as_bool() {
                return Err(Error::Display);
            }
        }
        if Identity::read(&self.item)? != self.id {
            return Err(Error::Changed);
        }
        Ok(())
    }

    /// Match the selected monitor to an active Rec.709 SDR output.
    pub(crate) fn adapter(&self) -> Result<IDXGIAdapter1, Error> {
        self.check()?;
        // SAFETY: the factory and its enumerated COM owners stay alive
        // while their child interfaces and copied descriptors are queried.
        // Successful return moves the adapter. Other references auto-release.
        unsafe {
            for index in 0..u32::MAX {
                let adapter = match self.factory.EnumAdapters1(index) {
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    other => other?,
                };
                if adapter.GetDesc1()?.Flags != 0 {
                    continue; // software or remote
                }
                for output_index in 0..u32::MAX {
                    let output = match adapter.EnumOutputs(output_index) {
                        Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                        other => other?,
                    };
                    let desc = output.cast::<IDXGIOutput6>()?.GetDesc1()?;
                    if desc.Monitor.0.addr() == self.id.monitor {
                        if !desc.AttachedToDesktop.as_bool()
                            || desc.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
                        {
                            return Err(Error::Display);
                        }
                        return Ok(adapter);
                    }
                }
            }
        }
        Err(Error::Display)
    }
}

struct Sta;

impl Drop for Sta {
    fn drop(&mut self) {
        // SAFETY: local guard pairs one successful RoInitialize on the
        // same picker thread after its apartment-local objects drop.
        unsafe { RoUninitialize() };
    }
}

/// Pump the picker STA without blocking the cancellation check on GetMessage.
fn pump() -> Result<bool, Error> {
    let mut msg = MSG::default();
    // SAFETY: dispatch only messages retrieved for this STA. No window
    // procedure is implemented by Rust. Only stack-local MSG storage is lent.
    unsafe {
        if MsgWaitForMultipleObjectsEx(None, 16, QS_ALLINPUT, MWMO_INPUTAVAILABLE) == WAIT_FAILED {
            return Err(Native::from_thread().into());
        }
        for _ in 0..32 {
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            if msg.message == WM_QUIT {
                return Ok(false);
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(true)
}

/// Call on a dedicated fresh thread with a receiving MTA already running.
/// Cancellation returns None. A display selection cannot open a session.
pub(crate) fn pick(cancelled: fn() -> bool) -> Result<Option<Source>, Error> {
    // SAFETY: only borrow our own console if it is a real visible window.
    let console = unsafe { windows::Win32::System::Console::GetConsoleWindow() };
    // SAFETY: the system validates the borrowed HWND, including a null handle.
    if unsafe { IsWindowVisible(console) }.as_bool() {
        pick_on(cancelled, Some(console))
    } else {
        pick_desktop(cancelled)
    }
}

// The picker needs a visible client area on its STA. An owned host avoids
// linking the recorder thread's lifetime to the settings window or terminal.
struct Host(HWND);

impl Host {
    fn open() -> Result<Self, Error> {
        use windows::{Win32::UI::WindowsAndMessaging::*, core::w};
        // SAFETY: predefined system class, static title, no borrowed context.
        // This STA is the sole owner. No close box can destroy it mid-pick.
        unsafe {
            let width = 800.min(GetSystemMetrics(SM_CXSCREEN));
            let height = 540.min(GetSystemMetrics(SM_CYSCREEN));
            let host = Self(CreateWindowExW(
                WS_EX_APPWINDOW,
                w!("STATIC"),
                w!("Kerwham   ·   Click this window to open the picker"),
                WS_OVERLAPPED | WS_CAPTION | WS_VISIBLE,
                (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
                (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
                width,
                height,
                None,
                None,
                None,
                None,
            )?);
            let _ = SetForegroundWindow(host.0);
            Ok(host)
        }
    }

    // When another app owns foreground input, Windows can decline activation.
    // Let the user bring this host forward instead of opening a picker that
    // cancels immediately. Do not retry SetForegroundWindow or force focus.
    fn ready(&self, cancelled: &impl Fn() -> bool) -> Result<bool, Error> {
        let start = std::time::Instant::now();
        while !cancelled() && start.elapsed() < std::time::Duration::from_secs(30) {
            // SAFETY: inspect only whether this STA's host is still visible
            // and owns the foreground. Never inspect another window's content.
            unsafe {
                if !IsWindowVisible(self.0).as_bool() {
                    return Ok(false);
                }
                if windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() == self.0 {
                    return Ok(true);
                }
            }
            if !pump()? {
                return Ok(false);
            }
        }
        Ok(false)
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: only our STA calls this, after the picker releases its owner.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0) };
    }
}

pub(crate) fn pick_desktop(cancelled: impl Fn() -> bool) -> Result<Option<Source>, Error> {
    pick_on(cancelled, None)
}

fn pick_on(cancelled: impl Fn() -> bool, console: Option<HWND>) -> Result<Option<Source>, Error> {
    if cancelled() {
        return Ok(None);
    }
    // SAFETY: the picker thread initializes itself, balances success even
    // on error, and never lends its apartment guard to another thread.
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    let _sta = Sta;
    if !GraphicsCaptureSession::IsSupported()? {
        return Err(Error::Unsupported);
    }
    let host;
    let owner = match console {
        Some(hwnd) => hwnd,
        None => {
            host = Host::open()?;
            if !host.ready(&cancelled)? {
                return Ok(None);
            }
            host.0
        }
    };
    let picker = GraphicsCapturePicker::new()?;
    let initialize = picker.cast::<IInitializeWithWindow>()?;
    // SAFETY: the owner is live throughout the picker operation on this STA.
    unsafe { initialize.Initialize(owner)? };
    let operation = picker.PickSingleItemAsync()?;
    let mut stopping = false;
    // Windows.Foundation.AsyncStatus ABI discriminants.
    const STARTED: i32 = 0;
    const CANCELED: i32 = 2;
    while operation.Status()?.0 == STARTED {
        if (!pump()? || cancelled()) && !stopping {
            stopping = true;
            operation.Cancel()?;
        }
    }
    let result = if stopping || cancelled() || operation.Status()?.0 == CANCELED {
        Ok(None)
    } else {
        match operation.GetResults() {
            // windows-core maps a successful null interface to Error::empty().
            Err(err) if err.code() == HRESULT(0) => Ok(None),
            Err(err) => Err(err.into()),
            Ok(item) => Source::bind(item).map(Some),
        }
    };
    operation.Close()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "briefly opens an empty desktop picker owner without starting capture"]
    fn desktop_host_lives_until_release() -> Result<(), Error> {
        let host = Host::open()?;
        let window = host.0;
        // SAFETY: inspect only a host created by this test thread.
        assert!(unsafe { IsWindowVisible(window) }.as_bool());
        drop(host);
        // SAFETY: IsWindow accepts a previously valid handle.
        let alive = unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(window)) };
        assert!(!alive.as_bool());
        Ok(())
    }

    #[test]
    #[ignore = "opens the picker host and cancels without selecting any source"]
    fn desktop_selection_waits_for_cancel() -> Result<(), Error> {
        let start = std::time::Instant::now();
        let delay = std::time::Duration::from_millis(900);
        let selected = pick_desktop(|| start.elapsed() >= delay)?;
        assert!(selected.is_none());
        assert!(start.elapsed() >= delay);
        Ok(())
    }

    #[test]
    fn cancelled_before_picker_needs_no_window_or_device() -> Result<(), Error> {
        assert!(pick(|| true)?.is_none());
        assert!(pick_desktop(|| true)?.is_none());
        Ok(())
    }
}
