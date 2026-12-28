//! The editor has one responsive coordinate system. Each interactive element
//! uses the same bounds for painting, pointer capture and keyboard focus.
mod layout;
mod paint;
#[cfg(test)]
mod tests;
mod tracks;

use super::{Action, Format, Mode, View};
use crate::palette::{BASE, CARD, FIELD, MINT, MUTED, STRIP, TEXT};
use layout::{FOOTER, Layout, area, controls, same};
use paint::{Font::*, Paint};
use windows::Win32::{
    Foundation::COLORREF,
    Graphics::Gdi::{DT_CENTER, DT_LEFT, DT_RIGHT, HDC},
};

const fn rgb(c: u32) -> COLORREF {
    COLORREF(c.swap_bytes() >> 8)
}
const PANEL: COLORREF = rgb(0x191c21);
const INK: COLORREF = rgb(0x0e1014);
const RULE: COLORREF = rgb(0x30343a);
const DIM: COLORREF = rgb(0x737b89);

fn map(px: i32, screen: i32, logical: i32) -> i32 {
    ((i64::from(px) * i64::from(logical) + i64::from(screen / 2)) / i64::from(screen.max(1))) as i32
}

pub(super) fn tab(v: &View, reverse: bool) -> Option<Action> {
    let list = controls(v);
    let i = v.focus.and_then(|a| list.iter().position(|&b| same(a, b)));
    let index = if reverse {
        i.unwrap_or(0).checked_sub(1)
    } else {
        Some(i.map_or(0, |i| i + 1))
    };
    index
        .and_then(|n| list.get(n))
        .or_else(|| if reverse { list.last() } else { list.first() })
        .copied()
}

pub(super) fn hit(width: i32, height: i32, x: i32, y: i32, v: &View) -> Option<Action> {
    let l = Layout::new(width, height, v);
    let x = map(x, width, l.w);
    let y = map(y, height, l.h);
    if !v.export && !v.busy {
        if x >= 0 && x < l.split && (l.head..l.transport).contains(&y) {
            return Some(Action::Play);
        }
        if let Some(i) = (0..v.tracks.len()).find(|&i| l.audio_mute(i).contains(x, y)) {
            return Some(Action::Mute(i));
        }
    }
    // Prefer the nearest handle when a short interval makes targets overlap.
    controls(v)
        .into_iter()
        .filter(|&a| l.bounds(a, v).contains(x, y))
        .min_by_key(|&a| {
            let r = l.bounds(a, v);
            if matches!(a, Action::Seek(_)) {
                i32::MAX
            } else {
                (r.x + r.w / 2 - x).abs()
            }
        })
        .map(|a| l.drag(x, a, v))
}

pub(super) fn drag(width: i32, height: i32, x: i32, a: Action, v: &View) -> Action {
    let l = Layout::new(width, height, v);
    l.drag(map(x, width, l.w), a, v)
}

#[cfg(test)]
pub(super) fn center(width: i32, height: i32, v: &View, a: Action) -> Option<(i32, i32)> {
    let l = Layout::new(width, height, v);
    if !controls(v).into_iter().any(|b| same(a, b)) {
        return None;
    }
    let r = l.bounds(a, v);
    let (x, y) = match a {
        Action::Seek(t) => (l.x(t), l.ruler + 12),
        Action::Gain(_, g) => (r.x + 7 + ((r.w - 14) * i32::from(g) + 100) / 200, r.mid()),
        _ => (r.x + r.w / 2, r.mid()),
    };
    Some((map(x, l.w, width), map(y, l.h, height)))
}

fn stamp(us: i64) -> String {
    let t = us.max(0) / 10_000;
    format!("{:02}:{:02}.{:02}", t / 6000, (t / 100) % 60, t % 100)
}
fn duration(us: i64) -> String {
    format!("{}.{:02} s", us / 1_000_000, us / 10_000 % 100)
}

fn header(p: &Paint, l: &Layout, v: &View) {
    let mid = l.head / 2;
    let bounds = |a| l.bounds(a, v);
    p.fill(area(0, l.head - 1, l.w, 1), RULE);
    let back = bounds(Action::Gallery);
    p.icon(area(12, back.y, 24, back.h), "\u{e72b}", MUTED);
    p.label(
        area(39, back.y, 58, back.h),
        "Gallery",
        Strong,
        TEXT,
        DT_LEFT,
    );
    p.fill(area(106, mid - 10, 1, 20), RULE);
    // Kerwham's K, built from the same mint strokes as the capture icon.
    p.fill(area(124, mid - 10, 5, 20), MINT);
    p.triangle([(127, mid), (137, mid - 10), (144, mid - 10)], MINT);
    p.triangle([(127, mid), (134, mid), (144, mid - 10)], MINT);
    p.triangle([(127, mid), (134, mid), (144, mid + 10)], MINT);
    p.triangle([(127, mid), (137, mid + 10), (144, mid + 10)], MINT);
    p.label(area(153, 0, 94, l.head), "Kerwham", Brand, TEXT, DT_LEFT);
    p.fill(area(256, mid - 10, 1, 20), RULE);
    p.label(
        area(275, 0, l.w - 639, l.head),
        &v.title,
        Title,
        TEXT,
        DT_LEFT,
    );
    p.label(
        area(l.w - 355, 0, 134, l.head),
        &v.meta,
        Small,
        MUTED,
        DT_RIGHT,
    );
    for (a, icon, enabled) in [
        (Action::Undo, "\u{e7a7}", v.undo),
        (Action::Redo, "\u{e7a6}", v.redo),
    ] {
        p.icon(bounds(a), icon, if enabled { TEXT } else { DIM });
    }
    let export = bounds(Action::Export);
    p.rounded(export, MINT, 11);
    p.icon(area(export.x + 9, export.y, 28, export.h), "\u{e898}", BASE);
    p.label(
        area(export.x + 42, export.y, 54, export.h),
        "Export",
        Strong,
        BASE,
        DT_LEFT,
    );
}

fn viewer(p: &Paint, l: &Layout, v: &View) {
    let screen = area(0, l.head, l.split, l.transport - l.head);
    p.fill(screen, rgb(0x08090c));
    if !v.video {
        p.label(
            area(23, screen.mid() - 42, screen.w - 46, 38),
            &v.title,
            Brand,
            TEXT,
            DT_CENTER,
        );
        p.label(
            area(0, screen.mid() + 3, screen.w, 24),
            &stamp(v.cursor),
            Title,
            MINT,
            DT_CENTER,
        );
    } else if let Some(f) = &v.frame {
        let w = screen.w.min(screen.h * 16 / 9);
        let h = w * 9 / 16;
        p.image(
            area((screen.w - w) / 2, screen.mid() - h / 2, w, h),
            640,
            360,
            &f.pixels,
        );
    } else {
        p.label(screen, "Loading preview…", Title, MUTED, DT_CENTER);
    }
    p.fill(area(0, l.transport, l.w, 1), RULE);
    let bounds = |a| l.bounds(a, v);
    let play = bounds(Action::Play);
    p.label(
        area(18, play.y, 63, play.h),
        &stamp(v.cursor),
        Strong,
        MINT,
        DT_LEFT,
    );
    p.label(
        area(85, play.y, 87, play.h),
        &format!("/   {}", stamp(v.duration)),
        Label,
        MUTED,
        DT_LEFT,
    );
    p.icon(bounds(Action::First), "\u{e892}", MUTED);
    p.icon(bounds(Action::Last), "\u{e893}", MUTED);
    let y = play.mid();
    for (a, d) in [(Action::Prev, -1), (Action::Next, 1)] {
        let r = bounds(a);
        let x = r.x + r.w / 2;
        p.triangle(
            [(x - 5 * d, y - 5), (x - 5 * d, y + 5), (x + 2 * d, y)],
            MUTED,
        );
        p.fill(area(x + 5 * d, y - 5, 1, 11), MUTED);
    }
    p.rounded(play, TEXT, play.h);
    let x = play.x + play.w / 2;
    if v.playing {
        for offset in [-5, 2] {
            p.fill(area(x + offset, y - 7, 4, 14), INK)
        }
    } else {
        p.triangle([(x - 4, y - 7), (x - 4, y + 7), (x + 7, y)], INK);
    }
    if !v.tracks.is_empty() {
        p.icon(
            bounds(Action::Monitor),
            speaker(v.monitor_muted),
            if v.monitor_muted { MINT } else { MUTED },
        );
    }
}

fn speaker(muted: bool) -> &'static str {
    if muted { "\u{e74f}" } else { "\u{e995}" }
}

fn tools(p: &Paint, l: &Layout, v: &View) {
    p.fill(area(0, l.tools, l.w, l.ruler - l.tools), rgb(0x1b1e23));
    p.fill(area(0, l.tools, l.w, 1), RULE);
    p.fill(area(0, l.ruler - 1, l.w, 1), RULE);
    for (a, label, icon, selected) in [
        (Action::Trim, "Trim", "\u{e78a}", v.edit.cut.is_none()),
        (Action::Cut, "Cut middle", "\u{e8c6}", v.edit.cut.is_some()),
        (Action::In, "Set in", "", false),
        (Action::Out, "Set out", "", false),
        (Action::Reset, "Reset", "", false),
    ] {
        let r = l.bounds(a, v);
        let fg = if selected { MINT } else { TEXT };
        if selected {
            p.rounded(r, STRIP, 10)
        }
        if icon.is_empty() {
            p.label(r, label, Label, fg, DT_CENTER);
        } else {
            p.icon(area(r.x + 6, r.y, 25, r.h), icon, fg);
            p.label(
                area(r.x + 33, r.y, r.w - 33, r.h),
                label,
                Strong,
                fg,
                DT_LEFT,
            );
        }
    }
    let mid = (l.tools + l.ruler) / 2;
    p.fill(area(206, mid - 10, 1, 20), RULE);
    let edge = if v.video { l.w - 160 } else { l.w - 18 };
    p.label(
        area(edge - 181, mid - 15, 180, 30),
        &format!("{}  selected", duration(v.selected)),
        Strong,
        TEXT,
        DT_RIGHT,
    );
    if v.video {
        p.rounded(area(l.w - 137, mid - 16, 122, 32), INK, 12);
        for (mode, label) in [(Mode::Fast, "Fast"), (Mode::Precise, "Precise")] {
            let r = l.bounds(Action::Mode(mode), v);
            let on = v.edit.mode == mode;
            if on {
                p.rounded(r, FIELD, 8)
            }
            p.label(r, label, Strong, if on { TEXT } else { MUTED }, DT_CENTER);
        }
    }
}

fn export(p: &Paint, l: &Layout, v: &View) {
    let r = l.panel;
    let line = |y, h| area(r.x + 22, r.y + y, r.w - 44, h);
    p.shade(area(0, 0, l.w, l.h - FOOTER), INK, 172);
    p.rounded(r.inset(-1, -1), FIELD, 19);
    p.rounded(r, PANEL, 18);
    let cancel = l.bounds(Action::Cancel, v);
    p.rounded(cancel, FIELD, 11);
    p.label(
        cancel,
        if v.busy { "Cancel export" } else { "Cancel" },
        Strong,
        TEXT,
        DT_CENTER,
    );
    if v.busy {
        p.label(line(55, 34), "Exporting a copy…", Brand, MINT, DT_CENTER);
        p.label(
            line(104, 27),
            "Checking the new file before saving it.",
            Label,
            TEXT,
            DT_CENTER,
        );
        p.label(
            line(135, 25),
            "Your original stays unchanged.",
            Label,
            MUTED,
            DT_CENTER,
        );
        return;
    }
    p.label(line(17, 30), "Export a copy", Brand, TEXT, DT_LEFT);
    p.label(line(17, 30), &duration(v.selected), Title, MINT, DT_RIGHT);
    for (format, name) in [
        (Format::Mp4, "MP4"),
        (Format::M4a, "M4A"),
        (Format::Wav, "WAV"),
        (Format::Mp3, "MP3"),
    ] {
        let b = l.bounds(Action::Format(format), v);
        let available = layout::available(v, format);
        let active = available && format == v.edit.format;
        p.rounded(b, if active { STRIP } else { CARD }, 10);
        p.label(
            b,
            name,
            Strong,
            if active {
                MINT
            } else if available {
                TEXT
            } else {
                DIM
            },
            DT_CENTER,
        );
    }
    let details = match v.edit.format {
        Format::Mp4 if v.edit.mode == Mode::Fast => "Fast • Copy video from independent frames",
        Format::Mp4 => "Precise • Re-encode H.264 video on the CPU",
        Format::M4a => "M4A • AAC audio only",
        Format::Wav => "WAV • Uncompressed PCM audio only",
        Format::Mp3 => "MP3 • Compressed audio only",
    };
    p.label(line(115, 24), details, Title, TEXT, DT_LEFT);
    let tracks = (0..v.tracks.len())
        .filter(|&i| tracks::audible(v, i))
        .count();
    let note = match tracks {
        0 if v.edit.format == Format::Mp4 => "Video only • All audio omitted".to_owned(),
        0 => "Enable an audio source to export sound.".to_owned(),
        1 => "One audio source selected".to_owned(),
        _ => format!("{tracks} sources mixed to one stereo track"),
    };
    p.label(line(140, 26), &note, Label, MUTED, DT_LEFT);
    p.label(
        line(165, 25),
        "Saves a new file beside the original.",
        Label,
        MUTED,
        DT_LEFT,
    );
    let ok = l.bounds(Action::Confirm, v);
    let valid = layout::can_confirm(v);
    p.rounded(ok, if valid { MINT } else { CARD }, 11);
    p.label(
        ok,
        "Export copy",
        Strong,
        if valid { BASE } else { DIM },
        DT_CENTER,
    );
}

pub(super) fn draw(dc: HDC, width: i32, height: i32, v: &View) {
    if width <= 0 || height <= 0 {
        return;
    }
    let l = Layout::new(width, height, v);
    let Some(p) = Paint::new(dc, width, height, &l) else {
        return;
    };
    p.fill(area(0, 0, l.w, l.h), PANEL);
    header(&p, &l, v);
    viewer(&p, &l, v);
    tracks::mixer(&p, &l, v);
    tools(&p, &l, v);
    tracks::timeline(&p, &l, v);
    if v.busy || v.export {
        export(&p, &l, v)
    }
    if let Some(a) = v.focus
        && controls(v).into_iter().any(|b| same(a, b))
    {
        p.outline(l.bounds(a, v).inset(-2, -2), MINT);
    }
    p.fill(area(0, l.h - FOOTER, l.w, 1), RULE);
    p.label(
        area(17, l.h - FOOTER, l.w - 34, FOOTER),
        &v.message,
        Small,
        TEXT,
        DT_LEFT,
    );
    p.present(dc, width, height);
}
