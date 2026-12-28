use super::super::Edit;
use super::*;

fn fixture() -> View {
    View {
        title: "Sunset Sprint".into(),
        meta: "1080p  ·  60 fps".into(),
        video: true,
        duration: 10_000_000,
        cursor: 5_900_000,
        viewport: Default::default(),
        selecting: false,
        selection: None,
        preview: None,
        hover: None,
        selected: 8_750_000,
        playing: false,
        monitor_muted: false,
        frame: None,
        scrub: None,
        cache: None,
        overview: None,
        tracks: [
            "Game",
            "Microphone",
            "Discord",
            "App 1 - Music.exe",
            "App 2 - Talk.exe",
        ]
        .map(String::from)
        .into(),
        export: false,
        part: 0,
        export_ranges: Vec::new(),
        busy: false,
        undo: true,
        redo: true,
        message: String::new(),
        edit: Edit {
            start: 750_000,
            end: 9_500_000,
            cuts: vec![(4_000_000, 5_500_000)],
            mode: Mode::Precise,
            format: Format::Mp4,
            gains: vec![80, 115, 90, 55, 100],
            muted: vec![false; 5],
            solo: None,
            protect: true,
        },
        focus: None,
    }
}

#[test]
fn keyboard_targets_match_pointer_bounds_at_normal_and_scaled_sizes() {
    let mut v = fixture();
    for (w, h) in [(900, 650), (1100, 840), (1920, 1080)] {
        for (panel, busy) in [(false, false), (true, false), (true, true)] {
            v.export = panel;
            v.busy = busy;
            let list = controls(&v);
            v.focus = None;
            assert_eq!(tab(&v, true), list.last().copied());
            for &a in &list {
                assert_eq!(tab(&v, false), Some(a));
                v.focus = Some(a);
                let target = center(w, h, &v, a);
                assert!(target.is_some());
                let actual = target.and_then(|(x, y)| hit(w, h, x, y, &v));
                assert!(
                    actual.is_some_and(|b| same(a, b)),
                    "{w}×{h}, {a:?} -> {actual:?}"
                );
            }
            assert_eq!(tab(&v, false), list.first().copied());
        }
    }
}

#[test]
fn restore_only_targets_the_cut_under_the_playhead_with_multiple_cuts() {
    let mut v = fixture();
    v.edit.cuts.push((6_000_000, 6_001_000));
    for (w, h) in [(900, 650), (1100, 854), (1920, 1080)] {
        for (cursor, enabled) in [(5_500_000, false), (6_000_000, true), (6_001_000, false)] {
            v.cursor = cursor;
            assert_eq!(controls(&v).contains(&Action::Restore), enabled);
            for a in [Action::PrevCut, Action::NextCut, Action::Restore] {
                let actual = center(w, h, &v, a).and_then(|(x, y)| hit(w, h, x, y, &v));
                assert_eq!(actual, (enabled || a != Action::Restore).then_some(a));
            }
        }
    }
}

#[test]
fn captured_drag_keeps_its_target_outside_the_tracks() {
    let v = fixture();
    let at = |x, a| drag(900, 650, x, a, &v);
    assert_eq!(at(-40, Action::Gain(4, 88)), Action::Gain(4, 0));
    assert_eq!(at(980, Action::Gain(2, 52)), Action::Gain(2, 200));
    assert!(matches!(at(-40, Action::Start(0)), Action::Start(t) if t<0));
    assert!(matches!(at(980, Action::CutEnd(0)), Action::CutEnd(t) if t>v.duration));
    assert_eq!(at(980, Action::Seek(0)), Action::Seek(v.duration));
}

#[test]
fn selecting_uses_lanes_but_leaves_the_ruler_for_scrubbing() {
    let mut v = fixture();
    v.edit.cuts.clear();
    v.selecting = true;
    for (w, h) in [(900, 650), (1100, 854), (1920, 1080)] {
        let initial = Layout::new(w, h, &v);
        for level in 0..=super::super::Viewport::MAX {
            v.viewport.zoom(level, 5_000_000, v.duration);
            let l = Layout::new(w, h, &v);
            assert_eq!(
                (l.transport, l.tools, l.strip.y),
                (initial.transport, initial.tools, initial.strip.y)
            );
            let x = map(l.x(5_000_000), l.w, w);
            let at = |y| hit(w, h, x, map(y, l.h, h), &v);
            assert!(matches!(at(l.strip.mid()), Some(Action::Range(_))));
            assert!(matches!(at(l.wave(4).mid()), Some(Action::Range(_))));
            assert!(matches!(at(l.ruler + 12), Some(Action::Seek(_))));
            assert!(!controls(&v).contains(&Action::Remove));
            if level > 0 {
                let pan = l.bounds(Action::Pan(0), &v);
                assert!(
                    pan.w >= 10 && pan.x >= l.strip.x && pan.x + pan.w <= l.strip.x + l.strip.w
                );
                assert!(matches!(at(pan.mid()), Some(Action::Pan(_))));
            }
        }
    }
}

#[test]
fn an_export_panel_blocks_timeline_input_and_hides_invalid_formats() {
    let mut v = fixture();
    assert_eq!(hit(900, 650, 60, 110, &v), Some(Action::Play));
    v.export = true;
    assert_eq!(hit(900, 650, 60, 110, &v), None);
    v.video = false;
    assert!(!controls(&v).contains(&Action::Format(Format::Mp4)));
    v.edit.format = Format::M4a;
    v.edit.gains.fill(0);
    assert_eq!(controls(&v), [Action::Cancel]);
    v.video = true;
    assert_eq!(controls(&v), [Action::Format(Format::Mp4), Action::Cancel]);
    v.edit.format = Format::Mp4;
    assert_eq!(
        controls(&v),
        [
            Action::Format(Format::Mp4),
            Action::Mode(Mode::Fast),
            Action::Mode(Mode::Precise),
            Action::Cancel,
            Action::Confirm
        ]
    );
    v.selected = 0;
    assert!(!controls(&v).contains(&Action::Confirm));
    v.busy = true;
    assert_eq!(controls(&v), [Action::Cancel]);
}
