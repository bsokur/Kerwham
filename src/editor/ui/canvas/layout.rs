//! One set of logical coordinates for rendering, mouse capture and tab order.
use super::{Action, View};
use Action::*;

#[derive(Clone, Copy)]
pub(super) struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub(super) fn area(x: i32, y: i32, w: i32, h: i32) -> Area {
    Area { x, y, w, h }
}

impl Area {
    pub fn inset(self, x: i32, y: i32) -> Self {
        area(self.x + x, self.y + y, self.w - 2 * x, self.h - 2 * y)
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
    pub fn mid(self) -> i32 {
        self.y + self.h / 2
    }
}

pub(super) struct Layout {
    pub w: i32,
    pub h: i32,
    pub head: i32,
    pub split: i32,
    pub transport: i32,
    pub tools: i32,
    pub ruler: i32,
    pub strip: Area,
    pub row: i32,
    pub panel: Area,
    pub duration: i64,
    pub start: i64,
    pub span: i64,
    bottom: i32,
}

pub(super) const FOOTER: i32 = 26;
pub(super) const LEFT: i32 = 155;

// The window procedure can be reentered while an edit is in progress.
// Derive the title and drag regions from the client size alone.
pub(in crate::ui) struct Header {
    w: i32,
    h: i32,
    bar: i32,
}

impl Header {
    pub(in crate::ui) fn new(width: i32, height: i32) -> Self {
        // Scale up only with room on both axes. Tight windows keep enough
        // logical space for five original sources and all four trim handles.
        let scale = (width / 10).min(height * 100 / 840);
        let (w, h) = if scale > 100 {
            (width * 100 / scale, height * 100 / scale)
        } else {
            (width.max(900), height.max(650))
        };
        let bar = (h / 16).clamp(41, 52);
        Self { w, h, bar }
    }

    pub(in crate::ui) fn draggable(&self, width: i32, height: i32, x: i32, y: i32) -> bool {
        let x = super::map(x, width, self.w);
        let y = super::map(y, height, self.h);
        (0..self.bar + 7).contains(&y) && (116..self.w - 305).contains(&x)
    }

    pub(in crate::ui) fn caption(&self, width: i32, height: i32, close: bool) -> [i32; 4] {
        let x = self.w - if close { 53 } else { 93 };
        let y = (self.bar + 7) / 2 - 17;
        [
            super::map(x, self.w, width),
            super::map(y, self.h, height),
            super::map(36, self.w, width),
            super::map(34, self.h, height),
        ]
    }
}

impl Layout {
    pub fn new(width: i32, height: i32, v: &View) -> Self {
        let Header { w, h, bar } = Header::new(width, height);
        let split = w - (w / 4 + 36).clamp(284, 338);
        let row = (h / 21).clamp(30, 44);
        let high = if v.video { (h / 12).clamp(48, 72) } else { 39 };
        // Keep the preview, zoom controls and ruler fixed under the pointer
        // when the scrollbar appears or disappears.
        let bottom = h - FOOTER - 23;
        let y = bottom - row * v.tracks.len() as i32 - high;
        let ruler = y - 55;
        let tools = ruler - bar + 2;
        let transport = tools - bar;
        let panel_h = if v.edit.cuts.is_empty() { 310 } else { 350 };
        Self {
            w,
            h,
            head: bar + 7,
            split,
            transport,
            tools,
            ruler,
            strip: area(LEFT, y, w - LEFT - 20, high),
            row,
            panel: area((w - 482) / 2, (h - panel_h) / 2, 482, panel_h),
            duration: v.duration.max(1),
            start: v.viewport.start,
            span: v.viewport.span(v.duration),
            bottom,
        }
    }

    pub fn x(&self, us: i64) -> i32 {
        self.strip.x
            + (((us - self.start).clamp(0, self.span) * i64::from(self.strip.w) + self.span / 2)
                / self.span) as i32
    }
    pub fn us(&self, x: i32) -> i64 {
        self.time(x, self.span)
            .clamp(self.start, self.start + self.span)
    }
    // Unclamped for grabs outside the strip. The delta, not the center of
    // the handle, determines how far the user moved the edit.
    fn time(&self, x: i32, span: i64) -> i64 {
        self.start
            + (i64::from(x - self.strip.x) * span + i64::from(self.strip.w / 2))
                .div_euclid(i64::from(self.strip.w))
    }
    pub fn visible(&self, t: i64) -> bool {
        (self.start..=self.start + self.span).contains(&t)
    }
    pub fn overview(&self) -> Area {
        area(self.strip.x, self.h - FOOTER - 18, self.strip.w, 12)
    }
    pub fn mixer(&self, i: usize, n: usize) -> Area {
        let top = self.head + self.tools - self.transport;
        let row = (self.transport - top) / n.max(3) as i32;
        area(self.split, top + i as i32 * row, self.w - self.split, row)
    }
    pub fn wave(&self, i: usize) -> Area {
        let strip = self.strip;
        area(
            strip.x,
            strip.y + strip.h + i as i32 * self.row,
            strip.w,
            self.row,
        )
    }
    pub fn audio_mute(&self, i: usize) -> Area {
        area(LEFT - 35, self.wave(i).mid() - 14, 29, 28)
    }

    pub fn bounds(&self, a: Action, v: &View) -> Area {
        let w = self.w;
        let m = self.split;
        let head = self.head / 2 - 17;
        let play = (self.tools + self.transport) / 2;
        let tool = (self.ruler + self.tools) / 2 - 15;
        let p = self.panel;
        let marker = |t, left: bool, draft: bool| {
            let width = if draft { 17 } else { 24 };
            let pad = if draft { 7 } else { 0 };
            let x = self.x(t) - if left { width } else { 0 };
            area(
                x.clamp(LEFT - 9, w - width - 5),
                self.strip.y + pad,
                width,
                self.strip.h - 2 * pad,
            )
        };
        match a {
            Gallery => area(16, head, 100, 34),
            Undo => area(w - 305, head, 35, 34),
            Redo => area(w - 267, head, 35, 34),
            Export => area(w - 219, head, 106, 34),
            Play => area(m / 2 - 17, play - 17, 34, 34),
            First => area(m / 2 - 95, play - 16, 32, 32),
            Prev => area(m / 2 - 58, play - 16, 32, 32),
            Next => area(m / 2 + 26, play - 16, 32, 32),
            Last => area(m / 2 + 63, play - 16, 32, 32),
            Monitor => area(m - 53, play - 17, 36, 34),
            Gain(i, _) | Mute(i) | Solo(i) => {
                let row = self.mixer(i, v.tracks.len());
                let button = (row.h / 2 - 1).min(25);
                if a == Mute(i) {
                    area(w - 79, row.mid() - button, 30, button)
                } else if a == Solo(i) {
                    area(w - 42, row.mid() - button, 25, button)
                } else {
                    area(m + 13, row.mid() + 1, w - m - 66, (button - 1).min(22))
                }
            }
            Protect => area(m + 12, play - 15, w - m - 25, 30),
            Trim => area(16, tool, 68, 30),
            SelectRange => area(90, tool, 123, 30),
            In => area(225, tool, 56, 30),
            Out => area(285, tool, 62, 30),
            Reset => area(351, tool, 56, 30),
            PrevCut => area(415, tool, 27, 30),
            Restore => area(443, tool, 70, 30),
            NextCut => area(514, tool, 27, 30),
            PrevPart => area(p.x + 21, p.y + 207, 32, 31),
            NextPart => area(p.x + p.w - 53, p.y + 207, 32, 31),
            Remove => area(230, tool, 150, 30),
            ZoomOut => area(w - 233, tool, 30, 30),
            Zoom(_) => area(w - 202, tool, 106, 30),
            ZoomIn => area(w - 95, tool, 30, 30),
            Fit => area(w - 60, tool, 44, 30),
            Pan(_) => {
                let r = self.overview();
                let pos = |t| ((t * i64::from(r.w) + self.duration / 2) / self.duration) as i32;
                area(
                    r.x + pos(self.start),
                    r.y,
                    pos(self.start + self.span) - pos(self.start),
                    r.h,
                )
            }
            Mode(super::Mode::Fast) => area(p.x + 309, p.y + 114, 65, 29),
            Mode(super::Mode::Precise) => area(p.x + 376, p.y + 114, 83, 29),
            Seek(_) => area(
                LEFT - 6,
                self.ruler,
                self.strip.w + 12,
                if v.selecting {
                    55
                } else {
                    self.bottom - self.ruler
                },
            ),
            Range(_) => area(
                LEFT,
                self.strip.y,
                self.strip.w + 1,
                self.bottom - self.strip.y,
            ),
            Start(_) => marker(v.edit.start, true, false),
            End(_) => marker(v.edit.end, false, false),
            CutStart(_) => marker(v.selection.unwrap_or_default().0, true, true),
            CutEnd(_) => marker(v.selection.unwrap_or_default().1, false, true),
            Format(f) => area(p.x + 21 + 111 * (f as i32), p.y + 63, 105, 38),
            Confirm => area(p.x + p.w - 178, p.y + p.h - 58, 156, 36),
            Cancel => area(
                if v.busy {
                    p.x + (p.w - 114) / 2
                } else {
                    p.x + p.w - 308
                },
                p.y + p.h - 58,
                114,
                36,
            ),
        }
    }

    pub fn drag(&self, x: i32, a: Action, v: &View) -> Action {
        match a {
            Gain(i, _) => {
                let r = self.bounds(a, v).inset(7, 0);
                Gain(i, (((x - r.x).clamp(0, r.w) * 200 + r.w / 2) / r.w) as u16)
            }
            Seek(_) => Seek(self.us(x)),
            Range(_) => Range(self.us(x)),
            Start(_) => Start(self.time(x, self.span)),
            End(_) => End(self.time(x, self.span)),
            CutStart(_) => CutStart(self.time(x, self.span)),
            CutEnd(_) => CutEnd(self.time(x, self.span)),
            Pan(_) => Pan(self.time(x, self.duration) - self.start),
            Zoom(_) => {
                let r = self.bounds(a, v).inset(7, 0);
                Zoom(
                    (((x - r.x).clamp(0, r.w) * i32::from(super::super::Viewport::MAX) + r.w / 2)
                        / r.w) as u8,
                )
            }
            _ => a,
        }
    }
}

pub(super) fn same(a: Action, b: Action) -> bool {
    match (a, b) {
        (Gain(i, _), Gain(j, _)) => i == j,
        (Seek(_), Seek(_))
        | (Range(_), Range(_))
        | (Zoom(_), Zoom(_))
        | (Pan(_), Pan(_))
        | (Start(_), Start(_))
        | (End(_), End(_))
        | (CutStart(_), CutStart(_))
        | (CutEnd(_), CutEnd(_)) => true,
        _ => a == b,
    }
}

pub(super) fn available(v: &View, f: super::Format) -> bool {
    if f == super::Format::Mp4 {
        v.video
    } else {
        (0..v.tracks.len()).any(|i| super::tracks::audible(v, i))
    }
}

pub(super) fn can_confirm(v: &View) -> bool {
    v.selected > 0 && available(v, v.edit.format)
}

// A pointer move can hit-test every visible control. Keep the ordered
// targets on the stack (at most 29 fixed targets plus three per source).
const CAPACITY: usize = 32 + 3 * kerwham::Source::ALL.len();
pub(super) struct Targets {
    entries: [Action; CAPACITY],
    len: usize,
}

impl Targets {
    fn push(&mut self, action: Action) {
        self.entries[self.len] = action;
        self.len += 1;
    }
    fn extend<const N: usize>(&mut self, actions: [Action; N]) {
        for action in actions {
            self.push(action);
        }
    }
}

impl std::ops::Deref for Targets {
    type Target = [Action];
    fn deref(&self) -> &[Action] {
        &self.entries[..self.len]
    }
}

impl IntoIterator for Targets {
    type Item = Action;
    type IntoIter = std::iter::Take<std::array::IntoIter<Action, CAPACITY>>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter().take(self.len)
    }
}

pub(super) fn controls(v: &View) -> Targets {
    let mut list = Targets {
        entries: [Cancel; CAPACITY],
        len: 0,
    };
    if v.busy {
        list.push(Cancel);
        return list;
    }
    if v.export {
        if v.video {
            list.push(Format(super::Format::Mp4))
        }
        if available(v, super::Format::M4a) {
            list.extend([
                Format(super::Format::M4a),
                Format(super::Format::Wav),
                Format(super::Format::Mp3),
            ]);
        }
        if v.video && v.edit.format == super::Format::Mp4 {
            list.extend([Mode(super::Mode::Fast), Mode(super::Mode::Precise)]);
        }
        if v.export_ranges.len() > 1 {
            list.extend([PrevPart, NextPart]);
        }
        list.push(Cancel);
        if can_confirm(v) {
            list.push(Confirm)
        }
        return list;
    }
    list.push(Gallery);
    if v.undo {
        list.push(Undo)
    }
    if v.redo {
        list.push(Redo)
    }
    list.extend([Export, First, Prev, Play, Next, Last]);
    if !v.tracks.is_empty() {
        list.push(Monitor);
        for (i, &level) in v.edit.gains.iter().enumerate() {
            list.extend([Mute(i), Solo(i), Gain(i, level)]);
        }
        list.push(Protect);
    }
    list.extend([Trim, SelectRange]);
    if v.selecting {
        if v.selection.is_some_and(|(a, b)| a < b) {
            list.push(Remove);
        }
    } else {
        list.extend([In, Out, Reset]);
        if !v.edit.cuts.is_empty() {
            list.push(PrevCut);
            if v.edit.restore_index(v.cursor).is_some() {
                list.push(Restore);
            }
            list.push(NextCut);
        }
    }
    list.extend([ZoomOut, Zoom(v.viewport.level), ZoomIn, Fit]);
    let visible =
        |t| (v.viewport.start..=v.viewport.start + v.viewport.span(v.duration)).contains(&t);
    if visible(v.edit.start) && !v.selecting {
        list.push(Start(v.edit.start))
    }
    if let Some((a, b)) = v.selection.filter(|(a, b)| a < b) {
        if visible(a) {
            list.push(CutStart(a))
        }
        if visible(b) {
            list.push(CutEnd(b))
        }
    }
    if visible(v.edit.end) && !v.selecting {
        list.push(End(v.edit.end))
    }
    list.push(Seek(v.cursor));
    if v.viewport.level > 0 {
        list.push(Pan(v.viewport.start))
    }
    list
}
