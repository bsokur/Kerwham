//! Source colors and names are shared between the mixer and waveform rows.
use super::{layout::LEFT, *};

const CUT: COLORREF = rgb(0xff787d);
const GAME: COLORREF = rgb(0x5accff);
const MIC: COLORREF = rgb(0xffb86b);
const VOICE: COLORREF = rgb(0xb59aff);
const APP: COLORREF = rgb(0xff80ab);

pub(super) fn audible(v: &View, i: usize) -> bool {
    v.edit.included(i) && v.edit.gains[i] > 0
}

fn source(v: &View, i: usize) -> (&str, &'static str, COLORREF) {
    let name = v.tracks[i].as_str();
    match name {
        "Game" => (name, "\u{e7fc}", GAME),
        "Microphone" => (name, "\u{e720}", MIC),
        "Discord" => (name, "\u{e7f6}", VOICE),
        _ => {
            let app = name.split_once(" - ").map_or(name, |(_, s)| s);
            let label = app.strip_suffix(".exe").unwrap_or(app);
            (label, "\u{e8d6}", if i == 4 { MINT } else { APP })
        }
    }
}

pub(super) fn mixer(p: &Paint, l: &Layout, v: &View) {
    let left = l.split;
    let w = l.w - left;
    let header = area(left, l.head, w, l.tools - l.transport);
    p.fill(area(left, l.head, 1, l.tools - l.head), RULE);
    p.fill(area(left, header.y + header.h - 1, w, 1), RULE);
    p.icon(area(left + 12, header.y, 27, header.h), "\u{e9e9}", MUTED);
    p.label(
        area(left + 44, header.y, 145, header.h),
        "Audio mixer",
        Title,
        TEXT,
        DT_LEFT,
    );
    let n = v.tracks.len();
    let count = if n == 1 {
        "1 track".to_owned()
    } else {
        format!("{n} tracks")
    };
    p.label(header.inset(18, 0), &count, Small, MUTED, DT_RIGHT);
    if n == 0 {
        p.label(
            area(left, l.head, w, l.transport - l.head),
            "This clip has no sound.",
            Label,
            MUTED,
            DT_CENTER,
        );
        return;
    }
    let bounds = |a| l.bounds(a, v);
    for i in 0..n {
        let (label, icon, color) = source(v, i);
        let row = l.mixer(i, n);
        let on = audible(v, i);
        let mute = bounds(Action::Mute(i));
        let solo = bounds(Action::Solo(i));
        let isolated = v.edit.solo == Some(i);
        let level = v.edit.gains[i];
        if i != 0 {
            p.fill(area(left + 18, row.y, w - 36, 1), rgb(0x26292f))
        }
        p.icon(area(left + 13, mute.y, 26, mute.h), icon, color);
        p.label(
            area(left + 44, mute.y, w - 125, mute.h),
            label,
            Strong,
            if on { TEXT } else { MUTED },
            DT_LEFT,
        );
        p.icon(
            mute,
            speaker(!v.edit.included(i)),
            if !v.edit.included(i) { color } else { MUTED },
        );
        p.rounded(solo, if isolated { color } else { rgb(0x2b3039) }, 10);
        p.label(
            solo,
            "S",
            Strong,
            if isolated { BASE } else { MUTED },
            DT_CENTER,
        );

        let rail = bounds(Action::Gain(i, level)).inset(7, 0);
        let y = rail.mid();
        let length = (rail.w * i32::from(level) + 100) / 200;
        let tint = if on { color } else { DIM };
        p.rounded(area(rail.x, y - 2, rail.w, 4), rgb(0x3b414c), 4);
        if length > 1 {
            p.rounded(area(rail.x, y - 2, length, 4), tint, 4)
        }
        p.rounded(area(rail.x + length - 8, y - 8, 16, 16), PANEL, 16);
        p.rounded(area(rail.x + length - 6, y - 6, 12, 12), tint, 12);
        p.label(
            area(l.w - 56, rail.y, 39, rail.h),
            &format!("{level}%"),
            Strong,
            if on { TEXT } else { MUTED },
            DT_RIGHT,
        );
    }
    let protect = bounds(Action::Protect);
    let color = if v.edit.protect { MINT } else { DIM };
    p.icon(area(left + 13, protect.y, 26, protect.h), "\u{ea18}", color);
    p.label(
        area(left + 44, protect.y, w - 104, protect.h),
        "Peak protection",
        Label,
        TEXT,
        DT_LEFT,
    );
    p.rounded(area(l.w - 49, protect.mid() - 9, 32, 18), color, 18);
    p.rounded(
        area(
            l.w - if v.edit.protect { 33 } else { 46 },
            protect.mid() - 6,
            12,
            12,
        ),
        BASE,
        12,
    );
}

fn ruler(p: &Paint, l: &Layout) {
    p.label(area(18, l.ruler, 120, 28), "TRACKS", Small, MUTED, DT_LEFT);
    let s = l.strip;
    let step = [
        10_000, 20_000, 50_000, 100_000, 200_000, 500_000, 1_000_000, 2_000_000, 5_000_000,
        10_000_000, 15_000_000, 30_000_000, 60_000_000,
    ]
    .into_iter()
    .find(|&step| l.duration <= step * 12)
    .unwrap_or(60_000_000);
    for k in 0..=l.duration / step {
        let t = k * step;
        let x = l.x(t);
        let label = if step < 1_000_000 {
            stamp(t)
        } else {
            format!("{}:{:02}", t / 60_000_000, t / 1_000_000 % 60)
        };
        let r = area((x - 28).clamp(LEFT - 4, l.w - 70), l.ruler, 56, 23);
        p.label(
            r,
            &label,
            Small,
            MUTED,
            if k == 0 { DT_LEFT } else { DT_CENTER },
        );
        p.fill(area(x, s.y - 9, 1, 6), FIELD);
        for j in 1..4 {
            let tick = t + j * step / 4;
            if tick < l.duration {
                p.fill(area(l.x(tick), s.y - 6, 1, 3), RULE)
            }
        }
    }
}

fn waveforms(p: &Paint, l: &Layout, v: &View) {
    for i in 0..v.tracks.len() {
        let (label, icon, accent) = source(v, i);
        let on = audible(v, i);
        let tint = if on { accent } else { DIM };
        let r = l.wave(i);
        p.icon(area(13, r.y, 26, r.h), icon, tint);
        p.label(
            area(42, r.y, 77, r.h),
            label,
            Strong,
            if on { TEXT } else { MUTED },
            DT_LEFT,
        );
        p.icon(l.audio_mute(i), speaker(!v.edit.included(i)), MUTED);
        p.rounded(r.inset(0, 2), rgb(0x161a21), 9);
        let Some(data) = v
            .overview
            .as_ref()
            .and_then(|o| o.waves.get(i))
            .filter(|d| !d.is_empty())
        else {
            continue;
        };
        let bars = (r.w / 2) as usize;
        for j in 0..bars {
            // Retain a transient even when several envelope bins share a bar.
            let first = j * data.len() / bars;
            let end = ((j + 1) * data.len() / bars).max(first + 1);
            let level = i32::from(data[first..end].iter().copied().max().unwrap_or(0));
            // A square-root scale keeps quieter sources and fades visible.
            let height = ((level as f32 / 255.).sqrt() * (r.h / 2 - 4) as f32).round() as i32;
            p.fill(
                area(r.x + 2 * j as i32, r.mid() - height, 1, 2 * height + 1),
                tint,
            );
        }
    }
}

pub(super) fn timeline(p: &Paint, l: &Layout, v: &View) {
    let s = l.strip;
    let end = l.h - FOOTER - 5;
    let x = |t| l.x(t);
    p.fill(area(0, l.ruler, l.w, l.h - l.ruler - FOOTER), INK);
    ruler(p, l);
    p.icon(
        area(13, s.y, 26, s.h),
        if v.video { "\u{e8b2}" } else { "\u{e8d6}" },
        MUTED,
    );
    p.label(
        area(42, s.y, 98, s.h),
        if v.video { "Video" } else { "Selection" },
        Strong,
        TEXT,
        DT_LEFT,
    );
    p.fill(s, STRIP);
    if v.video
        && let Some(o) = &v.overview
    {
        p.image(s, 1152, 54, &o.strip)
    }
    waveforms(p, l, v);

    let left = x(v.edit.start);
    let right = x(v.edit.end);
    p.shade(area(s.x, s.y, left - s.x, end - s.y), INK, 172);
    p.shade(area(right, s.y, s.x + s.w - right, end - s.y), INK, 172);
    let handle = |x, color| {
        p.fill(area(x, s.y, 1, end - s.y), color);
        p.rounded(area(x - 5, s.y, 11, s.h), color, 7);
        p.fill(area(x - 1, s.mid() - 8, 2, 16), BASE);
    };
    for y in [s.y, s.y + s.h - 2] {
        p.fill(area(left, y, right - left, 2), MINT)
    }
    handle(left, MINT);
    handle(right, MINT);
    if let Some((a, b)) = v.edit.cut {
        let removed = area(x(a), s.y, x(b) - x(a), end - s.y);
        p.shade(removed, rgb(0x3c141c), 190);
        if removed.w > 83 {
            p.label(
                area(removed.x, s.y, removed.w, s.h),
                "Removed",
                Strong,
                TEXT,
                DT_CENTER,
            );
        }
        handle(x(a), CUT);
        handle(x(b), CUT);
    }
    let cursor = x(v.cursor);
    p.fill(area(cursor - 1, l.ruler + 10, 2, end - l.ruler - 10), TEXT);
    p.rounded(area(cursor - 7, l.ruler + 2, 14, 12), TEXT, 5);
    p.triangle(
        [
            (cursor - 6, l.ruler + 13),
            (cursor + 6, l.ruler + 13),
            (cursor, l.ruler + 19),
        ],
        TEXT,
    );
}
