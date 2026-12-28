//! One UI-owned timeline. A drag is one undo step regardless of how many
//! pointer updates it produces. Media, native handles and frames never enter
//! the undo queue. Live gain changes do not reset the playback clock.
use super::*;
use kerwham::edit::{Interval, Media};
use std::{collections::VecDeque, time::Instant};

const HISTORY: usize = 64;
const HINT: &str = "Space  Play / pause     ← →  Step     I / O  Set trim     Wheel  Zoom     Ctrl+Z / Y  Undo / redo";

impl Edit {
    fn new(media: &Media) -> Self {
        Self {
            start: 0,
            end: media.duration_us,
            cuts: Vec::new(),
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
                cuts: self.cuts.clone(),
                mode: self.mode,
                format: self.format,
                gains: self.levels(),
            },
        )?)
    }

    /// Insert into a candidate edit only. The session checks every surviving
    /// interval before replacing the current edit or recording undo history.
    fn insert_cut(&mut self, (start, end): (i64, i64)) -> Result<()> {
        if !(self.start < start && start < end && end < self.end) {
            return Err(kerwham::edit::EditError::Range.into());
        }
        // Adjacent and intersecting removals are one continuous gap. A new
        // selection can also bridge several gaps or extend just one edge.
        let first = self.cuts.partition_point(|&(_, b)| b < start);
        let after = self.cuts.partition_point(|&(a, _)| a <= end);
        if first == after && self.cuts.len() >= kerwham::edit::MAX_CUTS {
            return Err(kerwham::edit::EditError::TooManyCuts.into());
        }
        let merged = if first == after {
            (start, end)
        } else {
            let span = (
                start.min(self.cuts[first].0),
                end.max(self.cuts[after - 1].1),
            );
            if first + 1 == after && span == self.cuts[first] {
                return Err(Error::Invalid(
                    "This section is already removed. Select a range that includes kept material.",
                ));
            }
            span
        };
        self.cuts.splice(first..after, [merged]);
        Ok(())
    }

    pub(super) fn restore_index(&self, cursor: i64) -> Option<usize> {
        if self.cuts.len() == 1 {
            return Some(0);
        }
        self.cuts
            .iter()
            .position(|&(a, b)| (a..b).contains(&cursor))
    }

    fn adjacent_cut(&self, cursor: i64, forward: bool) -> Option<i64> {
        let &(a, b) = if forward {
            self.cuts
                .iter()
                .find(|&&(a, _)| a > cursor)
                .or_else(|| self.cuts.first())
        } else {
            self.cuts
                .iter()
                .rev()
                .find(|&&(_, b)| b <= cursor)
                .or_else(|| self.cuts.last())
        }?;
        Some(a + (b - a) / 2)
    }

    fn change(&mut self, action: Action, duration: i64, cursor: i64) {
        let left = self.cuts.first().map_or(self.end, |&(a, _)| a);
        let right = self.cuts.last().map_or(self.start, |&(_, b)| b);
        match action {
            Action::Start(t) => self.start = t.clamp(0, left - 1),
            Action::End(t) => self.end = t.clamp(right + 1, duration),
            Action::In => self.start = cursor.min(left - 1),
            Action::Out => self.end = cursor.max(right + 1),
            Action::Restore => {
                if let Some(index) = self.restore_index(cursor) {
                    self.cuts.remove(index);
                }
            }
            Action::Reset => {
                self.start = 0;
                self.end = duration;
                self.cuts.clear();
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
    resume: bool,
    cursor: i64,
    viewport: Viewport,
    selection: Option<(i64, i64)>,
    settle: Option<Instant>,
}

impl Drag {
    fn position(&self, pointer: Action) -> Action {
        use Action::*;
        match (self.target, pointer) {
            (Start(at), Start(t)) => Start(self.original.start + t - at),
            (End(at), End(t)) => End(self.original.end + t - at),
            (CutStart(at), CutStart(t)) => CutStart(self.selection.unwrap_or_default().0 + t - at),
            (CutEnd(at), CutEnd(t)) => CutEnd(self.selection.unwrap_or_default().1 + t - at),
            (Pan(at), Pan(t)) => Pan(self.viewport.start + t - at),
            _ => pointer,
        }
    }
}

// Map the exclusive out point to the last *kept* frame, even for variable
// frame durations. Trim previews follow the same inward rounding as export.
fn edge(media: &Media, edit: &Edit, action: Action) -> i64 {
    match action {
        Action::Start(_) => {
            let index = media.video.partition_point(|f| f.start_us < edit.start);
            media.video.get(index).map_or(edit.start, |f| f.start_us)
        }
        _ => {
            let after = media.video.partition_point(|f| f.end_us <= edit.end);
            media
                .video
                .get(after.saturating_sub(1))
                .map_or(edit.end, |f| f.start_us)
        }
    }
}

impl View {
    fn selection_mode(&mut self, enabled: bool) {
        self.selection = None;
        self.selecting = enabled && self.edit.end - self.edit.start >= 3;
        self.focus = None;
        self.hover = None;
    }

    fn draft(&mut self, action: Action, anchor: Option<i64>) -> Option<i64> {
        if !self.selecting {
            return None;
        }
        let low = self.edit.start + 1;
        let high = self.edit.end - 1;
        let (a, b) = self.selection.unwrap_or((self.cursor, self.cursor));
        let (start, end, t) = match action {
            Action::Range(t) => {
                let t = t.clamp(low, high);
                let from = anchor?.clamp(low, high);
                (from.min(t), from.max(t), t)
            }
            Action::CutStart(t) if a < b => {
                let t = t.clamp(low, b - 1);
                (t, b, t)
            }
            Action::CutEnd(t) if a < b => {
                let t = t.clamp(a + 1, high);
                (a, t, t)
            }
            Action::In => {
                let t = self.cursor.clamp(low, high);
                (t, t.max(b.clamp(low, high)), t)
            }
            Action::Out => {
                let t = self.cursor.clamp(low, high);
                (a.clamp(low, high).min(t), t, t)
            }
            _ => return None,
        };
        self.selection = Some((start, end));
        Some(t)
    }
}

struct Transport {
    // One immutable itinerary for the entire play gesture. Neither media
    // worker needs the window thread to signal when the next part starts.
    parts: Arc<[Interval]>,
    // Video-only clips have no endpoint clock. Anchor them on first paintable frame.
    started: Option<Instant>,
    waiting_for_picture: bool,
}

impl Transport {
    fn new(mut parts: Vec<Interval>, media: &Media, cursor: i64) -> Result<Self> {
        // A cursor inside a cut starts at the next kept frame. At EOF, replay
        // the whole edit. A mid-frame resume keeps the picture under the cursor.
        let skipped = parts.partition_point(|part| part.end_us <= cursor);
        if skipped < parts.len() {
            parts.drain(..skipped);
            let first = &mut parts[0];
            if cursor > first.start_us {
                first.start_us = cursor;
                first.first = media.video.partition_point(|frame| frame.end_us <= cursor);
                // Match edit::resolve's absolute 48 kHz clock. Even a seek
                // within half a sample of the end stays inside this part.
                let sample = (cursor * 48 + 500) / 1000;
                first.start_sample = sample.min(first.end_sample - 1).max(first.start_sample);
            }
        }
        if parts.is_empty() {
            return Err(Error::Worker);
        }
        Ok(Self {
            parts: parts.into(),
            started: None,
            waiting_for_picture: false,
        })
    }

    fn end(&self) -> i64 {
        self.parts[self.parts.len() - 1].end_us
    }

    // Convert a single elapsed time to source time. Carry overshoot through
    // every join, including multiple short parts crossed in one timer tick.
    fn source_time(&self, mut elapsed: i64) -> i64 {
        for part in self.parts.iter() {
            let duration = part.end_us - part.start_us;
            if elapsed < duration {
                return part.start_us + elapsed;
            }
            elapsed -= duration;
        }
        self.end()
    }
}

pub(super) struct Session {
    pub view: View,
    clip: Arc<Clip>,
    preview: video::Preview,
    audio: Option<audio::Player>,
    transport: Option<Transport>,
    #[cfg(test)]
    pub(super) late_joins: usize,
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
        let mut preview = video::Preview::new(Arc::clone(&clip))?;
        let view = View {
            title: title.trim_start_matches("Kerwham - ").to_owned(),
            meta,
            video,
            duration: media.duration_us,
            cursor: 0,
            viewport: Viewport::default(),
            selection: None,
            selecting: false,
            preview: None,
            hover: None,
            selected: 0,
            playing: false,
            monitor_muted: false,
            frame: None,
            scrub: None,
            cache: video.then(|| preview.cache()),
            overview: None,
            tracks,
            export: false,
            part: 0,
            export_ranges: Vec::new(),
            busy: false,
            undo: false,
            redo: false,
            message: HINT.into(),
            edit,
            focus: None,
        };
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
            #[cfg(test)]
            late_joins: 0,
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

    pub fn close_export(&mut self) {
        self.view.export = false;
        self.view.edit.mode = Mode::Precise;
        self.view.edit.format = if self.view.video {
            Format::Mp4
        } else {
            Format::M4a
        };
        self.view.focus = None;
        self.refresh();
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
        self.view.export_ranges.clear();
        self.view.message = match self.plan() {
            Err(e) => e.to_string(),
            Ok(p) => {
                self.view.selected = p.intervals.iter().map(|r| r.end_us - r.start_us).sum();
                let ranges = if p.intervals.len() > 2 {
                    format!(
                        "{} parts  ·  {} cuts",
                        p.intervals.len(),
                        self.view.edit.cuts.len()
                    )
                } else {
                    p.intervals
                        .iter()
                        .map(|r| {
                            format!(
                                "{:.3}–{:.3} s",
                                r.start_us as f64 / 1e6,
                                r.end_us as f64 / 1e6
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("  +  ")
                };
                if self.view.export {
                    self.view.part = self.view.part.min(p.intervals.len() - 1);
                    self.view.export_ranges = p.intervals;
                }
                let label = match (p.format, p.mode) {
                    (Format::Mp4, Mode::Fast) => "Copy H.264 from independent frames",
                    (Format::Mp4, Mode::Precise) => "Re-encode H.264 on CPU",
                    _ if p.copy_audio => "Copy unchanged AAC packets",
                    _ => "Mix stereo audio at 48 kHz",
                };
                if !self.view.edit.protect && !p.copy_audio && p.gains.iter().any(|&g| g > 0) {
                    format!("{ranges}   ·   {label}   ·   Peaks can clip")
                } else if self.view.export {
                    format!("{ranges}   ·   {label}")
                } else if self.view.selecting {
                    "Select a range across the tracks     Delete  Remove section     Esc  Cancel selection".to_owned()
                } else if self.view.edit.cuts.len() > 1 {
                    format!(
                        "{ranges}     ·     Click a striped cut or use the arrows beside Restore     ·     Ctrl+Z / Y  Undo / redo"
                    )
                } else if self.view.edit.start != 0
                    || self.view.edit.end != self.view.duration
                    || !self.view.edit.cuts.is_empty()
                {
                    format!("Keeping {ranges}     ·     Wheel  Zoom     Ctrl+Z / Y  Undo / redo")
                } else {
                    HINT.to_owned()
                }
            }
        };
    }

    fn play(&mut self) -> Result<()> {
        let transport = Transport::new(self.plan()?.intervals, &self.clip.media, self.view.cursor)?;
        let start = transport.parts[0].start_us;
        self.view.cursor = start;
        self.view.viewport.reveal(start, self.view.duration);
        self.view.playing = true;
        if self.view.video {
            self.preview.play(Arc::clone(&transport.parts));
        }
        if let Some(player) = &mut self.audio {
            if self.view.video {
                player.prepare(start);
            } else {
                player.play(Arc::clone(&transport.parts));
            }
        }
        self.transport = Some(transport);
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
            transport.source_time(anchor.elapsed().as_micros() as i64)
        } else {
            return Ok(false);
        };
        let end = transport.end();
        if now >= end {
            self.view.cursor = end;
            self.pause();
            // The end is exclusive. Leave the last included picture visible.
            self.preview.seek(end - 1, false);
        } else {
            if self.view.video
                && range_at(&transport.parts, self.view.cursor).is_some_and(|r| now >= r.end_us)
            {
                transport.waiting_for_picture = true;
            }
            self.view.cursor = now;
        }
        self.view
            .viewport
            .reveal(self.view.cursor, self.view.duration);
        Ok(true)
    }

    pub fn tick(&mut self) -> Result<bool> {
        #[cfg(test)]
        let previous = self.view.cursor;
        let mut dirty = match self.advance() {
            Ok(value) => value,
            Err(e) => {
                self.pause();
                return Err(e);
            }
        };
        let target = self.view.preview.map_or(self.view.cursor, |(_, t)| t);
        // On sparse clips the immediate sample can precede the requested
        // picture. Refine a stationary edge once, never once per mouse move.
        if let Some(drag) = &mut self.drag
            && drag
                .settle
                .is_some_and(|since| since.elapsed().as_millis() >= 120)
        {
            drag.settle = None;
            self.preview.seek(target, false);
        }
        match self.preview.poll(target) {
            Ok(Some(frame)) => {
                self.view.scrub = None;
                self.view.frame = Some(frame);
                if let Some(t) = &mut self.transport {
                    t.waiting_for_picture = false;
                    if t.started.is_none() {
                        // Only the first picture gates sound. All subsequent
                        // parts share the same output stream and clock.
                        t.started = Some(Instant::now());
                        if let Some(player) = &mut self.audio {
                            player.play(Arc::clone(&t.parts));
                        }
                    }
                }
                dirty = true;
            }
            Ok(None) => {
                if let Some(t) = &self.transport
                    && t.waiting_for_picture
                {
                    #[cfg(test)]
                    if range_at(&t.parts, previous).is_some_and(|r| target >= r.end_us) {
                        self.late_joins += 1;
                    }
                    // A slow seek must never stall the audio clock. Only use
                    // a cached picture at the exact current source frame. An
                    // approximate thumbnail could show a discarded section.
                    let table = &self.clip.media.video;
                    let frame = table.partition_point(|f| f.end_us <= target);
                    self.view.scrub = self
                        .view
                        .cache
                        .as_ref()
                        .filter(|cache| {
                            table
                                .get(frame)
                                .is_some_and(|f| cache.has_frame(f.start_us))
                        })
                        .cloned();
                }
            }
            Err(e) => {
                self.pause();
                return Err(e);
            }
        }
        if self.preview.warmed()? {
            dirty = true;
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
        // Paint directly from the cache during the gesture. A single exact
        // decode on release replaces the provisional image. Keyboard steps
        // and clicks also get the provisional image until their decode lands.
        if self.view.video && self.view.scrub.is_none() {
            self.view.scrub = Some(self.preview.scrub());
        }
        if self.drag.is_none() {
            self.view
                .viewport
                .reveal(self.view.cursor, self.view.duration);
            self.preview.seek(self.view.cursor, false);
        }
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

    fn finish_drag(&mut self, commit: bool) -> Option<Action> {
        let drag = self.drag.take()?;
        if self.view.preview.take().is_some() && self.view.video {
            self.view.scrub = Some(self.preview.scrub());
        }
        if commit {
            self.record(drag.original);
        } else {
            self.view.edit = drag.original;
            self.view.selection = drag.selection;
            self.view.viewport = drag.viewport;
            if matches!(drag.target, Action::Seek(_)) {
                self.view.cursor = drag.cursor;
            }
            self.refresh();
        }
        if matches!(
            drag.target,
            Action::Gain(..) | Action::Zoom(_) | Action::Pan(_)
        ) {
            return None;
        }
        // Restore the stationary playhead after an edge preview. The pending
        // request is replaced by playback if a running scrub resumes.
        self.preview.seek(self.view.cursor, false);
        if commit && drag.resume {
            Some(Action::Play)
        } else {
            None
        }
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
            Some(Action::CutStart(_)) if let Some((t, _)) = self.view.selection => {
                Action::CutStart(by_frame(t))
            }
            Some(Action::CutEnd(_)) if let Some((_, t)) = self.view.selection => {
                Action::CutEnd(by_frame(t))
            }
            Some(Action::Zoom(_)) => {
                Action::Zoom(self.view.viewport.level.saturating_add_signed(delta as i8))
            }
            Some(Action::Pan(_)) => Action::Pan(
                self.view.viewport.start
                    + delta * (self.view.viewport.span(self.view.duration) / 5).max(1),
            ),
            _ if delta < 0 => Action::Prev,
            _ => Action::Next,
        }
    }

    pub fn input(&mut self, event: Event, w: i32, h: i32) -> Option<Action> {
        match event {
            Event::Tab(reverse) if self.drag.is_none() => {
                self.view.focus = canvas::tab(&self.view, reverse);
                None
            }
            Event::Hover(hover) => {
                self.view.hover = hover;
                None
            }
            Event::Wheel { anchor, direction }
                if self.drag.is_none() && !self.view.export && !self.view.busy =>
            {
                let level = self.view.viewport.level.saturating_add_signed(direction);
                self.view.viewport.zoom(level, anchor, self.view.duration);
                self.view.hover = None;
                None
            }
            Event::Nudge(delta) if self.drag.is_none() => Some(self.nudge(delta)),
            Event::Activate(a) if self.drag.is_none() => Some(a),
            Event::Activate(Action::Cancel) | Event::Lost => self.finish_drag(false),
            Event::Down(a) if self.drag.is_none() => {
                self.view.focus = None;
                self.view.hover = None;
                let a = a?;
                if a.draggable() && !self.view.busy && !self.view.export {
                    self.drag = Some(Drag {
                        target: a,
                        original: self.view.edit.clone(),
                        resume: self.view.playing && matches!(a, Action::Seek(_)),
                        viewport: self.view.viewport,
                        selection: self.view.selection,
                        cursor: self.view.cursor,
                        settle: None,
                    });
                    if matches!(a, Action::Pan(_)) {
                        return None;
                    }
                    if a.handle() || matches!(a, Action::Seek(_) | Action::Range(_)) {
                        self.pause();
                        if self.view.video {
                            self.view.scrub = Some(self.preview.scrub());
                        }
                    }
                    if a.handle() {
                        return self.drag.as_ref().map(|drag| drag.position(a));
                    }
                }
                Some(a)
            }
            Event::Move(x) | Event::Up(x) => {
                let drag = self.drag.as_ref()?;
                let a = drag.position(canvas::drag(w, h, x, drag.target, &self.view));
                if matches!(event, Event::Up(_)) {
                    // The OS may coalesce the last move with the button release.
                    self.adjust(a);
                    self.finish_drag(true)
                } else {
                    Some(a)
                }
            }
            _ => None,
        }
    }

    fn preview_edge(&mut self, action: Action, t: i64) {
        if let Some(drag) = &mut self.drag {
            if self.view.video && self.view.preview.is_none_or(|(_, old)| old != t) {
                if drag.settle.is_none() && self.view.preview.is_some() {
                    // Retire a refinement even if its result is already queued.
                    self.view.scrub = Some(self.preview.scrub());
                }
                drag.settle = Some(Instant::now());
            }
            self.view.preview = Some((action, t));
        } else {
            self.view.viewport.reveal(t, self.view.duration);
        }
    }

    fn adjust(&mut self, a: Action) {
        use Action::*;
        let v = &mut self.view;
        match a {
            Seek(t) => return self.seek(t),
            Pan(t) => {
                v.viewport.pan(t, v.duration);
                if v.focus.is_some() {
                    v.focus = Some(Pan(v.viewport.start))
                }
                return;
            }
            Zoom(level) => {
                let span = v.viewport.span(v.duration);
                let anchor = if (v.viewport.start..=v.viewport.start + span).contains(&v.cursor) {
                    v.cursor
                } else {
                    v.viewport.start + span / 2
                };
                v.viewport.zoom(level, anchor, v.duration);
                v.hover = None;
                if matches!(v.focus, Some(Zoom(_))) {
                    v.focus = Some(Zoom(v.viewport.level))
                }
                return;
            }
            Range(_) | CutStart(_) | CutEnd(_) | In | Out if v.selecting => {
                let anchor = self.drag.as_ref().and_then(|d| {
                    if let Range(t) = d.target {
                        Some(t)
                    } else {
                        None
                    }
                });
                if let Some(t) = v.draft(a, anchor) {
                    if v.focus.is_some() && a.handle() {
                        v.focus = Some(a);
                    }
                    self.preview_edge(a, t)
                }
                return;
            }
            _ => {}
        }
        let prev = self.drag.is_none().then(|| self.view.edit.clone());
        self.view
            .edit
            .change(a, self.view.duration, self.view.cursor);
        if let Some(prev) = prev {
            self.record(prev);
        }
        if !matches!(a, Gain(..) | Mute(_) | Solo(_) | Protect) {
            self.pause();
        }
        if matches!(a, Start(_) | End(_)) {
            let t = edge(&self.clip.media, &self.view.edit, a);
            self.preview_edge(a, t)
        }
        if self.view.focus.is_some() && a.draggable() {
            self.view.focus = Some(a)
        }
        self.refresh();
    }

    fn remove_section(&mut self) -> Result<()> {
        if let Some(pair) = self.view.selection.filter(|(a, b)| a < b) {
            let mut after = self.view.edit.clone();
            after.insert_cut(pair)?;
            // Confirm only when all surviving parts can be played. A failed
            // selection remains adjustable and leaves undo and export intact.
            after.plan(&self.clip.media)?;
            self.pause();
            let before = std::mem::replace(&mut self.view.edit, after);
            self.record(before);
            self.view.selection_mode(false);
            self.refresh();
        }
        Ok(())
    }

    pub fn apply(&mut self, a: Action) -> Result<()> {
        if self.view.export
            && !matches!(
                a,
                Action::Format(_)
                    | Action::Mode(_)
                    | Action::Cancel
                    | Action::PrevPart
                    | Action::NextPart
            )
        {
            return Ok(());
        }
        match a {
            Action::Play if self.view.playing => self.pause(),
            Action::Play => self.play()?,
            Action::Format(_) | Action::Mode(_) => {
                if self.view.export {
                    self.view
                        .edit
                        .change(a, self.view.duration, self.view.cursor);
                    self.refresh();
                }
            }
            Action::Cancel if self.view.export => self.close_export(),
            Action::Cancel | Action::Trim | Action::SelectRange => {
                self.pause();
                self.view
                    .selection_mode(a == Action::SelectRange && !self.view.selecting);
                self.refresh();
            }
            Action::Export => {
                self.pause();
                self.view.selection_mode(false);
                self.view.export = true;
                self.view.part = 0;
                self.refresh();
            }
            Action::PrevPart | Action::NextPart => {
                let n = self.view.export_ranges.len();
                if n > 1 {
                    let delta = if a == Action::PrevPart { n - 1 } else { 1 };
                    self.view.part = (self.view.part + delta) % n;
                }
            }
            Action::PrevCut | Action::NextCut => {
                if let Some(t) = self
                    .view
                    .edit
                    .adjacent_cut(self.view.cursor, a == Action::NextCut)
                {
                    self.seek(t);
                }
            }
            Action::Remove => self.remove_section()?,
            Action::ZoomIn => self.adjust(Action::Zoom(self.view.viewport.level + 1)),
            Action::ZoomOut => {
                self.adjust(Action::Zoom(self.view.viewport.level.saturating_sub(1)))
            }
            Action::Fit => self.adjust(Action::Zoom(0)),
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
                    .map_or(self.view.duration, |r| {
                        self.clip
                            .media
                            .video
                            .get(r.last.saturating_sub(1))
                            .map_or(r.end_us, |frame| frame.start_us)
                    }),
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
                    self.view.selection_mode(false);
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
    fn adding_ranges_preserves_the_union_in_any_order() -> Result<()> {
        let m = media();
        for order in [[0, 1, 2, 3], [2, 3, 1, 0], [3, 2, 1, 0], [1, 3, 0, 2]] {
            let mut e = Edit::new(&m);
            let pairs = [
                (100_000, 200_000),
                (400_000, 500_000),
                (300_000, 400_000),
                (170_000, 320_000),
            ];
            for index in order {
                e.insert_cut(pairs[index])?;
            }
            assert_eq!(e.cuts, [(100_000, 500_000)]);
            let original = e.clone();
            assert!(e.insert_cut((200_000, 300_000)).is_err());
            assert!(e.insert_cut((0, 110_000)).is_err());
            assert!(e.insert_cut((370_000, 200_000)).is_err());
            assert_eq!(e, original);
        }
        Ok(())
    }

    #[test]
    fn navigation_and_restoration_follow_source_time() -> Result<()> {
        let m = media();
        let mut e = Edit::new(&m);
        for pair in [(600_000, 700_000), (200_000, 300_000), (400_000, 500_000)] {
            e.insert_cut(pair)?;
        }
        assert_eq!(e.adjacent_cut(650_000, true), Some(250_000));
        assert_eq!(e.adjacent_cut(200_000, false), Some(650_000));
        assert_eq!(e.restore_index(300_000), None);
        assert_eq!(e.restore_index(400_000), Some(1));
        e.change(Action::Restore, m.duration_us, 500_000);
        assert_eq!(e.cuts.len(), 3);
        e.change(Action::Restore, m.duration_us, 450_000);
        assert_eq!(e.cuts, [(200_000, 300_000), (600_000, 700_000)]);
        let plan = e.plan(&m)?;
        assert_eq!(range_at(&plan.intervals, 625_000), Some(plan.intervals[2]));
        e.change(Action::Start(800_000), m.duration_us, 0);
        e.change(Action::End(1), m.duration_us, 0);
        assert_eq!((e.start, e.end), (199_999, 700_001));
        Ok(())
    }

    #[test]
    fn only_disjoint_additions_count_toward_the_limit() -> Result<()> {
        let mut e = Edit::new(&media());
        for i in 1..=kerwham::edit::MAX_CUTS as i64 {
            e.insert_cut((i * 20_000, i * 20_000 + 10_000))?;
        }
        let before = e.clone();
        assert!(matches!(
            e.insert_cut((910_000, 950_000)),
            Err(Error::Edit(kerwham::edit::EditError::TooManyCuts))
        ));
        assert_eq!(e, before);
        e.insert_cut((30_000, 40_000))?;
        assert_eq!(e.cuts.len(), kerwham::edit::MAX_CUTS - 1);
        e.insert_cut((910_000, 950_000))?;
        Ok(())
    }

    #[test]
    fn live_edges_follow_retained_vfr_frames_and_respect_exclusive_end() -> Result<()> {
        let mut media = media();
        media.video[1].end_us = 239_000;
        media.video[2].start_us = 239_000;
        let mut edit = Edit::new(&media);
        for (start, end) in [(0, 239_000), (101_000, 395_000), (101_000, 1_000_000)] {
            edit.start = start;
            edit.end = end;
            let p = edit.plan(&media)?;
            let range = p.intervals[0];
            assert_eq!(edge(&media, &edit, Action::Start(start)), range.start_us);
            assert_eq!(
                edge(&media, &edit, Action::End(end)),
                media.video[range.last - 1].start_us
            );
        }
        Ok(())
    }

    #[test]
    fn one_clock_preserves_overshoot_across_cuts_and_mid_frame_resumes() -> Result<()> {
        let mut m = media();
        m.audio.clear();
        let mut edit = Edit::new(&m);
        edit.insert_cut((300_000, 500_000))?;
        edit.insert_cut((600_000, 800_000))?;
        let parts = edit.plan(&m)?.intervals;
        let clock = Transport::new(parts.clone(), &m, 120_000)?;
        assert_eq!(
            (clock.parts[0].first, clock.parts[0].start_sample),
            (1, 5760)
        );
        for (elapsed, expected) in [
            (0, 120_000),
            (179_999, 299_999),
            (180_000, 500_000),
            (180_001, 500_001),
            (280_000, 800_000),
            (292_345, 812_345),
            (480_000, 1_000_000),
            (500_000, 1_000_000),
        ] {
            assert_eq!(clock.source_time(elapsed), expected);
        }
        let after = Transport::new(parts.clone(), &m, 312_000)?;
        assert_eq!(&*after.parts, &parts[1..]);
        let again = Transport::new(parts.clone(), &m, m.duration_us)?;
        assert_eq!(&*again.parts, parts.as_slice());
        Ok(())
    }

    #[test]
    fn audio_resume_never_starts_outside_the_last_kept_sample() -> Result<()> {
        let mut m = media();
        m.video.clear();
        let mut edit = Edit::new(&m);
        edit.insert_cut((200_000, 800_000))?;
        let parts = edit.plan(&m)?.intervals;
        let resumed = Transport::new(parts.clone(), &m, 199_999)?;
        assert_eq!(resumed.parts[0].start_sample, 9599);
        assert_eq!(resumed.parts[1], parts[1]);
        let next = Transport::new(parts.clone(), &m, 200_000)?;
        assert_eq!(&*next.parts, &parts[1..]);
        Ok(())
    }

    #[test]
    fn frame_steps_and_cut_navigation_use_half_open_intervals() -> Result<()> {
        let m = media();
        let mut e = Edit::new(&m);
        assert_eq!(step(&m, 0, -1), 0);
        assert_eq!(step(&m, 199_999, 1), 200_000);
        assert_eq!(step(&m, 200_000, -1), 100_000);
        e.insert_cut((400_000, 501_000))?;
        e.change(Action::Mode(Mode::Fast), m.duration_us, 0);
        let p = e.plan(&m)?;
        assert_eq!(range_at(&p.intervals, 399_999), Some(p.intervals[0]));
        assert_eq!(
            range_at(&p.intervals, 400_000).map(|r| r.start_us),
            Some(600_000)
        );
        assert!(range_at(&p.intervals, m.duration_us).is_none());
        for a in [Action::Start(800_000), Action::End(0)] {
            e.change(a, m.duration_us, 0);
            let &(a, b) = e.cuts.first().ok_or(Error::Worker)?;
            assert!(e.start < a && a < b && b < e.end);
        }
        assert!(matches!(
            e.plan(&m),
            Err(Error::Edit(kerwham::edit::EditError::Empty))
        ));
        Ok(())
    }
}
