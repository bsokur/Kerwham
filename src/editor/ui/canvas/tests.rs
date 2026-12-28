use super::super::Edit;
use super::*;

fn fixture() -> View {
    View {
        title: "Sunset Sprint".into(),
        meta: "1080p  ·  60 fps".into(),
        video: true,
        duration: 10_000_000,
        cursor: 5_900_000,
        selected: 8_750_000,
        playing: false,
        monitor_muted: false,
        frame: None,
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
        busy: false,
        undo: true,
        redo: true,
        message: String::new(),
        edit: Edit {
            start: 750_000,
            end: 9_500_000,
            cut: Some((4_000_000, 5_500_000)),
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
fn captured_drag_keeps_its_target_outside_the_tracks() {
    let v = fixture();
    let at = |x, a| drag(900, 650, x, a, &v);
    assert_eq!(at(-40, Action::Gain(4, 88)), Action::Gain(4, 0));
    assert_eq!(at(980, Action::Gain(2, 52)), Action::Gain(2, 200));
    assert_eq!(at(-40, Action::Start(0)), Action::Start(0));
    assert_eq!(at(980, Action::CutEnd(0)), Action::CutEnd(v.duration));
    assert_eq!(at(980, Action::Seek(0)), Action::Seek(v.duration));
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
        [Action::Format(Format::Mp4), Action::Cancel, Action::Confirm]
    );
    v.selected = 0;
    assert!(!controls(&v).contains(&Action::Confirm));
    v.busy = true;
    assert_eq!(controls(&v), [Action::Cancel]);
}
