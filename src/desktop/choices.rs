//! A transient, owner-drawn LISTBOX. Windows supplies the accessible
//! strings and keyboard search. Only this STA tracks a tentative choice.
use super::{
    Error,
    palette::{ACCENT, FAINT, Fonts, HOVER, MINT, TEXT},
    scale,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::{DRAWITEMSTRUCT, ODS_SELECTED},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, w},
};

pub(crate) const ID: u16 = 223;

// Focus moves between the button and the popup while a key can still be
// held. Bit 30 distinguishes auto-repeat from the first key press.
pub(crate) fn repeated_activation(msg: &MSG) -> bool {
    msg.message == WM_KEYDOWN
        && msg.lParam.0 & (1 << 30) != 0
        && matches!(VIRTUAL_KEY(msg.wParam.0 as u16), VK_RETURN | VK_SPACE)
}

pub(super) enum Route {
    Dispatch,
    Handled,
    Dismiss,
    Defer,
}

pub(crate) const ROW: i32 = 36;
const MAX_ROWS: i32 = 8;
const UNAVAILABLE: Error = Error::Settings("Cannot display these choices.");

pub(super) struct Dropdown {
    pub(super) list: HWND,
    pub(super) anchor: HWND,
    pub(super) panel: RECT,
    pub(super) visible: i32,
    pub(super) count: i32,
    pub(super) dpi: i32,
}

impl Drop for Dropdown {
    fn drop(&mut self) {
        // SAFETY: destroy only our own child, before its parent and borrowed
        // font retire. Never steal focus back from a different window.
        unsafe {
            if GetCapture() == self.list {
                let _ = ReleaseCapture();
            }
            if GetFocus() == self.list {
                let _ = SetFocus(Some(self.anchor));
            }
            let _ = DestroyWindow(self.list);
            let flags = GetWindowLongPtrW(self.anchor, GWLP_USERDATA);
            SetWindowLongPtrW(self.anchor, GWLP_USERDATA, flags & !4);
            let _ = InvalidateRect(Some(self.anchor), None, false);
        }
    }
}

fn place(client: RECT, anchor: RECT, width: i32, count: i32, dpi: i32) -> RECT {
    let px = |units| scale(units, dpi);
    let gap = px(5);
    let inset = px(10);
    let width = width
        .max(anchor.right - anchor.left)
        .min(client.right - 2 * inset);
    let left = anchor.left.min(client.right - inset - width).max(inset);
    let above = anchor.top - gap - inset;
    let below = client.bottom - inset - anchor.bottom - gap;
    let row = px(ROW);
    let height = count.min(MAX_ROWS).min(above.max(below) / row) * row;
    let top = if height <= below {
        anchor.bottom + gap
    } else {
        anchor.top - gap - height
    };
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

impl Dropdown {
    pub(super) fn open(
        owner: HWND,
        anchor: HWND,
        fonts: &Fonts,
        dpi: i32,
        labels: &[impl AsRef<str>],
        current: Option<usize>,
    ) -> Result<Self, Error> {
        let count = i32::try_from(labels.len()).map_err(|_| UNAVAILABLE)?;
        let px = |units| scale(units, dpi);
        let rows: Vec<_> = labels.iter().map(|s| HSTRING::from(s.as_ref())).collect();
        let width = Self::choice_width(anchor, fonts, &rows)?;
        // SAFETY: the child is created hidden and guarded immediately.
        // The system class copies each terminated string before return.
        // No pointer into application state reaches the window procedure.
        unsafe {
            let mut r = RECT::default();
            GetWindowRect(anchor, &mut r)?;
            let mut origin = POINT::default();
            if !ClientToScreen(owner, &mut origin).as_bool() {
                return Err(UNAVAILABLE);
            }
            let _ = OffsetRect(&mut r, -origin.x, -origin.y);
            let mut client = RECT::default();
            GetClientRect(owner, &mut client)?;
            let area = place(client, r, width + px(60), count, dpi);
            let (w, h) = (area.right - area.left, area.bottom - area.top);
            if w <= 0 || h < px(ROW) {
                return Err(UNAVAILABLE);
            }
            let style = LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT;
            let list = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("LISTBOX"),
                w!("Choices"),
                WS_CHILD | WS_CLIPSIBLINGS | WINDOW_STYLE(style as u32),
                0,
                0,
                0,
                0,
                Some(owner),
                Some(HMENU(usize::from(ID) as *mut _)),
                None,
                None,
            )?;
            let popup = Dropdown {
                list,
                anchor,
                panel: RECT {
                    right: w,
                    bottom: h,
                    ..Default::default()
                },
                count,
                visible: h / px(ROW),
                dpi,
            };
            fonts.assign(list, 0);
            for (i, text) in rows.iter().enumerate() {
                if SendMessageW(
                    list,
                    LB_ADDSTRING,
                    None,
                    Some(LPARAM(text.as_ptr() as isize)),
                )
                .0 != i as isize
                {
                    return Err(UNAVAILABLE);
                }
            }
            // SetWindowRgn takes ownership only on success.
            let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, px(19), px(19));
            if region.is_invalid() {
                return Err(UNAVAILABLE);
            }
            if SetWindowRgn(list, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
                return Err(UNAVAILABLE);
            }
            SetWindowPos(
                list,
                Some(HWND_TOP),
                area.left,
                area.top,
                w,
                h,
                SWP_NOACTIVATE,
            )?;
            if let Some(index) = current.filter(|&i| i < labels.len()) {
                SetWindowLongPtrW(list, GWLP_USERDATA, (index + 1) as isize);
                SendMessageW(list, LB_SETCURSEL, Some(WPARAM(index)), None);
                let top = (index as i32 - h / px(ROW) / 2).max(0);
                SendMessageW(list, LB_SETTOPINDEX, Some(WPARAM(top as usize)), None);
            }
            let flags = GetWindowLongPtrW(anchor, GWLP_USERDATA);
            // The menu loop can consume the anchor's pending WM_MOUSELEAVE.
            SetWindowLongPtrW(anchor, GWLP_USERDATA, (flags & !2) | 4);
            let _ = InvalidateRect(Some(anchor), None, false);
            let _ = ShowWindow(list, SW_SHOWNOACTIVATE);
            let _ = SetFocus(Some(list));
            Ok(popup)
        }
    }

    fn choice_width(anchor: HWND, fonts: &Fonts, rows: &[HSTRING]) -> Result<i32, Error> {
        // SAFETY: borrow the form font synchronously and restore it before
        // releasing the DC. No application state is retained.
        unsafe {
            let dc = GetDC(Some(anchor));
            if dc.is_invalid() {
                return Err(UNAVAILABLE);
            }
            let old = SelectObject(dc, fonts.handle(0).into());
            let width = rows.iter().try_fold(0, |width: i32, text| {
                let mut size = SIZE::default();
                if text.len() >= CHOICE_CAPACITY
                    || !GetTextExtentPoint32W(dc, text, &mut size).as_bool()
                {
                    return Err(UNAVAILABLE);
                }
                Ok(width.max(size.cx))
            });
            SelectObject(dc, old);
            ReleaseDC(Some(anchor), dc);
            width
        }
    }
}

impl Dropdown {
    pub(super) fn top(&self) -> i32 {
        // SAFETY: the list belongs to this STA and remains live until Drop.
        unsafe { SendMessageW(self.list, LB_GETTOPINDEX, None, None).0 as i32 }
    }

    fn selected(&self) -> Option<usize> {
        // SAFETY: synchronous scalar query on our private listbox.
        let i = unsafe { SendMessageW(self.list, LB_GETCURSEL, None, None).0 } as usize;
        (i < self.count as usize).then_some(i)
    }

    fn scroll(&self, target: i32) {
        let top = target.clamp(0, self.count - self.visible);
        if top == self.top() {
            return;
        }
        // SAFETY: keep the tentative keyboard choice visible. All indices
        // refer to the fixed rows of this live list.
        unsafe {
            if let Some(i) = self.selected() {
                let next = i.clamp(top as usize, (top + self.visible - 1) as usize);
                SendMessageW(self.list, LB_SETCURSEL, Some(WPARAM(next)), None);
            }
            SendMessageW(self.list, LB_SETTOPINDEX, Some(WPARAM(top as usize)), None);
            let _ = InvalidateRect(Some(self.list), None, false);
        }
    }

    fn scrollbar(&self, msg: &MSG, drag: &mut Option<i32>) -> bool {
        // A fully visible list needs no synchronous scroll-position query.
        if self.count <= self.visible {
            return false;
        }
        let Some(thumb) = choice_thumb(self.panel, self.dpi, self.visible, self.count, self.top())
        else {
            return false;
        };
        let x = msg.lParam.0 as i16 as i32;
        let y = (msg.lParam.0 >> 16) as i16 as i32;
        let inset = scale(9, self.dpi);
        let height = thumb.bottom - thumb.top;
        // SAFETY: capture only while dragging this list's thumb. Both mouse
        // release and dismissal release it if still held by our child.
        unsafe {
            if GetCapture() != self.list {
                *drag = None;
            }
            if drag.is_none() {
                if x < self.panel.right - scale(11, self.dpi) {
                    return false;
                }
                if msg.message != WM_LBUTTONDOWN {
                    return true;
                }
                let _ = SetCapture(self.list);
                *drag = Some(if (thumb.top..thumb.bottom).contains(&y) {
                    y - thumb.top
                } else {
                    height / 2
                });
            }
            if let Some(offset) = *drag {
                let travel = (self.panel.bottom - 2 * inset - height).max(1);
                let pos = (y - inset - offset).clamp(0, travel);
                self.scroll((pos * (self.count - self.visible) + travel / 2) / travel);
            }
            if msg.message == WM_LBUTTONUP {
                *drag = None;
                let _ = ReleaseCapture();
            }
        }
        true
    }

    pub(super) fn track(
        &self,
        owner: HWND,
        suspended: impl Fn() -> bool,
        mut route: impl FnMut(&MSG, bool) -> Result<Route, Error>,
    ) -> Result<Option<usize>, Error> {
        let list = self.list;
        let mut msg = MSG::default();
        let mut wheel = 0i32;
        let mut down = None;
        let mut drag = None;
        // SAFETY: all controls remain owned by this STA. No window procedure
        // borrows App. Defer commands to the main loop after dropping the list.
        unsafe {
            while GetFocus() == list && !suspended() && IsWindowVisible(owner).as_bool() {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => return Err(windows::core::Error::from_thread().into()),
                    0 => {
                        PostQuitMessage(msg.wParam.0 as i32);
                        break;
                    }
                    _ => {}
                }
                // GetMessage can dispatch a focus change before returning a
                // pending command. Let the owner preserve its queued work first.
                let focused = !suspended() && GetFocus() == list;
                match route(&msg, focused)? {
                    Route::Defer => {
                        // Callers only defer scalar messages to their own form.
                        PostMessageW(Some(owner), msg.message, msg.wParam, msg.lParam)?;
                        break;
                    }
                    Route::Dismiss => break,
                    Route::Handled => continue,
                    Route::Dispatch if !focused => break,
                    Route::Dispatch => {}
                }
                if matches!(
                    msg.message,
                    WM_LBUTTONDOWN | WM_NCLBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
                ) && msg.hwnd != list
                {
                    break;
                }
                if msg.hwnd == list {
                    if repeated_activation(&msg) {
                        continue;
                    }
                    match msg.message {
                        WM_KEYDOWN => match VIRTUAL_KEY(msg.wParam.0 as u16) {
                            VK_ESCAPE => break,
                            VK_TAB => {
                                PostMessageW(
                                    Some(self.anchor),
                                    WM_KEYDOWN,
                                    msg.wParam,
                                    msg.lParam,
                                )?;
                                break;
                            }
                            VK_RETURN | VK_SPACE => return Ok(self.selected()),
                            _ => {}
                        },
                        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                            if self.scrollbar(&msg, &mut drag) {
                                down = None;
                                continue;
                            }
                            let hit = SendMessageW(list, LB_ITEMFROMPOINT, None, Some(msg.lParam)).0
                                as usize;
                            if hit >= self.count as usize {
                                continue;
                            }
                            if msg.message == WM_LBUTTONDOWN {
                                down = Some(hit);
                            }
                            if msg.message == WM_LBUTTONUP && down.take() == Some(hit) {
                                return Ok(Some(hit));
                            }
                            if self.selected() != Some(hit) {
                                SendMessageW(list, LB_SETCURSEL, Some(WPARAM(hit)), None);
                            }
                            continue;
                        }
                        WM_MOUSEWHEEL => {
                            wheel += (msg.wParam.0 >> 16) as i16 as i32;
                            let lines = wheel / 120;
                            wheel %= 120;
                            if lines != 0 {
                                self.scroll(self.top() - lines * 3);
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if msg.hwnd == list && matches!(msg.message, WM_KEYDOWN | WM_CHAR) {
                    let _ = InvalidateRect(Some(list), None, false);
                }
            }
        }
        Ok(None)
    }
}

// Includes the terminator. Allow long executable paths plus audio details.
const CHOICE_CAPACITY: usize = 8192;

fn choice_thumb(panel: RECT, dpi: i32, visible: i32, count: i32, top: i32) -> Option<RECT> {
    if count <= visible || visible <= 0 {
        return None;
    }
    let px = |v| scale(v, dpi);
    let track = panel.bottom - px(9) * 2;
    let length = (track * visible / count).max(px(22));
    let y = px(9) + (track - length) * top / (count - visible);
    Some(RECT {
        left: panel.right - px(7),
        right: panel.right - px(4),
        top: y,
        bottom: y + length,
    })
}

pub(crate) fn draw(
    item: &DRAWITEMSTRUCT,
    dpi: i32,
    font: impl Into<HGDIOBJ>,
    icons: impl Into<HGDIOBJ>,
) -> LRESULT {
    let list = item.hwndItem;
    let dc = item.hDC;
    let r = item.rcItem;
    let index = WPARAM(item.itemID as usize);
    let mut text = [0u16; CHOICE_CAPACITY];
    // SAFETY: this STA populates the private LBS_HASSTRINGS control once,
    // before showing it. Labels are immutable throughout drawing. Check the
    // UTF-16 length including space for the terminator before LB_GETTEXT.
    // Clip the common outline and scroll marker to this row, then restore
    // the borrowed DC before returning to the Windows listbox.
    unsafe {
        let n = SendMessageW(list, LB_GETTEXTLEN, Some(index), None).0 as usize;
        if n >= text.len() {
            return LRESULT(0);
        }
        let copied = SendMessageW(
            list,
            LB_GETTEXT,
            Some(index),
            Some(LPARAM(text.as_mut_ptr() as isize)),
        )
        .0;
        let mut panel = RECT::default();
        if copied != n as isize || GetClientRect(list, &mut panel).is_err() {
            return LRESULT(0);
        }
        let count = SendMessageW(list, LB_GETCOUNT, None, None).0 as i32;
        let top = SendMessageW(list, LB_GETTOPINDEX, None, None).0 as i32;
        let checked = GetWindowLongPtrW(list, GWLP_USERDATA) == index.0 as isize + 1;
        let hot = item.itemState.0 & ODS_SELECTED.0 != 0;
        let saved = SaveDC(dc);
        if saved == 0 {
            return LRESULT(0);
        }
        let px = |v| scale(v, dpi);
        let block = |bounds: RECT, fill, edge, arc| {
            SetDCBrushColor(dc, fill);
            SetDCPenColor(dc, edge);
            let a = px(arc);
            let _ = RoundRect(
                dc,
                bounds.left,
                bounds.top,
                bounds.right,
                bounds.bottom,
                a,
                a,
            );
        };
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        block(panel, COLORREF(0x231c19), COLORREF(0x5b4d46), 19);
        let visible = panel.bottom / (r.bottom - r.top).max(1);
        let thumb = choice_thumb(panel, dpi, visible, count, top);
        let mut inset = r;
        let _ = InflateRect(&mut inset, -px(5), -px(3));
        if thumb.is_some() {
            inset.right -= px(5);
        }
        if hot || checked {
            let fill = if checked { ACCENT } else { HOVER };
            block(inset, fill, fill, 12);
        }
        let mut bounds = r;
        bounds.left += px(15);
        bounds.right = inset.right - px(34);
        let style = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
        SetTextColor(dc, if checked { MINT } else { TEXT });
        DrawTextW(
            dc,
            &mut text[..n],
            &mut bounds,
            style | DT_PATH_ELLIPSIS | DT_END_ELLIPSIS,
        );
        if checked {
            let mut mark = RECT {
                left: bounds.right,
                right: inset.right,
                ..r
            };
            SelectObject(dc, icons.into());
            DrawTextW(dc, &mut [0xe73e], &mut mark, style | DT_CENTER);
        }
        if let Some(thumb) = thumb {
            block(thumb, FAINT, FAINT, 3);
        }
        let _ = RestoreDC(dc, saved);
    }
    LRESULT(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_fit_whole_rows_on_either_side_of_the_field() {
        for dpi in [64, 72, 96, 120, 144, 192, 384] {
            let px = |value| scale(value, dpi);
            for (height, y) in [(644, 76), (670, 90), (670, 315), (670, 490), (670, 592)] {
                let client = RECT {
                    right: px(920),
                    bottom: px(height),
                    ..Default::default()
                };
                let field = RECT {
                    left: px(708),
                    right: px(895),
                    top: px(y),
                    bottom: px(y + 38),
                };
                for count in [1, 5, 8, 32, 400] {
                    for width in [px(80), px(1200)] {
                        let area = place(client, field, width, count, dpi);
                        assert!(area.top >= 0 && area.bottom <= client.bottom);
                        assert!(area.left >= 0 && area.right <= client.right);
                        assert!(area.bottom < field.top || area.top > field.bottom);
                        assert_eq!(area.bottom - area.top, count.min(MAX_ROWS) * px(ROW));
                        assert!(area.right - area.left >= field.right - field.left);
                    }
                }
            }
        }
    }
}
