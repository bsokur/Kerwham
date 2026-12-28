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
const VISIBILITY: u16 = 8;
const LOST: u16 = 9;
const REFRESH: u16 = 10;
const SORT: u16 = 11;
const FOLDER: u16 = 12;
const PREV: u16 = 13;
const NEXT: u16 = 14;
const PAGE: u16 = 15;
const BUDGET: u16 = 16;
const SEARCH: u16 = 17;
const SEARCH_FRAME: u16 = 18;
const EMPTY: u16 = 19;
const ALL: u16 = 20;
const VIDEO: u16 = 21;
const AUDIO: u16 = 22;
const CLEAR: u16 = 23;
const APPLY_QUERY: u16 = 24;
const MINIMIZE_WINDOW: u16 = 25;
const CLOSE_WINDOW: u16 = 26;
const HEADER_RULE: u16 = 27;
const OPEN: u16 = 50;
const DELETE: u16 = 60;
const ORDER: [(Sort, bool, &str); 8] = [
    (Sort::Date, true, "Newest first"),
    (Sort::Date, false, "Oldest first"),
    (Sort::Name, false, "Name A–Z"),
    (Sort::Name, true, "Name Z–A"),
    (Sort::Size, true, "Largest first"),
    (Sort::Size, false, "Smallest first"),
    (Sort::Type, false, "Type A–Z"),
    (Sort::Type, true, "Type Z–A"),
];

mod browser;
mod canvas;
mod form;
mod library_actions;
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
    library: browser::Library,
    session: Option<Session>,
    minimized: bool,
}
impl App {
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
        let was_imaging = self.worker.images_only();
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
        if (self.minimized || was_imaging) && matches!(done, Err(Error::Cancelled)) && !was_saving {
            return Ok(());
        }
        match done? {
            Some(Reply::Rows(rows, budget)) => self.loaded(rows, budget)?,
            Some(Reply::Image(i, data)) => {
                PICTURES.with_borrow_mut(|images| images[i] = data);
                self.form.thumbnail(i as u16)?;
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
            self.status(&message, false)
        }
    }

    fn next(&self) -> Result<Event> {
        self.form.next(
            self.session.as_ref().map(|s| &s.view),
            self.worker.image_thread(),
        )
    }

    fn action(&mut self, event: Event) -> Result<()> {
        let Event::Command(id) = event else {
            return self.interact(event);
        };
        if id == MINIMIZE_WINDOW {
            self.form.minimize(self.session.is_some());
            return Ok(());
        }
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
        if id == CANCEL && self.worker.busy() && !self.worker.images_only() {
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
        library: browser::Library::default(),
        session: None,
        minimized: false,
    };
    if let Some(entry) = clip {
        app.form.switch(false)?;
        app.page_view()?;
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
            app.form.visible(CANCEL, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod workflow;
