//! Paint the complete frame into a private memory DC before presenting it.
//! Form-owned fonts are shared across paints on the UI thread. Every memory
//! DC and bitmap is local to one repaint and releases its font before return.
use super::layout::{Area, Layout, area};
use windows::{
    Win32::{
        Foundation::{COLORREF, POINT, RECT},
        Graphics::Gdi::*,
    },
    core::w,
};

#[derive(Clone, Copy)]
pub(super) enum Font {
    Small,
    Label,
    Strong,
    Title,
    Brand,
    Icon,
}

pub(in crate::ui) struct Fonts([HFONT; 6]);

impl Fonts {
    pub(in crate::ui) fn new() -> Option<Self> {
        let mut fonts = Self([HFONT::default(); 6]);
        // Logical units scale with the canvas's anisotropic mapping, even
        // when the gallery and editor use different client dimensions.
        for (i, (size, weight)) in [
            (13, 400),
            (14, 400),
            (14, 700),
            (16, 700),
            (20, 700),
            (16, 400),
        ]
        .into_iter()
        .enumerate()
        {
            let family = if i == Font::Icon as usize {
                w!("Segoe Fluent Icons")
            } else {
                w!("Space Grotesk")
            };
            // SAFETY: each successful call with a static, terminated family
            // name transfers one unique handle, including on partial failure.
            fonts.0[i] = unsafe {
                CreateFontW(
                    -size,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    family,
                )
            };
            if fonts.0[i].is_invalid() {
                return None;
            }
        }
        Some(fonts)
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in &self.0 {
            if !font.is_invalid() {
                // SAFETY: the form outlives every Paint borrowing this font.
                // No DC still selects it, and no native window retains it.
                unsafe {
                    let _ = DeleteObject((*font).into());
                }
            }
        }
    }
}

pub(super) struct Paint<'a> {
    dc: HDC,
    bitmap: HBITMAP,
    fonts: &'a Fonts,
    footer: i32,
}

impl Drop for Paint<'_> {
    fn drop(&mut self) {
        // SAFETY: the memory DC is the sole user of these private objects.
        // Destroy it first to release selected objects even on early return.
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

fn rectangle(r: Area) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

impl<'a> Paint<'a> {
    pub fn new(target: HDC, width: i32, height: i32, l: &Layout, fonts: &'a Fonts) -> Option<Self> {
        // SAFETY: the form lends its paint DC for this synchronous call.
        // Select only a private compatible bitmap or stock GDI objects.
        unsafe {
            let dc = CreateCompatibleDC(Some(target));
            if dc.is_invalid() {
                return None;
            }
            let p = Self {
                dc,
                bitmap: CreateCompatibleBitmap(target, width, height),
                fonts,
                footer: l.h - 6,
            };
            if p.bitmap.is_invalid() || SelectObject(dc, p.bitmap.into()).is_invalid() {
                return None;
            }
            SetMapMode(dc, MM_ANISOTROPIC);
            let _ = SetWindowExtEx(dc, l.w, l.h, None);
            let _ = SetViewportExtEx(dc, width, height, None);
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            SetBkMode(dc, TRANSPARENT);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
            Some(p)
        }
    }

    pub fn present(&self, target: HDC, width: i32, height: i32) {
        // SAFETY: source and borrowed destination are distinct live DCs.
        // Blit one client-sized bitmap using device pixel coordinates.
        unsafe {
            SetMapMode(self.dc, MM_TEXT);
            let _ = BitBlt(target, 0, 0, width, height, Some(self.dc), 0, 0, SRCCOPY);
        }
    }

    pub fn fill(&self, r: Area, color: COLORREF) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        // SAFETY: this DC owns the current color. Its stock brush is borrowed.
        unsafe {
            SetDCBrushColor(self.dc, color);
            FillRect(self.dc, &rectangle(r), HBRUSH(GetStockObject(DC_BRUSH).0));
        }
    }

    /// Batch the waveform strokes so moving the playhead doesn't issue
    /// thousands of individual GDI calls to redraw the same tracks.
    pub fn waveform(&self, r: Area, color: COLORREF, heights: impl Iterator<Item = i32>) {
        self.strokes(
            color,
            heights.enumerate().map(|(i, height)| {
                let x = r.x + 2 * i as i32;
                [
                    POINT {
                        x,
                        y: r.mid() - height,
                    },
                    POINT {
                        x,
                        y: r.mid() + height + 1,
                    },
                ]
            }),
        );
    }

    /// Clip the diagonal lines to the discarded portion, including partial
    /// stripes at either edge. No GDI clipping state survives this operation.
    pub fn hatch(&self, r: Area, color: COLORREF) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        self.strokes(
            color,
            (5..r.w + r.h - 1).step_by(11).map(|d| {
                // Each stripe has local x + y == d.
                let point = |y| POINT {
                    x: r.x + d - y,
                    y: r.y + y,
                };
                [point((d - r.w + 1).max(0)), point(d.min(r.h - 1))]
            }),
        );
    }

    fn strokes(&self, color: COLORREF, mut segments: impl Iterator<Item = [POINT; 2]>) {
        const LINES: [u32; 512] = [2; 512];
        let mut points = [[POINT::default(); 2]; LINES.len()];
        loop {
            let mut n = 0;
            for (dst, segment) in points.iter_mut().zip(&mut segments) {
                *dst = segment;
                n += 1;
            }
            if n == 0 {
                break;
            }
            // SAFETY: each of the n strokes names exactly two initialized
            // stack points. Both slices and the DC live through the draw.
            unsafe {
                SetDCPenColor(self.dc, color);
                let _ = PolyPolyline(self.dc, points.as_flattened().as_ptr(), &LINES[..n]);
            }
        }
    }

    pub fn rounded(&self, r: Area, color: COLORREF, radius: i32) {
        self.tile(r, color, color, radius);
    }

    pub fn tile(&self, r: Area, color: COLORREF, edge: COLORREF, radius: i32) {
        // SAFETY: the stock pen and brush stay selected on the private DC.
        unsafe {
            SetDCBrushColor(self.dc, color);
            SetDCPenColor(self.dc, edge);
            let _ = RoundRect(self.dc, r.x, r.y, r.x + r.w, r.y + r.h, radius, radius);
        }
    }

    pub fn outline(&self, r: Area, color: COLORREF) {
        // SAFETY: the frame uses a borrowed stock brush and a stack rectangle.
        unsafe {
            SetDCBrushColor(self.dc, color);
            FrameRect(self.dc, &rectangle(r), HBRUSH(GetStockObject(DC_BRUSH).0));
        }
    }

    pub fn triangle(&self, points: [(i32, i32); 3], color: COLORREF) {
        // SAFETY: GDI consumes the three stack points synchronously.
        unsafe {
            SetDCBrushColor(self.dc, color);
            SetDCPenColor(self.dc, color);
            let _ = Polygon(self.dc, &points.map(|(x, y)| POINT { x, y }));
        }
    }

    pub fn label(&self, r: Area, s: &str, font: Font, color: COLORREF, align: DRAW_TEXT_FORMAT) {
        let mut buf = [0u16; 512];
        let mut n = 0;
        for unit in s.encode_utf16().take(buf.len()) {
            buf[n] = unit;
            n += 1;
        }
        // SAFETY: selected fonts outlive this paint frame. The counted
        // UTF-16 buffer and stack rectangle outlive DrawTextW.
        unsafe {
            SelectObject(self.dc, self.fonts.0[font as usize].into());
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                &mut buf[..n],
                &mut rectangle(r),
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
            );
        }
    }

    pub fn icon(&self, r: Area, glyph: &str, color: COLORREF) {
        self.label(r, glyph, Font::Icon, color, DT_CENTER);
    }

    pub fn image(&self, r: Area, width: i32, height: i32, data: &[u8]) {
        self.blit(r, width, height, 0..width, 32, data);
    }

    pub fn scrub(&self, r: Area, data: &[u8]) {
        use crate::video::scrub::{HEIGHT, WIDTH};
        self.blit(r, WIDTH, HEIGHT, 0..WIDTH, 24, data);
    }

    pub fn tile_image(&self, r: Area, index: i32, data: &[u8]) {
        self.blit(r, 1152, 54, 96 * index..96 * (index + 1), 32, data);
    }

    fn blit(
        &self,
        r: Area,
        width: i32,
        height: i32,
        span: std::ops::Range<i32>,
        bits: u16,
        data: &[u8],
    ) {
        if span.start < 0 || span.end > width || span.is_empty() || height <= 0 {
            return;
        }
        let pitch = width as usize * usize::from(bits / 8);
        if !pitch.is_multiple_of(4) || data.len() != pitch * height as usize {
            return;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: bits,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: fixed positive dimensions are checked against a complete
        // top-down BGR/BGRA image, including DWORD-aligned rows. The source
        // span is inside it. GDI copies the borrowed pixels synchronously.
        unsafe {
            // Drag feedback may be repainted at pointer frequency. Use the
            // faster stretch for these small pictures and restore the smooth
            // filter for the final picture and timeline.
            let quick = bits == 24 || span.start != 0 || span.end != width;
            if quick {
                SetStretchBltMode(self.dc, COLORONCOLOR);
            }
            StretchDIBits(
                self.dc,
                r.x,
                r.y,
                r.w,
                r.h,
                span.start,
                0,
                span.end - span.start,
                height,
                Some(data.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if quick {
                SetStretchBltMode(self.dc, HALFTONE);
                let _ = SetBrushOrgEx(self.dc, 0, 0, None);
            }
        }
    }

    pub fn shade(&self, r: Area, color: COLORREF, alpha: u8) {
        if r.y + r.h >= self.footer || r.w <= 0 || r.h <= 0 {
            return;
        }
        // Use a spare corner of the footer as a solid source pixel.
        self.fill(area(0, self.footer, 4, 4), color);
        // SAFETY: the source and destination are disjoint rectangles on the
        // same private bitmap. No per-pixel alpha data is required.
        unsafe {
            let _ = AlphaBlend(
                self.dc,
                r.x,
                r.y,
                r.w,
                r.h,
                self.dc,
                0,
                self.footer,
                3,
                3,
                BLENDFUNCTION {
                    SourceConstantAlpha: alpha,
                    ..Default::default()
                },
            );
        }
        self.fill(area(0, self.footer, 4, 4), super::BASE);
    }
}
