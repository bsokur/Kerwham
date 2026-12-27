//! GDI objects stay on the window thread. Keep fonts alive until the last
//! child has been destroyed. Nothing here crosses into the media worker.
use super::*;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};

const BASE: COLORREF = rgb(0x15171c);
const CARD: COLORREF = rgb(0x20232b);
const FIELD: COLORREF = rgb(0x333842);
const MINT: COLORREF = rgb(0x58f5b5);
const TEXT: COLORREF = rgb(0xf5f7fa);
const MUTED: COLORREF = rgb(0xb5bfce);
const STRIP: COLORREF = rgb(0x1a302d);
const fn rgb(hex: u32) -> COLORREF {
    COLORREF(hex.swap_bytes() >> 8)
}

struct Typeface(HANDLE);
impl Typeface {
    fn load(data: &'static [u8]) -> Option<Self> {
        let mut n = 0;
        // SAFETY: the unmodified OFL font has static storage. Windows copies
        // its bytes and returns a process-private token, never a system install.
        let token = unsafe {
            AddFontMemResourceEx(
                data.as_ptr().cast(),
                data.len().try_into().ok()?,
                None,
                &raw mut n,
            )
        };
        if token.is_invalid() {
            None
        } else {
            Some(Self(token))
        }
    }
}
impl Drop for Typeface {
    fn drop(&mut self) {
        // SAFETY: font handles are dropped before these private tokens.
        unsafe {
            let _ = RemoveFontMemResourceEx(self.0);
        }
    }
}
struct Font(HFONT);
impl Font {
    fn make(size: i32, bold: bool, custom: bool) -> Result<Self, Error> {
        let name = if custom {
            w!("Space Grotesk")
        } else {
            w!("Segoe UI")
        };
        // SAFETY: borrow a static NUL-terminated family name. One private
        // HFONT is transferred to this owner on success.
        let f = unsafe {
            CreateFontW(
                -size,
                0,
                0,
                0,
                if bold { 700 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                name,
            )
        };
        if f.is_invalid() {
            return Err(Error::Settings("Cannot create the settings font."));
        }
        Ok(Self(f))
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: all controls borrowing this HFONT are destroyed first.
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

pub(super) struct Fonts {
    fonts: [Font; 4],
    _faces: [Option<Typeface>; 2],
}
impl Fonts {
    pub(super) fn new(dpi: i32) -> Result<Self, Error> {
        let faces = [
            Typeface::load(include_bytes!(
                "../../brand/fonts/SpaceGrotesk_400Regular.ttf"
            )),
            Typeface::load(include_bytes!("../../brand/fonts/SpaceGrotesk_700Bold.ttf")),
        ];
        let make =
            |size, bold| Font::make(scale(size, dpi), bold, faces[usize::from(bold)].is_some());
        let fonts = [
            make(16, false)?,
            make(14, false)?,
            make(19, true)?,
            make(28, true)?,
        ];
        Ok(Self {
            fonts,
            _faces: faces,
        })
    }
    pub(super) fn assign(&self, hwnd: HWND, index: usize) {
        // SAFETY: the owning form outlives the child and retains the font.
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(self.fonts[index].0.0 as usize)),
                None,
            );
        }
    }
}

// Stock brush and pen belong to the DC. SaveDC makes every selection local
// to this paint operation, including when the control is disabled.
fn tile(dc: HDC, r: RECT, fill: COLORREF, edge: COLORREF, arc: i32) {
    // SAFETY: caller lends a live DC for this synchronous draw only.
    unsafe {
        let state = SaveDC(dc);
        if state == 0 {
            return;
        }
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, edge);
        let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, arc, arc);
        let _ = RestoreDC(dc, state);
    }
}

pub(super) fn paint(hwnd: HWND) -> LRESULT {
    // SAFETY: WM_PAINT pairs one BeginPaint with EndPaint on the owner
    // thread. All brushes are stock objects. The client clips its children.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut bounds = RECT::default();
        if !dc.is_invalid() && GetClientRect(hwnd, &mut bounds).is_ok() {
            let d = (bounds.right * 96 + WIDTH / 2) / WIDTH;
            let state = SaveDC(dc);
            if state != 0 {
                SetDCBrushColor(dc, BASE);
                FillRect(dc, &bounds, HBRUSH(GetStockObject(DC_BRUSH).0));
                for (x, y, w, h, fill) in [
                    (24, 88, 760, 64, STRIP),
                    (24, 168, 372, 252, CARD),
                    (412, 168, 372, 252, CARD),
                    (24, 436, 760, 66, CARD),
                ] {
                    let y = if y >= 168 { y + window::NAV } else { y };
                    let r = RECT {
                        left: scale(x, d),
                        top: scale(y, d),
                        right: scale(x + w, d),
                        bottom: scale(y + h, d),
                    };
                    tile(dc, r, fill, fill, scale(22, d));
                }
                let _ = RestoreDC(dc, state);
            }
        }
        let _ = EndPaint(hwnd, &ps);
    }
    LRESULT(0)
}

pub(super) fn colors(dc: HDC, child: HWND, edit: bool) -> LRESULT {
    // SAFETY: WM_CTLCOLOR supplies a borrowed child and its live DC. Return
    // a stock brush, not an application allocation that could expire.
    unsafe {
        let id = GetDlgCtrlID(child) as u16;
        let bg = match id {
            NAME | TAG | NOTICE => BASE,
            STATUS | INPUTS | SOURCE => STRIP,
            HISTORY | GRACE | LIMIT if edit => FIELD,
            _ => CARD,
        };
        let fg = match id {
            STATUS | ESTIMATE => MINT,
            TAG | DETAIL | HINT | NOTE | INPUTS | NOTICE | PATH_TEXT => MUTED,
            _ => TEXT,
        };
        SetBkColor(dc, bg);
        SetTextColor(dc, fg);
        SetDCBrushColor(dc, bg);
        LRESULT(GetStockObject(DC_BRUSH).0 as isize)
    }
}

pub(super) fn button(item: &DRAWITEMSTRUCT) -> LRESULT {
    let id = item.CtlID as u16;
    let dc = item.hDC;
    let mut r = item.rcItem;
    // SAFETY: the native control is borrowed for the draw. Page buttons
    // store a boolean indicating the current section in their user data.
    let selected = unsafe { GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) } == 1;
    let active = matches!(id, START | APPLY) || selected;
    let disabled = item.itemState.0 & ODS_DISABLED.0 != 0;
    let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
    let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
    let back =
        if matches!(id, START | APPLY | VIDEO | AUDIO) || PAGES.iter().any(|&(tab, _)| id == tab) {
            BASE
        } else {
            CARD
        };
    let fill = if disabled {
        CARD
    } else if pressed {
        rgb(0x41be91)
    } else if active {
        MINT
    } else {
        FIELD
    };
    let fg = if disabled {
        rgb(0x919bad)
    } else if active || pressed {
        BASE
    } else {
        TEXT
    };
    let edge = if focused {
        if active { TEXT } else { MINT }
    } else if active && !disabled {
        fill
    } else {
        rgb(0x414753)
    };
    // SAFETY: DRAWITEMSTRUCT lends its control and DC for this call. Copy
    // the label into bounded storage and restore all changes before returning.
    unsafe {
        let old = SaveDC(dc);
        if old == 0 {
            return LRESULT(0);
        }
        SetDCBrushColor(dc, back);
        FillRect(dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
        let radius = (r.bottom - r.top) / 3;
        tile(dc, r, fill, edge, radius);
        if focused {
            r.left += 3;
            r.right -= 3;
            r.top += 3;
            r.bottom -= 3;
            let _ = DrawFocusRect(dc, &r);
        }
        let mut text = [0u16; 256];
        let count = GetWindowTextW(item.hwndItem, &mut text);
        let font = SendMessageW(item.hwndItem, WM_GETFONT, None, None);
        if font.0 != 0 {
            SelectObject(dc, HGDIOBJ(font.0 as *mut _));
        }
        SetTextColor(dc, fg);
        SetBkMode(dc, TRANSPARENT);
        r.left += 5;
        r.right -= 5;
        if let Some(label) = text.get_mut(..count as usize) {
            DrawTextW(
                dc,
                label,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }
        let _ = RestoreDC(dc, old);
    }
    LRESULT(1)
}
