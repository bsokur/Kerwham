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
const VISIBILITY: u16 = 8;
const LOST: u16 = 9;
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
const SORTS: [(Sort, &str); 4] = [
    (Sort::Date, "date"),
    (Sort::Name, "name"),
    (Sort::Size, "size"),
    (Sort::Type, "type"),
];

mod canvas;
mod form;
mod session;
mod timeline;
use form::{Form, PICTURES};
use session::Session;
use timeline::Viewport;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Gallery,
    Undo,
    Redo,
    Export,
    Confirm,
    Cancel,
    Format(Format),
    Play,
    First,
    Last,
    Prev,
    Next,
    Monitor,
    Gain(usize, u16),
    Mute(usize),
    Solo(usize),
    Protect,
    Seek(i64),
    Start(i64),
    End(i64),
    CutStart(i64),
    CutEnd(i64),
    Trim,
    SelectRange,
    Range(i64),
    Remove,
    Restore,
    PrevCut,
    NextCut,
    PrevPart,
    NextPart,
    ZoomIn,
    ZoomOut,
    Zoom(u8),
    Pan(i64),
    Fit,
    In,
    Out,
    Mode(Mode),
    Reset,
}

impl Action {
    fn handle(self) -> bool {
        matches!(
            self,
            Self::Start(_) | Self::End(_) | Self::CutStart(_) | Self::CutEnd(_)
        )
    }
    fn draggable(self) -> bool {
        self.handle()
            || matches!(
                self,
                Self::Seek(_) | Self::Gain(..) | Self::Range(_) | Self::Pan(_) | Self::Zoom(_)
            )
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Edit {
    start: i64,
    end: i64,
    cuts: Vec<(i64, i64)>,
    mode: Mode,
    format: Format,
    gains: Vec<u16>,
    muted: Vec<bool>,
    solo: Option<usize>,
    protect: bool,
}
struct View {
    title: String,
    meta: String,
    video: bool,
    duration: i64,
    cursor: i64,
    viewport: Viewport,
    selecting: bool,
    selection: Option<(i64, i64)>,
    preview: Option<(Action, i64)>,
    hover: Option<Action>,
    selected: i64,
    playing: bool,
    monitor_muted: bool,
    frame: Option<video::Frame>,
    scrub: Option<Arc<video::scrub::Cache>>,
    cache: Option<Arc<video::scrub::Cache>>,
    overview: Option<video::Overview>,
    tracks: Vec<String>,
    export: bool,
    part: usize,
    export_ranges: Vec<kerwham::edit::Interval>,
    busy: bool,
    undo: bool,
    redo: bool,
    message: String,
    edit: Edit,
    focus: Option<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Command(u16),
    Activate(Action),
    Down(Option<Action>),
    Move(i32),
    Up(i32),
    Lost,
    Hover(Option<Action>),
    Wheel { anchor: i64, direction: i8 },
    Tab(bool),
    Nudge(i64),
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
struct App {
    form: Form,
    worker: Worker,
    folder: PathBuf,
    rows: Vec<Entry>,
    page: usize,
    sort: usize,
    descending: bool,
    session: Option<Session>,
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
        self.session = None;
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
        let session = Session::new(clip)?;
        PICTURES.replace(Default::default());
        self.form.switch(true)?;
        self.session = Some(session);
        self.form.redraw();
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        let was_saving = self.worker.saving;
        let done = self.worker.poll();
        if let Some(session) = &mut self.session {
            if was_saving && !self.worker.busy() {
                session.view.busy = false;
                session.close_export();
                session.view.focus = None;
                self.form.redraw();
            } else if !was_saving && !self.minimized && session.tick()? {
                self.form.redraw();
            }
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
            Some(Reply::Published(path)) => {
                self.notice(format!("Saved    /    {}", name(&path)))?
            }
            None if self.worker.saving && self.session.is_some() => {
                let pct = self.worker.progress();
                self.notice(if pct == 100 {
                    "Decoding and verifying copy…".to_owned()
                } else {
                    format!("Rendering    /    {pct}%")
                })?;
            }
            None => {}
        }
        Ok(())
    }
    fn notice(&mut self, message: String) -> Result<()> {
        if let Some(session) = &mut self.session {
            if session.view.message != message {
                session.view.message = message;
                self.form.redraw();
            }
            Ok(())
        } else {
            self.form.text(NOTICE, &message)
        }
    }

    fn next(&self) -> Result<Event> {
        self.form.next(self.session.as_ref().map(|s| &s.view))
    }

    fn action(&mut self, event: Event) -> Result<()> {
        let Event::Command(id) = event else {
            return self.interact(event);
        };
        if id == VISIBILITY {
            // SAFETY: query only this form, which outlives dispatch.
            let hidden = unsafe { IsIconic(self.form.hwnd) }.as_bool();
            if self.minimized != hidden {
                self.minimized = hidden;
                if hidden {
                    if let Some(s) = &mut self.session {
                        s.pause();
                    }
                    self.worker.hide_images();
                    PICTURES.replace(Default::default());
                } else if self.session.is_some() {
                    self.form.redraw();
                } else if !self.worker.busy() || self.worker.images_only() {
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
            self.notice("Canceling…".into())?;
        } else if self.session.is_none() && !self.worker.saving {
            self.browse(id)?;
        }
        Ok(())
    }

    fn interact(&mut self, event: Event) -> Result<()> {
        let Some(s) = &mut self.session else {
            return Ok(());
        };
        let (width, height) = self.form.size()?;
        let action = s.input(event, width, height);
        self.form.redraw();
        let Some(action) = action else { return Ok(()) };
        if s.view.busy {
            if action == Action::Cancel {
                self.worker.cancel();
                self.notice("Canceling…".into())?;
            }
            return Ok(());
        }
        match action {
            Action::Gallery if !s.view.export => self.gallery(),
            Action::Confirm if s.view.export => {
                let task = s.save()?;
                self.worker.submit(task)?;
                s.view.busy = true;
                s.view.focus = None;
                s.view.message = "Preparing copy…".into();
                Ok(())
            }
            _ => s.apply(action),
        }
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
        session: None,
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
        let id = app.next()?;
        if id == Event::Command(CLOSE) {
            app.worker.cancel();
            break;
        }
        if let Err(e) = app.action(id) {
            app.notice(e.to_string())?;
        }
        if !app.worker.busy() && app.session.is_none() {
            app.form.timer(false)?;
            app.form.enable(CANCEL, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod workflow;
