//! GDI objects stay on the window thread. Keep fonts alive until the last
//! child has been destroyed. Nothing here crosses into the media worker.
use super::*;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};

pub(crate) const BASE: COLORREF = rgb(0x15171c);
pub(crate) const CARD: COLORREF = rgb(0x20232b);
pub(crate) const FIELD: COLORREF = rgb(0x333842);
pub(crate) const MINT: COLORREF = rgb(0x58f5b5);
pub(crate) const TEXT: COLORREF = rgb(0xf5f7fa);
pub(crate) const MUTED: COLORREF = rgb(0xb5bfce);
pub(crate) const STRIP: COLORREF = rgb(0x1a302d);
pub(crate) const LINE: COLORREF = rgb(0x363b46);
pub(crate) const HOVER: COLORREF = rgb(0x303641);
pub(crate) const FAINT: COLORREF = rgb(0x939eb1);
pub(crate) const WELL: COLORREF = rgb(0x171a20);
pub(crate) const CONTROL: COLORREF = rgb(0x282c35);
pub(crate) const ACCENT: COLORREF = rgb(0x233b36);
pub(crate) const CORAL: COLORREF = rgb(0xff9187);
const fn rgb(hex: u32) -> COLORREF {
    COLORREF(hex.swap_bytes() >> 8)
}

pub(crate) fn caption_fill(close: bool, pressed: bool) -> COLORREF {
    match (close, pressed) {
        (true, true) => rgb(0x982a36),
        (true, false) => rgb(0xc42b3b),
        (false, true) => FIELD,
        (false, false) => HOVER,
    }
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
            return Err(Error::Settings("Cannot create the interface font."));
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

pub(crate) struct Fonts {
    fonts: [Font; 4],
    _faces: [Option<Typeface>; 2],
}
impl Fonts {
    pub(crate) fn new(dpi: i32) -> Result<Self, Error> {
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
    pub(crate) fn handle(&self, index: usize) -> HFONT {
        self.fonts[index].0
    }
    pub(crate) fn assign(&self, hwnd: HWND, index: usize) {
        // SAFETY: the owning form outlives the child and retains the font.
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(self.handle(index).0 as usize)),
                None,
            );
        }
    }
}

// Stock brush and pen belong to the DC. SaveDC makes every selection local
// to this paint operation, including when the control is disabled.
pub(crate) fn tile(dc: HDC, r: RECT, fill: COLORREF, edge: COLORREF, arc: i32) {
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

pub(crate) fn button(item: &DRAWITEMSTRUCT, active: bool, back: COLORREF) -> LRESULT {
    let dc = item.hDC;
    let mut r = item.rcItem;
    let disabled = item.itemState.0 & ODS_DISABLED.0 != 0;
    let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
    let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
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
