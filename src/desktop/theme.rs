//! Owner-drawn native controls with the Gallery palette. No images, animation
//! loop or per-paint handle allocation. The window owns the font through teardown.
use super::{palette::*, *};
use windows::Win32::UI::{
    Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
    Input::KeyboardAndMouse::GetFocus,
};

const fn rgb(hex: u32) -> COLORREF {
    COLORREF(hex.swap_bytes() >> 8)
}
const LINE: COLORREF = rgb(0x363b46);
const HOVER: COLORREF = rgb(0x303641);
const FAINT: COLORREF = rgb(0x939eb1);
const WELL: COLORREF = rgb(0x171a20);
const CONTROL: COLORREF = rgb(0x282c35);
const ACCENT: COLORREF = rgb(0x233b36);
const CORAL: COLORREF = rgb(0xff9187);

// There is one registered Settings class per process. Copy handles on the
// owner STA instead of retaining a borrow of Form across window callbacks.
#[derive(Clone, Copy)]
struct Assets {
    dpi: i32,
    icons: HGDIOBJ,
    title: HGDIOBJ,
    regular: HGDIOBJ,
}
thread_local! {
    static ASSETS:std::cell::Cell<Option<Assets>>=const{std::cell::Cell::new(None)};
}
fn assets() -> Option<Assets> {
    ASSETS.try_with(std::cell::Cell::get).ok().flatten()
}

pub(super) struct Icons(HFONT);
impl Icons {
    pub(super) fn new(dpi: i32, fonts: &palette::Fonts) -> Result<Self, Error> {
        // SAFETY: immutable terminated family name. The sole owned HFONT
        // transfers to this guard before another fallible operation.
        let font = unsafe {
            CreateFontW(
                -scale(17, dpi),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe Fluent Icons"),
            )
        };
        if font.is_invalid() {
            return Err(Error::Settings("Cannot load Settings icons."));
        }
        ASSETS.set(Some(Assets {
            dpi,
            icons: font.into(),
            title: fonts.handle(3).into(),
            regular: fonts.handle(0).into(),
        }));
        Ok(Self(font))
    }
}
impl Drop for Icons {
    fn drop(&mut self) {
        let _ = ASSETS.try_with(|a| a.set(None));
        // SAFETY: no child or draw DC still has this font selected.
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

pub(super) fn rect([x, y, w, h]: [i32; 4], d: i32) -> RECT {
    RECT {
        left: scale(x, d),
        top: scale(y, d),
        right: scale(x + w, d),
        bottom: scale(y + h, d),
    }
}

pub(super) fn paint(hwnd: HWND) -> LRESULT {
    // SAFETY: one BeginPaint/EndPaint pair on the owner thread. The
    // clipping region excludes all native children, including edit fields.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        if !dc.is_invalid()
            && let Some(skin) = assets()
        {
            let d = skin.dpi;
            let state = SaveDC(dc);
            if state != 0 {
                SetDCBrushColor(dc, BASE);
                FillRect(dc, &ps.rcPaint, HBRUSH(GetStockObject(DC_BRUSH).0));
                let icon = rect([26, 20, 35, 35], d);
                let title = rect([78, 17, 154, 41], d);
                if RectVisible(dc, &icon).as_bool() || RectVisible(dc, &title).as_bool() {
                    SetBkMode(dc, TRANSPARENT);
                    SelectObject(dc, skin.title);
                    let ink = Ink {
                        dc,
                        font: skin.title,
                        icons: skin.icons,
                        r: icon,
                        dpi: d,
                        disabled: false,
                    };
                    tile(dc, icon, MINT, MINT, scale(18, d));
                    ink.glyph(icon, 0xe713, BASE);
                    let mut name = [0u16; 8];
                    for (c, v) in name.iter_mut().zip("Settings".encode_utf16()) {
                        *c = v;
                    }
                    ink.text(title, &mut name, TEXT, DT_LEFT);
                }
                let divider = rect([804, 25, 1, 25], d);
                SetDCBrushColor(dc, LINE);
                FillRect(dc, &divider, HBRUSH(GetStockObject(DC_BRUSH).0));
                for area in [
                    [26, window::HEADER_HEIGHT, 868, 68],
                    [26, 210, 426, 296],
                    [468, 210, 426, 296],
                    [26, 522, 868, 70],
                ] {
                    let r = rect(area, d);
                    if RectVisible(dc, &r).as_bool() {
                        tile(dc, r, CARD, CARD, scale(20, d));
                    }
                }
                let page = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u16;
                let focus = Some(GetFocus()).filter(|f| !f.is_invalid());
                for &id in window::fields(page) {
                    if matches!(id, LEVEL_PRESET..=LEVEL_TWO)
                        && !GetDlgItem(Some(hwnd), i32::from(id))
                            .is_ok_and(|c| IsWindowVisible(c).as_bool())
                    {
                        continue;
                    }
                    let r = rect(window::number_box(id), d);
                    if RectVisible(dc, &r).as_bool() {
                        let focused = focus.is_some_and(|f| GetDlgCtrlID(f) == i32::from(id));
                        tile(dc, r, WELL, if focused { MINT } else { LINE }, scale(14, d));
                    }
                }
                let _ = RestoreDC(dc, state);
            }
        }
        let _ = EndPaint(hwnd, &ps);
    }
    LRESULT(0)
}

pub(super) fn colors(dc: HDC, child: HWND, edit: bool) -> LRESULT {
    // SAFETY: the child and DC are borrowed for WM_CTLCOLOR. A disabled
    // EDIT sends WM_CTLCOLORSTATIC and still needs its field background.
    unsafe {
        let id = GetDlgCtrlID(child) as u16;
        let bg = match id {
            NOTICE => BASE,
            HISTORY | GRACE | LIMIT | LEVEL_GAME..=LEVEL_TWO => WELL,
            _ if edit => WELL,
            _ => CARD,
        };
        let fg = match id {
            ESTIMATE | PREVIEW | USAGE | WATCH_STATUS => MINT,
            DETAIL
            | NOTE
            | NOTICE
            | 136..=137
            | 139
            | 140
            | 148
            | 150..=152
            | 161..=164
            | 212..=218
            | SYSTEM_SCOPE
            | SYSTEM_MIX => MUTED,
            _ => TEXT,
        };
        SetBkColor(dc, bg);
        SetTextColor(dc, fg);
        SetDCBrushColor(dc, bg);
        LRESULT(GetStockObject(DC_BRUSH).0 as isize)
    }
}

struct Ink {
    dc: HDC,
    font: HGDIOBJ,
    icons: HGDIOBJ,
    r: RECT,
    dpi: i32,
    disabled: bool,
}
impl Ink {
    fn px(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }
    fn block(&self, r: RECT, fill: COLORREF, edge: COLORREF, arc: i32) {
        // SAFETY: draw selected stock objects on this borrowed control DC.
        unsafe {
            SetDCBrushColor(self.dc, fill);
            SetDCPenColor(self.dc, edge);
            let a = self.px(arc);
            let _ = RoundRect(self.dc, r.left, r.top, r.right, r.bottom, a, a);
        }
    }
    fn span(&self, left: i32, width: i32, height: i32) -> RECT {
        let top = (self.r.bottom - self.px(height)) / 2;
        RECT {
            left,
            top,
            right: left + self.px(width),
            bottom: top + self.px(height),
        }
    }
    fn text(&self, mut r: RECT, bytes: &mut [u16], color: COLORREF, align: DRAW_TEXT_FORMAT) {
        if bytes.is_empty() || r.left >= r.right {
            return;
        }
        // SAFETY: the text stays borrowed for measurement and drawing.
        // Use a single text run for simple labels. DrawText handles
        // ellipsis and shaping when a device or path needs them.
        unsafe {
            SetTextColor(self.dc, if self.disabled { FAINT } else { color });
            let mut size = SIZE::default();
            if bytes
                .iter()
                .all(|&v| v < 128 || (0xe000..0xf900).contains(&v))
                && GetTextExtentPoint32W(self.dc, bytes, &mut size).as_bool()
                && size.cx <= r.right - r.left
            {
                let x = if align == DT_RIGHT {
                    r.right - size.cx
                } else if align == DT_CENTER {
                    (r.right + r.left - size.cx) / 2
                } else {
                    r.left
                };
                let y = (r.top + r.bottom - size.cy) / 2;
                let _ = TextOutW(self.dc, x, y, bytes);
            } else {
                DrawTextW(
                    self.dc,
                    bytes,
                    &mut r,
                    DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
                );
            }
        }
    }
    fn glyph(&self, r: RECT, code: u16, color: COLORREF) {
        // SAFETY: both fonts outlive this synchronous WM_DRAWITEM.
        unsafe {
            SelectObject(self.dc, self.icons);
            self.text(r, &mut [code], color, DT_CENTER);
            SelectObject(self.dc, self.font);
        }
    }
    fn icon_label(&self, code: u16, text: &mut [u16], color: COLORREF) {
        let mut size = SIZE::default();
        // SAFETY: current text font and borrowed, bounded UTF-16.
        unsafe {
            let _ = GetTextExtentPoint32W(self.dc, text, &mut size);
        }
        let left = ((self.r.right - size.cx - self.px(27)) / 2).max(self.px(4));
        self.glyph(self.span(left, 20, 24), code, color);
        self.text(
            RECT {
                left: left + self.px(27),
                ..self.r
            },
            text,
            color,
            DT_LEFT,
        );
    }
    fn summary(&self, text: &mut [u16]) {
        let mut r = self.r;
        let split = text.iter().position(|&c| c == 9).unwrap_or(text.len());
        let (names, detail) = text.split_at_mut(split);
        if let Some((_, detail)) = detail.split_first_mut() {
            let mut size = SIZE::default();
            // SAFETY: measure only the trailing detection mode or video
            // format, in the same borrowed font in which it will be drawn.
            unsafe {
                let _ = GetTextExtentPoint32W(self.dc, detail, &mut size);
            }
            self.text(r, detail, MUTED, DT_RIGHT);
            r.right -= size.cx + self.px(16);
        }
        if equals(names, "Game") {
            let mut full = [0u16; 10];
            for (unit, v) in full.iter_mut().zip("Game audio".encode_utf16()) {
                *unit = v;
            }
            self.text(r, &mut full, MUTED, DT_LEFT);
        } else {
            self.text(r, names, MUTED, DT_LEFT);
        }
    }
    fn folder(&self, regular: HGDIOBJ, text: &mut [u16]) {
        let (heading, path) = text.split_at_mut(text.iter().position(|&v| v == 9).unwrap_or(0));
        let mut r = self.r;
        let Some((_, path)) = path.split_first_mut() else {
            return;
        };
        // SAFETY: borrowed fonts, no DT_MODIFYSTRING. Ellipsize the middle
        // of a long path to keep the final directory name visible.
        unsafe {
            SelectObject(self.dc, regular);
            r.bottom = self.px(23);
            self.text(r, heading, TEXT, DT_LEFT);
            SelectObject(self.dc, self.font);
            let mut r = RECT {
                top: self.px(24),
                ..self.r
            };
            SetTextColor(self.dc, MUTED);
            DrawTextW(
                self.dc,
                path,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_PATH_ELLIPSIS,
            );
        }
    }
    fn toggle(&self, label: &mut [u16], value: &mut [u16], on: bool) {
        let r = self.r;
        let pill = self.span(r.right - self.px(47), 34, 18);
        let track = if self.disabled {
            FIELD
        } else if on {
            MINT
        } else {
            rgb(0x555f70)
        };
        self.block(pill, track, track, 18);
        let knob = self.span(pill.left + self.px(if on { 19 } else { 3 }), 12, 12);
        let fg = if self.disabled {
            FAINT
        } else if on {
            BASE
        } else {
            TEXT
        };
        self.block(knob, fg, fg, 12);
        let edge = pill.left - self.px(9);
        self.text(
            RECT {
                left: r.left + self.px(13),
                right: edge - self.px(30),
                ..r
            },
            label,
            TEXT,
            DT_LEFT,
        );
        self.text(
            RECT { right: edge, ..r },
            value,
            if on { MINT } else { MUTED },
            DT_RIGHT,
        );
    }
    fn content(&self, id: u16, label: &mut [u16], fg: COLORREF, expanded: bool) {
        let r = self.r;
        let icon = match id {
            RECORDING => 0xe714,
            MIXER => 0xe8d6,
            STORAGE => 0xeda2,
            ADVANCED => 0xe9e9,
            GAMES => 0xe7fc,
            DIAGNOSTICS => 0xe9d9,
            GALLERY => 0xe8a9,
            OPEN => 0xe8b7,
            APPLY => 0xe73e,
            EXPORT => 0xe74e,
            RESCAN => 0xe72c,
            START => {
                if fg == CORAL {
                    0xe769
                } else {
                    0xe7f4
                }
            }
            _ => 0,
        };
        if icon != 0 {
            self.icon_label(icon, label, fg);
            return;
        }
        if matches!(id, APP_ONE | APP_TWO) {
            self.text(
                RECT {
                    left: self.px(13),
                    right: r.right - self.px(34),
                    ..r
                },
                label,
                fg,
                DT_LEFT,
            );
            self.glyph(
                self.span(r.right - self.px(31), 20, 24),
                if expanded { 0xe70e } else { 0xe70d },
                MUTED,
            );
            return;
        }
        // The complete accessible name (label, spaces, value) stays on
        // the native button. Only split the first separator for painting.
        let Some(split) = label.windows(3).position(|s| s == [32; 3]) else {
            self.text(r, label, fg, DT_CENTER);
            return;
        };
        let (name, value) = label.split_at_mut(split);
        let n = value.iter().take_while(|&&v| v == 32).count();
        let value = &mut value[n..];
        if matches!(
            id,
            GAME | DISCORD | MIX_DISCORD | APP_GAME | APP_DISCORD | MIX_GAME
                ..=MIX_TWO | SIGN_IN | CHIME | ADAPTIVE
        ) && !equals(name, "Output")
            && (equals(value, "On") || equals(value, "Off"))
        {
            let on = equals(value, "On");
            self.toggle(name, value, on);
            return;
        }
        let mut bounds = RECT {
            left: self.px(13),
            right: r.right - self.px(12),
            ..r
        };
        if matches!(id, VIDEO | AUDIO) {
            let key = self.span(bounds.right - self.px(37), 37, 23);
            self.block(key, CONTROL, LINE, 9);
            self.text(key, value, fg, DT_CENTER);
            bounds.right = key.left - self.px(4);
            self.text(bounds, name, fg, DT_LEFT);
            return;
        }
        let remove = matches!(id, MIC | APP_MIC) && !equals(name, "Microphone");
        let dropdown = matches!(
            id,
            VKEY | AKEY
                | AUDIO_MODE
                | HEIGHT_CHOICE
                | FPS
                | BITRATE
                | PRESET
                | REVIEW
                | EXCLUSIONS
                | AUTO
                | MIC
                | APP_MIC
        ) || equals(name, "Output");
        if dropdown {
            self.glyph(
                self.span(r.right - self.px(30), 20, 22),
                if remove {
                    0xe711
                } else if expanded {
                    0xe70e
                } else {
                    0xe70d
                },
                if remove { CORAL } else { MUTED },
            );
            bounds.right -= self.px(24);
        }
        let mut size = SIZE::default();
        // SAFETY: the original label is still borrowed for this paint.
        unsafe {
            let _ = GetTextExtentPoint32W(self.dc, name, &mut size);
        }
        self.text(bounds, name, if remove { CORAL } else { fg }, DT_LEFT);
        bounds.left += size.cx + self.px(8);
        self.text(
            bounds,
            value,
            if equals(value, "Off") || id == SIGN_IN {
                MUTED
            } else {
                MINT
            },
            DT_RIGHT,
        );
    }
}

fn equals(value: &[u16], s: &str) -> bool {
    value.iter().copied().eq(s.encode_utf16())
}

// Includes the terminator. Allow long executable paths plus audio details.
pub(super) const CHOICE_CAPACITY: usize = 8192;

pub(super) fn choice_thumb(
    panel: RECT,
    dpi: i32,
    visible: i32,
    count: i32,
    top: i32,
) -> Option<RECT> {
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

pub(super) fn choice(item: &DRAWITEMSTRUCT) -> LRESULT {
    let Some(skin) = assets() else {
        return LRESULT(0);
    };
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
        let ink = Ink {
            dc,
            font: skin.regular,
            icons: skin.icons,
            r,
            dpi: skin.dpi,
            disabled: false,
        };
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, ink.font);
        SetBkMode(dc, TRANSPARENT);
        ink.block(panel, rgb(0x191c23), rgb(0x464d5b), 19);
        let visible = panel.bottom / (r.bottom - r.top).max(1);
        let thumb = choice_thumb(panel, skin.dpi, visible, count, top);
        let mut inset = r;
        let _ = InflateRect(&mut inset, -ink.px(5), -ink.px(3));
        if thumb.is_some() {
            inset.right -= ink.px(5);
        }
        if hot || checked {
            let fill = if checked { ACCENT } else { HOVER };
            ink.block(inset, fill, fill, 12);
        }
        let mut bounds = r;
        bounds.left += ink.px(15);
        bounds.right = inset.right - ink.px(34);
        ink.text(
            bounds,
            &mut text[..n],
            if checked { MINT } else { TEXT },
            DT_LEFT | DT_PATH_ELLIPSIS,
        );
        if checked {
            ink.glyph(
                RECT {
                    left: bounds.right,
                    right: inset.right,
                    ..r
                },
                0xe73e,
                MINT,
            );
        }
        if let Some(thumb) = thumb {
            ink.block(thumb, FAINT, FAINT, 3);
        }
        let _ = RestoreDC(dc, saved);
    }
    LRESULT(1)
}

pub(super) fn draw(item: &DRAWITEMSTRUCT) -> LRESULT {
    let id = item.CtlID as u16;

    let r = item.rcItem;
    let tab = matches!(id, RECORDING..=MIXER);
    let caption = matches!(id, MINIMIZE_SETTINGS | CLOSE_SETTINGS);
    let back = if tab || caption || matches!(id, VIDEO | AUDIO | START | APPLY) {
        BASE
    } else {
        CARD
    };
    // SAFETY: the procedure lends this child and its DC synchronously.
    // Fonts are borrowed from live native controls on this same STA.
    // No callback references App, and RestoreDC precedes all handle drops.
    unsafe {
        let flags = GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA);
        let selected = tab && flags & 1 != 0;
        let Some(skin) = assets() else {
            return palette::button(item, selected, back);
        };
        let mut buf = [0u16; 512];
        let count = GetWindowTextW(item.hwndItem, &mut buf) as usize;
        let label = &mut buf[..count.min(511)];
        let dc = item.hDC;
        let previous = SaveDC(dc);
        if previous == 0 {
            return LRESULT(0);
        }
        let font = if matches!(id, STATUS | INPUTS | PATH_TEXT) {
            HGDIOBJ(SendMessageW(item.hwndItem, WM_GETFONT, None, None).0 as *mut _)
        } else {
            skin.regular
        };
        let disabled = item.itemState.0 & ODS_DISABLED.0 != 0;
        let ink = Ink {
            dc,
            font,
            icons: skin.icons,
            r,
            dpi: skin.dpi,
            disabled,
        };
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, ink.font);
        SetBkMode(dc, TRANSPARENT);
        SetDCBrushColor(dc, back);
        FillRect(dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
        if id == INPUTS {
            ink.summary(label);
        } else if id == PATH_TEXT {
            ink.folder(skin.regular, label);
        } else if id == STATUS {
            let color = if label.starts_with(w!("Recording").as_wide()) {
                MINT
            } else if label.starts_with(w!("Frozen").as_wide()) {
                CORAL
            } else {
                MUTED
            };
            ink.block(ink.span(0, 10, 10), color, color, 10);
            ink.text(
                RECT {
                    left: ink.px(20),
                    ..r
                },
                label,
                TEXT,
                DT_LEFT,
            );
        } else {
            let focus = item.itemState.0 & ODS_FOCUS.0 != 0;
            let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
            let hover = flags & 2 != 0;
            let (mut fill, mut edge, fg) = if caption {
                (BASE, BASE, if hover || pressed { TEXT } else { MUTED })
            } else if disabled {
                (CARD, LINE, FAINT)
            } else if id == START && !equals(label, "Choose window") {
                (rgb(0x402b2e), rgb(0x64383d), CORAL)
            } else if selected || matches!(id, START | APPLY) {
                (MINT, MINT, BASE)
            } else if tab {
                (BASE, BASE, MUTED)
            } else if id == GALLERY {
                (ACCENT, ACCENT, MINT)
            } else if matches!(
                id,
                VIDEO
                    | AUDIO
                    | OPEN
                    | BROWSE
                    | EXPORT
                    | RESCAN
                    | RESUME
                    | REMEMBER
                    | REVIEW
                    | EXCLUDE
                    | EXCLUSIONS
            ) {
                (CARD, LINE, TEXT)
            } else {
                (CONTROL, CONTROL, TEXT)
            };
            if (hover || pressed) && !disabled {
                fill = if id == CLOSE_SETTINGS {
                    if pressed {
                        rgb(0x982a36)
                    } else {
                        rgb(0xc42b3b)
                    }
                } else if fg == BASE {
                    if pressed {
                        rgb(0x41be91)
                    } else {
                        rgb(0x8efad0)
                    }
                } else if id == GALLERY {
                    STRIP
                } else if pressed {
                    FIELD
                } else {
                    HOVER
                };
                edge = fill;
            }
            let expanded = flags & 4 != 0;
            if focus || expanded {
                edge = if fg == BASE { TEXT } else { MINT };
            }
            if fill != back || edge != back {
                ink.block(r, fill, edge, 16);
            }
            if caption {
                let glyph = if id == CLOSE_SETTINGS { 0xe8bb } else { 0xe921 };
                ink.glyph(r, glyph, fg);
            } else {
                ink.content(id, label, fg, expanded);
            }
        }
        let _ = RestoreDC(dc, previous);
    }
    LRESULT(1)
}
