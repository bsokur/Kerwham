//! One UI-owned timeline. A drag is one undo step regardless of how many
//! pointer updates it produces. Media, native handles and frames never enter
//! the undo queue. Live gain changes do not reset the playback clock.
use super::*;
use kerwham::edit::{Interval, Media};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const HISTORY: usize = 64;
const HINT: &str =
    "Space  Play / pause     ← →  Step     I / O  Set trim     Ctrl+Z / Y  Undo / redo";

impl Edit {
    fn new(media: &Media) -> Self {
        Self {
            start: 0,
            end: media.duration_us,
            cut: None,
            mode: Mode::Precise,
            format: if media.video.is_empty() {
                Format::M4a
            } else {
                Format::Mp4
            },
            gains: vec![100; media.audio.len()],
            muted: vec![false; media.audio.len()],
            solo: None,
            protect: true,
        }
    }

    pub(super) fn included(&self, i: usize) -> bool {
        self.solo.map_or(!self.muted[i], |solo| solo == i)
    }

    fn levels(&self) -> Vec<u16> {
        self.gains
            .iter()
            .enumerate()
            .map(|(i, &level)| if self.included(i) { level } else { 0 })
            .collect()
    }

    fn plan(&self, media: &Media) -> Result<Plan> {
        Ok(resolve(
            media,
            &Request {
                start_us: self.start,
                end_us: self.end,
                cut: self.cut,
                mode: self.mode,
                format: self.format,
                gains: self.levels(),
            },
        )?)
    }

    fn change(&mut self, action: Action, duration: i64, cursor: i64) {
        let (left, right) = self.cut.unwrap_or((self.end, self.start));
        match action {
            Action::Start(t) => self.start = t.clamp(0, left - 1),
            Action::End(t) => self.end = t.clamp(right + 1, duration),
            Action::In => self.start = cursor.min(left - 1),
            Action::Out => self.end = cursor.max(right + 1),
            Action::CutStart(t) if self.cut.is_some() => {
                self.cut = Some((t.clamp(self.start + 1, right - 1), right))
            }
            Action::CutEnd(t) if self.cut.is_some() => {
                self.cut = Some((left, t.clamp(left + 1, self.end - 1)))
            }
            Action::Cut if self.cut.is_none() && self.end - self.start >= 3 => {
                let d = ((self.end - self.start) / 8).max(1);
                // A new cut must keep both sides, even when the playhead
                // touches a handle or the remaining selection is tiny.
                let mid = (self.start + self.end) / 2;
                let center = if cursor <= self.start + d || cursor >= self.end - d {
                    mid
                } else {
                    cursor
                };
                let first = (center - d).clamp(self.start + 1, self.end - 2);
                self.cut = Some((first, (center + d).clamp(first + 1, self.end - 1)));
            }
            Action::Trim => self.cut = None,
            Action::Reset => {
                self.start = 0;
                self.end = duration;
                self.cut = None;
            }
            Action::Mode(m) => self.mode = m,
            Action::Format(f) => self.format = f,
            Action::Gain(i, v) if i < self.gains.len() => self.gains[i] = v.min(200),
            Action::Mute(i) if i < self.muted.len() => {
                if self.solo == Some(i) {
                    self.solo = None;
                    self.muted[i] = true;
                } else {
                    self.muted[i] = !self.muted[i];
                }
            }
            Action::Solo(i) if i < self.gains.len() => {
                self.solo = (self.solo != Some(i)).then_some(i);
            }
            Action::Protect => self.protect = !self.protect,
            _ => {}
        }
    }
}

fn step(media: &Media, t: i64, direction: i64) -> i64 {
    if media.video.is_empty() {
        return (t + direction * 10_000).clamp(0, media.duration_us);
    }
    if direction < 0 {
        let after = media.video.partition_point(|f| f.start_us < t);
        media.video[after.saturating_sub(1)].start_us
    } else {
        let next = media.video.partition_point(|f| f.start_us <= t);
        media
            .video
            .get(next)
            .map_or(media.duration_us, |f| f.start_us)
    }
}

fn range_at(intervals: &[Interval], t: i64) -> Option<Interval> {
    intervals.iter().find(|r| r.end_us > t).copied()
}

struct Drag {
    target: Action,
    original: Edit,
    last_seek: Option<Instant>,
    resume: bool,
}

struct Transport {
    end: i64,
    origin: i64,
    // Video-only clips have no endpoint clock. Anchor them on first paintable frame.
    started: Option<Instant>,
}

pub(super) struct Session {
    pub view: View,
    clip: Arc<Clip>,
    preview: video::Preview,
    audio: Option<audio::Player>,
    transport: Option<Transport>,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    drag: Option<Drag>,
}

impl Session {
    pub fn new(clip: Arc<Clip>) -> Result<Self> {
        let media = &clip.media;
        let title = clip
            .entry
            .path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let edit = Edit::new(media);
        let tracks = media
            .audio
            .iter()
            .map(|track| track.label.clone())
            .collect();
        let video = !media.video.is_empty();
        let meta = if video {
            let fps = media.video.len() as f64 * 1e6 / media.duration_us as f64;
            format!("{}p  ·  {fps:.0} fps", clip.height)
        } else {
            "Audio".to_owned()
        };
        let view = View {
            title: title.trim_start_matches("Kerwham - ").to_owned(),
            meta,
            video,
            duration: media.duration_us,
            cursor: 0,
            selected: 0,
            playing: false,
            monitor_muted: false,
            frame: None,
            overview: None,
            tracks,
            export: false,
            busy: false,
            undo: false,
            redo: false,
            message: HINT.into(),
            edit,
            focus: None,
        };
        let mut preview = video::Preview::new(Arc::clone(&clip))?;
        preview.seek(0, false);
        let audio = if !media.audio.is_empty() {
            Some(audio::Player::new(Arc::clone(&clip))?)
        } else {
            None
        };
        let mut session = Self {
            view,
            clip,
            preview,
            audio,
            transport: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            drag: None,
        };
        session.refresh();
        Ok(session)
    }

    pub fn plan(&self) -> Result<Plan> {
        self.view.edit.plan(&self.clip.media)
    }

    pub fn save(&self) -> Result<Task> {
        Ok(Task::Save(
            Arc::clone(&self.clip),
            self.plan()?,
            self.view.edit.protect,
        ))
    }

    fn mix(&mut self) {
        if let Some(player) = &mut self.audio {
            let mut gains = self.view.edit.levels();
            if self.view.monitor_muted {
                gains.fill(0);
            }
            player.set_gains(&gains, self.view.edit.protect);
        }
    }

    fn refresh(&mut self) {
        self.mix();
        self.view.undo = !self.undo.is_empty();
        self.view.redo = !self.redo.is_empty();
        self.view.selected = 0;
        self.view.message = match self.plan() {
            Err(e) => e.to_string(),
            Ok(p) => {
                self.view.selected = p.intervals.iter().map(|r| r.end_us - r.start_us).sum();
                let ranges = p
                    .intervals
                    .iter()
                    .map(|r| {
                        format!(
                            "{:.3}–{:.3} s",
                            r.start_us as f64 / 1e6,
                            r.end_us as f64 / 1e6
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("  +  ");
                let label = match (p.format, p.mode) {
                    (Format::Mp4, Mode::Fast) => "Copy H.264 from independent frames",
                    (Format::Mp4, Mode::Precise) => "Re-encode H.264 on CPU",
                    _ if p.copy_audio => "Copy unchanged AAC packets",
                    _ => "Mix stereo audio at 48 kHz",
                };
                if !self.view.edit.protect && !p.copy_audio && p.gains.iter().any(|&g| g > 0) {
                    format!("{ranges}   ·   {label}   ·   Peaks can clip")
                } else if self.view.export
                    || self.view.edit.start != 0
                    || self.view.edit.end != self.view.duration
                    || self.view.edit.cut.is_some()
                {
                    format!("{ranges}   ·   {label}")
                } else {
                    HINT.to_owned()
                }
            }
        };
    }

    fn begin(&mut self, range: Interval, t: i64) {
        let start = t.max(range.start_us);
        self.view.cursor = start;
        self.view.playing = true;
        self.preview.seek(start, true);
        if let Some(player) = &mut self.audio {
            if self.view.video {
                player.prepare(start);
            } else {
                player.play(start, range.end_us);
            }
        }
        self.transport = Some(Transport {
            end: range.end_us,
            origin: start,
            started: None,
        });
    }

    fn play(&mut self) -> Result<()> {
        let plan = self.plan()?;
        let t = self.view.cursor;
        let first = plan.intervals.first().ok_or(Error::Worker)?;
        if let Some(range) = range_at(&plan.intervals, t) {
            self.begin(range, t);
        } else {
            self.begin(*first, first.start_us);
        }
        Ok(())
    }

    pub fn pause(&mut self) {
        if self.transport.take().is_some() {
            self.view.playing = false;
            if let Some(player) = &mut self.audio {
                player.pause();
            }
            self.preview.seek(self.view.cursor, false);
        }
    }

    fn advance(&mut self) -> Result<bool> {
        let Some(transport) = self.transport.as_mut() else {
            return Ok(false);
        };
        if self.view.video && transport.started.is_none() {
            return Ok(false);
        }
        let now = if let Some(player) = &mut self.audio {
            let Some(t) = player.position()? else {
                return Ok(false);
            };
            t
        } else if let Some(anchor) = transport.started {
            transport.origin + anchor.elapsed().as_micros() as i64
        } else {
            return Ok(false);
        };
        let end = transport.end;
        if now >= end {
            self.view.cursor = end;
            if let Some(next) = range_at(&self.plan()?.intervals, end) {
                self.begin(next, next.start_us);
            } else {
                self.pause();
                // The end is exclusive. Leave the last included picture visible.
                self.preview.seek(end - 1, false);
            }
        } else {
            self.view.cursor = now;
        }
        Ok(true)
    }

    pub fn tick(&mut self) -> Result<bool> {
        let mut dirty = match self.advance() {
            Ok(value) => value,
            Err(e) => {
                self.pause();
                return Err(e);
            }
        };
        match self.preview.poll(self.view.cursor) {
            Ok(Some(frame)) => {
                self.view.frame = Some(frame);
                if let Some(t) = &mut self.transport
                    && t.started.is_none()
                {
                    // A seek can need an entire GOP of preroll. Anchor playback
                    // only when its first retained picture is ready.
                    t.started = Some(Instant::now());
                    if let Some(player) = &mut self.audio {
                        player.play(t.origin, t.end);
                    }
                }
                dirty = true;
            }
            Ok(None) => {}
            Err(e) => {
                self.pause();
                return Err(e);
            }
        }
        if let Some(overview) = self.preview.overview()? {
            self.view.overview = Some(overview);
            dirty = true;
        }
        Ok(dirty)
    }

    fn seek(&mut self, t: i64) {
        self.pause();
        self.view.cursor = t.clamp(0, self.view.duration);
        if let Some(drag) = &mut self.drag {
            if drag
                .last_seek
                .is_some_and(|a| a.elapsed() < Duration::from_millis(240))
            {
                return;
            }
            drag.last_seek = Some(Instant::now());
        }
        self.preview.seek(self.view.cursor, false);
    }

    fn record(&mut self, before: Edit) {
        if before == self.view.edit {
            return;
        }
        if self.undo.len() == HISTORY {
            self.undo.pop_front();
        }
        self.undo.push_back(before);
        self.redo.clear();
        self.view.undo = true;
        self.view.redo = false;
    }

    fn finish_drag(&mut self, resume: bool) -> Option<Action> {
        let drag = self.drag.take()?;
        self.record(drag.original);
        if !matches!(drag.target, Action::Gain(..)) {
            self.preview.seek(self.view.cursor, false);
            if resume && drag.resume {
                return Some(Action::Play);
            }
        }
        None
    }

    fn nudge(&self, delta: i64) -> Action {
        let by_frame = |t| step(&self.clip.media, t, delta);
        let edit = &self.view.edit;
        match self.view.focus {
            Some(Action::Gain(i, _)) if i < edit.gains.len() => {
                Action::Gain(i, (i64::from(edit.gains[i]) + delta).clamp(0, 200) as u16)
            }
            Some(Action::Start(_)) => Action::Start(by_frame(edit.start)),
            Some(Action::End(_)) => Action::End(by_frame(edit.end)),
            Some(Action::CutStart(_)) if edit.cut.is_some() => {
                Action::CutStart(by_frame(edit.cut.unwrap_or_default().0))
            }
            Some(Action::CutEnd(_)) if edit.cut.is_some() => {
                Action::CutEnd(by_frame(edit.cut.unwrap_or_default().1))
            }
            _ if delta < 0 => Action::Prev,
            _ => Action::Next,
        }
    }

    pub fn input(&mut self, event: Event, w: i32, h: i32) -> Option<Action> {
        match event {
            Event::Tab(reverse) => {
                self.view.focus = canvas::tab(&self.view, reverse);
                None
            }
            Event::Nudge(delta) if self.drag.is_none() => Some(self.nudge(delta)),
            Event::Activate(a) if self.drag.is_none() => Some(a),
            Event::Down(a) => {
                self.view.focus = None;
                let a = a?;
                if a.draggable() && !self.view.busy && !self.view.export {
                    self.drag = Some(Drag {
                        target: a,
                        original: self.view.edit.clone(),
                        last_seek: None,
                        resume: self.view.playing && matches!(a, Action::Seek(_)),
                    });
                    if a.handle() {
                        self.pause();
                        return None;
                    }
                }
                Some(a)
            }
            Event::Move(x) | Event::Up(x) => {
                let target = self.drag.as_ref()?.target;
                let a = canvas::drag(w, h, x, target, &self.view);
                if target.handle()
                    && a == target
                    && self
                        .drag
                        .as_ref()
                        .is_some_and(|d| d.original == self.view.edit)
                {
                    if matches!(event, Event::Up(_)) {
                        self.drag = None;
                    }
                    return None;
                }
                if matches!(event, Event::Up(_)) {
                    // Final pointer position is authoritative even when the OS
                    // coalesced the last WM_MOUSEMOVE with the button release.
                    self.adjust(a);
                    self.finish_drag(true)
                } else {
                    Some(a)
                }
            }
            Event::Lost => self.finish_drag(false),
            _ => None,
        }
    }

    fn adjust(&mut self, a: Action) {
        if let Action::Seek(t) = a {
            self.seek(t);
            return;
        }
        let prev = self.drag.is_none().then(|| self.view.edit.clone());
        self.view
            .edit
            .change(a, self.view.duration, self.view.cursor);
        if let Some(prev) = prev {
            self.record(prev);
        }
        if !matches!(
            a,
            Action::Gain(..) | Action::Mute(_) | Action::Solo(_) | Action::Protect
        ) {
            self.pause();
        }
        match a {
            Action::Start(_) | Action::Reset => self.seek(self.view.edit.start),
            Action::End(_) => self.seek(self.view.edit.end),
            Action::CutStart(_) | Action::CutEnd(_) => {
                if let Some((l, r)) = self.view.edit.cut {
                    self.seek(if matches!(a, Action::CutStart(_)) {
                        l
                    } else {
                        r
                    });
                }
            }
            _ => {}
        }
        if self.view.focus.is_some() && a.draggable() {
            self.view.focus = Some(a);
        }
        self.refresh();
    }

    pub fn apply(&mut self, a: Action) -> Result<()> {
        if self.view.export && !matches!(a, Action::Format(_) | Action::Cancel) {
            return Ok(());
        }
        match a {
            Action::Play if self.view.playing => self.pause(),
            Action::Play => self.play()?,
            Action::Cancel | Action::Export => {
                self.pause();
                self.view.focus = None;
                self.view.export = a == Action::Export;
                self.refresh();
            }
            Action::Monitor => {
                self.view.monitor_muted = !self.view.monitor_muted;
                self.mix();
            }
            Action::First => self.seek(
                self.plan()
                    .ok()
                    .and_then(|p| p.intervals.first().copied())
                    .map_or(0, |r| r.start_us),
            ),
            Action::Last => self.seek(
                self.plan()
                    .ok()
                    .and_then(|p| p.intervals.last().copied())
                    .map_or(self.view.duration, |r| r.end_us),
            ),
            Action::Prev | Action::Next => self.seek(step(
                &self.clip.media,
                self.view.cursor,
                if a == Action::Prev { -1 } else { 1 },
            )),
            Action::Undo | Action::Redo => {
                let change = if a == Action::Undo {
                    self.undo.pop_back()
                } else {
                    self.redo.pop()
                };
                if let Some(edit) = change {
                    self.pause();
                    self.view.focus = None;
                    let old = std::mem::replace(&mut self.view.edit, edit);
                    if a == Action::Undo {
                        self.redo.push(old);
                    } else {
                        self.undo.push_back(old);
                    }
                    self.refresh();
                }
            }
            _ => self.adjust(a),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kerwham::edit::{Frame, Track};
    fn media() -> Media {
        Media {
            duration_us: 1_000_000,
            video: (0..10)
                .map(|n| Frame {
                    start_us: n * 100_000,
                    end_us: (n + 1) * 100_000,
                    independent: n % 3 == 0,
                })
                .collect(),
            audio: (1..=3)
                .map(|audio_index| Track {
                    audio_index,
                    label: String::new(),
                    start_us: 0,
                    aac_samples: vec![],
                })
                .collect(),
        }
    }
    #[test]
    fn solo_is_reversible_and_monitoring_never_adds_the_playback_mix() -> Result<()> {
        let m = media();
        let mut e = Edit::new(&m);
        for a in [
            Action::Gain(0, 201),
            Action::Gain(1, 65),
            Action::Mute(1),
            Action::Solo(1),
        ] {
            e.change(a, m.duration_us, 0);
        }
        assert_eq!(e.plan(&m)?.gains, [0, 65, 0]);
        e.change(Action::Solo(1), m.duration_us, 0);
        assert_eq!(e.plan(&m)?.gains, [200, 0, 100]);
        e.change(Action::Mute(1), m.duration_us, 0);
        assert_eq!(e.plan(&m)?.gains, [200, 65, 100]);
        Ok(())
    }
    #[test]
    fn frame_steps_and_cut_navigation_use_half_open_intervals() -> Result<()> {
        let m = media();
        let mut e = Edit::new(&m);
        assert_eq!(step(&m, 0, -1), 0);
        assert_eq!(step(&m, 199_999, 1), 200_000);
        assert_eq!(step(&m, 200_000, -1), 100_000);
        for a in [
            Action::Cut,
            Action::CutStart(400_000),
            Action::CutEnd(501_000),
            Action::Mode(Mode::Fast),
        ] {
            e.change(a, m.duration_us, 0);
        }
        let p = e.plan(&m)?;
        assert_eq!(range_at(&p.intervals, 399_999), Some(p.intervals[0]));
        assert_eq!(
            range_at(&p.intervals, 400_000).map(|r| r.start_us),
            Some(600_000)
        );
        assert!(range_at(&p.intervals, m.duration_us).is_none());
        for a in [
            Action::Start(800_000),
            Action::End(0),
            Action::CutEnd(0),
            Action::CutStart(999_999),
        ] {
            e.change(a, m.duration_us, 0);
            let (a, b) = e.cut.ok_or(Error::Worker)?;
            assert!(e.start < a && a < b && b < e.end);
        }
        assert!(matches!(
            e.plan(&m),
            Err(Error::Edit(kerwham::edit::EditError::Empty))
        ));
        Ok(())
    }
}
