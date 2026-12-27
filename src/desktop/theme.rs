pub(super) use super::palette::Fonts;
use super::{palette::*, *};
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;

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
    // SAFETY: the native control is borrowed for the draw. Page buttons
    // store a boolean indicating the current section in their user data.
    let selected = unsafe { GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) } == 1;
    let active = matches!(id, START | APPLY) || selected;
    let back =
        if matches!(id, START | APPLY | VIDEO | AUDIO) || PAGES.iter().any(|&(tab, _)| id == tab) {
            BASE
        } else {
            CARD
        };
    palette::button(item, active, back)
}
