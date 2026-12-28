//! Source colors and names are shared between the mixer and waveform rows.
use super::*;

const CUT: COLORREF = CORAL;
const GAME: COLORREF = rgb(0x5accff);
const MIC: COLORREF = rgb(0xffb86b);
const VOICE: COLORREF = rgb(0xb59aff);
const APP: COLORREF = rgb(0xff80ab);

pub(super) fn audible(v: &View, i: usize) -> bool {
    v.edit.included(i) && v.edit.gains[i] > 0
}

fn source(v: &View, i: usize) -> (&str, &'static str, COLORREF) {
    source_style(&v.tracks[i])
}

fn source_style(name: &str) -> (&str, &'static str, COLORREF) {
    match name {
        "Game" => (name, "\u{e7fc}", GAME),
        "Microphone" => (name, "\u{e720}", MIC),
        "Discord" => (name, "\u{e7f6}", VOICE),
        _ => {
            // Track ordinals can shift when the microphone is disabled or
            // application slots are empty. Color by stable slot instead.
            let (slot, app) = name.split_once(" - ").unwrap_or(("", name));
            let color = match slot {
                "Auto 1" => VOICE,
                "Auto 3" | "App 2" => MINT,
                _ => APP,
            };
            let label = app
                .rsplit_once('.')
                .filter(|(_, ext)| ext.eq_ignore_ascii_case("exe"))
                .map_or(app, |(base, _)| base);
            (label, "\u{e8d6}", color)
        }
    }
}

#[test]
fn automatic_tracks_show_app_names_and_distinct_colors() {
    for (name, label, color) in [
        ("Auto 1 - chrome.exe", "chrome", VOICE),
        ("Auto 2 - Player.EXE", "Player", APP),
        ("Auto 3 - Team - Chat.exe", "Team - Chat", MINT),
    ] {
        let (actual, _, shade) = source_style(name);
        assert_eq!((actual, shade), (label, color));
    }
}

pub(super) fn mixer(p: &Paint, l: &Layout, v: &View) {
    let left = l.split;
    let w = l.w - left;
    let header = area(left, l.head, w, l.tools - l.transport);
    p.fill(area(left, l.head, 1, l.tools - l.head), LINE);
    p.icon(area(left + 12, header.y, 27, header.h), "\u{e9e9}", MINT);
    p.label(
        area(left + 44, header.y, 145, header.h),
        "Audio mixer",
        Title,
        TEXT,
        DT_LEFT,
    );
    let n = v.tracks.len();
    if n > 0 {
        p.label(
            header.inset(18, 0),
            &readout(format_args!("{n} track{}", if n == 1 { "" } else { "s" })),
            Label,
            MUTED,
            DT_RIGHT,
        );
    }
    if n == 0 {
        p.label(
            area(left, l.head + header.h, w, l.transport - l.head - header.h),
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
        let compact = row.h < 60;
        let background = if compact { BASE } else { CARD };
        if !compact {
            let card = row.inset(8, 4);
            p.rounded(card, background, 17);
        } else if i != 0 {
            p.fill(area(left + 18, row.y, w - 36, 1), LINE)
        }
        p.icon(area(left + 13, mute.y, 26, mute.h), icon, color);
        p.label(
            area(left + 44, mute.y, w - 125, mute.h),
            label,
            if compact { Strong } else { Title },
            if on { TEXT } else { MUTED },
            DT_LEFT,
        );
        highlight(p, l, v, Action::Mute(i));
        p.icon(
            mute,
            speaker(!v.edit.included(i)),
            if !v.edit.included(i) { CORAL } else { TEXT },
        );
        let solo_fill = if isolated {
            color
        } else if hot(v, Action::Solo(i)) {
            HOVER
        } else {
            CONTROL
        };
        p.tile(solo, solo_fill, if isolated { color } else { LINE }, 10);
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
        let tint = if on { color } else { FAINT };
        p.rounded(area(rail.x, y - 2, rail.w, 4), FIELD, 4);
        if length > 1 {
            p.rounded(area(rail.x, y - 2, length, 4), tint, 4)
        }
        let active = hot(v, Action::Gain(i, level));
        let d = if active { 7 } else { 6 };
        p.rounded(
            area(rail.x + length - d, y - d, d * 2, d * 2),
            if active { TEXT } else { tint },
            d * 2,
        );
        p.label(
            area(l.w - 57, rail.y, 41, rail.h),
            &readout(format_args!("{level}%")),
            Strong,
            if on { TEXT } else { MUTED },
            DT_RIGHT,
        );
    }
    let protect = bounds(Action::Protect);
    let color = if v.edit.protect { MINT } else { FAINT };
    highlight(p, l, v, Action::Protect);
    p.icon(area(left + 13, protect.y, 26, protect.h), "\u{ea18}", color);
    p.label(
        area(left + 44, protect.y, w - 142, protect.h),
        "Peak protection",
        Label,
        TEXT,
        DT_LEFT,
    );
    p.label(
        area(l.w - 96, protect.y, 36, protect.h),
        if v.edit.protect { "On" } else { "Off" },
        Label,
        color,
        DT_RIGHT,
    );
    p.rounded(area(l.w - 50, protect.mid() - 9, 34, 18), color, 18);
    p.rounded(
        area(
            l.w - if v.edit.protect { 31 } else { 47 },
            protect.mid() - 6,
            12,
            12,
        ),
        BASE,
        12,
    );
}

fn ruler(p: &Paint, l: &Layout, v: &View) {
    let s = l.strip;
    p.label(area(18, s.y - 28, 120, 24), "TRACKS", Small, MUTED, DT_LEFT);
    let slots = i64::from(s.w / 65);
    let step = [
        10_000, 20_000, 50_000, 100_000, 200_000, 500_000, 1_000_000, 2_000_000, 5_000_000,
        10_000_000, 15_000_000, 30_000_000, 60_000_000,
    ]
    .into_iter()
    .find(|&step| l.span <= step * slots)
    .unwrap_or(60_000_000);
    let minor = step / 4;
    let mut next = s.x;
    for k in l.start / minor..=(l.start + l.span) / minor {
        let t = k * minor;
        if !l.visible(t) {
            continue;
        }
        let x = l.x(t);
        if k % 4 != 0 {
            p.fill(area(x, s.y - 6, 1, 3), LINE);
            continue;
        }
        p.fill(area(x, s.y - 9, 1, 6), FAINT);
        let width = if step < 1_000_000 { 62 } else { 37 };
        let left = (x - width / 2).clamp(s.x, s.x + s.w - width);
        // Keep numbers clear of the needle and of labels pushed in from
        // either edge when the viewport starts between major ticks.
        if left < next
            || l.visible(v.cursor) && (left - 3..left + width + 3).contains(&l.x(v.cursor))
        {
            continue;
        }
        next = left + width + 4;
        let label = if step < 1_000_000 {
            stamp(t)
        } else {
            readout(format_args!("{}:{:02}", t / 60_000_000, t / 1_000_000 % 60))
        };
        p.label(
            area(left, s.y - 28, width, 18),
            &label,
            Small,
            MUTED,
            DT_CENTER,
        );
    }
}

// Sample the same source clock as the ruler, even before every scrub image
// has arrived. Stretching one fraction of the original strip would crop the
// individual pictures and distort their aspect ratios at higher zoom.
fn film(p: &Paint, l: &Layout, v: &View) {
    let s = l.strip;
    p.fill(s, STRIP);
    if !v.video {
        return;
    }
    let cache = v.cache.as_deref();
    let strip = cache
        .and_then(|c| c.strip())
        .or_else(|| v.overview.as_ref().map(|o| o.strip.as_ref()));
    let count = ((s.w * 9 + s.h * 8) / (s.h * 16)).clamp(1, 64);
    for i in 0..count {
        let left = s.x + s.w * i / count;
        let right = s.x + s.w * (i + 1) / count;
        let tile = area(left, s.y, right - left, s.h);
        let t = l.us((left + right) / 2);
        if let Some(frame) = cache.and_then(|c| c.at(t)) {
            p.scrub(tile, frame)
        } else if let Some(images) = strip {
            p.tile_image(tile, (t * 12 / l.duration).clamp(0, 11) as i32, images);
        }
    }
}

// A bar covers all intersecting source bins. Do the rescaling before
// rounding so an arbitrarily narrow or offset viewport retains transients.
fn peaks(data: &[u8], start: i64, span: i64, duration: i64, bars: i64) -> impl Iterator<Item = u8> {
    let bins = data.len() as i64;
    let origin = start * bins * bars;
    let width = span * bins;
    let scale = duration * bars;
    (0..bars).map(move |j| {
        let left = origin + j * width;
        let first = (left / scale) as usize;
        let end = ((left + width + scale - 1) / scale) as usize;
        data[first..end].iter().copied().max().unwrap_or(0)
    })
}

fn waveforms(p: &Paint, l: &Layout, v: &View) {
    for i in 0..v.tracks.len() {
        let (label, icon, accent) = source(v, i);
        let on = audible(v, i);
        let tint = if on { accent } else { FAINT };
        let r = l.wave(i);
        p.icon(area(13, r.y, 26, r.h), icon, tint);
        p.label(
            area(39, r.y, 82, r.h),
            label,
            Strong,
            if on { TEXT } else { MUTED },
            DT_LEFT,
        );
        let mute = l.audio_mute(i);
        if hot(v, Action::Mute(i)) {
            p.rounded(mute, HOVER, 10);
        }
        p.icon(
            mute,
            speaker(!v.edit.included(i)),
            if v.edit.included(i) { MUTED } else { CORAL },
        );
        let background = match tint {
            GAME => rgb(0x1d2c39),
            MIC => rgb(0x30261f),
            VOICE => rgb(0x28243a),
            APP => rgb(0x32212d),
            MINT => rgb(0x1b322f),
            _ => rgb(0x161a21),
        };
        p.rounded(r.inset(0, 2), background, 9);
        let Some(data) = v
            .overview
            .as_ref()
            .and_then(|o| o.waves.get(i))
            .filter(|d| !d.is_empty())
        else {
            continue;
        };
        let levels = peaks(data, l.start, l.span, l.duration, i64::from(r.w / 2));
        // A square-root scale keeps quieter sources and fades visible.
        p.waveform(
            r,
            tint,
            levels.map(|level| {
                ((f32::from(level) / 255.).sqrt() * (r.h / 2 - 4) as f32).round() as i32
            }),
        );
    }
}

fn shading(p: &Paint, l: &Layout, v: &View, end: i32) {
    let s = l.strip;
    let left = l.x(v.edit.start);
    let right = l.x(v.edit.end);
    for r in [
        area(s.x, s.y, left - s.x, end - s.y),
        area(right, s.y, s.x + s.w - right, end - s.y),
    ] {
        p.shade(r, INK, 183);
        p.hatch(r, rgb(0x22252d));
    }
    for y in [s.y, s.y + s.h - 2] {
        p.fill(area(left, y, right - left, 2), MINT)
    }
    // Layer the uncommitted selection over every existing cut, even when a
    // new drag bridges two or more gaps. Clip offscreen ranges independently.
    for (i, &(a, b)) in v.edit.cuts.iter().chain(v.selection.iter()).enumerate() {
        let pending = i == v.edit.cuts.len();
        let active = !pending && !v.selecting && (a..b).contains(&v.cursor);
        let r = area(l.x(a), s.y, l.x(b) - l.x(a), end - s.y);
        if r.w <= 0 {
            // A pointer-down or a subpixel interval has no area to tint.
            if l.visible(a) || l.visible(b) {
                p.fill(area(r.x, r.y, 2, r.h), CUT);
            }
            continue;
        }
        if pending {
            p.shade(r, CUT, 66);
        } else {
            let dark = rgb(0x361b1c);
            p.shade(r, dark, 196);
            p.hatch(r, rgb(0x66332c));
            if active {
                p.outline(r, CUT);
            }
            if r.w >= 59 {
                let badge = area(r.x + r.w / 2 - 27, s.mid() - 11, 54, 22);
                p.rounded(badge, if active { CUT } else { dark }, 8);
                p.label(
                    badge,
                    &readout(format_args!("Cut {}", i + 1)),
                    Strong,
                    if active { INK } else { CUT },
                    DT_CENTER,
                );
            }
        }
        for t in [a, b] {
            if l.visible(t) {
                p.fill(area(l.x(t), s.y, 2, end - s.y), CUT);
            }
        }
    }
}

fn markers(p: &Paint, l: &Layout, v: &View, end: i32) {
    let s = l.strip;
    let hot = v.preview.map(|(a, _)| a).or(v.hover);
    if l.visible(v.cursor) {
        let x = l.x(v.cursor);
        let y = l.ruler + 24;
        p.fill(area(x - 1, y, 2, end - y), TEXT);
        p.triangle([(x - 6, y), (x + 6, y), (x, y + 7)], TEXT);
    }
    let grip = |a, t, color| {
        if !l.visible(t) {
            return;
        }
        let r = l.bounds(a, v);
        let active = hot.is_some_and(|h| same(a, h));
        if color == MINT {
            p.fill(area(l.x(t), s.y - 5, 1, end - s.y + 5), color);
            if v.selecting {
                // Keep the trim guides visible while the lanes belong to
                // range selection. Only the coral handles can be grabbed.
                return;
            }
        }
        if active {
            p.rounded(r.inset(-2, -2), TEXT, 12);
        }
        p.rounded(r, color, 10);
        let height = (r.h / 3).clamp(8, 21);
        for offset in [-3, 2] {
            p.fill(
                area(r.x + r.w / 2 + offset, r.mid() - height / 2, 2, height),
                INK,
            );
        }
    };
    grip(Action::Start(v.edit.start), v.edit.start, MINT);
    grip(Action::End(v.edit.end), v.edit.end, MINT);
    if let Some((a, b)) = v.selection
        && a < b
    {
        grip(Action::CutStart(a), a, CUT);
        grip(Action::CutEnd(b), b, CUT);
    }
    // Timestamp priority is active grip, playhead, then untouched trim edges.
    // Never draw overlapping numbers, including at the ends of the ruler.
    let mut occupied = [-100; 4];
    let mut slot = 0;
    let mut tag = |t, bg, fg| {
        let x = (l.x(t) - 33).clamp(s.x, s.x + s.w - 66);
        if l.visible(t) && occupied.iter().all(|&left| (x - left).abs() > 69) {
            occupied[slot] = x;
            slot += 1;
            let badge = area(x, l.ruler + 3, 66, 22);
            p.rounded(badge, bg, 9);
            p.label(badge, &stamp(t), Strong, fg, DT_CENTER);
        }
    };
    match (hot, v.selection) {
        (Some(Action::Start(_)), _) => tag(v.edit.start, MINT, INK),
        (Some(Action::End(_)), _) => tag(v.edit.end, MINT, INK),
        (Some(Action::CutStart(_)), Some((a, _))) => tag(a, CUT, INK),
        (Some(Action::CutEnd(_)), Some((_, b))) => tag(b, CUT, INK),
        _ => {}
    }
    tag(v.cursor, TEXT, INK);
    tag(v.edit.start, rgb(0x17372e), MINT);
    tag(v.edit.end, rgb(0x17372e), MINT);
}

pub(super) fn timeline(p: &Paint, l: &Layout, v: &View) {
    let s = l.strip;
    let end = s.y + s.h + l.row * v.tracks.len() as i32;
    p.fill(area(0, l.ruler, l.w, l.h - l.ruler - FOOTER), INK);
    ruler(p, l, v);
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
    film(p, l, v);
    waveforms(p, l, v);
    shading(p, l, v, end);
    markers(p, l, v, end);
    if v.viewport.level > 0 {
        let rail = l.overview();
        let thumb = l.bounds(Action::Pan(0), v);
        p.rounded(rail, LINE, 8);
        p.rounded(
            thumb,
            if hot(v, Action::Pan(0)) {
                FAINT
            } else {
                rgb(0x56616f)
            },
            8,
        );
        for offset in [-4, 0, 4] {
            p.fill(
                area(thumb.x + thumb.w / 2 + offset, thumb.y + 3, 1, thumb.h - 6),
                MUTED,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::peaks;

    #[test]
    fn zoomed_envelopes_follow_the_visible_source_interval() {
        let data = [255, 0, 2, 63, 1, 4, 0, 250];
        assert!(peaks(&data, 0, 80, 80, 4).eq([255, 63, 4, 250]));
        assert!(peaks(&data, 20, 40, 80, 2).eq([63, 4]));
        assert!(peaks(&data, 29, 3, 80, 3).eq([2, 63, 63]));
        assert!(peaks(&data, 79, 1, 80, 4).eq([250; 4]));
    }
}
