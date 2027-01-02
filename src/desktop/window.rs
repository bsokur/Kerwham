//! Owner-thread controls. Native buttons keep their names, focus and tab
//! behavior. The callback never borrows App, including during modal menus.
#[path = "choices.rs"]
pub(super) mod choices;
mod dropdown;
mod layout;
#[cfg(test)]
mod tests;
use super::*;
use choices::{ID as DROPDOWN, repeated_activation};
pub(super) use layout::{fields, number_box};
use windows::Win32::{
    Graphics::Dwm::{
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        DwmSetWindowAttribute,
    },
    System::{
        LibraryLoader::GetModuleHandleW, SystemInformation::GetTickCount64, SystemServices::*,
    },
    UI::{
        Controls::{
            DRAWITEMSTRUCT, EM_SETLIMITTEXT, MEASUREITEMSTRUCT, ODT_LISTBOX, WM_MOUSELEAVE,
        },
        HiDpi::*,
        Input::KeyboardAndMouse::*,
    },
};

const STYLE: WINDOW_STYLE =
    WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);
const HEIGHT: i32 = 670;
pub(super) const HEADER_HEIGHT: i32 = 74;
const TABS: [(u16, &str); 6] = [
    (RECORDING, "Recording"),
    (MIXER, "Audio mixer"),
    (STORAGE, "Storage"),
    (ADVANCED, "Advanced"),
    (GAMES, "Games"),
    (DIAGNOSTICS, "Diagnostics"),
];

pub(super) fn adjacent_page(page: u16, reverse: bool) -> u16 {
    let n = TABS.len();
    let index = TABS.iter().position(|&(id, _)| id == page).unwrap_or(0);
    TABS[(index + if reverse { n - 1 } else { 1 }) % n].0
}
fn number_field(id: u16) -> bool {
    matches!(id, HISTORY | GRACE | LIMIT | LEVEL_GAME..=LEVEL_TWO)
}

pub(super) fn visible_in_mode(id: u16, system: bool) -> bool {
    match id {
        SYSTEM_SCOPE | SYSTEM_MIX => system,
        APP_DISCORD..=APP_TWO | MIX_PRESET..=MIX_TWO | LEVEL_PRESET..=LEVEL_TWO | 216..=218 => {
            !system
        }
        _ => true,
    }
}
pub(super) const CLASS: PCWSTR = w!("Kerwham.Settings.1");
pub(super) const COMMAND: u32 = WM_APP + 1;
pub(super) const REOPEN: u32 = WM_APP + 2;
const POPUP: u32 = WM_APP + 4;
const CHECK_TRAY: u32 = WM_APP + 5;
pub(super) const INSPECT: u32 = WM_APP + 6;
const SAVED_TIMER: usize = 4;
const SAVED_MS: u32 = 1500;

fn save_label(recording: bool) -> &'static str {
    if recording {
        "Save replay length"
    } else {
        "Save settings"
    }
}

thread_local! {
    static EXPLORER:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
    // Modal shell loops can dispatch these messages without Form::next.
    // Never allow a discovery hint to overtake a privacy stop.
    static SUSPENDED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    static INSPECTION:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    static RESTORE_TRAY:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    static GENERATION:std::cell::Cell<isize>=const{std::cell::Cell::new(0)};
    static APPLY_GENERATION:std::cell::Cell<isize>=const{std::cell::Cell::new(0)};
}

fn layout_dpi(hwnd: HWND) -> i32 {
    let mut bounds = RECT::default();
    // SAFETY: the layout and frame use the same fixed client size.
    unsafe {
        let _ = GetClientRect(hwnd, &mut bounds);
    }
    (bounds.right * 96 + WIDTH / 2) / WIDTH
}

fn field_rect(hwnd: HWND, id: u16) -> RECT {
    theme::rect(number_box(id), layout_dpi(hwnd))
}

fn hit_test(hwnd: HWND, lp: LPARAM) -> LRESULT {
    // Screen coordinates are signed on monitors left of or above the primary.
    let mut point = POINT {
        x: lp.0 as i16 as i32,
        y: (lp.0 >> 16) as i16 as i32,
    };
    // SAFETY: the parent is live for WM_NCHITTEST. Both queries use a
    // stack point. The child handle is compared only, never retained.
    unsafe {
        if ScreenToClient(hwnd, &mut point).as_bool()
            && (0..scale(HEADER_HEIGHT, layout_dpi(hwnd))).contains(&point.y)
            && ChildWindowFromPointEx(hwnd, point, CWP_SKIPINVISIBLE) == hwnd
        {
            // The title and gaps drag. Even disabled save buttons remain
            // client areas, so clicking them can never move the window.
            return LRESULT(HTCAPTION as isize);
        }
    }
    LRESULT(HTCLIENT as isize)
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the supplied handles, DRAWITEMSTRUCT and MEASUREITEMSTRUCT
    // are borrowed only during the matching synchronous control messages.
    // No pointers cross posted messages.
    // There is no shared App reference or fallible Rust user callback here.
    unsafe {
        let post = |message, cmd| {
            let _ = PostMessageW(Some(hwnd), message, WPARAM(cmd), LPARAM(0));
        };
        match msg {
            // Keep WS_CAPTION and the real title for shell integration and
            // Alt+Space. Leave the entire proposed rectangle to the client.
            WM_NCCALCSIZE => return LRESULT(0),
            WM_NCHITTEST => return hit_test(hwnd, lp),
            WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, wp, LPARAM(-1)),
            WM_PAINT => return theme::paint(hwnd),
            WM_ERASEBKGND => return LRESULT(1),
            WM_MEASUREITEM if wp.0 == usize::from(DROPDOWN) && lp.0 != 0 => {
                let item = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
                if item.CtlType == ODT_LISTBOX {
                    item.itemHeight = scale(choices::ROW, layout_dpi(hwnd)) as u32;
                    return LRESULT(1);
                }
            }
            WM_DRAWITEM if lp.0 != 0 && wp.0 != 0 => {
                let item = &*(lp.0 as *const DRAWITEMSTRUCT);
                if item.CtlType == ODT_LISTBOX && wp.0 == usize::from(DROPDOWN) {
                    return theme::choice(item);
                }
                return theme::draw(item);
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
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
            WM_LBUTTONDOWN => {
                // The EDIT owns the caret. Let the entire surrounding well
                // accept clicks without intercepting native text selection.
                let point = POINT {
                    x: lp.0 as i16 as i32,
                    y: (lp.0 >> 16) as i16 as i32,
                };
                for &id in fields(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u16) {
                    if PtInRect(&field_rect(hwnd, id), point).as_bool()
                        && let Ok(edit) = GetDlgItem(Some(hwnd), i32::from(id))
                        && IsWindowEnabled(edit).as_bool()
                    {
                        let _ = SetFocus(Some(edit));
                        break;
                    }
                }
            }
            WM_COMMAND => {
                let id = wp.0 as u16;
                let code = (wp.0 >> 16) as u32;
                if id == DROPDOWN {
                    if code == LBN_KILLFOCUS {
                        post(WM_NULL, 0);
                    }
                    return LRESULT(0);
                }
                if number_field(id) && matches!(code, EN_SETFOCUS | EN_KILLFOCUS) {
                    let _ = InvalidateRect(Some(hwnd), Some(&field_rect(hwnd, id)), false);
                }
                if code == BN_CLICKED
                    && lp.0 != 0
                    && let Ok(c) = GetDlgItem(Some(hwnd), i32::from(id))
                {
                    // A modal menu can consume the pending leave notification.
                    let flags = GetWindowLongPtrW(c, GWLP_USERDATA);
                    if flags & 2 != 0 {
                        SetWindowLongPtrW(c, GWLP_USERDATA, flags & !2);
                        let _ = InvalidateRect(Some(c), None, false);
                    }
                }
                if lp.0 != 0 && (code == BN_CLICKED || (code == EN_CHANGE && number_field(id))) {
                    let counter = if id == APPLY {
                        &APPLY_GENERATION
                    } else {
                        &GENERATION
                    };
                    let _ = counter.try_with(|generation| {
                        let _ = PostMessageW(
                            Some(hwnd),
                            COMMAND,
                            WPARAM(id.into()),
                            LPARAM(generation.get()),
                        );
                    });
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
                // A shell dialog may consume the wakeup. Retain the work
                // until the main loop can safely borrow the tray again.
                let _ = RESTORE_TRAY.try_with(|pending| pending.set(true));
                post(WM_NULL, 0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

pub(super) enum Action {
    Measure,
    Inspect,
    Settled,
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
    stopped_at: std::cell::Cell<Option<u64>>,
    saved: std::cell::Cell<Option<(u64, &'static str)>>,
    _class: Class,
    _icons: theme::Icons,
    fonts: palette::Fonts,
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
            RESTORE_TRAY.set(false);
            GENERATION.set(0);
            let mut work = RECT::default();
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&raw mut work).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
            let (width, height) = (work.right - work.left, work.bottom - work.top);
            let dpi = (GetDpiForSystem() as i32)
                .min((width - 8) * 96 / WIDTH)
                .min((height - 8) * 96 / HEIGHT)
                .clamp(72, 384);
            let fonts = palette::Fonts::new(dpi)?;
            let icons = theme::Icons::new(dpi, &fonts)?;
            let (w, h) = (scale(WIDTH, dpi), scale(HEIGHT, dpi));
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
                stopped_at: std::cell::Cell::new(None),
                saved: std::cell::Cell::new(None),
                _class: class,
                fonts,
                _icons: icons,
                dpi,
            };
            let dark = 1i32;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                4,
            );
            let corners = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corners).cast(),
                size_of_val(&corners) as u32,
            );
            form.controls()?;
            use windows::Win32::System::RemoteDesktop::*;
            WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)?;
            Ok(form)
        }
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
            Kind::Graphic => (w!("STATIC"), WINDOW_STYLE(SS_OWNERDRAW.0)),
            Kind::Text => (
                w!("STATIC"),
                WINDOW_STYLE(
                    SS_NOPREFIX.0
                        | match id {
                            NOTICE | NOTE | SYSTEM_SCOPE | SYSTEM_MIX => 0,
                            SOURCE => SS_RIGHT.0 | SS_ENDELLIPSIS.0,
                            _ => SS_ENDELLIPSIS.0,
                        },
                ),
            ),
            Kind::Button => (w!("BUTTON"), WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32)),
            Kind::Number => (
                w!("EDIT"),
                WS_TABSTOP | WINDOW_STYLE((ES_CENTER | ES_NUMBER) as u32),
            ),
        };
        let [x, y, w, h] = rect.map(|v| scale(v, self.dpi));
        let style = if PAGES.iter().any(|&(_, children)| children.contains(&id)) {
            style
        } else {
            style | WS_VISIBLE
        };
        // SAFETY: system classes copy strings. For child windows HMENU denotes
        // a numeric ID. Owned by the parent with a stable font for its lifetime.
        unsafe {
            let child = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(text),
                style | WS_CHILD | WS_CLIPSIBLINGS,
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
    pub(super) fn page(&self, page: u16, system: bool) -> Result<(), Error> {
        // SAFETY: the form stores only its page ID. Each button owns two
        // scalar bits for selection and hover. No pointers cross messages.
        unsafe {
            let old = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as u16;
            if page == old && page != MIXER {
                return Ok(());
            }
            let focus = Some(GetFocus())
                .filter(|c| !c.is_invalid())
                .filter(|&c| GetParent(c).ok() == Some(self.hwnd))
                .map(|c| GetDlgCtrlID(c) as u16);
            if focus.is_some_and(|id| {
                TABS.iter().any(|t| t.0 == id)
                    || PAGES
                        .iter()
                        .any(|&(owner, ids)| owner == old && ids.contains(&id))
            }) {
                let _ = SetFocus(Some(self.control(page)?));
            }
            // Resolve all fallible lookups before taking ownership of the
            // HDWP. DeferWindowPos consumes it even on failure. Windows
            // applies both visibility changes together at EndDeferWindowPos.
            let mut changes = Vec::with_capacity(48);
            for (id, show) in [(old, SWP_HIDEWINDOW), (page, SWP_SHOWWINDOW)] {
                if page == old && show == SWP_HIDEWINDOW {
                    continue;
                }
                for &(_, ids) in PAGES.iter().filter(|(owner, _)| *owner == id) {
                    for &child in ids {
                        let show = if visible_in_mode(child, system) {
                            show
                        } else {
                            SWP_HIDEWINDOW
                        };
                        changes.push((self.control(child)?, show));
                    }
                }
            }
            let mut batch = BeginDeferWindowPos(changes.len() as i32)?;
            for (child, show) in changes {
                batch = DeferWindowPos(
                    batch,
                    child,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | show,
                )?;
            }
            EndDeferWindowPos(batch)?;
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, page as isize);
            for id in [old, page] {
                if id != 0 {
                    let tab = self.control(id)?;
                    SetWindowLongPtrW(tab, GWLP_USERDATA, isize::from(page == id));
                    let _ = InvalidateRect(Some(tab), None, false);
                }
            }
            // Include the padding and borders around native edit controls.
            let rect = theme::rect([26, 210, 868, 296], self.dpi);
            let _ = InvalidateRect(Some(self.hwnd), Some(&rect), false);
        }
        Ok(())
    }
    pub(super) fn control(&self, id: u16) -> Result<HWND, Error> {
        // SAFETY: borrowed child valid until form destruction.
        Ok(unsafe { GetDlgItem(Some(self.hwnd), i32::from(id))? })
    }

    pub(super) fn apply_mode(&self, recording: bool) -> Result<(), Error> {
        // A replay length click must never become a full settings save if the
        // recording ends between pressing the button and handling its command.
        let button = self.control(APPLY)?;
        // SAFETY: cancel a pending press on this thread's own button.
        unsafe { SendMessageW(button, WM_CANCELMODE, None, None) };
        APPLY_GENERATION.set(APPLY_GENERATION.get().wrapping_add(1));
        self.clear_saved()?;
        self.text(APPLY, save_label(recording))
    }

    pub(super) fn show_saved(&self, recording: bool) -> Result<(), Error> {
        self.enable(APPLY, false)?;
        // SAFETY: owner-thread timer independent of capture, scans and detection.
        // If Windows cannot arm it, keep the normal label and the save notice.
        unsafe {
            let start = GetTickCount64();
            if SetTimer(Some(self.hwnd), SAVED_TIMER, SAVED_MS, None) != 0 {
                self.saved.set(Some((start, save_label(recording))));
                self.text(APPLY, "Saved")?;
            }
        }
        Ok(())
    }

    pub(super) fn clear_saved(&self) -> Result<(), Error> {
        if let Some((_, label)) = self.saved.take() {
            // SAFETY: the form owns this timer until the window is destroyed.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), SAVED_TIMER);
            }
            self.text(APPLY, label)?;
        }
        Ok(())
    }

    pub(super) fn text(&self, id: u16, text: &str) -> Result<(), Error> {
        let c = self.control(id)?;
        // SAFETY: the child copies the string synchronously. All controls
        // belong to this UI thread. No application borrow in the procedure.
        unsafe {
            SetWindowTextW(c, &HSTRING::from(text))?;
            if matches!(id, STATUS | INPUTS | PATH_TEXT | APPLY) {
                let _ = InvalidateRect(Some(c), None, false);
            }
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
    pub(super) fn caption_command(&self, minimize: bool) {
        let command = if minimize { SC_MINIMIZE } else { SC_CLOSE };
        // SAFETY: scalar-only system command to this STA's own live form.
        // WM_SIZE and WM_CLOSE still hide it and request the tray check.
        unsafe {
            SendMessageW(
                self.hwnd,
                WM_SYSCOMMAND,
                Some(WPARAM(command as usize)),
                None,
            );
        }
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
    pub(super) fn settle_timer(&self, active: bool) -> Result<(), Error> {
        // SAFETY: owner-thread timer with no callback. It repeats only while
        // waiting for saved audio. Any stop disarms it. Stale ticks cannot arm.
        unsafe {
            if active {
                if SetTimer(Some(self.hwnd), 3, 750, None) == 0 {
                    return Err(Native::from_thread().into());
                }
            } else {
                let _ = KillTimer(Some(self.hwnd), 3);
            }
        }
        Ok(())
    }
    fn privacy_pending(&self) -> bool {
        // A posted lock can sit behind a click and a benign session change.
        // Check on admission only. Bound each burst like the recorder MTA.
        if SUSPENDED.get() {
            return true;
        }
        let mut message = MSG::default();
        // SAFETY: dispatch only this STA's session and power notifications.
        // WM_QUIT bypasses filters and must reach the outer loop.
        unsafe {
            for id in [WM_WTSSESSION_CHANGE, WM_POWERBROADCAST] {
                for n in 0..16 {
                    if !PeekMessageW(&mut message, Some(self.hwnd), id, id, PM_REMOVE).as_bool() {
                        break;
                    }
                    if message.message == WM_QUIT {
                        PostQuitMessage(message.wParam.0 as i32);
                        return true;
                    }
                    DispatchMessageW(&message);
                    if n == 15 {
                        // An unexamined backlog cannot authorize capture.
                        SUSPENDED.set(true);
                    }
                    if SUSPENDED.get() {
                        return true;
                    }
                }
            }
        }
        SUSPENDED.get()
    }

    // Pause and Resume share a button. A pause queued before a lock must not
    // turn into a fresh resume when the owner disarms the watcher first.
    pub(super) fn command_allowed(&self, id: u16, posted: Option<isize>) -> bool {
        if id == APPLY {
            return posted.is_none_or(|generation| generation == APPLY_GENERATION.get());
        }
        !capture_command(id)
            || (posted.is_none_or(|generation| generation == GENERATION.get())
                && !self.privacy_pending())
    }

    // A sent lock can overtake a queued key or click before the button has
    // even produced BN_CLICKED. A generation on COMMAND alone cannot date it.
    fn stale_activation(&self, msg: &MSG) -> bool {
        let Some(stop) = self.stopped_at.get() else {
            return false;
        };
        let id = match msg.message {
            WM_COMMAND if msg.hwnd == self.hwnd => msg.wParam.0 as u16,
            WM_KEYDOWN | WM_KEYUP | WM_CHAR
                if msg.wParam.0 != usize::from(VK_RETURN.0)
                    && msg.wParam.0 != usize::from(VK_SPACE.0) =>
            {
                return false;
            }
            WM_KEYDOWN | WM_KEYUP | WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
            | BM_CLICK => {
                // SAFETY: only inspect the borrowed message target. No
                // pointer from the message is dereferenced.
                unsafe {
                    if GetParent(msg.hwnd).ok() != Some(self.hwnd) {
                        return false;
                    }
                    GetDlgCtrlID(msg.hwnd) as u16
                }
            }
            _ => return false,
        };
        // SAFETY: reading system uptime takes no pointers or resources.
        capture_command(id) && queued_at_or_before(msg.time, stop, unsafe { GetTickCount64() })
    }

    // A stop can overtake a queued click or a button halfway through a
    // press. Never turn that Pause into Resume or Choose window.
    pub(super) fn cancel_capture_commands(&self) {
        for id in [START, RESUME, VIDEO, AUDIO] {
            if let Ok(button) = self.control(id) {
                // SAFETY: this STA owns the button. No pointers or
                // borrowed app state cross the synchronous dispatch.
                unsafe { SendMessageW(button, WM_CANCELMODE, None, None) };
            }
        }
        GENERATION.set(GENERATION.get().wrapping_add(1));
        // SAFETY: no parameters. Use the same uptime clock as MSG.time.
        self.stopped_at.set(Some(unsafe { GetTickCount64() }));
    }

    #[cfg(test)]
    pub(super) fn next(&self) -> Result<Action, Error> {
        self.next_with_game(None)
    }

    pub(super) fn next_with_game(
        &self,
        game: Option<std::os::windows::io::BorrowedHandle<'_>>,
    ) -> Result<Action, Error> {
        use std::os::windows::io::AsRawHandle;
        let mut msg = MSG::default();
        loop {
            if SUSPENDED.replace(false) {
                INSPECTION.set(false);
                self.cancel_capture_commands();
                return Ok(Action::Suspend);
            }
            if RESTORE_TRAY.replace(false) {
                return Ok(Action::Restore);
            }
            if INSPECTION.replace(false) {
                if self.privacy_pending() {
                    continue;
                }
                return Ok(Action::Inspect);
            }
            // SAFETY: this thread owns the queue and its stack MSG. Dispatch
            // is deliberately outside the application state machine.
            unsafe {
                if let Some(game) = game {
                    // Drain queued commands first so a pause beats an exit.
                    // The process is borrowed for this call. A sent message
                    // may wake the wait without leaving a message to remove.
                    if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        if SUSPENDED.get() || INSPECTION.get() || RESTORE_TRAY.get() {
                            continue;
                        }
                        match MsgWaitForMultipleObjectsEx(
                            Some(&[HANDLE(game.as_raw_handle())]),
                            u32::MAX,
                            QS_ALLINPUT,
                            MWMO_INPUTAVAILABLE,
                        ) {
                            WAIT_OBJECT_0 => INSPECTION.set(true),
                            WAIT_FAILED => SUSPENDED.set(true),
                            _ => {}
                        }
                        continue;
                    }
                    if msg.message == WM_QUIT {
                        return Ok(Action::Quit);
                    }
                } else {
                    match GetMessageW(&mut msg, None, 0, 0).0 {
                        -1 => return Err(Native::from_thread().into()),
                        0 => return Ok(Action::Quit),
                        _ => {}
                    }
                }
                if self.stale_activation(&msg) {
                    continue;
                }
                if msg.hwnd == self.hwnd {
                    match msg.message {
                        REOPEN => return Ok(Action::Show),
                        COMMAND => {
                            let id = msg.wParam.0 as u16;
                            if self.command_allowed(id, Some(msg.lParam.0)) {
                                return Ok(Action::Command(id));
                            }
                            continue;
                        }
                        CHECK_TRAY => return Ok(Action::Hide),
                        INSPECT => {
                            INSPECTION.set(true);
                            continue;
                        }
                        // GetMessage can deliver a sent privacy notification
                        // before returning a queued menu or timer message.
                        POPUP | WM_TIMER if SUSPENDED.get() => continue,
                        POPUP => return Ok(Action::Menu),
                        WM_TIMER if msg.wParam.0 == 1 => return Ok(Action::Tick),
                        WM_TIMER if msg.wParam.0 == 2 => return Ok(Action::Measure),
                        WM_TIMER if msg.wParam.0 == 3 => {
                            if self.privacy_pending() {
                                continue;
                            }
                            return Ok(Action::Settled);
                        }
                        WM_TIMER if msg.wParam.0 == SAVED_TIMER => {
                            // KillTimer cannot withdraw a tick already in the queue.
                            if let Some((start, _)) = self.saved.get()
                                && !queued_at_or_before(msg.time, start, GetTickCount64())
                            {
                                self.clear_saved()?;
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                if matches!(msg.message, WM_MOUSEMOVE | WM_MOUSELEAVE)
                    && GetParent(msg.hwnd).ok() == Some(self.hwnd)
                    && GetWindowLongPtrW(msg.hwnd, GWL_STYLE) & WS_TABSTOP.0 as isize != 0
                    && !number_field(GetDlgCtrlID(msg.hwnd) as u16)
                {
                    let flags = GetWindowLongPtrW(msg.hwnd, GWLP_USERDATA);
                    let over = msg.message == WM_MOUSEMOVE;
                    if (flags & 2 != 0) != over {
                        SetWindowLongPtrW(msg.hwnd, GWLP_USERDATA, flags ^ 2);
                        let _ = InvalidateRect(Some(msg.hwnd), None, false);
                        if over {
                            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: msg.hwnd,
                                ..Default::default()
                            });
                        }
                    }
                }
                if repeated_activation(&msg) {
                    continue;
                }
                if msg.message == WM_KEYDOWN {
                    if msg.wParam.0 == usize::from(VK_TAB.0)
                        && GetKeyState(i32::from(VK_CONTROL.0)) < 0
                        && GetParent(msg.hwnd).ok() == Some(self.hwnd)
                    {
                        let page = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as u16;
                        let next = adjacent_page(page, GetKeyState(i32::from(VK_SHIFT.0)) < 0);
                        let _ = SetFocus(Some(self.control(next)?));
                        return Ok(Action::Command(next));
                    }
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
                        if !self.command_allowed(id, None) {
                            continue;
                        }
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

fn capture_command(id: u16) -> bool {
    matches!(id, START | RESUME | VIDEO | AUDIO)
}

fn queued_at_or_before(queued: u32, event: u64, now: u64) -> bool {
    // MSG carries only the low 32 bits. Compare ages across rollover.
    // Conservatively discard messages from the same clock tick as the event.
    u64::from((now as u32).wrapping_sub(queued)) >= now.saturating_sub(event)
}

enum Kind {
    Graphic,
    Text,
    Button,
    Number,
}
