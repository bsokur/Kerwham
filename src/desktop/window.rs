//! Owner-thread controls. Native buttons keep their names, focus and tab
//! behavior. The callback never borrows App, including during modal menus.
use super::*;
use windows::Win32::{
    Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    System::{LibraryLoader::GetModuleHandleW, SystemServices::*},
    UI::{
        Controls::{DRAWITEMSTRUCT, EM_SETLIMITTEXT},
        HiDpi::*,
        Input::KeyboardAndMouse::*,
    },
};

const STYLE: WINDOW_STYLE =
    WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);
pub(super) const NAV: i32 = 48;
const HEIGHT: i32 = 580 + NAV;
fn number_field(id: u16) -> bool {
    matches!(id, HISTORY | GRACE | LIMIT | LEVEL_GAME..=LEVEL_TWO)
}
pub(super) const CLASS: PCWSTR = w!("Kerwham.Settings.1");
pub(super) const COMMAND: u32 = WM_APP + 1;
pub(super) const REOPEN: u32 = WM_APP + 2;
const RESTORE: u32 = WM_APP + 3;
const POPUP: u32 = WM_APP + 4;
const CHECK_TRAY: u32 = WM_APP + 5;
pub(super) const INSPECT: u32 = WM_APP + 6;
thread_local! {
    static EXPLORER:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
    // Modal shell loops can dispatch these messages without Form::next.
    // Never allow a discovery hint to overtake a privacy stop.
    static SUSPENDED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    static INSPECTION:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: all supplied handles and DRAWITEMSTRUCT are borrowed for this
    // synchronous window message only. No pointers cross posted messages.
    // There is no shared App reference or fallible Rust user callback here.
    unsafe {
        let post = |message, cmd| {
            let _ = PostMessageW(Some(hwnd), message, WPARAM(cmd), LPARAM(0));
        };
        match msg {
            WM_PAINT => return theme::paint(hwnd),
            WM_ERASEBKGND => return LRESULT(1),
            WM_DRAWITEM if lp.0 != 0 && wp.0 != 0 => {
                return theme::button(&*(lp.0 as *const DRAWITEMSTRUCT));
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                return theme::colors(
                    HDC(wp.0 as *mut _),
                    HWND(lp.0 as *mut _),
                    msg == WM_CTLCOLOREDIT,
                );
            }
            WM_SIZE if wp.0 == SIZE_MINIMIZED as usize => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                post(CHECK_TRAY, 0);
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                post(CHECK_TRAY, 0);
            }
            WM_POWERBROADCAST | WM_WTSSESSION_CHANGE if crate::controls::privacy(msg, wp.0) => {
                let _ = SUSPENDED.try_with(|v| v.set(true));
                post(WM_NULL, 0);
                return LRESULT(1);
            }
            INSPECT => {
                let _ = INSPECTION.try_with(|v| v.set(true));
            }
            WM_COMMAND => {
                let id = wp.0 as u16;
                let code = (wp.0 >> 16) as u32;
                if lp.0 != 0 && (code == BN_CLICKED || (code == EN_CHANGE && number_field(id))) {
                    post(COMMAND, usize::from(id));
                }
            }
            tray::CALLBACK if (lp.0 as u32 >> 16) == 1 => match lp.0 as u16 as u32 {
                WM_CONTEXTMENU => post(POPUP, 0),
                Shell::NIN_SELECT | Shell::NIN_BALLOONUSERCLICK | WM_LBUTTONDBLCLK => {
                    post(REOPEN, 0)
                }
                n if n == Shell::NIN_SELECT | Shell::NINF_KEY => post(REOPEN, 0),
                _ => {}
            },
            n if n >= 0xc000 && EXPLORER.try_with(|m| m.get() == n).unwrap_or(false) => {
                post(RESTORE, 0)
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

pub(super) enum Action {
    Measure,
    Inspect,
    Suspend,
    Command(u16),
    Menu,
    Show,
    Restore,
    Hide,
    Tick,
    Quit,
}

struct Class(HINSTANCE);
impl Drop for Class {
    fn drop(&mut self) {
        // SAFETY: registered by this thread, after any window was destroyed.
        unsafe {
            let _ = UnregisterClassW(CLASS, Some(self.0));
        }
    }
}

pub(super) struct Form {
    pub(super) hwnd: HWND,
    _class: Class,
    fonts: theme::Fonts,
    dpi: i32,
}
impl Drop for Form {
    fn drop(&mut self) {
        // SAFETY: destroying the parent first also destroys child windows
        // and any timers, before class and fonts are released.
        unsafe {
            let _ =
                windows::Win32::System::RemoteDesktop::WTSUnRegisterSessionNotification(self.hwnd);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl Form {
    pub(super) fn new() -> Result<Self, Error> {
        // SAFETY: class name/procedure have static lifetimes. The module is
        // borrowed. Guard each allocation before any later fallible operation.
        unsafe {
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                hInstance: module,
                lpszClassName: CLASS,
                lpfnWndProc: Some(procedure),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Native::from_thread().into());
            }
            let class = Class(module);
            let restart = RegisterWindowMessageW(w!("TaskbarCreated"));
            if restart == 0 {
                return Err(Native::from_thread().into());
            }
            EXPLORER.set(restart);
            INSPECTION.set(false);
            SUSPENDED.set(false);
            let mut work = RECT::default();
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&raw mut work).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
            let (width, height) = (work.right - work.left, work.bottom - work.top);
            let dpi = (GetDpiForSystem() as i32)
                .min((width - 24) * 96 / WIDTH)
                .min((height - 64) * 96 / HEIGHT)
                .clamp(72, 384);
            let fonts = theme::Fonts::new(dpi)?;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scale(WIDTH, dpi),
                bottom: scale(HEIGHT, dpi),
            };
            AdjustWindowRectExForDpi(
                &mut r,
                STYLE,
                false,
                WINDOW_EX_STYLE::default(),
                GetDpiForSystem(),
            )?;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!("Kerwham  ·  Settings"),
                STYLE,
                work.left + (width - w) / 2,
                work.top + (height - h) / 2,
                w,
                h,
                None,
                None,
                Some(module),
                None,
            )?;
            let form = Self {
                hwnd,
                _class: class,
                fonts,
                dpi,
            };
            let dark = 1i32;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                4,
            );
            form.controls()?;
            use windows::Win32::System::RemoteDesktop::*;
            WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)?;
            Ok(form)
        }
    }

    fn controls(&self) -> Result<(), Error> {
        let label =
            |id, text, x, y, w, h, font| self.child(id, text, [x, y, w, h], font, Kind::Text);
        let button = |id, text, x, y, w, h| self.child(id, text, [x, y, w, h], 0, Kind::Button);
        label(NAME, "Kerwham", 26, 14, 226, 36, 3)?;
        label(TAG, "Keep the chaos.", 27, 51, 230, 22, 1)?;
        button(START, "Choose window", 607, 25, 177, 42)?;
        button(VIDEO, "Save clip", 285, 25, 145, 42)?;
        button(AUDIO, "Save sound", 440, 25, 157, 42)?;
        label(STATUS, "Capture off", 44, 97, 300, 23, 2)?;
        label(SOURCE, "", 353, 99, 410, 23, 0)?;
        label(INPUTS, "", 44, 125, 716, 20, 1)?;
        button(RECORDING, "Recording", 24, 164, 120, 36)?;
        button(MIXER, "Audio mixer", 152, 164, 120, 36)?;
        button(STORAGE, "Storage", 280, 164, 120, 36)?;
        button(ADVANCED, "Advanced", 408, 164, 120, 36)?;
        button(GAMES, "Games", 536, 164, 120, 36)?;
        button(DIAGNOSTICS, "Diagnostics", 664, 164, 120, 36)?;
        label(210, "Record audio", 44, 185, 334, 26, 2)?;
        label(211, "Default playback mix", 432, 185, 334, 26, 2)?;
        label(
            212,
            "Each input keeps its original track and level.",
            44,
            214,
            334,
            22,
            1,
        )?;
        label(
            213,
            "Volume 0–200%   ·   Peak protection on",
            432,
            214,
            334,
            22,
            1,
        )?;
        for source in Source::ALL {
            let i = source as u16;
            let y = 237 + i32::from(i) * 35;
            button(APP_GAME + i, "", 44, y, 332, 30)?;
            button(MIX_GAME + i, "", 432, y, 154, 30)?;
            label(214 + i, "Volume %", 604, y + 4, 80, 24, 0)?;
            self.child(LEVEL_GAME + i, "", [688, y + 1, 76, 28], 0, Kind::Number)?;
        }
        label(166, "Process and GPU", 44, 185, 330, 26, 2)?;
        label(167, "Media", 432, 185, 330, 26, 2)?;
        for (i, &id) in ROWS.iter().enumerate() {
            label(
                id,
                "",
                if (7..14).contains(&i) { 432 } else { 44 },
                214 + (if i >= 14 { i - 7 } else { i % 7 }) as i32 * 22,
                334,
                21,
                1,
            )?;
        }
        button(EXPORT, "Save redacted report", 432, 370, 332, 34)?;
        label(159, "Startup", 44, 185, 330, 26, 2)?;
        button(SIGN_IN, "Start at sign-in", 44, 221, 332, 34)?;
        button(AUTO, "Record approved games", 44, 265, 332, 34)?;
        label(WATCH_STATUS, "", 44, 316, 332, 24, 1)?;
        button(RESUME, "Resume automatic detection", 44, 367, 332, 36)?;
        label(160, "Approved games", 432, 185, 330, 26, 2)?;
        button(REMEMBER, "Remember this game", 432, 221, 332, 34)?;
        button(REVIEW, "Review or revoke", 432, 265, 332, 34)?;
        label(
            161,
            "Choose a game window first to remember it.",
            432,
            315,
            332,
            21,
            1,
        )?;
        label(162, "Approvals are saved on this PC.", 432, 339, 332, 21, 1)?;
        label(
            163,
            "Revoking stops capture and clears history.",
            432,
            366,
            332,
            21,
            1,
        )?;
        label(164, "Both switches apply immediately.", 44, 340, 332, 20, 1)?;
        label(147, "Hardware H.264", 44, 185, 330, 26, 2)?;
        button(PRESET, "Preset", 44, 221, 332, 34)?;
        button(HEIGHT_CHOICE, "Size", 44, 265, 160, 34)?;
        button(FPS, "Frame rate", 216, 265, 160, 34)?;
        button(BITRATE, "Video bitrate", 44, 309, 332, 34)?;
        label(
            148,
            "Changing an individual value selects Custom.",
            44,
            354,
            334,
            21,
            1,
        )?;
        label(PREVIEW, "", 44, 382, 334, 22, 1)?;
        label(149, "Encoder overload", 432, 185, 330, 26, 2)?;
        button(ADAPTIVE, "Auto 60 → 30 fps", 432, 221, 332, 34)?;
        label(
            150,
            "A rate change clears replay history.",
            432,
            273,
            332,
            22,
            0,
        )?;
        label(
            151,
            "After 10 s of sustained skips, restart at 30 fps.",
            432,
            305,
            332,
            22,
            1,
        )?;
        label(
            152,
            "Use Economy to fit a longer replay in memory.",
            432,
            367,
            332,
            24,
            1,
        )?;
        label(134, "Folder budget", 44, 185, 330, 26, 2)?;
        label(135, "Limit in GiB (0 for unlimited)", 44, 229, 247, 22, 0)?;
        self.child(LIMIT, "", [300, 225, 76, 28], 0, Kind::Number)?;
        label(
            136,
            "Counts MP4, M4A, WAV and MP3 files.",
            44,
            267,
            330,
            22,
            1,
        )?;
        label(
            137,
            "New saves stop at the limit. No auto-delete.",
            44,
            291,
            336,
            22,
            1,
        )?;
        label(USAGE, "", 44, 330, 330, 24, 0)?;
        button(RESCAN, "Refresh usage", 44, 367, 332, 36)?;
        label(138, "Save confirmation", 432, 185, 330, 26, 2)?;
        button(CHIME, "Success sound", 432, 225, 332, 36)?;
        label(
            139,
            "Play a Windows sound after a verified save.",
            432,
            282,
            332,
            22,
            1,
        )?;
        label(
            140,
            "Open the gallery below to review clips.",
            432,
            330,
            332,
            22,
            1,
        )?;
        label(20, "Replay", 44, 185, 320, 26, 2)?;
        label(
            DETAIL,
            "Standard    /    1080p   ·   60 fps   ·   10 Mb/s",
            44,
            215,
            333,
            22,
            1,
        )?;
        label(21, "History (15–300 s)", 44, 251, 240, 24, 0)?;
        self.child(HISTORY, "", [300, 248, 76, 28], 0, Kind::Number)?;
        label(22, "Crash recovery (0–60 s)", 44, 291, 250, 24, 0)?;
        self.child(GRACE, "", [300, 288, 76, 28], 0, Kind::Number)?;
        label(ESTIMATE, "", 44, 330, 334, 24, 1)?;
        button(VKEY, "Clip key", 44, 367, 160, 36)?;
        button(AKEY, "Sound key", 216, 367, 160, 36)?;
        label(23, "Audio tracks", 432, 185, 316, 26, 2)?;
        label(
            HINT,
            "Game audio can include in-game voices.",
            432,
            211,
            333,
            20,
            1,
        )?;
        label(
            NOTE,
            "Save settings to remember voice inputs.",
            432,
            231,
            334,
            20,
            1,
        )?;
        button(GAME, "Game audio", 432, 253, 160, 32)?;
        button(DISCORD, "Discord", 604, 253, 160, 32)?;
        button(MIC, "Microphone", 432, 291, 332, 32)?;
        button(
            MIX_DISCORD,
            "Include Discord in default mix",
            432,
            329,
            332,
            32,
        )?;
        button(TRACK, "Save sound from", 432, 367, 332, 36)?;
        label(24, "Clips folder", 44, 445, 412, 24, 0)?;
        label(PATH_TEXT, "", 44, 473, 335, 22, 1)?;
        button(BROWSE, "Change…", 388, 451, 106, 36)?;
        button(OPEN, "Open folder", 504, 451, 120, 36)?;
        button(GALLERY, "Open gallery", 634, 451, 130, 36)?;
        label(NOTICE, "", 26, 520, 565, 55, 1)?;
        button(APPLY, "Save settings", 607, 521, 177, 40)?;
        Ok(())
    }
    fn child(
        &self,
        id: u16,
        text: &str,
        rect: [i32; 4],
        font: usize,
        kind: Kind,
    ) -> Result<(), Error> {
        let (class, style) = match kind {
            Kind::Text => (
                w!("STATIC"),
                WINDOW_STYLE(
                    SS_NOPREFIX.0
                        | match id {
                            NOTICE => 0,
                            PATH_TEXT => SS_PATHELLIPSIS.0,
                            _ => SS_ENDELLIPSIS.0,
                        },
                ),
            ),
            Kind::Button => (w!("BUTTON"), WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32)),
            Kind::Number => (
                w!("EDIT"),
                WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_CENTER | ES_NUMBER) as u32),
            ),
        };
        let [x, y, w, h] = rect;
        let [x, y, w, h] =
            [x, if y >= 168 { y + NAV } else { y }, w, h].map(|value| scale(value, self.dpi));
        // SAFETY: system classes copy strings. For child windows HMENU denotes
        // a numeric ID. Owned by the parent with a stable font for its lifetime.
        unsafe {
            let child = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(text),
                style | WS_CHILD | WS_VISIBLE,
                x,
                y,
                w,
                h,
                Some(self.hwnd),
                Some(HMENU(usize::from(id) as *mut _)),
                None,
                None,
            )?;
            self.fonts.assign(child, font);
            if matches!(kind, Kind::Number) {
                SendMessageW(child, EM_SETLIMITTEXT, Some(WPARAM(3)), None);
            }
        }
        Ok(())
    }
    pub(super) fn page(&self, page: u16) -> Result<(), Error> {
        for &(id, children) in PAGES {
            let selected = page == id;
            let tab = self.control(id)?;
            // SAFETY: only a scalar flag on the owner-drawn child, never a
            // pointer. Hidden controls are excluded from tab navigation.
            unsafe {
                SetWindowLongPtrW(tab, GWLP_USERDATA, isize::from(selected));
                let _ = InvalidateRect(Some(tab), None, false);
                for &child in children {
                    let _ = ShowWindow(
                        self.control(child)?,
                        if selected { SW_SHOWNA } else { SW_HIDE },
                    );
                }
            }
        }
        Ok(())
    }
    pub(super) fn control(&self, id: u16) -> Result<HWND, Error> {
        // SAFETY: borrowed child valid until form destruction.
        Ok(unsafe { GetDlgItem(Some(self.hwnd), i32::from(id))? })
    }
    pub(super) fn text(&self, id: u16, text: &str) -> Result<(), Error> {
        let c = self.control(id)?;
        // SAFETY: the child copies the string synchronously. All controls
        // belong to this UI thread. No application borrow in the procedure.
        unsafe {
            SetWindowTextW(c, &HSTRING::from(text))?;
            let _ = InvalidateRect(Some(c), None, false);
        }
        Ok(())
    }
    pub(super) fn enable(&self, id: u16, value: bool) -> Result<(), Error> {
        let c = self.control(id)?;
        // SAFETY: synchronous, only a valid child window on this thread.
        unsafe {
            let _ = EnableWindow(c, value);
        }
        Ok(())
    }
    pub(super) fn number(&self, id: u16) -> Result<u16, Error> {
        let mut buf = [0_u16; 8];
        let edit = self.control(id)?;
        // SAFETY: fixed-size output borrowed for a single synchronous read.
        let len = unsafe { GetWindowTextW(edit, &mut buf) };
        String::from_utf16_lossy(&buf[..len as usize])
            .parse()
            .map_err(|_| {
                Error::Settings(if matches!(id, LEVEL_GAME..=LEVEL_TWO) {
                    "In Audio mixer, enter whole percentages from 0 to 200."
                } else {
                    "Enter whole numbers for history, recovery and storage."
                })
            })
    }
    pub(super) fn show(&self) {
        // SAFETY: Only ever restore and foreground our own form.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
            if let Ok(c) = self.control(START) {
                let _ = SetFocus(Some(c));
            }
        }
    }
    pub(super) fn timer(&self, active: bool) -> Result<(), Error> {
        // SAFETY: window-scoped timer with no native callback. The sole
        // receiver is this thread. No polling timer is needed when idle.
        unsafe {
            if active {
                if SetTimer(Some(self.hwnd), 1, 150, None) == 0 {
                    return Err(Native::from_thread().into());
                }
            } else {
                let _ = KillTimer(Some(self.hwnd), 1);
            }
        }
        Ok(())
    }
    pub(super) fn diagnostics_timer(&self, active: bool) -> Result<(), Error> {
        // SAFETY: distinct window-scoped ID, no native callback. Destroying
        // the owner also removes any remaining timer.
        unsafe {
            if active {
                if SetTimer(Some(self.hwnd), 2, 1000, None) == 0 {
                    return Err(Native::from_thread().into());
                }
            } else {
                let _ = KillTimer(Some(self.hwnd), 2);
            }
        }
        Ok(())
    }
    pub(super) fn next(&self) -> Result<Action, Error> {
        let mut msg = MSG::default();
        loop {
            if SUSPENDED.replace(false) {
                INSPECTION.set(false);
                return Ok(Action::Suspend);
            }
            if INSPECTION.replace(false) {
                return Ok(Action::Inspect);
            }
            // SAFETY: this thread owns the queue and its stack MSG. Dispatch
            // is deliberately outside the application state machine.
            unsafe {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => return Err(Native::from_thread().into()),
                    0 => return Ok(Action::Quit),
                    _ => {}
                }
                if msg.hwnd == self.hwnd {
                    match msg.message {
                        REOPEN => return Ok(Action::Show),
                        COMMAND => return Ok(Action::Command(msg.wParam.0 as u16)),
                        RESTORE => return Ok(Action::Restore),
                        CHECK_TRAY => return Ok(Action::Hide),
                        INSPECT => {
                            INSPECTION.set(true);
                            continue;
                        }
                        POPUP => return Ok(Action::Menu),
                        WM_TIMER if msg.wParam.0 == 1 => return Ok(Action::Tick),
                        WM_TIMER if msg.wParam.0 == 2 => return Ok(Action::Measure),
                        _ => {}
                    }
                }
                if msg.message == WM_KEYDOWN {
                    if msg.wParam.0 == usize::from(VK_Q.0)
                        && GetKeyState(i32::from(VK_CONTROL.0)) < 0
                    {
                        return Ok(Action::Command(QUIT));
                    }
                    if msg.wParam.0 == usize::from(VK_ESCAPE.0) {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                        return Ok(Action::Hide);
                    }
                    if msg.wParam.0 == usize::from(VK_RETURN.0)
                        && GetParent(msg.hwnd).ok() == Some(self.hwnd)
                    {
                        let id = GetDlgCtrlID(msg.hwnd) as u16;
                        return Ok(Action::Command(if number_field(id) { APPLY } else { id }));
                    }
                }
                if !IsDialogMessageW(self.hwnd, &msg).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}
enum Kind {
    Text,
    Button,
    Number,
}
