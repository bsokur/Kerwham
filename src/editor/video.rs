//! The source packet table supplies the clock for a passthrough raw-video pipe.
//! One playback decoder, one scrub cache and one overview job share the pinned clip.
//! Seeking closes the old bounded pipe first and replaces one pending request.

mod overview;
pub(super) mod scrub;
#[cfg(test)]
mod tests;

pub(super) use overview::Overview;

use crate::{Error, Job, Result, render, work::Clip};
use kerwham::edit::Frame as Picture;
use std::{
    ffi::OsString,
    io::Read,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};

const BYTES: usize = 640 * 360 * 4;
const BACKLOG: usize = 4;

pub(super) struct Frame {
    /// Top-down BGRA, scaled to fit 640 × 360 with black padding.
    pub pixels: Vec<u8>,
}

struct Decode<T> {
    job: Arc<Job>,
    handle: JoinHandle<Result<T>>,
}

impl<T: Send + 'static> Decode<T> {
    fn start(run: impl FnOnce(&Job) -> Result<T> + Send + 'static) -> Result<Self> {
        let job = Arc::new(Job::default());
        let worker = Arc::clone(&job);
        let handle = thread::Builder::new()
            .name("editor-preview".into())
            .spawn(move || run(&worker))?;
        Ok(Self { job, handle })
    }

    fn poll(active: &mut Option<Self>) -> Result<Option<T>> {
        if !active.as_ref().is_some_and(|d| d.handle.is_finished()) {
            return Ok(None);
        }
        let done = active.take().ok_or(Error::Worker)?;
        let result = done.handle.join().map_err(|_| Error::Worker)?;
        // Superseded requests must never surface stale frames or errors.
        if done.job.check().is_err() {
            return Ok(None);
        }
        result.map(Some)
    }
}

type Timed = (usize, Frame);

#[derive(Clone, Copy)]
struct Request {
    first: usize,
    playing: bool,
}

pub(super) struct Preview {
    clip: Arc<Clip>,
    overview: Option<Decode<Overview>>,
    cache: Arc<scrub::Cache>,
    painted: (bool, usize),
    warming: Option<Decode<()>>,
    decode: Option<Decode<()>>,
    pending: Option<Request>,
    frames: Option<Receiver<Timed>>,
    next: Option<Timed>,
}

impl Preview {
    pub fn new(clip: Arc<Clip>) -> Result<Self> {
        let source = Arc::clone(&clip);
        let cache = Arc::new(scrub::Cache::new(&clip.media.video));
        let mut preview = Self {
            clip,
            overview: None,
            cache,
            painted: (false, 0),
            warming: None,
            decode: None,
            pending: None,
            frames: None,
            next: None,
        };
        let tiles = Arc::clone(&preview.cache);
        preview.overview = Some(Decode::start(move |job| {
            overview::build(&source, job, &tiles)
        })?);
        if !preview.clip.media.video.is_empty() {
            let source = Arc::clone(&preview.clip);
            let slots = Arc::clone(&preview.cache);
            preview.warming = Some(Decode::start(move |job| slots.build(&source, job))?);
        }
        Ok(preview)
    }

    /// The timeline can share the provisional images even during playback.
    pub fn cache(&self) -> Arc<scrub::Cache> {
        Arc::clone(&self.cache)
    }

    /// Stop exact playback once on pointer capture. A drag reads the cache
    /// synchronously without starting a new decoder on each mouse move.
    pub fn scrub(&mut self) -> Arc<scrub::Cache> {
        self.retire();
        self.pending = None;
        self.cache()
    }

    /// Coalesce new images into at most one repaint per UI tick. In particular,
    /// holding still on a trim handle should improve the displayed image as soon
    /// as its slot arrives, without waiting for the rest of a long clip.
    pub fn warmed(&mut self) -> Result<bool> {
        Decode::poll(&mut self.warming)?;
        let ready = self.cache.progress();
        Ok(std::mem::replace(&mut self.painted, ready) != ready)
    }

    /// Returns once when the timeline is ready, independently of playback.
    pub fn overview(&mut self) -> Result<Option<Overview>> {
        Decode::poll(&mut self.overview)
    }

    fn retire(&mut self) {
        if let Some(worker) = &self.decode {
            worker.job.cancel();
        }
        // Unblock a sender even if the transport has stopped draining frames.
        self.frames = None;
        self.next = None;
    }

    /// Nonblocking. A later seek before the next poll replaces this request.
    pub fn seek(&mut self, us: i64, playing: bool) {
        self.retire();
        self.pending = picture(&self.clip.media.video, us).map(|first| Request { first, playing });
    }

    /// Advance only to the latest picture due at the supplied source clock.
    pub fn poll(&mut self, us: i64) -> Result<Option<Frame>> {
        Decode::poll(&mut self.decode)?;
        if self.decode.is_none()
            && let Some(request) = self.pending.take()
        {
            let (tx, rx) = mpsc::sync_channel(BACKLOG);
            let clip = Arc::clone(&self.clip);
            self.decode = Some(Decode::start(move |job| stream(&clip, request, tx, job))?);
            self.frames = Some(rx);
        }
        let Some(rx) = &self.frames else {
            return Ok(None);
        };
        let Some(now) = picture(&self.clip.media.video, us) else {
            return Ok(None);
        };
        let mut due = None;
        // One lookahead plus the bounded backlog. Do not starve mouse input.
        for _ in 0..=BACKLOG {
            let Some((index, frame)) = self.next.take().or_else(|| rx.try_recv().ok()) else {
                break;
            };
            if index > now {
                self.next = Some((index, frame));
                break;
            }
            due = Some(frame);
        }
        Ok(due)
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.retire();
        if let Some(warming) = &self.warming {
            warming.job.cancel();
        }
        if let Some(overview) = &self.overview {
            overview.job.cancel();
        }
        if let Some(worker) = self.decode.take() {
            let _ = worker.handle.join();
        }
        if let Some(worker) = self.warming.take() {
            let _ = worker.handle.join();
        }
        if let Some(worker) = self.overview.take() {
            let _ = worker.handle.join();
        }
    }
}

fn picture(table: &[Picture], us: i64) -> Option<usize> {
    let last = table.len().checked_sub(1)?;
    Some(table.partition_point(|frame| frame.end_us <= us).min(last))
}

fn input(clip: &Clip, extra: &[OsString]) -> Result<Vec<OsString>> {
    let path = &clip.entry.path;
    let mut args = Vec::from(
        [
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-xerror",
            "-filter_threads",
            "1",
            "-threads",
            "3",
        ]
        .map(OsString::from),
    );
    args.extend_from_slice(extra);
    args.extend(render::input_args(render::demuxer(path)?, path));
    Ok(args)
}

fn video_output(args: &mut Vec<OsString>, filter: &str, pixels: &str) {
    args.extend(
        [
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            filter,
            "-fps_mode",
            "passthrough",
            "-threads:v",
            "1",
            "-pix_fmt",
            pixels,
            "-f",
            "rawvideo",
            "pipe:1",
        ]
        .map(OsString::from),
    );
}

fn stream(clip: &Clip, request: Request, tx: SyncSender<Timed>, job: &Job) -> Result<()> {
    let table = &clip.media.video;
    let first = request.first;
    let mut args = if first == 0 {
        input(clip, &[])?
    } else {
        // Start just inside the preceding sample. Seeking to a rounded-up
        // microsecond could otherwise discard the requested picture.
        let previous = table.get(first - 1).ok_or(Error::Worker)?;
        let offset = previous.end_us - (previous.end_us - previous.start_us) / 4;
        input(clip, &["-ss".into(), format!("{offset}us").into()])?
    };
    let end = if request.playing {
        table.len()
    } else {
        args.extend(["-frames:v".into(), "1".into()]);
        first + 1
    };
    video_output(
        &mut args,
        "scale=640:360:force_original_aspect_ratio=decrease:reset_sar=1:flags=fast_bilinear,pad=640:360:(ow-iw)/2:(oh-ih)/2",
        "bgra",
    );
    job.stream(&args, move |mut stdout| {
        for index in first..end {
            let mut pixels = vec![0; BYTES];
            stdout.read_exact(&mut pixels)?;
            tx.send((index, Frame { pixels }))
                .map_err(|_| Error::Cancelled)?;
        }
        if stdout.read(&mut [0])? != 0 {
            return Err(Error::Invalid(
                "Unexpected preview timing. Reopen the clip.",
            ));
        }
        Ok(())
    })
}
