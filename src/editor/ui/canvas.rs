//! The editor has one responsive coordinate system. Each interactive element
//! uses the same bounds for painting, pointer capture and keyboard focus.
pub(super) mod layout;
mod paint;
#[cfg(test)]
mod tests;
mod tracks;

use super::{Action, Format, Mode, View};
use crate::palette::{
    ACCENT, BASE, CARD, CONTROL, CORAL, FAINT, FIELD, HOVER, LINE, MINT, MUTED, STRIP, TEXT, WELL,
};
use layout::{FOOTER, Layout, area, controls, same};
pub(super) use paint::Fonts;
use paint::{Font::*, Paint};
use windows::Win32::{
    Foundation::COLORREF,
    Graphics::Gdi::{DT_CENTER, DT_LEFT, DT_RIGHT, HDC},
};

const fn rgb(c: u32) -> COLORREF {
    COLORREF(c.swap_bytes() >> 8)
}
const INK: COLORREF = rgb(0x0e1014);
const MINT_HOVER: COLORREF = rgb(0x8efad0);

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
    let control = controls(v)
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
        .map(|a| l.drag(x, a, v));
    if control.is_none()
        && v.selecting
        && !v.busy
        && !v.export
        && l.bounds(Action::Range(0), v).contains(x, y)
    {
        return Some(Action::Range(l.us(x)));
    }
    control
}

// Hover changes once per target. In particular, moving along a slider or
// across the preview must not invalidate the entire video on every pixel.
pub(super) fn hover(width: i32, height: i32, x: i32, y: i32, v: &View) -> Option<Action> {
    use Action::*;
    match hit(width, height, x, y, v)? {
        Seek(_) | Range(_) => None,
        Play => {
            let l = Layout::new(width, height, v);
            l.bounds(Play, v)
                .contains(map(x, width, l.w), map(y, height, l.h))
                .then_some(Play)
        }
        ZoomOut if v.viewport.level == 0 => None,
        ZoomIn if v.viewport.level == super::Viewport::MAX => None,
        Gain(i, _) => Some(Gain(i, 0)),
        Zoom(_) => Some(Zoom(0)),
        Pan(_) => Some(Pan(0)),
        other => Some(other),
    }
}

fn hot(v: &View, action: Action) -> bool {
    v.hover.is_some_and(|a| same(a, action))
}

fn highlight(p: &Paint, l: &Layout, v: &View, a: Action) {
    if hot(v, a) {
        p.rounded(l.bounds(a, v), HOVER, 13);
    }
}

fn primary(v: &View, a: Action) -> COLORREF {
    if hot(v, a) { MINT_HOVER } else { MINT }
}

pub(super) fn wheel(width: i32, height: i32, x: i32, y: i32, v: &View) -> Option<i64> {
    let l = Layout::new(width, height, v);
    let x = map(x, width, l.w);
    let y = map(y, height, l.h);
    (!v.export
        && !v.busy
        && (l.strip.x..=l.strip.x + l.strip.w).contains(&x)
        && (l.ruler..l.h - FOOTER).contains(&y))
    .then(|| l.us(x))
}

pub(super) fn drag(width: i32, height: i32, x: i32, a: Action, v: &View) -> Action {
    let l = Layout::new(width, height, v);
    l.drag(map(x, width, l.w), a, v)
}

#[cfg(test)]
pub(super) fn center(width: i32, height: i32, v: &View, a: Action) -> Option<(i32, i32)> {
    let l = Layout::new(width, height, v);
    if !(controls(v).into_iter().any(|b| same(a, b))
        || v.selecting && matches!(a, Action::Range(_)))
    {
        return None;
    }
    let r = l.bounds(a, v);
    let (x, y) = match a {
        Action::Seek(t) => (l.x(t), l.ruler + 12),
        Action::Range(t) => (l.x(t), l.strip.mid()),
        Action::Gain(_, g) => (r.x + 7 + ((r.w - 14) * i32::from(g) + 100) / 200, r.mid()),
        _ => (r.x + r.w / 2, r.mid()),
    };
    Some((map(x, l.w, width), map(y, l.h, height)))
}

// Paint short numeric labels directly from a bounded stack buffer. These
// strings contain no user input and never leave the current paint call.
struct Readout {
    bytes: [u8; 64],
    len: usize,
}

fn readout(args: std::fmt::Arguments<'_>) -> Readout {
    use std::io::Write;
    let mut bytes = [0; 64];
    let mut remaining = &mut bytes[..];
    let len = if remaining.write_fmt(args).is_ok() {
        64 - remaining.len()
    } else {
        0
    };
    Readout { bytes, len }
}

impl std::ops::Deref for Readout {
    type Target = str;

    fn deref(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

fn stamp(us: i64) -> Readout {
    let t = us.max(0) / 10_000;
    readout(format_args!(
        "{:02}:{:02}.{:02}",
        t / 6000,
        (t / 100) % 60,
        t % 100
    ))
}
fn duration(us: i64) -> Readout {
    readout(format_args!(
        "{}.{:02} s",
        us / 1_000_000,
        us / 10_000 % 100
    ))
}

fn header(p: &Paint, l: &Layout, v: &View) {
    let mid = l.head / 2;
    let bounds = |a| l.bounds(a, v);
    p.fill(area(0, l.head - 1, l.w, 1), LINE);
    let back = bounds(Action::Gallery);
    let fill = if hot(v, Action::Gallery) { HOVER } else { CARD };
    p.tile(back, fill, LINE, 15);
    p.icon(area(back.x + 7, back.y, 24, back.h), "\u{e72b}", TEXT);
    p.label(
        area(back.x + 35, back.y, back.w - 39, back.h),
        "Gallery",
        Label,
        TEXT,
        DT_LEFT,
    );
    let badge = area(back.x + back.w + 18, back.y, back.h, back.h);
    p.rounded(badge, MINT, 17);
    p.icon(badge, "\u{e70f}", BASE);
    let title = badge.x + badge.w + 13;
    let meta = bounds(Action::Undo).x - 152;
    p.label(
        area(title, 0, meta - title - 10, l.head),
        &v.title,
        Brand,
        TEXT,
        DT_LEFT,
    );
    p.label(area(meta, 0, 134, l.head), &v.meta, Label, MUTED, DT_RIGHT);
    for (a, icon, enabled) in [
        (Action::Undo, "\u{e7a7}", v.undo),
        (Action::Redo, "\u{e7a6}", v.redo),
    ] {
        if enabled {
            highlight(p, l, v, a);
        }
        p.icon(bounds(a), icon, if enabled { TEXT } else { FAINT });
    }
    let export = bounds(Action::Export);
    p.rounded(export, primary(v, Action::Export), 15);
    p.icon(
        area(export.x + 10, export.y, 28, export.h),
        "\u{e898}",
        BASE,
    );
    p.label(
        area(export.x + 43, export.y, 57, export.h),
        "Export",
        Strong,
        BASE,
        DT_LEFT,
    );
    p.fill(area(l.w - 104, mid - 12, 1, 24), LINE);
}

fn viewer(p: &Paint, l: &Layout, v: &View) {
    let screen = area(0, l.head, l.split, l.transport - l.head);
    let at = v.preview.map_or(v.cursor, |(_, t)| t);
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
            &stamp(at),
            Title,
            MINT,
            DT_CENTER,
        );
    } else {
        let w = screen.w.min(screen.h * 16 / 9);
        let h = w * 9 / 16;
        let target = area((screen.w - w) / 2, screen.mid() - h / 2, w, h);
        if let Some(pixels) = v.scrub.as_ref().and_then(|cache| cache.at(at)) {
            p.scrub(target, pixels);
        } else if let Some(strip) = v.scrub.as_ref().and_then(|cache| cache.strip()) {
            // A coarse strip covers positions beyond the progressive cache.
            let index = (at * 12 / v.duration.max(1)).clamp(0, 11) as i32;
            p.tile_image(target, index, strip);
        } else if let Some(f) = &v.frame {
            p.image(target, 640, 360, &f.pixels);
        } else {
            p.label(screen, "Loading preview…", Title, MUTED, DT_CENTER);
        }
    }
    if let Some((action, t)) = v.preview {
        let label = match action {
            Action::Start(_) if v.video => "First frame",
            Action::End(_) if v.video => "Last frame",
            Action::Start(_) => "Trim start",
            Action::End(_) => "Trim end",
            _ => "Range edge",
        };
        let r = area((screen.w - 210) / 2, l.transport - 47, 210, 32);
        p.rounded(r, INK, 12);
        p.label(r.inset(16, 0), label, Strong, TEXT, DT_LEFT);
        p.label(
            r.inset(16, 0),
            &stamp(t),
            Strong,
            if v.selecting { CORAL } else { MINT },
            DT_RIGHT,
        );
    }
    p.fill(area(0, l.transport, l.w, 1), LINE);
    let bounds = |a| l.bounds(a, v);
    let play = bounds(Action::Play);
    p.label(
        area(18, play.y, 69, play.h),
        &stamp(v.cursor),
        Strong,
        MINT,
        DT_LEFT,
    );
    p.label(
        area(90, play.y, 97, play.h),
        &readout(format_args!("/   {}", &*stamp(v.duration))),
        Label,
        MUTED,
        DT_LEFT,
    );
    for a in [Action::First, Action::Prev, Action::Next, Action::Last] {
        highlight(p, l, v, a);
    }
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
    p.rounded(play, primary(v, Action::Play), play.h);
    let x = play.x + play.w / 2;
    if v.playing {
        for offset in [-5, 2] {
            p.fill(area(x + offset, y - 7, 4, 14), INK)
        }
    } else {
        p.triangle([(x - 4, y - 7), (x - 4, y + 7), (x + 7, y)], INK);
    }
    if !v.tracks.is_empty() {
        highlight(p, l, v, Action::Monitor);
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
    use Action::*;
    p.fill(area(0, l.tools, l.w, l.ruler - l.tools), CARD);
    p.fill(area(0, l.tools, l.w, 1), LINE);
    p.fill(area(0, l.ruler - 1, l.w, 1), LINE);
    let mid = (l.tools + l.ruler) / 2;
    let bounds = |a| l.bounds(a, v);
    for (a, label) in [(Trim, "Trim"), (SelectRange, "Select range")] {
        let r = bounds(a);
        let color = if a == Trim && !v.selecting {
            p.rounded(r, primary(v, a), 14);
            BASE
        } else if a == SelectRange && v.selecting {
            p.rounded(r, CORAL, 14);
            BASE
        } else {
            highlight(p, l, v, a);
            MUTED
        };
        if a == SelectRange {
            let x = r.x + 9;
            for j in 0..3 {
                for side in [0, 12] {
                    p.fill(area(x + side, mid - 6 + 5 * j, 1, 3), color);
                    p.fill(area(x + 5 * j, mid - 6 + side, 3, 1), color);
                }
            }
        } else {
            p.icon(area(r.x + 4, r.y, 24, r.h), "\u{e78a}", color);
        }
        p.label(
            area(r.x + 31, r.y, r.w - 31, r.h),
            label,
            Strong,
            color,
            DT_LEFT,
        );
    }
    p.fill(area(219, mid - 10, 1, 20), LINE);
    if v.selecting {
        if let Some((a, b)) = v.selection.filter(|(a, b)| a < b) {
            let r = bounds(Remove);
            p.rounded(r, if hot(v, Remove) { rgb(0xffb4a8) } else { CORAL }, 14);
            p.icon(area(r.x + 6, r.y, 25, r.h), "\u{e8c6}", INK);
            p.label(
                area(r.x + 35, r.y, 112, r.h),
                "Remove section",
                Strong,
                INK,
                DT_LEFT,
            );
            let overlap: i64 = v
                .edit
                .cuts
                .iter()
                .map(|&(x, y)| (b.min(y) - a.max(x)).max(0))
                .sum();
            p.label(
                area(r.x + r.w + 9, r.y, 96, r.h),
                &duration(b - a - overlap),
                Strong,
                CORAL,
                DT_LEFT,
            );
        } else {
            p.label(
                area(236, mid - 15, 270, 30),
                "Drag across the tracks or use I / O",
                Label,
                MUTED,
                DT_LEFT,
            );
        }
    } else {
        for (action, label) in [(In, "Set in"), (Out, "Set out"), (Reset, "Reset")] {
            highlight(p, l, v, action);
            p.label(bounds(action), label, Label, TEXT, DT_CENTER);
        }
        if !v.edit.cuts.is_empty() {
            p.fill(area(409, mid - 10, 1, 20), LINE);
            highlight(p, l, v, PrevCut);
            highlight(p, l, v, NextCut);
            p.icon(bounds(PrevCut), "\u{e76b}", MUTED);
            p.icon(bounds(NextCut), "\u{e76c}", MUTED);
            let enabled = v.edit.restore_index(v.cursor).is_some();
            let r = bounds(Restore);
            if enabled {
                p.rounded(
                    r,
                    if hot(v, Restore) {
                        rgb(0x64383d)
                    } else {
                        rgb(0x402b2e)
                    },
                    13,
                );
            }
            p.label(
                r,
                "Restore",
                Strong,
                if enabled { CORAL } else { FAINT },
                DT_CENTER,
            );
        }
    }
    p.label(
        area(l.w - 354, mid - 15, 99, 30),
        &readout(format_args!("{} kept", &*duration(v.selected))),
        Strong,
        TEXT,
        DT_RIGHT,
    );
    p.fill(area(l.w - 243, mid - 10, 1, 20), LINE);
    let level = v.viewport.level;
    let r = bounds(Zoom(level)).inset(7, 0);
    let offset = r.w * i32::from(level) / i32::from(super::Viewport::MAX);
    p.fill(area(r.x, mid - 2, r.w, 4), FIELD);
    if offset > 0 {
        p.fill(area(r.x, mid - 2, offset, 4), MUTED);
    }
    let thumb = if hot(v, Zoom(level)) { MINT } else { TEXT };
    p.rounded(area(r.x + offset - 6, mid - 6, 12, 12), thumb, 12);
    for a in [ZoomOut, ZoomIn, Fit] {
        highlight(p, l, v, a);
    }
    p.icon(
        bounds(ZoomOut),
        "\u{e738}",
        if level == 0 { FAINT } else { TEXT },
    );
    p.icon(
        bounds(ZoomIn),
        "\u{e710}",
        if level == super::Viewport::MAX {
            FAINT
        } else {
            TEXT
        },
    );
    p.label(
        bounds(Fit),
        "Fit",
        Strong,
        if level == 0 { MUTED } else { MINT },
        DT_CENTER,
    );
}

fn export(p: &Paint, l: &Layout, v: &View) {
    let r = l.panel;
    let line = |y, h| area(r.x + 22, r.y + y, r.w - 44, h);
    p.shade(area(0, 0, l.w, l.h - FOOTER), INK, 172);
    p.tile(r, CARD, LINE, 20);
    let cancel = l.bounds(Action::Cancel, v);
    p.tile(
        cancel,
        if hot(v, Action::Cancel) {
            HOVER
        } else {
            CONTROL
        },
        LINE,
        15,
    );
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
    let badge = area(r.x + 22, r.y + 16, 32, 32);
    p.rounded(badge, MINT, 16);
    p.icon(badge, "\u{e898}", BASE);
    p.label(
        line(17, 30).inset(44, 0),
        "Export a copy",
        Brand,
        TEXT,
        DT_LEFT,
    );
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
        let (fill, ink) = if !available {
            (CARD, FAINT)
        } else if active {
            (primary(v, Action::Format(format)), BASE)
        } else if hot(v, Action::Format(format)) {
            (HOVER, TEXT)
        } else {
            (CONTROL, TEXT)
        };
        p.tile(b, fill, if available { fill } else { LINE }, 16);
        p.label(b, name, Strong, ink, DT_CENTER);
    }
    let details = match v.edit.format {
        Format::Mp4 if v.edit.mode == Mode::Fast => "Fast • Copy video from independent frames",
        Format::Mp4 => "Precise • Re-encode H.264 video on the CPU",
        Format::M4a => "M4A • AAC audio only",
        Format::Wav => "WAV • Uncompressed PCM audio only",
        Format::Mp3 => "MP3 • Compressed audio only",
    };
    let video = v.video && v.edit.format == Format::Mp4;
    if video {
        p.label(line(114, 29), "Cut mode", Strong, TEXT, DT_LEFT);
        for (mode, name) in [(Mode::Fast, "Fast"), (Mode::Precise, "Precise")] {
            let a = Action::Mode(mode);
            let r = l.bounds(a, v);
            let (fill, ink) = if mode == v.edit.mode {
                (ACCENT, MINT)
            } else if hot(v, a) {
                (HOVER, TEXT)
            } else {
                (CONTROL, MUTED)
            };
            p.rounded(r, fill, 13);
            p.label(r, name, Strong, ink, DT_CENTER);
        }
    }
    let y = if video { 151 } else { 124 };
    p.label(line(y, 24), details, Title, TEXT, DT_LEFT);
    let tracks = (0..v.tracks.len())
        .filter(|&i| tracks::audible(v, i))
        .count();
    let note: &str = match tracks {
        0 if v.edit.format == Format::Mp4 => "Video only • All audio omitted",
        0 => "Enable an audio source to export sound.",
        1 => "One audio source selected",
        _ => &readout(format_args!("{tracks} sources mixed to one stereo track")),
    };
    p.label(line(y + 27, 26), note, Label, MUTED, DT_LEFT);
    if v.export_ranges.len() > 1
        && let Some(part) = v.export_ranges.get(v.part)
    {
        p.rounded(line(207, 31), WELL, 12);
        highlight(p, l, v, Action::PrevPart);
        highlight(p, l, v, Action::NextPart);
        p.icon(l.bounds(Action::PrevPart, v), "\u{e76b}", TEXT);
        p.icon(l.bounds(Action::NextPart, v), "\u{e76c}", TEXT);
        let label = readout(format_args!(
            "Part {} / {}      {:.3}–{:.3} s",
            v.part + 1,
            v.export_ranges.len(),
            part.start_us as f64 / 1e6,
            part.end_us as f64 / 1e6
        ));
        p.label(line(207, 31).inset(38, 0), &label, Strong, MINT, DT_CENTER);
    }
    p.label(
        line(r.h - 105, 25),
        "Saves a new file beside the original.",
        Label,
        MUTED,
        DT_LEFT,
    );
    let ok = l.bounds(Action::Confirm, v);
    let valid = layout::can_confirm(v);
    let active = primary(v, Action::Confirm);
    p.tile(
        ok,
        if valid { active } else { CARD },
        if valid { active } else { LINE },
        15,
    );
    p.label(
        ok,
        "Export copy",
        Strong,
        if valid { BASE } else { FAINT },
        DT_CENTER,
    );
}

fn hint(action: Action) -> &'static str {
    use Action::*;
    match action {
        Gallery => "Back to gallery",
        Undo => "Undo  ·  Ctrl+Z",
        Redo => "Redo  ·  Ctrl+Y",
        Export => "Export a copy",
        Play => "Play or pause  ·  Space",
        First => "Go to start  ·  Home",
        Last => "Go to end  ·  End",
        Prev => "Step back  ·  ←",
        Next => "Step forward  ·  →",
        Monitor => "Mute or unmute preview only",
        Mute(_) => "Mute or unmute this track",
        Solo(_) => "Listen to just this track",
        Gain(..) => "Track volume  ·  0–200%",
        Protect => "Prevent loud peaks from clipping",
        In => "Set trim start  ·  I",
        Out => "Set trim end  ·  O",
        Remove => "Remove section  ·  Delete",
        PrevCut => "Previous cut",
        NextCut => "Next cut",
        PrevPart => "Previous part",
        NextPart => "Next part",
        Fit => "Fit timeline  ·  0",
        ZoomIn => "Zoom in  ·  +",
        ZoomOut => "Zoom out  ·  −",
        _ => "",
    }
}

pub(super) fn draw(dc: HDC, width: i32, height: i32, v: &View, fonts: &Fonts) {
    if width <= 0 || height <= 0 {
        return;
    }
    let l = Layout::new(width, height, v);
    let Some(p) = Paint::new(dc, width, height, &l, fonts) else {
        return;
    };
    p.fill(area(0, 0, l.w, l.h), BASE);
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
    p.fill(area(0, l.h - FOOTER, l.w, 1), LINE);
    let tip = v.hover.or(v.focus).map_or("", hint);
    let reserved = if tip.is_empty() { 0 } else { 235 };
    p.label(
        area(17, l.h - FOOTER, l.w - 34 - reserved, FOOTER),
        &v.message,
        Small,
        MUTED,
        DT_LEFT,
    );
    if !tip.is_empty() {
        p.label(
            area(l.w - reserved, l.h - FOOTER, reserved - 17, FOOTER),
            tip,
            Small,
            MINT,
            DT_RIGHT,
        );
    }
    p.present(dc, width, height);
}
