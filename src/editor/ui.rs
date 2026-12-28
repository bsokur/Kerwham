//! User32 owns native controls. The callback only paints or posts a scalar
//! action. It never holds an App borrow across a modal dialog or message pump.
use super::*;
use gallery::{Entry, Sort};
use kerwham::edit::{Format, Mode, Plan, Request, resolve};
use std::{path::Path, sync::Arc};
use work::{Clip, Reply, THUMB_H, THUMB_W, Task, Worker};

const COUNT: usize = 5;
const TICK: u16 = 1;
const CLOSE: u16 = 2;
const CANCEL: u16 = 3;
const NOTICE: u16 = 4;
const TITLE: u16 = 5;
const SUB: u16 = 6;
const BACK: u16 = 7;
const VISIBILITY: u16 = 8;
const REFRESH: u16 = 10;
const SORT: u16 = 11;
const DIRECTION: u16 = 12;
const PREV: u16 = 13;
const NEXT: u16 = 14;
const PAGE: u16 = 15;
const BUDGET: u16 = 16;
const IMAGES: u16 = 20;
const NAMES: u16 = 30;
const DETAILS: u16 = 40;
const OPEN: u16 = 50;
const DELETE: u16 = 60;
const FROM: u16 = 100;
const TO: u16 = 101;
const CUT_FROM: u16 = 102;
const CUT_TO: u16 = 103;
const TIMELINE: u16 = 104;
const EFFECT: u16 = 105;
const ENCODING: u16 = 106;
const RESET: u16 = 107;
const FAST: u16 = 110;
const PRECISE: u16 = 111;
const TRACK: u16 = 120;
const GAIN: u16 = 130;
const ACTIVE: u16 = 140;
const SOURCES: usize = kerwham::Source::ALL.len();
const LAST_ACTIVE: u16 = ACTIVE + SOURCES as u16 - 1;
const FORMAT: u16 = 150;
const PREVIEW: u16 = 155;
const EXPORT: u16 = 156;
const FORMATS: [Format; 4] = [Format::Mp4, Format::M4a, Format::Wav, Format::Mp3];
const SORTS: [(Sort, &str); 4] = [
    (Sort::Date, "date"),
    (Sort::Name, "name"),
    (Sort::Size, "size"),
    (Sort::Type, "type"),
];

mod form;
use form::{BARS, Form, PICTURES};
fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn seconds(us: i64) -> String {
    let s = format!("{}.{:06}", us / 1_000_000, us % 1_000_000);
    s.trim_end_matches('0').trim_end_matches('.').into()
}
fn micros(text: &str) -> Result<i64> {
    const INVALID: Error =
        Error::Invalid("Enter seconds with up to six decimal places, for example 3.25.");
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    if part.len() > 6 || !text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err(INVALID);
    }
    let value = whole.parse::<u32>().map_err(|_| INVALID)?;
    let fraction = format!("{part:0<6}").parse::<u32>().map_err(|_| INVALID)?;
    Ok(i64::from(value) * 1_000_000 + i64::from(fraction))
}

struct App {
    form: Form,
    worker: Worker,
    folder: PathBuf,
    rows: Vec<Entry>,
    page: usize,
    sort: usize,
    descending: bool,
    clip: Option<Arc<Clip>>,
    format: Format,
    mode: Mode,
    enabled: [bool; SOURCES],
    preview: bool,
    minimized: bool,
}
impl App {
    fn submit(&mut self, task: Task, notice: &str) -> Result<()> {
        self.worker.submit(task)?;
        self.form.timer(true)?;
        self.form.enable(CANCEL, true)?;
        if !notice.is_empty() {
            self.form.text(NOTICE, notice)?;
        }
        Ok(())
    }
    fn gallery(&mut self) -> Result<()> {
        self.clip = None;
        self.form.switch(false)?;
        self.form.text(TITLE, "Clip gallery")?;
        self.form.text(SUB, &self.folder.display().to_string())?;
        self.form.text(BUDGET, "Usage unavailable")?;
        self.rows.clear();
        self.page = 0;
        self.page_view()?;
        self.submit(Task::Scan(self.folder.clone()), "Reading local clips…")
    }
    fn page_view(&mut self) -> Result<()> {
        let f = &self.form;
        self.worker.hide_images();
        PICTURES.replace(Default::default());
        f.text(SORT, &format!("Sort by {}", SORTS[self.sort].1))?;
        f.text(
            DIRECTION,
            if self.descending {
                "Descending"
            } else {
                "Ascending"
            },
        )?;
        f.enable(PREV, self.page > 0)?;
        let pages = self.rows.len().div_ceil(COUNT).max(1);
        f.enable(NEXT, self.page + 1 < pages)?;
        f.text(PAGE, &format!("Page {} of {pages}", self.page + 1))?;
        for i in 0..COUNT as u16 {
            let row = self.rows.get(self.page * COUNT + usize::from(i));
            for base in [IMAGES, NAMES, DETAILS, OPEN, DELETE] {
                f.visible(base + i, row.is_some())?;
            }
            if let Some(row) = row {
                let ext = row
                    .path
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_uppercase();
                f.active(IMAGES + i, ext != "MP4")?;
                f.text(NAMES + i, &name(&row.path))?;
                f.text(
                    DETAILS + i,
                    &format!(
                        "{ext}    /    {}    /    {:.2} MiB",
                        row.date,
                        row.size as f64 / 1048576.
                    ),
                )?;
                f.text(OPEN + i, "Edit")?;
            }
        }
        self.image(0)
    }
    fn image(&mut self, start: usize) -> Result<()> {
        if self.minimized {
            return Ok(());
        }
        for i in start..COUNT {
            if let Some(row) = self.rows.get(self.page * COUNT + i)
                && row
                    .path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
            {
                return self.submit(Task::Image(i, row.clone()), "");
            }
        }
        Ok(())
    }
    fn browse(&mut self, id: u16) -> Result<()> {
        match id {
            REFRESH => return self.gallery(),
            NEXT if (self.page + 1) * COUNT < self.rows.len() => self.page += 1,
            PREV if self.page > 0 => self.page -= 1,
            SORT | DIRECTION => {
                if id == SORT {
                    self.sort = (self.sort + 1) % SORTS.len();
                } else {
                    self.descending = !self.descending;
                }
                self.page = 0;
                gallery::sort(&mut self.rows, SORTS[self.sort].0, self.descending);
            }
            OPEN..=54 | DELETE..=64 => {
                let i = usize::from(id % 10);
                let entry = self
                    .rows
                    .get(self.page * COUNT + i)
                    .ok_or(Error::Destination)?
                    .clone();
                if id < DELETE {
                    return self.submit(Task::Open(entry), "Checking clip and independent frames…");
                }
                let question = format!(
                    "Permanently delete this clip?\n\n{}\n\nThis cannot be undone.",
                    name(&entry.path)
                );
                // SAFETY: the modal question borrows a live owner and text.
                // Only Yes admits the exact row copied before the prompt.
                let answer = unsafe {
                    MessageBoxW(
                        Some(self.form.hwnd),
                        &HSTRING::from(question),
                        w!("Delete clip"),
                        MB_ICONWARNING | MB_YESNO | MB_DEFBUTTON2,
                    )
                };
                if answer == IDYES {
                    return self.submit(Task::Delete(entry), "Deleting selected clip…");
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.page_view()
    }
    fn editor(&mut self, clip: Arc<Clip>) -> Result<()> {
        let f = &self.form;
        let media = &clip.media;
        PICTURES.replace(Default::default());
        self.enabled = [true; SOURCES];
        self.format = if media.video.is_empty() {
            Format::M4a
        } else {
            Format::Mp4
        };
        self.mode = Mode::Fast;
        f.switch(true)?;
        f.text(TITLE, "Clip editor")?;
        f.text(
            SUB,
            &format!(
                "{} s    /    {}",
                seconds(media.duration_us),
                name(&clip.entry.path)
            ),
        )?;
        f.text(
            NOTICE,
            if media.audio.len() > 1 {
                "All original tracks are on. Click On to mute a source before exporting."
            } else {
                "Leave both middle fields empty to keep one interval."
            },
        )?;
        f.visible(168, media.audio.is_empty())?;
        for i in 0..SOURCES as u16 {
            let track = media.audio.get(usize::from(i));
            for base in [TRACK, ACTIVE, GAIN] {
                f.visible(base + i, track.is_some())?;
            }
            if let Some(track) = track {
                f.text(TRACK + i, &track.label)?;
                f.text(GAIN + i, "100")?;
            }
        }
        self.clip = Some(clip);
        self.edit(RESET)
    }
    fn plan(&self, clip: &Clip) -> Result<Plan> {
        let f = &self.form;
        let (a, b) = (f.read(CUT_FROM)?, f.read(CUT_TO)?);
        let cut = if a.is_empty() && b.is_empty() {
            None
        } else {
            Some((micros(&a)?, micros(&b)?))
        };
        let gains = (0..clip.media.audio.len())
            .map(|i| {
                if !self.enabled[i] {
                    return Ok(0);
                }
                f.read(GAIN + i as u16)?
                    .parse()
                    .map_err(|_| Error::Invalid("Enter whole gain percentages from 0 to 200."))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(resolve(
            &clip.media,
            &Request {
                mode: self.mode,
                format: self.format,
                start_us: micros(&f.read(FROM)?)?,
                end_us: micros(&f.read(TO)?)?,
                cut,
                gains,
            },
        )?)
    }
    fn move_handle(&self, duration: i64) -> Result<()> {
        let bar = self.form.child(TIMELINE)?;
        let mut rect = RECT::default();
        let mut pos = POINT::default();
        // SAFETY: both output buffers are local and the HWND is borrowed.
        unsafe {
            GetWindowRect(bar, &mut rect)?;
            GetCursorPos(&mut pos)?;
        }
        let width = i64::from((rect.right - rect.left).max(1));
        let when = i64::from(pos.x - rect.left).clamp(0, width) * duration / width;
        if let Some((id, _)) = (FROM..=CUT_TO)
            .filter_map(|id| Some((id, micros(&self.form.read(id).ok()?).ok()?)))
            .min_by_key(|(_, t)| t.abs_diff(when))
        {
            self.form.text(id, &seconds(when))?;
        }
        Ok(())
    }
    fn edit(&mut self, id: u16) -> Result<()> {
        let Some(clip) = &self.clip else {
            return Ok(());
        };
        let f = &self.form;
        let duration = clip.media.duration_us;
        match id {
            BACK => return self.gallery(),
            RESET => {
                for (key, value) in [
                    (FROM, "0"),
                    (TO, &seconds(duration)),
                    (CUT_FROM, ""),
                    (CUT_TO, ""),
                ] {
                    f.text(key, value)?;
                }
            }
            FAST => self.mode = Mode::Fast,
            PRECISE => self.mode = Mode::Precise,
            ACTIVE..=LAST_ACTIVE => {
                let index = usize::from(id - ACTIVE);
                let Some(track) = clip.media.audio.get(index) else {
                    return Ok(());
                };
                let on = &mut self.enabled[index];
                *on = !*on;
                let state = if *on { "On" } else { "Muted" };
                f.text(NOTICE, &format!("{state}    /    {}", track.label))?;
            }
            FORMAT..=153 => self.format = FORMATS[usize::from(id - FORMAT)],
            TIMELINE => self.move_handle(duration)?,
            EXPORT | PREVIEW => {
                let task = Task::Save(Arc::clone(clip), self.plan(clip)?, id == PREVIEW);
                self.preview = id == PREVIEW;
                self.submit(task, "Rendering selection…")?;
                return self.lock(true);
            }
            _ => {}
        }
        let video = self.format == Format::Mp4;
        let mut audio = false;
        for (i, &on) in self.enabled.iter().enumerate().take(clip.media.audio.len()) {
            let key = i as u16;
            f.text(ACTIVE + key, if on { "On" } else { "Muted" })?;
            f.active(ACTIVE + key, on)?;
            f.enable(GAIN + key, on)?;
            audio |= on && f.read(GAIN + key)?.parse::<u16>().is_ok_and(|g| g > 0);
        }
        for (i, fmt) in FORMATS.into_iter().enumerate() {
            f.enable(
                FORMAT + i as u16,
                if i == 0 {
                    !clip.media.video.is_empty()
                } else {
                    audio
                },
            )?;
            f.active(FORMAT + i as u16, self.format == fmt)?;
        }
        for (key, mode) in [(FAST, Mode::Fast), (PRECISE, Mode::Precise)] {
            f.enable(key, video)?;
            f.active(key, video && self.mode == mode)?;
        }
        let plan = self.plan(clip);
        let mut bars = [(0, 0); 2];
        let ranges = match &plan {
            Ok(plan) => {
                let mut text = Vec::new();
                for (bar, r) in bars.iter_mut().zip(&plan.intervals) {
                    let percent = |t: i64| (t * 10_000 / duration) as i32;
                    *bar = (percent(r.start_us), percent(r.end_us));
                    text.push(format!("{}–{} s", seconds(r.start_us), seconds(r.end_us)));
                }
                format!("Keep    /    {}", text.join("    +    "))
            }
            Err(e) => e.to_string(),
        };
        BARS.set(bars);
        f.active(TIMELINE, false)?;
        f.text(EFFECT, &ranges)?;
        let detail = if video {
            match self.mode {
                Mode::Fast => "Copy video from independent frames.",
                Mode::Precise => "Re-encode H.264 on the CPU for frame cuts.",
            }
        } else if plan.as_ref().is_ok_and(|p| p.copy_audio) {
            "Copy unchanged AAC packets."
        } else {
            "Mix selected sources at 48 kHz."
        };
        f.text(ENCODING, detail)?;
        f.enable(PREVIEW, plan.is_ok())?;
        f.enable(EXPORT, plan.is_ok())
    }
    fn lock(&self, locked: bool) -> Result<()> {
        for id in [BACK, RESET, FAST, PRECISE, PREVIEW, EXPORT, TIMELINE]
            .into_iter()
            .chain(FROM..=CUT_TO)
            .chain(FORMAT..=153)
            .chain(ACTIVE..=LAST_ACTIVE)
            .chain(GAIN..GAIN + SOURCES as u16)
        {
            self.form.enable(id, !locked)?;
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        let was_saving = self.worker.saving;
        let done = self.worker.poll();
        if was_saving && !self.worker.busy() && self.clip.is_some() {
            self.lock(false)?;
            self.edit(TICK)?;
        }
        if self.minimized && matches!(done, Err(Error::Cancelled)) && !was_saving {
            return Ok(());
        }
        match done? {
            Some(Reply::Rows(rows, budget)) => {
                self.rows = rows;
                gallery::sort(&mut self.rows, SORTS[self.sort].0, self.descending);
                let label = match budget {
                    Ok((used, limit)) => {
                        let cap = limit.map_or_else(
                            || "Unlimited".into(),
                            |n| format!("{} GiB limit", n >> 30),
                        );
                        format!(
                            "{} clips    /    {:.3} GiB    /    {cap}",
                            self.rows.len(),
                            used as f64 / 1073741824.
                        )
                    }
                    Err(_) => format!("{} clips    /    Check storage settings", self.rows.len()),
                };
                self.form.text(BUDGET, &label)?;
                self.form.text(
                    NOTICE,
                    if self.rows.is_empty() {
                        "Suspiciously quiet in here."
                    } else {
                        "Manage the folder and storage limit in Kerwham settings."
                    },
                )?;
                self.page_view()?;
            }
            Some(Reply::Image(i, data)) => {
                PICTURES.with_borrow_mut(|images| images[i] = data);
                self.form.active(IMAGES + i as u16, false)?;
                self.image(i + 1)?;
            }
            Some(Reply::Opened(clip)) => self.editor(clip)?,
            Some(Reply::Deleted) => self.gallery()?,
            Some(Reply::Published(path)) => self
                .form
                .text(NOTICE, &format!("Saved    /    {}", name(&path)))?,
            Some(Reply::Played) => self.form.text(NOTICE, "Preview closed.")?,
            None if self.worker.saving && self.clip.is_some() => {
                let pct = self.worker.progress();
                let label = if pct == 100 {
                    if self.preview {
                        "Checking and playing preview…".to_owned()
                    } else {
                        "Decoding and verifying copy…".to_owned()
                    }
                } else {
                    format!("Rendering    /    {pct}%")
                };
                self.form.text(NOTICE, &label)?;
            }
            None => {}
        }
        Ok(())
    }
    fn action(&mut self, id: u16) -> Result<()> {
        if id == VISIBILITY {
            // SAFETY: query only this form, which outlives dispatch.
            let hidden = unsafe { IsIconic(self.form.hwnd) }.as_bool();
            if self.minimized != hidden {
                self.minimized = hidden;
                if hidden {
                    self.worker.hide_images();
                    PICTURES.replace(Default::default());
                } else if self.clip.is_none() && (!self.worker.busy() || self.worker.images_only())
                {
                    self.page_view()?;
                }
            }
            return Ok(());
        }
        if id == TICK {
            return self.tick();
        }
        if id == CANCEL && self.worker.busy() {
            self.worker.cancel();
            self.form.text(NOTICE, "Canceling…")?;
        } else if !self.worker.saving {
            if self.clip.is_some() {
                self.edit(id)?;
            } else {
                self.browse(id)?;
            }
        }
        Ok(())
    }
}
fn create(folder: PathBuf, clip: Option<Entry>) -> Result<App> {
    let mut app = App {
        form: Form::new()?,
        worker: Worker::default(),
        folder,
        rows: Vec::new(),
        page: 0,
        sort: 0,
        descending: true,
        clip: None,
        format: Format::Mp4,
        mode: Mode::Fast,
        enabled: [true; SOURCES],
        preview: false,
        minimized: false,
    };
    if let Some(entry) = clip {
        app.form.switch(false)?;
        app.page_view()?;
        app.form.text(SUB, &name(&entry.path))?;
        app.submit(Task::Open(entry), "Opening local clip…")?;
    } else {
        app.gallery()?;
    }
    Ok(app)
}
pub(super) fn run(folder: PathBuf, clip: Option<Entry>) -> Result<()> {
    let mut app = create(folder, clip)?;
    // SAFETY: show only the newly created top-level window on its owner thread.
    unsafe {
        let _ = ShowWindow(app.form.hwnd, SW_SHOW);
    }
    loop {
        let id = app.form.next()?;
        if id == CLOSE {
            app.worker.cancel();
            break;
        }
        if let Err(e) = app.action(id) {
            app.form.text(NOTICE, &e.to_string())?;
        }
        if !app.worker.busy() {
            app.form.timer(false)?;
            app.form.enable(CANCEL, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod workflow;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_time_fields_reject_invalid_precision() -> Result<()> {
        for us in [0, 1, 33333, 500000, 119_999_999, 600_000_000] {
            assert_eq!(micros(&seconds(us))?, us);
        }
        for bad in ["", "-1", "0.0000001", "0..2", "NaN", "1e2"] {
            assert!(micros(bad).is_err());
        }
        Ok(())
    }
}
