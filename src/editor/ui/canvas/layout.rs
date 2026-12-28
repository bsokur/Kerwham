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
}

pub(super) const FOOTER: i32 = 26;
pub(super) const LEFT: i32 = 155;

impl Layout {
    pub fn new(width: i32, height: i32, v: &View) -> Self {
        // Scale up only with room on both axes. Tight windows keep enough
        // logical space for five original sources and all four trim handles.
        let scale = (width / 10).min(height * 100 / 840);
        let (w, h) = if scale > 100 {
            (width * 100 / scale, height * 100 / scale)
        } else {
            (width.max(900), height.max(650))
        };
        let split = w - (w / 4 + 36).clamp(284, 338);
        let row = (h / 21).clamp(30, 44);
        let bar = (h / 16).clamp(41, 52);
        let high = if v.video { (h / 15).clamp(43, 59) } else { 34 };
        let y = h - FOOTER - 6 - row * v.tracks.len() as i32 - high;
        let ruler = y - 31;
        let tools = ruler - bar + 2;
        let transport = tools - bar;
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
            panel: area((w - 482) / 2, (h - 270) / 2, 482, 270),
            duration: v.duration.max(1),
        }
    }

    pub fn x(&self, us: i64) -> i32 {
        self.strip.x
            + ((us.clamp(0, self.duration) * i64::from(self.strip.w) + self.duration / 2)
                / self.duration) as i32
    }
    pub fn us(&self, x: i32) -> i64 {
        let s = self.strip;
        (i64::from((x - s.x).clamp(0, s.w)) * self.duration + i64::from(s.w) / 2) / i64::from(s.w)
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
        let marker = |t| area(self.x(t) - 8, self.strip.y, 17, self.strip.h);
        match a {
            Gallery => area(11, head, 86, 34),
            Undo => area(w - 204, head, 35, 34),
            Redo => area(w - 166, head, 35, 34),
            Export => area(w - 116, head, 98, 34),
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
            Cut => area(90, tool, 107, 30),
            In => area(218, tool, 61, 30),
            Out => area(283, tool, 71, 30),
            Reset => area(362, tool, 56, 30),
            Mode(super::Mode::Fast) => area(w - 134, tool + 2, 49, 26),
            Mode(super::Mode::Precise) => area(w - 84, tool + 2, 66, 26),
            Seek(_) => area(
                LEFT - 6,
                self.ruler,
                self.strip.w + 12,
                self.h - self.ruler - FOOTER,
            ),
            Start(_) => marker(v.edit.start),
            End(_) => marker(v.edit.end),
            CutStart(_) => marker(v.edit.cut.unwrap_or_default().0),
            CutEnd(_) => marker(v.edit.cut.unwrap_or_default().1),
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
            Start(_) => Start(self.us(x)),
            End(_) => End(self.us(x)),
            CutStart(_) => CutStart(self.us(x)),
            CutEnd(_) => CutEnd(self.us(x)),
            _ => a,
        }
    }
}

pub(super) fn same(a: Action, b: Action) -> bool {
    match (a, b) {
        (Gain(i, _), Gain(j, _)) => i == j,
        (Seek(_), Seek(_))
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

pub(super) fn controls(v: &View) -> Vec<Action> {
    if v.busy {
        return vec![Cancel];
    }
    let mut list = Vec::with_capacity(40);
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
    list.extend([Trim, Cut, In, Out, Reset]);
    if v.video {
        list.extend([Mode(super::Mode::Fast), Mode(super::Mode::Precise)])
    }
    list.push(Start(v.edit.start));
    if let Some((a, b)) = v.edit.cut {
        list.extend([CutStart(a), CutEnd(b)])
    }
    list.extend([End(v.edit.end), Seek(v.cursor)]);
    list
}
