use super::*;
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    System::{LibraryLoader::GetModuleHandleW, SystemServices::*},
    UI::{
        Controls::{DRAWITEMSTRUCT, EM_SETLIMITTEXT},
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
    pub(super) static BARS:Cell<[(i32,i32);2]>=const{Cell::new([(0,0);2])};
}

fn draw(item: &DRAWITEMSTRUCT) -> LRESULT {
    use palette::*;
    let id = item.CtlID as u16;
    // SAFETY: User32 lends this child and DC only within WM_DRAWITEM.
    // Window data is a scalar selection flag. Images own complete BGRA rows.
    unsafe {
        if id != TIMELINE && !(IMAGES..IMAGES + COUNT as u16).contains(&id) {
            let selected = GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) == 1;
            return button(item, selected || id == EXPORT, BASE);
        }
        let r = item.rcItem;
        let dc = item.hDC;
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        tile(dc, r, FIELD, FIELD, 6);
        if id == TIMELINE {
            for (a, b) in BARS.try_with(Cell::get).unwrap_or_default() {
                if b > a {
                    let x = |p| r.left + w * p / 10000;
                    let band = RECT {
                        left: x(a),
                        right: x(b).max(x(a) + 1),
                        top: r.top + 4,
                        bottom: r.bottom - 4,
                    };
                    tile(dc, band, STRIP, MINT, 6);
                    for edge in [band.left, band.right - 4] {
                        tile(
                            dc,
                            RECT {
                                left: edge,
                                right: edge + 4,
                                ..r
                            },
                            MINT,
                            MINT,
                            4,
                        );
                    }
                }
            }
        } else if GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) == 1 {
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
            WM_CLOSE => post(CLOSE),
            WM_SIZE => post(VISIBILITY),
            WM_COMMAND if lp.0 != 0 => {
                let code = (wp.0 >> 16) as u32;
                if code == BN_CLICKED || code == EN_CHANGE {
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
                    NOTICE | EFFECT | BUDGET => MINT,
                    SUB | DETAILS..=44 | ENCODING | PAGE => MUTED,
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
    Input,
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
            Kind::Graphic => (
                w!("STATIC"),
                WINDOW_STYLE(SS_OWNERDRAW.0 | if id == TIMELINE { SS_NOTIFY.0 } else { 0 }),
                0,
            ),
            Kind::Button => (
                w!("BUTTON"),
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
            ),
            Kind::Input => (
                w!("EDIT"),
                WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_CENTER | ES_AUTOHSCROLL) as u32),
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
            if matches!(kind, Kind::Input) {
                SendMessageW(child, EM_SETLIMITTEXT, Some(WPARAM(14)), None);
            }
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
        self.add(BACK, Button, "Gallery", [724, 19, 130, 36])?;
        self.add(160, Label(2), "Trim in seconds", [27, 92, 220, 30])?;
        self.add(RESET, Button, "Reset trim", [721, 86, 133, 36])?;
        self.add(
            161,
            Label(1),
            "Click the bar to move the nearest handle.",
            [258, 98, 450, 24],
        )?;
        self.add(TIMELINE, Graphic, "Effective selection", [27, 134, 827, 32])?;
        for (i, label) in ["Start", "End", "Remove from", "Resume at"]
            .into_iter()
            .enumerate()
        {
            let x = 27 + i as i32 * 211;
            self.add(162 + i as u16, Label(1), label, [x, 178, 182, 22])?;
            self.add(FROM + i as u16, Input, "", [x, 202, 190, 30])?;
        }
        self.add(EFFECT, Label(0), "", [27, 246, 827, 24])?;
        self.add(166, Label(2), "Audio mix", [27, 278, 200, 29])?;
        self.add(167, Label(1), "Level  ·  0–200%", [307, 284, 136, 23])?;
        for i in 0..SOURCES as u16 {
            let y = 315 + i32::from(i) * 39;
            self.add(TRACK + i, Label(0), "", [27, y + 5, 218, 26])?;
            self.add(ACTIVE + i, Button, "On", [255, y, 76, 32])?;
            self.add(GAIN + i, Input, "100", [343, y + 1, 78, 30])?;
        }
        self.add(
            168,
            Label(1),
            "No audio tracks in this clip.",
            [27, 350, 350, 28],
        )?;
        self.add(169, Label(2), "Output", [451, 278, 200, 30])?;
        for (i, label) in ["MP4", "M4A", "WAV", "MP3"].into_iter().enumerate() {
            self.add(
                FORMAT + i as u16,
                Button,
                label,
                [451 + i as i32 * 103, 315, 94, 36],
            )?;
        }
        self.add(FAST, Button, "Fast", [451, 366, 197, 36])?;
        self.add(PRECISE, Button, "Precise", [657, 366, 197, 36])?;
        self.add(ENCODING, Label(1), "", [451, 422, 403, 24])?;
        self.add(
            170,
            Label(1),
            "Preview   /   Space to pause, arrows to seek, Q to close",
            [27, 513, 412, 24],
        )?;
        self.add(PREVIEW, Button, "Preview", [451, 501, 197, 42])?;
        self.add(EXPORT, Button, "Export copy", [657, 501, 197, 42])?;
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
    pub(super) fn read(&self, id: u16) -> Result<String> {
        let mut buf = [0; 32];
        // SAFETY: all edit controls limit input to 14 units. Windows copies
        // into our buffer, returning a count excluding the terminator.
        let n = unsafe { GetWindowTextW(self.child(id)?, &mut buf) };
        Ok(String::from_utf16_lossy(&buf[..n as usize]))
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
    pub(super) fn switch(&self, editing: bool) -> Result<()> {
        for &id in &self.controls {
            let show = if id < BACK {
                true
            } else if id == BACK || id >= FROM {
                editing
            } else {
                !editing
            };
            self.visible(id, show)?;
        }
        // SAFETY: parent owns and outlives the focused child.
        unsafe {
            let _ = SetFocus(Some(self.child(if editing { FROM } else { SORT })?));
        }
        Ok(())
    }
    pub(super) fn timer(&self, enabled: bool) -> Result<()> {
        // SAFETY: window-scoped timer, no callback. Teardown kills the timer.
        unsafe {
            if enabled {
                if SetTimer(Some(self.hwnd), 1, 75, None) == 0 {
                    return Err(windows::core::Error::from_thread().into());
                }
            } else {
                let _ = KillTimer(Some(self.hwnd), 1);
            }
        }
        Ok(())
    }
    pub(super) fn next(&self) -> Result<u16> {
        let mut m = MSG::default();
        loop {
            // SAFETY: UI thread owns this queue and its stack message. The
            // procedure cannot access the mutable application state.
            unsafe {
                match GetMessageW(&mut m, None, 0, 0).0 {
                    -1 => return Err(windows::core::Error::from_thread().into()),
                    0 => return Ok(CLOSE),
                    _ => {}
                }
                if m.hwnd == self.hwnd {
                    match m.message {
                        COMMAND => return Ok(m.wParam.0 as u16),
                        WM_TIMER => return Ok(TICK),
                        _ => {}
                    }
                }
                if m.message == WM_KEYDOWN {
                    match VIRTUAL_KEY(m.wParam.0 as u16) {
                        VK_ESCAPE => return Ok(CANCEL),
                        VK_NEXT => return Ok(NEXT),
                        VK_PRIOR => return Ok(PREV),
                        VK_F5 => return Ok(REFRESH),
                        VK_RETURN if GetParent(m.hwnd).ok() == Some(self.hwnd) => {
                            let id = GetDlgCtrlID(m.hwnd) as u16;
                            if IsWindowEnabled(m.hwnd).as_bool() {
                                return Ok(id);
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
