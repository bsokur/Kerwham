//! Owner-drawn native controls. The five visible rows share the existing
//! thumbnail slots. Nothing here owns a file, a decoder or a running timer.
use super::*;
use palette::*;
use windows::Win32::UI::Controls::{ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};

const fn rgb(hex: u32) -> COLORREF {
    COLORREF(hex.swap_bytes() >> 8)
}
const LILAC: COLORREF = rgb(0xc6b0ff);
const PLUM: COLORREF = rgb(0x332e48);
const DEEP: COLORREF = rgb(0x101318);

struct Row {
    title: Vec<u16>,
    kind: Vec<u16>,
    details: Vec<u16>,
    video: bool,
}

struct Assets {
    dpi: i32,
    // The first four are borrowed from Form::fonts. Only the final icon
    // font is owned here. Children are destroyed before clearing this slot.
    fonts: [HFONT; 5],
    rows: [Option<Row>; COUNT],
}

impl Drop for Assets {
    fn drop(&mut self) {
        // SAFETY: the icon font has been deselected from all borrowed DCs.
        unsafe {
            let _ = DeleteObject(self.fonts[4].into());
        }
    }
}

thread_local! {
    static ASSETS: RefCell<Option<Assets>> = const { RefCell::new(None) };
}

pub(super) fn install(form: &Form) -> Result<()> {
    let mut fonts = [HFONT::default(); 5];
    // SAFETY: read the assigned font handles from live children on this
    // thread. The only newly allocated handle moves straight into Assets.
    unsafe {
        for (font, id) in fonts.iter_mut().zip([SEARCH, PAGE, OPEN, TITLE]) {
            *font = HFONT(SendMessageW(form.child(id)?, WM_GETFONT, None, None).0 as *mut _);
        }
        fonts[4] = CreateFontW(
            -scale(17, form.dpi),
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
        );
    }
    if fonts[4].is_invalid() {
        return Err(Error::Settings("Could not load Gallery icons."));
    }
    ASSETS.replace(Some(Assets {
        dpi: form.dpi,
        fonts,
        rows: Default::default(),
    }));
    Ok(())
}

pub(super) fn clear() {
    ASSETS.replace(None);
}

pub(super) fn set_row(slot: u16, entry: &Entry, size: &str) {
    let stem = entry.path.file_stem().unwrap_or_default().to_string_lossy();
    let title = stem.strip_prefix("Kerwham - ").unwrap_or(&stem);
    let kind = entry.kind();
    let date = display_date(&entry.date);
    ASSETS.with_borrow_mut(|assets| {
        if let Some(a) = assets {
            a.rows[usize::from(slot)] = Some(Row {
                title: title.encode_utf16().collect(),
                kind: kind.to_ascii_uppercase().encode_utf16().collect(),
                details: format!("{date}    ·    {size}").encode_utf16().collect(),
                video: kind == "mp4",
            });
        }
    });
}

fn display_date(saved: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let Some((date, time)) = saved.split_once(' ') else {
        return saved.into();
    };
    let mut fields = date.split('-');
    let year = fields.next().unwrap_or_default();
    let month = fields
        .next()
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| MONTHS.get(n));
    let Some(month) = month else {
        return saved.into();
    };
    let day = fields.next().unwrap_or_default().trim_start_matches('0');
    format!("{day} {month} {year}   {time}")
}

struct Ink<'a> {
    dc: HDC,
    skin: &'a Assets,
    rect: RECT,
    hot: bool,
    pressed: bool,
    expanded: bool,
    focus: bool,
    disabled: bool,
}

impl Ink<'_> {
    fn rect(&self, [x, y, w, h]: [i32; 4]) -> RECT {
        let s = |n| scale(n, self.skin.dpi);
        RECT {
            left: s(x),
            top: s(y),
            right: s(x + w),
            bottom: s(y + h),
        }
    }
    fn block(&self, r: RECT, fill: COLORREF, edge: COLORREF, radius: i32) {
        // SAFETY: draw borrows this DC inside a single SaveDC/RestoreDC pair.
        // The stock brush and pen have already been selected.
        unsafe {
            SetDCBrushColor(self.dc, fill);
            if radius == 0 {
                FillRect(self.dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
            } else {
                SetDCPenColor(self.dc, edge);
                let arc = scale(radius * 2, self.skin.dpi);
                let _ = RoundRect(self.dc, r.left, r.top, r.right, r.bottom, arc, arc);
            }
        }
    }
    fn text(
        &self,
        r: RECT,
        content: &[u16],
        font: usize,
        color: COLORREF,
        align: DRAW_TEXT_FORMAT,
    ) {
        let mut r = r;
        // SAFETY: a bounded copy allows DrawTextW's mutable parameter without
        // exposing a shared string to native code. No DT_MODIFYSTRING.
        unsafe {
            SelectObject(self.dc, self.skin.fonts[font].into());
            SetTextColor(self.dc, color);
            let mut buf = [0u16; 512];
            let count = content.len().min(buf.len());
            buf[..count].copy_from_slice(&content[..count]);
            DrawTextW(
                self.dc,
                &mut buf[..count],
                &mut r,
                align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
    }
    fn label(&self, r: [i32; 4], s: &str, font: usize, color: COLORREF) {
        let mut buf = [0u16; 96];
        let count = buf
            .iter_mut()
            .zip(s.encode_utf16())
            .map(|(d, u)| *d = u)
            .count();
        self.text(self.rect(r), &buf[..count], font, color, DT_CENTER);
    }
    fn icon(&self, r: [i32; 4], glyph: char, color: COLORREF) {
        self.text(self.rect(r), &[glyph as u16], 4, color, DT_CENTER);
    }
    fn tile(&self, r: [i32; 4], color: COLORREF, radius: i32) {
        self.block(self.rect(r), color, color, radius);
    }
    fn thumb(&self, i: usize, video: bool) {
        let r = self.rect([10, 9, 114, 64]);
        if video {
            let shown = PICTURES.with(|p| {
                let Ok(p) = p.try_borrow() else { return false };
                let Some(data) = &p[i] else { return false };
                if data.len() != (THUMB_W * THUMB_H * 4) as usize {
                    return false;
                }
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: THUMB_W,
                        biHeight: -THUMB_H,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                // SAFETY: the immutable slot holds all rows of the top-down
                // 32-bit bitmap throughout this synchronous GDI operation.
                unsafe {
                    StretchDIBits(
                        self.dc,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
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
                true
            });
            if !shown {
                self.block(r, DEEP, DEEP, 6);
                self.icon([10, 9, 114, 64], '\u{e714}', MUTED);
            }
        } else {
            self.block(r, PLUM, PLUM, 6);
            // Batch the decorative equalizer in one call per audio card.
            const HEIGHTS: [i32; 13] = [3, 6, 10, 5, 13, 18, 10, 15, 8, 4, 9, 6, 3];
            let bars: [[POINT; 4]; HEIGHTS.len()] = std::array::from_fn(|n| {
                let h = HEIGHTS[n];
                let r = self.rect([30 + n as i32 * 6, 41 - h, 3, 2 * h]);
                let (x, y) = (r.right - 1, r.bottom - 1);
                [
                    POINT {
                        x: r.left,
                        y: r.top,
                    },
                    POINT { x, y: r.top },
                    POINT { x, y },
                    POINT { x: r.left, y },
                ]
            });
            // SAFETY: each polygon consumes four stack points. The borrowed
            // DC has a stock brush and pen selected until draw restores it.
            unsafe {
                SetDCBrushColor(self.dc, LILAC);
                SetDCPenColor(self.dc, LILAC);
                let _ = PolyPolygon(self.dc, bars.as_flattened().as_ptr(), &[4; HEIGHTS.len()]);
            }
        }
    }
    fn row(&self, i: usize, row: &Row) {
        let fill = if self.hot || self.focus { HOVER } else { CARD };
        let active = self.focus || self.hot;
        let mut wide = self.rect([0, 0, 830, 82]);
        wide.bottom = self.rect.bottom;
        self.block(wide, fill, if self.focus { MINT } else { fill }, 10);
        if self.focus {
            self.tile([1, 12, 3, 58], MINT, 1)
        }
        self.thumb(i, row.video);
        self.text(self.rect([144, 11, 538, 31]), &row.title, 2, TEXT, DT_LEFT);
        let (tag, accent) = if row.video {
            (STRIP, MINT)
        } else {
            (PLUM, LILAC)
        };
        self.tile([144, 46, 48, 22], tag, 5);
        self.text(
            self.rect([144, 46, 48, 22]),
            &row.kind,
            1,
            accent,
            DT_CENTER,
        );
        self.text(
            self.rect([204, 45, 485, 24]),
            &row.details,
            1,
            MUTED,
            DT_LEFT,
        );
        let ink = if active { BASE } else { MINT };
        self.tile([714, 23, 88, 36], if active { MINT } else { ACCENT }, 8);
        self.icon([723, 23, 27, 36], '\u{e70f}', ink);
        self.label([750, 23, 42, 36], "Edit", 0, ink);
    }

    fn paint(&self, id: u16, text: &[u16], active: bool) {
        if id < OPEN {
            self.block(self.rect, BASE, BASE, 0);
        } else {
            // Only the outer rounded corners need the window background.
            let x = if id >= DELETE { 42 } else { 0 };
            self.tile([x, 0, 14, 12], BASE, 0);
            self.tile([x, 70, 14, 14], BASE, 0);
        }
        let edge = if self.focus || self.expanded {
            MINT
        } else {
            LINE
        };
        let fg = if self.disabled {
            FAINT
        } else if self.hot {
            MINT
        } else {
            TEXT
        };
        let fill = if self.pressed {
            FIELD
        } else if self.hot {
            HOVER
        } else {
            CARD
        };
        match id {
            MINIMIZE_WINDOW | CLOSE_WINDOW => {
                let close = id == CLOSE_WINDOW;
                let bg = if self.hot {
                    caption_fill(close, self.pressed)
                } else {
                    BASE
                };
                if self.hot || self.focus {
                    self.block(self.rect, bg, if self.focus { MINT } else { bg }, 8);
                }
                self.text(
                    self.rect,
                    &[if close { 0xe8bb } else { 0xe921 }],
                    4,
                    if self.hot { TEXT } else { MUTED },
                    DT_CENTER,
                );
            }
            HEADER_RULE => self.block(self.rect, LINE, LINE, 0),
            OPEN..=54 => {
                let i = usize::from(id - OPEN);
                if let Some(row) = &self.skin.rows[i] {
                    self.row(i, row)
                }
            }
            DELETE..=64 => {
                let mut r = self.rect;
                r.left = -scale(12, self.skin.dpi);
                self.block(r, CARD, CARD, 10);
                let accent = self.hot || self.focus;
                if accent {
                    self.block(
                        self.rect([2, 23, 40, 36]),
                        rgb(0x482c33),
                        if self.focus { CORAL } else { rgb(0x482c33) },
                        8,
                    );
                }
                self.icon(
                    [2, 23, 40, 36],
                    '\u{e74d}',
                    if accent { CORAL } else { MUTED },
                );
            }
            TITLE => {
                self.tile([0, 4, 35, 35], MINT, 9);
                self.icon([0, 4, 35, 35], '\u{e8a9}', BASE);
                self.label([46, 0, 109, 43], "Gallery", 3, TEXT);
                if let Some(count) = text.get("Gallery    ".len()..) {
                    self.text(self.rect([172, 4, 310, 38]), count, 0, MUTED, DT_LEFT);
                }
            }
            SEARCH_FRAME => {
                self.block(self.rect, CARD, if active { MINT } else { LINE }, 8);
                self.icon([5, 0, 30, 38], '\u{e721}', MUTED);
                self.label([34, 0, 56, 38], "Search", 0, MUTED);
                self.tile([100, 9, 1, 20], LINE, 0);
            }
            ALL | VIDEO | AUDIO => {
                let tint = if active {
                    BASE
                } else if self.hot {
                    TEXT
                } else {
                    MUTED
                };
                let bg = if active && self.pressed {
                    rgb(0x41be91)
                } else if active && self.hot {
                    rgb(0x8efad0)
                } else if active {
                    MINT
                } else if self.hot {
                    HOVER
                } else {
                    BASE
                };
                self.block(
                    self.rect,
                    bg,
                    if self.focus {
                        if active { TEXT } else { MINT }
                    } else {
                        bg
                    },
                    8,
                );
                if id == ALL {
                    self.text(self.rect, text, 0, tint, DT_CENTER);
                } else {
                    self.icon(
                        [6, 0, 28, 38],
                        if id == VIDEO { '\u{e714}' } else { '\u{e8d6}' },
                        tint,
                    );
                    self.text(self.rect([36, 0, 60, 38]), text, 0, tint, DT_LEFT);
                }
            }
            BUDGET => {
                self.icon([0, 0, 24, 36], '\u{eda2}', MUTED);
                self.text(self.rect([33, 0, 470, 36]), text, 1, MUTED, DT_LEFT);
            }
            NOTICE => self.text(self.rect, text, 1, TEXT, DT_LEFT),
            PAGE => self.text(self.rect, text, 1, MUTED, DT_RIGHT),
            EMPTY => {
                self.tile([328, 12, 64, 64], STRIP, 30);
                self.icon(
                    [328, 12, 64, 64],
                    if active { '\u{e721}' } else { '\u{e8a9}' },
                    MINT,
                );
                self.text(self.rect([0, 86, 720, 40]), text, 2, TEXT, DT_CENTER);
                self.label(
                    [0, 128, 720, 24],
                    if active {
                        "Try another name or clear your filters."
                    } else {
                        "Save a clip in Kerwham, then refresh your gallery."
                    },
                    0,
                    MUTED,
                );
            }
            FOLDER | REFRESH | SORT | PREV | NEXT | CLEAR => {
                self.block(self.rect, fill, edge, 8);
                match id {
                    PREV | NEXT => self.icon(
                        [0, 0, 40, 36],
                        if id == NEXT { '\u{e76c}' } else { '\u{e76b}' },
                        fg,
                    ),
                    FOLDER | REFRESH => {
                        self.icon(
                            [8, 0, 28, 39],
                            if id == REFRESH {
                                '\u{e72c}'
                            } else {
                                '\u{e8b7}'
                            },
                            fg,
                        );
                        self.text(self.rect([41, 0, 110, 39]), text, 0, fg, DT_LEFT);
                    }
                    SORT => {
                        self.icon([7, 0, 26, 38], '\u{e8cb}', MUTED);
                        self.text(self.rect([39, 0, 108, 38]), text, 0, fg, DT_LEFT);
                        self.icon(
                            [140, 0, 25, 38],
                            if self.expanded {
                                '\u{e70e}'
                            } else {
                                '\u{e70d}'
                            },
                            if self.expanded { MINT } else { fg },
                        );
                    }
                    _ => self.text(self.rect, text, 0, MINT, DT_CENTER),
                }
            }
            _ => {}
        }
    }
}

pub(super) fn choice(item: &DRAWITEMSTRUCT) -> LRESULT {
    let assets = ASSETS
        .try_with(|state| {
            state
                .try_borrow()
                .ok()?
                .as_ref()
                .map(|a| (a.dpi, a.fonts[0], a.fonts[4]))
        })
        .ok()
        .flatten();
    assets.map_or(LRESULT(0), |(dpi, text, icon)| {
        choices::draw(item, dpi, text, icon)
    })
}

pub(super) fn draw(item: &DRAWITEMSTRUCT) -> LRESULT {
    let id = item.CtlID as u16;
    if id == CANCEL {
        return palette::button(item, false, BASE);
    }
    // SAFETY: the parent lends one synchronous draw record. Restore selected
    // GDI objects before any later draw or destruction of the form's fonts.
    unsafe {
        let dc = item.hDC;
        let saved = SaveDC(dc);
        if saved == 0 {
            return LRESULT(0);
        }
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetBkMode(dc, TRANSPARENT);
        let flags = GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA);
        let active = if id == SEARCH_FRAME {
            GetParent(item.hwndItem)
                .and_then(|h| GetDlgItem(Some(h), i32::from(SEARCH)))
                .is_ok_and(|h| h == GetFocus())
        } else {
            flags & 1 != 0
        };
        let mut text = [0u16; 512];
        let len = if id < OPEN {
            GetWindowTextW(item.hwndItem, &mut text) as usize
        } else {
            0
        };
        let _ = ASSETS.try_with(|state| {
            if let Ok(skin) = state.try_borrow()
                && let Some(skin) = skin.as_ref()
            {
                Ink {
                    dc,
                    skin,
                    rect: item.rcItem,
                    hot: flags & 2 != 0 || item.itemState.0 & ODS_SELECTED.0 != 0,
                    pressed: item.itemState.0 & ODS_SELECTED.0 != 0,
                    expanded: flags & 4 != 0,
                    focus: item.itemState.0 & ODS_FOCUS.0 != 0,
                    disabled: item.itemState.0 & ODS_DISABLED.0 != 0,
                }
                .paint(id, &text[..len], active)
            }
        });
        let _ = RestoreDC(dc, saved);
    }
    LRESULT(1)
}
