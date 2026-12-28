use super::library_actions::choices;
use super::*;
use canvas::layout::Header;
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};
use windows::Win32::{
    Graphics::Dwm::{
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        DwmSetWindowAttribute,
    },
    System::{LibraryLoader::GetModuleHandleW, SystemServices::*},
    UI::{
        Controls::{DRAWITEMSTRUCT, EM_LIMITTEXT, MEASUREITEMSTRUCT, ODT_LISTBOX, WM_MOUSELEAVE},
        HiDpi::*,
        Input::KeyboardAndMouse::*,
    },
};
const CLASS: windows::core::PCWSTR = w!("Kerwham.Editor.1");
mod tiles;

const WIDTH: i32 = 920;
const HEIGHT: i32 = 644;
pub(super) const SEARCH_DELAY: usize = 2;
pub(super) const COMMAND: u32 = WM_APP + 1;
thread_local! {
    pub(super) static PICTURES:RefCell<[Option<Vec<u8>>;COUNT]>=const{RefCell::new([const{None};COUNT])};
    // Updating an accessible Delete name changes no pixels. Suppress only
    // that button's synchronous draw, never a pending or future WM_PAINT.
    static RENAMING: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

fn gallery_dpi(width: i32) -> i32 {
    (width * 96 + WIDTH / 2) / WIDTH
}

fn hit_test(hwnd: HWND, lp: LPARAM) -> LRESULT {
    let mut point = POINT {
        x: lp.0 as i16 as i32,
        y: (lp.0 >> 16) as i16 as i32,
    };
    let mut rect = RECT::default();
    // SAFETY: WM_NCHITTEST lends this live HWND. Use only stack coordinates
    // and the scalar mode flag. No access to App during modal window drags.
    let drag = unsafe {
        if GetCapture() == hwnd
            || !ScreenToClient(hwnd, &mut point).as_bool()
            || GetClientRect(hwnd, &mut rect).is_err()
        {
            false
        } else if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 {
            Header::new(rect.right, rect.bottom).draggable(
                rect.right,
                rect.bottom,
                point.x,
                point.y,
            )
        } else if (0..scale(74, gallery_dpi(rect.right))).contains(&point.y) {
            let child = ChildWindowFromPointEx(hwnd, point, CWP_SKIPINVISIBLE);
            child == hwnd || matches!(GetDlgCtrlID(child) as u16, TITLE | HEADER_RULE)
        } else {
            false
        }
    };
    LRESULT(if drag { HTCAPTION } else { HTCLIENT } as isize)
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: synchronous messages only. No retained pointers or application
    // state. Dispatch cannot unwind Rust code through the native boundary.
    unsafe {
        let post = |id: u16| {
            let _ = PostMessageW(Some(hwnd), COMMAND, WPARAM(id.into()), LPARAM(0));
        };
        match msg {
            // Keep the shell caption, system menu and Alt+F4. Draw the full
            // client area ourselves, including the draggable header.
            WM_NCCALCSIZE => return LRESULT(0),
            WM_NCHITTEST => return hit_test(hwnd, lp),
            WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, wp, LPARAM(-1)),
            WM_CAPTURECHANGED => post(LOST),
            WM_CLOSE => post(CLOSE),
            WM_SIZE => post(VISIBILITY),
            WM_COMMAND if lp.0 != 0 => {
                let code = (wp.0 >> 16) as u32;
                if wp.0 as u16 == choices::ID {
                    if code == LBN_KILLFOCUS {
                        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                    }
                } else if wp.0 as u16 == SEARCH {
                    if code == EN_CHANGE {
                        // A one-shot delay coalesces fast typing and avoids
                        // starting a thumbnail process for every keystroke.
                        if SetTimer(Some(hwnd), SEARCH_DELAY, 150, None) == 0 {
                            post(APPLY_QUERY);
                        }
                    } else if matches!(code, EN_SETFOCUS | EN_KILLFOCUS)
                        && let Ok(frame) = GetDlgItem(Some(hwnd), i32::from(SEARCH_FRAME))
                    {
                        let _ = InvalidateRect(Some(frame), None, false);
                    }
                } else if code == BN_CLICKED {
                    post(wp.0 as u16);
                }
            }
            WM_MOUSEWHEEL => post(if (wp.0 >> 16) as i16 > 0 { PREV } else { NEXT }),
            WM_MEASUREITEM if wp.0 == usize::from(choices::ID) && lp.0 != 0 => {
                let item = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
                let mut r = RECT::default();
                if item.CtlType == ODT_LISTBOX && GetClientRect(hwnd, &mut r).is_ok() {
                    item.itemHeight = scale(choices::ROW, gallery_dpi(r.right)) as u32;
                    return LRESULT(1);
                }
            }
            WM_DRAWITEM if lp.0 != 0 && wp.0 != 0 => {
                let item = &*(lp.0 as *const DRAWITEMSTRUCT);
                if wp.0 >= usize::from(DELETE) && RENAMING.get() == item.hwndItem {
                    return LRESULT(1);
                }
                if item.CtlType == ODT_LISTBOX && wp.0 == usize::from(choices::ID) {
                    return tiles::choice(item);
                }
                return tiles::draw(item);
            }
            WM_ERASEBKGND => {
                let mut r = RECT::default();
                if GetClientRect(hwnd, &mut r).is_ok() {
                    palette::tile(HDC(wp.0 as *mut _), r, palette::BASE, palette::BASE, 0);
                }
                return LRESULT(1);
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                use palette::*;
                let dc = HDC(wp.0 as *mut _);
                let color = TEXT;
                let bg = if msg == WM_CTLCOLOREDIT { CARD } else { BASE };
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
    canvas_fonts: canvas::Fonts,
    pub(super) fonts: palette::Fonts,
    pub(super) dpi: i32,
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
        tiles::clear();
        PICTURES.replace(Default::default());
    }
}
#[derive(Clone, Copy)]
enum Kind {
    Graphic(usize),
    Button,
    Search,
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
                .min((width - 8) * 96 / WIDTH)
                .min((height - 8) * 96 / HEIGHT)
                .clamp(64, 384);
            let fonts = palette::Fonts::new(dpi)?;
            let canvas_fonts =
                canvas::Fonts::new().ok_or(Error::Settings("Cannot create editor fonts."))?;
            let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            let (w, h) = (scale(WIDTH, dpi), scale(HEIGHT, dpi));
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
                canvas_fonts,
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
            let corners = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corners).cast(),
                size_of_val(&corners) as u32,
            );
            form.layout()?;
            tiles::install(&form)?;
            Ok(form)
        }
    }
    fn add(&mut self, id: u16, kind: Kind, text: &str, rect: [i32; 4]) -> Result<()> {
        let (class, style, font) = match kind {
            Kind::Graphic(f) => (
                w!("STATIC"),
                WINDOW_STYLE(SS_OWNERDRAW.0) | WS_CLIPSIBLINGS,
                f,
            ),
            Kind::Search => (
                w!("EDIT"),
                WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
            ),
            Kind::Button => (
                w!("BUTTON"),
                WS_TABSTOP | WS_CLIPSIBLINGS | WINDOW_STYLE(BS_OWNERDRAW as u32),
                if (OPEN..OPEN + COUNT as u16).contains(&id) {
                    2
                } else {
                    0
                },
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
                style
                    | WS_CHILD
                    | if id == SEARCH_FRAME {
                        WINDOW_STYLE(SS_NOTIFY.0)
                    } else {
                        WINDOW_STYLE::default()
                    },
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
        self.add(TITLE, Graphic(3), "Gallery", [26, 16, 462, 43])?;
        self.add(REFRESH, Button, "Refresh", [516, 18, 114, 39])?;
        self.add(FOLDER, Button, "Open folder", [640, 18, 150, 39])?;
        self.add(HEADER_RULE, Graphic(1), "", [804, 25, 1, 25])?;
        self.add(MINIMIZE_WINDOW, Button, "Minimize", [818, 18, 36, 39])?;
        self.add(CLOSE_WINDOW, Button, "Close window", [858, 18, 36, 39])?;
        self.add(ALL, Button, "All clips", [26, 76, 102, 38])?;
        self.add(VIDEO, Button, "Video", [134, 76, 96, 38])?;
        self.add(AUDIO, Button, "Audio", [236, 76, 96, 38])?;
        self.add(SEARCH, Search, "", [491, 85, 206, 22])?;
        self.add(SEARCH_FRAME, Graphic(1), "Search clips", [378, 76, 331, 38])?;
        self.add(SORT, Button, ORDER[0].2, [721, 76, 173, 38])?;
        for i in 0..COUNT as u16 {
            let y = 133 + i32::from(i) * 90;
            self.add(OPEN + i, Button, "", [26, y, 814, 82])?;
            self.add(DELETE + i, Button, "", [840, y, 54, 82])?;
        }
        self.add(EMPTY, Graphic(2), "", [100, 228, 720, 165])?;
        self.add(CLEAR, Button, "Clear filters", [386, 406, 148, 38])?;
        self.add(BUDGET, Graphic(1), "", [26, 589, 510, 36])?;
        self.add(NOTICE, Graphic(1), "", [26, 589, 519, 36])?;
        self.add(CANCEL, Button, "Cancel", [549, 589, 96, 36])?;
        self.add(PAGE, Graphic(1), "", [650, 589, 145, 36])?;
        self.add(PREV, Button, "Previous page", [805, 589, 40, 36])?;
        self.add(NEXT, Button, "Next page", [854, 589, 40, 36])?;
        let edit = self.child(SEARCH)?;
        // SAFETY: the form owns the edit and the length limit is a scalar.
        unsafe {
            SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(128)), None);
        }
        Ok(())
    }

    pub(super) fn row(&self, slot: u16, entry: Option<&Entry>) -> Result<()> {
        if let Some(row) = entry {
            let file = name(&row.path);
            let size = browser::size(row.size);
            tiles::set_row(slot, row, &size);
            self.text(OPEN + slot, &format!("Edit {file}, {}, {size}", row.date))?;
            self.text(DELETE + slot, &format!("Delete {file}"))?;
        }
        self.visible(OPEN + slot, entry.is_some())?;
        self.visible(DELETE + slot, entry.is_some())
    }

    pub(super) fn thumbnail(&self, slot: u16) -> Result<()> {
        let r = RECT {
            left: scale(10, self.dpi),
            top: scale(9, self.dpi),
            right: scale(124, self.dpi),
            bottom: scale(73, self.dpi),
        };
        // SAFETY: request repaint only for the thumbnail in this live row.
        unsafe {
            let _ = InvalidateRect(Some(self.child(OPEN + slot)?), Some(&r), false);
        }
        Ok(())
    }

    pub(super) fn focus_row(&self) -> Result<()> {
        // SAFETY: called only with the populated first button visible.
        unsafe {
            let _ = SetFocus(Some(self.child(OPEN)?));
        }
        Ok(())
    }

    pub(super) fn child(&self, id: u16) -> Result<HWND> {
        // SAFETY: ID denotes an existing child of this thread's live form.
        Ok(unsafe { GetDlgItem(Some(self.hwnd), i32::from(id))? })
    }
    pub(super) fn text(&self, id: u16, value: &str) -> Result<()> {
        let hwnd = self.child(id)?;
        let text = HSTRING::from(value);
        // SAFETY: this thread owns the live control. It copies the label
        // before returning. Restore the previous marker even on error.
        unsafe {
            if (DELETE..DELETE + COUNT as u16).contains(&id)
                && IsWindowVisible(hwnd).as_bool()
                && !GetUpdateRect(hwnd, None, false).as_bool()
            {
                let old = RENAMING.replace(hwnd);
                let result = SetWindowTextW(hwnd, &text);
                RENAMING.set(old);
                result?;
            } else {
                SetWindowTextW(hwnd, &text)?;
                if id < OPEN {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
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
            let old = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (old & !1) | isize::from(yes));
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
    pub(super) fn minimize(&self, editing: bool) {
        // SAFETY: return keyboard focus to the editor canvas before minimizing.
        // WM_SIZE still pauses playback and releases visible thumbnails.
        unsafe {
            if editing {
                let _ = SetFocus(Some(self.hwnd));
            }
            let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
        }
    }
    pub(super) fn switch(&self, editing: bool) -> Result<()> {
        self.wheel_remainder.set(0);
        for &id in &self.controls {
            if matches!(id, MINIMIZE_WINDOW | CLOSE_WINDOW) {
                continue;
            }
            self.visible(
                id,
                !editing
                    && matches!(
                        id,
                        TITLE
                            | HEADER_RULE
                            | REFRESH
                            | FOLDER
                            | ALL
                            | VIDEO
                            | AUDIO
                            | SEARCH
                            | SEARCH_FRAME
                            | SORT
                    ),
            )?;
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
            if editing {
                let fit = (GetDpiForSystem() as i32)
                    .min((width - 8) * 96 / 1100)
                    .min((height - 8) * 96 / 854);
                area.right = scale(1100, fit).max(940).min(width - 8);
                area.bottom = scale(854, fit).max(650).min(height - 8);
            } else {
                area.right = scale(WIDTH, self.dpi);
                area.bottom = scale(HEIGHT, self.dpi);
            }
            let (w, h) = (area.right, area.bottom);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, isize::from(editing));
            SetWindowTextW(
                self.hwnd,
                if editing {
                    w!("Kerwham · Editor")
                } else {
                    w!("Kerwham · Gallery")
                },
            )?;
            SetWindowPos(
                self.hwnd,
                None,
                work.left + (width - w) / 2,
                work.top + (height - h) / 2,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            for id in [MINIMIZE_WINDOW, CLOSE_WINDOW] {
                let close = id == CLOSE_WINDOW;
                let [x, y, width, height] = if editing {
                    Header::new(w, h).caption(w, h, close)
                } else {
                    [if close { 858 } else { 818 }, 18, 36, 39].map(|n| scale(n, self.dpi))
                };
                let child = self.child(id)?;
                SetWindowPos(
                    child,
                    None,
                    x,
                    y,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )?;
            }
            let _ = SetFocus(Some(if editing { self.hwnd } else { self.child(ALL)? }));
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
                canvas::draw(dc, w, h, view, &self.canvas_fonts);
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
                    let _ = SetFocus(Some(self.hwnd));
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
                    let hover = canvas::hover(w, h, x, y, view);
                    if hover.is_some() && view.hover.is_none() {
                        // User32 copies this request. It retains no Rust pointer.
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: self.hwnd,
                            dwHoverTime: 0,
                        });
                    }
                    if hover.is_some_and(Action::handle)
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
    pub(super) fn next(
        &self,
        view: Option<&View>,
        image: Option<std::os::windows::io::BorrowedHandle<'_>>,
    ) -> Result<Event> {
        use std::os::windows::io::AsRawHandle;
        let command = |id| Ok(Event::Command(if id == CLOSE_WINDOW { CLOSE } else { id }));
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
                // The UI owns the join handle for this entire call. Wake as
                // soon as a thumbnail finishes instead of losing a timer tick
                // per picture. Input, paint and cancellation still wake the
                // same thread, with the regular timer as a fallback.
                if let Some(thread) = image
                    && MsgWaitForMultipleObjectsEx(
                        Some(&[HANDLE(thread.as_raw_handle())]),
                        u32::MAX,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    ) == WAIT_OBJECT_0
                {
                    return command(TICK);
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
                        WM_TIMER if m.wParam.0 == SEARCH_DELAY => {
                            let _ = KillTimer(Some(self.hwnd), SEARCH_DELAY);
                            if view.is_none() {
                                return command(APPLY_QUERY);
                            }
                            continue;
                        }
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
                if matches!(m.message, WM_MOUSEMOVE | WM_MOUSELEAVE)
                    && GetParent(m.hwnd).ok() == Some(self.hwnd)
                {
                    let id = GetDlgCtrlID(m.hwnd) as u16;
                    if !matches!(
                        id,
                        SEARCH
                            | SEARCH_FRAME
                            | TITLE
                            | HEADER_RULE
                            | EMPTY
                            | PAGE
                            | BUDGET
                            | NOTICE
                    ) {
                        let over = m.message == WM_MOUSEMOVE;
                        let old = GetWindowLongPtrW(m.hwnd, GWLP_USERDATA);
                        if (old & 2 != 0) != over {
                            SetWindowLongPtrW(m.hwnd, GWLP_USERDATA, old ^ 2);
                            let _ = InvalidateRect(Some(m.hwnd), None, false);
                            if over {
                                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                    dwFlags: TME_LEAVE,
                                    hwndTrack: m.hwnd,
                                    ..Default::default()
                                });
                            }
                        }
                    }
                }
                if m.message == WM_KEYDOWN {
                    if choices::repeated_activation(&m)
                        && GetParent(m.hwnd).ok() == Some(self.hwnd)
                        && matches!(
                            GetDlgCtrlID(m.hwnd) as u16,
                            SORT | MINIMIZE_WINDOW | CLOSE_WINDOW
                        )
                    {
                        continue;
                    }
                    match VIRTUAL_KEY(m.wParam.0 as u16) {
                        VK_F if view.is_none() && GetKeyState(i32::from(VK_CONTROL.0)) < 0 => {
                            self.focus_search()?;
                            continue;
                        }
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
                let caption_up = view.is_some()
                    && m.message == WM_LBUTTONUP
                    && GetParent(m.hwnd).ok() == Some(self.hwnd)
                    && matches!(GetDlgCtrlID(m.hwnd) as u16, MINIMIZE_WINDOW | CLOSE_WINDOW);
                if !IsDialogMessageW(self.hwnd, &m).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                // Releasing outside a caption button cancels its click. Give
                // Space and Enter back to the canvas while we still own focus.
                if caption_up && GetFocus() == m.hwnd {
                    let _ = SetFocus(Some(self.hwnd));
                }
            }
        }
    }
}
