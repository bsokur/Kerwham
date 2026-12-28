use super::*;
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};
use windows::Win32::{
    Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    System::{LibraryLoader::GetModuleHandleW, SystemServices::*},
    UI::{
        Controls::{DRAWITEMSTRUCT, WM_MOUSELEAVE},
        HiDpi::*,
        Input::KeyboardAndMouse::*,
    },
};
const CLASS: windows::core::PCWSTR = w!("Kerwham.Editor.1");
const WIDTH: i32 = 880;
const HEIGHT: i32 = 614;
const COMMAND: u32 = WM_APP + 1;
thread_local! {
    pub(super) static PICTURES:RefCell<[Option<Vec<u8>>;COUNT]>=const{RefCell::new([const{None};COUNT])};
}

fn draw(item: &DRAWITEMSTRUCT) -> LRESULT {
    use palette::*;
    let id = item.CtlID as u16;
    // SAFETY: User32 lends this child and DC only within WM_DRAWITEM.
    // Window data is a scalar selection flag. Images own complete BGRA rows.
    unsafe {
        if !(IMAGES..IMAGES + COUNT as u16).contains(&id) {
            let selected = GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) == 1;
            return button(item, selected, BASE);
        }
        let r = item.rcItem;
        let dc = item.hDC;
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        tile(dc, r, FIELD, FIELD, 6);
        if GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) == 1 {
            // Fixed audio glyph. Never decode a sound file while browsing.
            let mid = r.top + h / 2;
            let unit = (w / 18).max(1);
            for (i, amplitude) in [1, 2, 4, 2, 3, 1, 2].into_iter().enumerate() {
                let x = r.left + w / 2 + (i as i32 - 3) * unit - 1;
                let length = amplitude * h / 12;
                tile(
                    dc,
                    RECT {
                        left: x,
                        right: x + 3,
                        top: mid - length,
                        bottom: mid + length,
                    },
                    MINT,
                    MINT,
                    2,
                );
            }
        } else {
            let _ = PICTURES.try_with(|images| {
                if let Ok(images) = images.try_borrow()
                    && let Some(Some(data)) = images.get(usize::from(id - IMAGES))
                    && data.len() == (THUMB_W * THUMB_H * 4) as usize
                {
                    let info = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: THUMB_W,
                            biHeight: -THUMB_H,
                            biPlanes: 1,
                            biBitCount: 32,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    StretchDIBits(
                        dc,
                        r.left,
                        r.top,
                        w,
                        h,
                        0,
                        0,
                        THUMB_W,
                        THUMB_H,
                        Some(data.as_ptr().cast()),
                        &info,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
            });
        }
    }
    LRESULT(1)
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: synchronous messages only. No retained pointers or application
    // state. Dispatch cannot unwind Rust code through the native boundary.
    unsafe {
        let post = |id: u16| {
            let _ = PostMessageW(Some(hwnd), COMMAND, WPARAM(id.into()), LPARAM(0));
        };
        match msg {
            WM_CAPTURECHANGED => post(LOST),
            WM_CLOSE => post(CLOSE),
            WM_SIZE => post(VISIBILITY),
            WM_COMMAND if lp.0 != 0 => {
                let code = (wp.0 >> 16) as u32;
                if code == BN_CLICKED {
                    post(wp.0 as u16);
                }
            }
            WM_MOUSEWHEEL => post(if (wp.0 >> 16) as i16 > 0 { PREV } else { NEXT }),
            WM_DRAWITEM if lp.0 != 0 && wp.0 != 0 => {
                return draw(&*(lp.0 as *const DRAWITEMSTRUCT));
            }
            WM_ERASEBKGND => {
                let mut r = RECT::default();
                if GetClientRect(hwnd, &mut r).is_ok() {
                    palette::tile(HDC(wp.0 as *mut _), r, palette::BASE, palette::BASE, 0);
                }
                return LRESULT(1);
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                use palette::*;
                let id = GetDlgCtrlID(HWND(lp.0 as *mut _)) as u16;
                let dc = HDC(wp.0 as *mut _);
                let color = match id {
                    NOTICE | BUDGET => MINT,
                    SUB | DETAILS..=44 | PAGE => MUTED,
                    _ => TEXT,
                };
                let bg = if msg == WM_CTLCOLOREDIT { FIELD } else { BASE };
                SetBkColor(dc, bg);
                SetTextColor(dc, color);
                SetDCBrushColor(dc, bg);
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

struct Class(HINSTANCE);
impl Drop for Class {
    fn drop(&mut self) {
        // SAFETY: same thread that registered the class, after window destruction.
        unsafe {
            let _ = UnregisterClassW(CLASS, Some(self.0));
        }
    }
}
pub(super) struct Form {
    pub(super) hwnd: HWND,
    _class: Class,
    fonts: palette::Fonts,
    dpi: i32,
    controls: Vec<u16>,
    last_paint: Cell<Option<Instant>>,
    wheel_remainder: Cell<i32>,
}
impl Drop for Form {
    fn drop(&mut self) {
        // SAFETY: the parent destroys controls and timer before fonts drop.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        PICTURES.replace(Default::default());
    }
}
#[derive(Clone, Copy)]
enum Kind {
    Label(usize),
    Button,
    Graphic,
}

impl Form {
    pub(super) fn new() -> Result<Self> {
        // SAFETY: process-local class with static callback and name. Guard
        // registration and the HWND before each subsequent fallible call.
        unsafe {
            let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                hInstance: module,
                lpszClassName: CLASS,
                lpfnWndProc: Some(procedure),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
            let class = Class(module);
            let mut area = RECT::default();
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&raw mut area).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            let dpi = (GetDpiForSystem() as i32)
                .min((width - 28) * 96 / WIDTH)
                .min((height - 68) * 96 / HEIGHT)
                .clamp(64, 384);
            let fonts = palette::Fonts::new(dpi)?;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scale(WIDTH, dpi),
                bottom: scale(HEIGHT, dpi),
            };
            let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            AdjustWindowRectExForDpi(
                &mut r,
                style,
                false,
                WINDOW_EX_STYLE::default(),
                GetDpiForSystem(),
            )?;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!("Kerwham Editor"),
                style,
                area.left + (width - w) / 2,
                area.top + (height - h) / 2,
                w,
                h,
                None,
                None,
                Some(module),
                None,
            )?;
            let mut form = Self {
                hwnd,
                _class: class,
                fonts,
                dpi,
                controls: Vec::new(),
                last_paint: Cell::new(None),
                wheel_remainder: Cell::new(0),
            };
            let dark = 1i32;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                4,
            );
            form.layout()?;
            Ok(form)
        }
    }
    fn add(&mut self, id: u16, kind: Kind, text: &str, rect: [i32; 4]) -> Result<()> {
        let (class, style, font) = match kind {
            Kind::Label(f) => (
                w!("STATIC"),
                WINDOW_STYLE(SS_NOPREFIX.0 | SS_ENDELLIPSIS.0),
                f,
            ),
            Kind::Graphic => (w!("STATIC"), WINDOW_STYLE(SS_OWNERDRAW.0), 0),
            Kind::Button => (
                w!("BUTTON"),
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
            ),
        };
        let [x, y, w, h] = rect.map(|n| scale(n, self.dpi));
        // SAFETY: parent owns every child. HMENU is the numeric child ID.
        // The child copies its name and borrows a form-owned font.
        unsafe {
            let child = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(text),
                style | WS_CHILD,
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
        }
        self.controls.push(id);
        Ok(())
    }

    fn layout(&mut self) -> Result<()> {
        use Kind::*;
        self.add(TITLE, Label(3), "Clip gallery", [26, 16, 484, 38])?;
        self.add(SUB, Label(1), "", [27, 56, 822, 24])?;
        self.add(SORT, Button, "Sort by saved", [462, 19, 152, 36])?;
        self.add(DIRECTION, Button, "Descending", [624, 19, 120, 36])?;
        self.add(REFRESH, Button, "Refresh", [754, 19, 100, 36])?;
        for i in 0..COUNT as u16 {
            let y = 89 + i32::from(i) * 80;
            self.add(IMAGES + i, Graphic, "", [27, y, 112, 63])?;
            self.add(NAMES + i, Label(2), "", [159, y + 7, 473, 27])?;
            self.add(DETAILS + i, Label(1), "", [159, y + 36, 478, 23])?;
            self.add(OPEN + i, Button, "Edit", [645, y + 12, 100, 38])?;
            self.add(DELETE + i, Button, "Delete", [755, y + 12, 99, 38])?;
        }
        self.add(BUDGET, Label(0), "", [27, 510, 445, 28])?;
        self.add(PREV, Button, "Previous", [487, 503, 108, 36])?;
        self.add(PAGE, Label(0), "", [615, 511, 124, 26])?;
        self.add(NEXT, Button, "Next", [746, 503, 108, 36])?;
        self.add(NOTICE, Label(0), "", [27, 571, 710, 28])?;
        self.add(CANCEL, Button, "Cancel", [747, 562, 107, 38])?;
        Ok(())
    }
    pub(super) fn child(&self, id: u16) -> Result<HWND> {
        // SAFETY: ID denotes an existing child of this thread's live form.
        Ok(unsafe { GetDlgItem(Some(self.hwnd), i32::from(id))? })
    }
    pub(super) fn text(&self, id: u16, value: &str) -> Result<()> {
        let hwnd = self.child(id)?;
        // SAFETY: the child copies the borrowed text before returning.
        unsafe {
            SetWindowTextW(hwnd, &HSTRING::from(value))?;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        Ok(())
    }
    pub(super) fn visible(&self, id: u16, visible: bool) -> Result<()> {
        // SAFETY: only hide/show a borrowed child on its UI thread.
        unsafe {
            let _ = ShowWindow(self.child(id)?, if visible { SW_SHOWNA } else { SW_HIDE });
        }
        Ok(())
    }
    pub(super) fn enable(&self, id: u16, yes: bool) -> Result<()> {
        // SAFETY: handle remains owned by this form during synchronous dispatch.
        unsafe {
            let _ = EnableWindow(self.child(id)?, yes);
        }
        Ok(())
    }
    pub(super) fn active(&self, id: u16, yes: bool) -> Result<()> {
        let hwnd = self.child(id)?;
        // SAFETY: the draw callback consumes a boolean, never a pointer.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, isize::from(yes));
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        Ok(())
    }
    pub(super) fn size(&self) -> Result<(i32, i32)> {
        let mut r = RECT::default();
        // SAFETY: window is live on this thread and the rectangle is writable.
        unsafe {
            GetClientRect(self.hwnd, &mut r)?;
        }
        Ok((r.right, r.bottom))
    }
    pub(super) fn redraw(&self) {
        // SAFETY: request a queued paint of this window only.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
    pub(super) fn switch(&self, editing: bool) -> Result<()> {
        self.wheel_remainder.set(0);
        for &id in &self.controls {
            self.visible(id, !editing)?;
        }
        // SAFETY: this UI thread owns the live parent and its children.
        // Adjust the client size within the work area without stealing focus.
        unsafe {
            let mut area = RECT::default();
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return Err(windows::core::Error::from_thread().into());
            }
            let work = info.rcWork;
            let (width, height) = (work.right - work.left, work.bottom - work.top);
            let dpi = GetDpiForSystem();
            if editing {
                let fit = (dpi as i32)
                    .min((width - 28) * 96 / 1100)
                    .min((height - 65) * 96 / 854);
                area.right = scale(1100, fit).max(940).min(width - 24);
                area.bottom = scale(854, fit).max(650).min(height - 56);
            } else {
                area.right = scale(WIDTH, self.dpi);
                area.bottom = scale(HEIGHT, self.dpi);
            }
            let style = WINDOW_STYLE(GetWindowLongW(self.hwnd, GWL_STYLE) as u32);
            AdjustWindowRectExForDpi(&mut area, style, false, WINDOW_EX_STYLE::default(), dpi)?;
            let (w, h) = (area.right - area.left, area.bottom - area.top);
            SetWindowPos(
                self.hwnd,
                None,
                work.left + (width - w) / 2,
                work.top + (height - h) / 2,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            let _ = SetFocus(Some(if editing {
                self.hwnd
            } else {
                self.child(SORT)?
            }));
        }
        self.redraw();
        Ok(())
    }
    pub(super) fn timer(&self, enabled: bool) -> Result<()> {
        // SAFETY: window-scoped timer, no callback. Teardown kills the timer.
        unsafe {
            if enabled {
                if SetTimer(Some(self.hwnd), 1, 16, None) == 0 {
                    return Err(windows::core::Error::from_thread().into());
                }
            } else {
                let _ = KillTimer(Some(self.hwnd), 1);
            }
        }
        Ok(())
    }
    pub(super) fn paint(&self, view: &View) -> Result<()> {
        let (w, h) = self.size()?;
        let mut ps = PAINTSTRUCT::default();
        self.last_paint.set(Some(Instant::now()));
        // SAFETY: this thread owns the window. The DC and stack paint data
        // are confined to the paired calls. Reentry has no access to View.
        unsafe {
            let dc = BeginPaint(self.hwnd, &mut ps);
            if !dc.is_invalid() && w > 0 && h > 0 {
                canvas::draw(dc, w, h, view);
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
        Ok(())
    }

    fn editor_event(&self, m: &MSG, view: &View) -> Result<Option<Event>> {
        let x = i32::from(m.lParam.0 as i16);
        let y = i32::from((m.lParam.0 >> 16) as i16);
        // SAFETY: handle queued messages on the window's own thread. The DC
        // belongs to this paint transaction only. No View reference is stored
        // in native data or made available to reentrant window procedures.
        unsafe {
            Ok(match m.message {
                WM_PAINT => {
                    self.paint(view)?;
                    None
                }
                WM_LBUTTONDOWN => {
                    let (w, h) = self.size()?;
                    let action = canvas::hit(w, h, x, y, view);
                    if action.is_some_and(Action::draggable) {
                        let _ = SetCapture(self.hwnd);
                    }
                    Some(Event::Down(action))
                }
                WM_MOUSEMOVE if GetCapture() == self.hwnd => Some(Event::Move(x)),
                WM_MOUSEMOVE => {
                    let (w, h) = self.size()?;
                    let hover = canvas::hit(w, h, x, y, view).filter(|a| a.handle());
                    if hover.is_some() && view.hover.is_none() {
                        // User32 copies this request. It retains no Rust pointer.
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: self.hwnd,
                            dwHoverTime: 0,
                        });
                    }
                    if hover.is_some()
                        && let Ok(cursor) = LoadCursorW(None, IDC_SIZEWE)
                    {
                        SetCursor(Some(cursor));
                    }
                    (hover != view.hover).then_some(Event::Hover(hover))
                }
                WM_MOUSELEAVE => view.hover.map(|_| Event::Hover(None)),
                WM_MOUSEWHEEL => {
                    let (w, h) = self.size()?;
                    let mut pos = POINT { x, y };
                    let delta = (m.wParam.0 >> 16) as i16;
                    if delta != 0 && ScreenToClient(self.hwnd, &mut pos).as_bool() {
                        canvas::wheel(w, h, pos.x, pos.y, view).and_then(|anchor| {
                            // Precision wheels may send several fractions of one detent.
                            let units = self.wheel_remainder.get() + i32::from(delta);
                            let steps = units / WHEEL_DELTA as i32;
                            self.wheel_remainder.set(units % WHEEL_DELTA as i32);
                            (steps != 0).then_some(Event::Wheel {
                                anchor,
                                direction: steps
                                    .clamp(-i32::from(Viewport::MAX), i32::from(Viewport::MAX))
                                    as i8,
                            })
                        })
                    } else {
                        None
                    }
                }
                WM_LBUTTONUP if GetCapture() == self.hwnd => {
                    let _ = ReleaseCapture();
                    Some(Event::Up(x))
                }
                WM_KEYDOWN => {
                    let key = VIRTUAL_KEY(m.wParam.0 as u16);
                    let ctrl = GetKeyState(i32::from(VK_CONTROL.0)) < 0;
                    let repeat = m.lParam.0 & (1 << 30) != 0;
                    match key {
                        VK_TAB => Some(Event::Tab(GetKeyState(i32::from(VK_SHIFT.0)) < 0)),
                        VK_LEFT | VK_DOWN => Some(Event::Nudge(-1)),
                        VK_RIGHT | VK_UP => Some(Event::Nudge(1)),
                        _ if repeat => None,
                        VK_ESCAPE => {
                            if GetCapture() == self.hwnd {
                                let _ = ReleaseCapture();
                            }
                            Some(Event::Activate(Action::Cancel))
                        }
                        VK_DELETE if view.selecting => Some(Event::Activate(Action::Remove)),
                        VK_ADD | VK_OEM_PLUS => Some(Event::Activate(Action::ZoomIn)),
                        VK_SUBTRACT | VK_OEM_MINUS => Some(Event::Activate(Action::ZoomOut)),
                        VK_0 => Some(Event::Activate(Action::Fit)),
                        VK_SPACE if !view.export => Some(Event::Activate(Action::Play)),
                        VK_RETURN | VK_SPACE => {
                            Some(Event::Activate(view.focus.unwrap_or(if view.export {
                                Action::Confirm
                            } else {
                                Action::Play
                            })))
                        }
                        VK_HOME => Some(Event::Activate(Action::First)),
                        VK_END => Some(Event::Activate(Action::Last)),
                        VK_I => Some(Event::Activate(Action::In)),
                        VK_O => Some(Event::Activate(Action::Out)),
                        VK_Z if ctrl => Some(Event::Activate(Action::Undo)),
                        VK_Y if ctrl => Some(Event::Activate(Action::Redo)),
                        _ => None,
                    }
                }
                _ => None,
            })
        }
    }
    pub(super) fn next(&self, view: Option<&View>) -> Result<Event> {
        let command = |id| Ok(Event::Command(id));
        let mut m = MSG::default();
        loop {
            // SAFETY: UI thread owns this queue and its stack message. The
            // procedure cannot access the mutable application state.
            unsafe {
                // Mouse messages outrank WM_PAINT. During a sustained drag,
                // present the latest position at frame intervals without
                // skipping button-up or capture-loss events in the queue.
                if let Some(v) = view
                    && v.scrub.is_some()
                    && GetCapture() == self.hwnd
                    && self
                        .last_paint
                        .get()
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(16))
                    && GetUpdateRect(self.hwnd, None, false).as_bool()
                {
                    self.paint(v)?;
                }
                match GetMessageW(&mut m, None, 0, 0).0 {
                    -1 => return Err(windows::core::Error::from_thread().into()),
                    0 => return command(CLOSE),
                    _ => {}
                }
                if m.hwnd == self.hwnd {
                    match m.message {
                        COMMAND if m.wParam.0 == usize::from(LOST) => {
                            // A new drag can have captured the pointer before the
                            // notification for the previous release was dequeued.
                            if GetCapture() != self.hwnd {
                                return Ok(Event::Lost);
                            }
                            continue;
                        }
                        COMMAND => return command(m.wParam.0 as u16),
                        WM_TIMER => return command(TICK),
                        WM_PAINT | WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP | WM_KEYDOWN
                        | WM_MOUSEWHEEL | WM_MOUSELEAVE
                            if view.is_some() =>
                        {
                            if let Some(v) = view
                                && let Some(e) = self.editor_event(&m, v)?
                            {
                                return Ok(e);
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                if m.message == WM_KEYDOWN {
                    match VIRTUAL_KEY(m.wParam.0 as u16) {
                        VK_ESCAPE => return command(CANCEL),
                        VK_NEXT => return command(NEXT),
                        VK_PRIOR => return command(PREV),
                        VK_F5 => return command(REFRESH),
                        VK_RETURN if GetParent(m.hwnd).ok() == Some(self.hwnd) => {
                            let id = GetDlgCtrlID(m.hwnd) as u16;
                            if IsWindowEnabled(m.hwnd).as_bool() {
                                return command(id);
                            }
                        }
                        _ => {}
                    }
                }
                if !IsDialogMessageW(self.hwnd, &m).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
    }
}
