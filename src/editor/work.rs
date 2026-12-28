//! A single, joinable operation. A change of page cancels the old thumbnail
//! before another starts. Only a finished, validated export may be published.
use super::{
    Error, Job, Result, Tool,
    gallery::{self, Entry, Opened, Output},
    inspect, render,
};
use kerwham::edit::{Format, Media, Plan};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
};

pub(super) struct Clip {
    pub entry: Entry,
    pub media: Media,
    _pin: Opened,
}
impl Clip {
    fn open(entry: Entry, job: &Job) -> Result<Self> {
        let pin = entry.open()?;
        let media = inspect::inspect(&entry.path, job)?;
        Ok(Self {
            entry,
            media,
            _pin: pin,
        })
    }
    fn save(&self, plan: &Plan, preview: bool, job: &Job) -> Result<Reply> {
        job.check()?;
        let path = &self.entry.path;
        let ext = match plan.format {
            Format::Mp4 => "mp4",
            Format::M4a => "m4a",
            Format::Mp3 => "mp3",
            Format::Wav => "wav",
        };
        // For copies use the source average. For CPU encoding budget at the
        // configured peak. Add an allowance for container tables and headers.
        let duration = plan
            .intervals
            .iter()
            .map(|r| (r.end_us - r.start_us) as u64)
            .sum::<u64>();
        let encoded = |bytes_per_sec: u64| (duration * bytes_per_sec).div_ceil(1_000_000);
        let audio = if plan.gains.iter().all(|&n| n == 0) {
            0
        } else {
            encoded(20_000)
        };
        let estimate = match plan.format {
            Format::Mp4 if plan.mode == kerwham::edit::Mode::Precise => encoded(2_500_000) + audio,
            Format::Mp4 => self
                .entry
                .size
                .saturating_mul(duration)
                .div_ceil(self.media.duration_us as u64)
                .saturating_add(audio),
            Format::Wav => {
                plan.intervals
                    .iter()
                    .map(|v| (v.end_sample - v.start_sample) as u64)
                    .sum::<u64>()
                    * 4
            }
            Format::M4a => audio,
            Format::Mp3 => encoded(24_000),
        };
        let estimate = estimate.saturating_add(estimate / 100).saturating_add(4096);
        let mut temp = if preview {
            Output::preview(path, ext)?
        } else {
            Output::new(path, ext, estimate)?
        };
        render::render(path, &self.media, plan, temp.path(), job)?;
        job.check()?;
        temp.seal()?;
        render::verify(temp.path(), plan, job)?;
        job.check()?;
        if !preview {
            return temp.publish(job).map(Reply::Published);
        }
        playback(temp.path(), plan.format, job)?;
        Ok(Reply::Played)
    }
}

fn playback(path: &Path, format: Format, job: &Job) -> Result<()> {
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file",
        "-autoexit",
        "-window_title",
        "Kerwham preview   /   Space to pause   /   Arrows to seek   /   Q to close",
        "-x",
        "800",
        "-y",
        "450",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    if format != Format::Mp4 {
        args.extend(["-showmode".into(), "waves".into()]);
    }
    args.push(path.into());
    // FFplay may write a final newline on normal close, including at
    // log level error. Discard its bounded status output.
    job.run(Tool::Play, &args, 65536)?;
    Ok(())
}

pub(super) const THUMB_W: i32 = 160;
pub(super) const THUMB_H: i32 = 90;
fn thumbnail(entry: &Entry, job: &Job) -> Result<Vec<u8>> {
    let _pin = entry.open()?;
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-v",
        "error",
        "-nostdin",
        "-n",
        "-protocol_whitelist",
        "file",
        "-max_alloc",
        "67108864",
        "-max_streams",
        inspect::MAX_STREAMS,
        "-codec_whitelist",
        "h264,aac",
        "-enable_drefs",
        "0",
        "-use_absolute_path",
        "0",
        "-f",
        "mov",
        "-threads",
        "1",
        "-i",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    args.push(entry.path.as_os_str().to_owned());
    args.extend(
        [
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-frames:v",
            "1",
            "-vf",
            "scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2",
            "-pix_fmt",
            "bgra",
            "-f",
            "rawvideo",
            "pipe:1",
        ]
        .into_iter()
        .map(OsString::from),
    );
    let size = (THUMB_W * THUMB_H * 4) as usize;
    let data = job.run(Tool::Ffmpeg, &args, size)?;
    if data.len() != size {
        return Err(Error::Invalid("Thumbnail unavailable."));
    }
    Ok(data)
}

pub(super) enum Task {
    Scan(PathBuf),
    Image(usize, Entry),
    Open(Entry),
    Save(Arc<Clip>, Plan, bool),
    Delete(Entry),
}
pub(super) enum Reply {
    Rows(Vec<Entry>, Result<(u64, Option<u64>)>),
    Image(usize, Option<Vec<u8>>),
    Opened(Arc<Clip>),
    Published(PathBuf),
    Played,
    Deleted,
}
impl Task {
    fn run(self, job: &Job) -> Result<Reply> {
        job.check()?;
        match self {
            Self::Scan(folder) => {
                let rows = gallery::scan(&folder, job)?;
                job.check()?;
                // A broken settings file blocks writing. Still allow an
                // already successful scan to be reviewed and cleaned up.
                let budget = gallery::usage(&folder)
                    .and_then(|used| gallery::limit(&folder).map(|limit| (used, limit)));
                job.check()?;
                Ok(Reply::Rows(rows, budget))
            }
            Self::Image(index, entry) => {
                let result = thumbnail(&entry, job);
                job.check()?;
                Ok(Reply::Image(index, result.ok()))
            }
            Self::Open(entry) => Clip::open(entry, job).map(Arc::new).map(Reply::Opened),
            Self::Save(clip, plan, preview) => clip.save(&plan, preview, job),
            Self::Delete(entry) => {
                entry.delete()?;
                Ok(Reply::Deleted)
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Worker {
    job: Arc<Job>,
    handle: Option<JoinHandle<Result<Reply>>>,
    pending: Option<Task>,
    pub saving: bool,
    pub imaging: bool,
}
impl Worker {
    pub fn busy(&self) -> bool {
        self.handle.is_some()
    }
    pub fn images_only(&self) -> bool {
        self.imaging && matches!(self.pending, None | Some(Task::Image(..)))
    }
    pub fn progress(&self) -> u8 {
        self.job.percent()
    }
    pub fn submit(&mut self, task: Task) -> Result<()> {
        if self.busy() {
            // Only browsing requests can displace obsolete browsing work.
            if self.saving {
                return Err(Error::Invalid("Wait for the current save or cancel it."));
            }
            self.job.cancel();
            self.pending = Some(task);
        } else {
            self.job = Arc::default();
            let job = Arc::clone(&self.job);
            let saving = matches!(task, Task::Save(..) | Task::Delete(..));
            let imaging = matches!(task, Task::Image(..));
            self.handle = Some(
                thread::Builder::new()
                    .name("editor".into())
                    .spawn(move || task.run(&job))?,
            );
            self.imaging = imaging;
            self.saving = saving;
        }
        Ok(())
    }
    pub fn cancel(&mut self) {
        self.pending = None;
        self.job.cancel();
    }
    pub fn hide_images(&mut self) {
        if matches!(self.pending, Some(Task::Image(..))) {
            self.pending = None;
        }
        if self.imaging {
            self.job.cancel();
        }
    }
    pub fn poll(&mut self) -> Result<Option<Reply>> {
        if !self.handle.as_ref().is_some_and(JoinHandle::is_finished) {
            return Ok(None);
        }
        self.saving = false;
        self.imaging = false;
        let result = self
            .handle
            .take()
            .ok_or(Error::Worker)?
            .join()
            .map_err(|_| Error::Worker)?;
        if let Some(task) = self.pending.take() {
            self.submit(task)?;
            return Ok(None);
        }
        if !matches!(result, Ok(Reply::Published(_) | Reply::Deleted)) {
            self.job.check()?;
        }
        result.map(Some)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
