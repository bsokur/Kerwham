//! The source packet table supplies the clock for a passthrough raw-video pipe.
//! One playback decoder, one scrub cache and one overview job share the pinned clip.
//! Seeking closes the old bounded pipe first and replaces one pending request.

mod overview;
pub(super) mod scrub;
#[cfg(test)]
mod tests;

pub(super) use overview::Overview;

use crate::{Error, Job, Result, render, work::Clip};
use kerwham::edit::{Frame as Picture, Interval};
use std::{
    ffi::OsString,
    io::Read,
    ops::Range,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};

const BYTES: usize = 640 * 360 * 4;
// One third of a second at 60 fps. Across all parts we retain at most this
// many queued pictures, one lookahead and one in the pipe reader.
const BACKLOG: usize = 20;
// For short gaps keep the codec warm and skip scaling or piping the unwanted
// pictures. A longer gap warrants a fresh demuxer seek instead.
const MAX_SKIP: usize = 60;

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

struct Timed {
    index: usize,
    part_end: usize,
    frame: Frame,
}

fn take_due(rx: &Receiver<Timed>, next: &mut Option<Timed>, now: usize) -> Option<Frame> {
    let mut due = None;
    // One lookahead plus the bounded backlog. Do not starve mouse input.
    for _ in 0..=BACKLOG {
        let Some(timed) = next.take().or_else(|| rx.try_recv().ok()) else {
            break;
        };
        if timed.index > now {
            *next = Some(timed);
            break;
        }
        // A late decoder must never repaint the preceding part after a
        // clock jump. Keep any provisional preview until this part arrives.
        if now < timed.part_end {
            due = Some(timed.frame);
        }
    }
    due
}

enum Request {
    Seek(Range<usize>),
    Play(Arc<[Interval]>),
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
        let table = &self.clip.media.video;
        self.pending = picture(table, us).map(|first| {
            let end = if playing { table.len() } else { first + 1 };
            Request::Seek(first..end)
        });
    }

    /// Queue the remaining edit once. The decoder can then run ahead into the
    /// next part before the output clock reaches a cut.
    pub fn play(&mut self, parts: Arc<[Interval]>) {
        self.retire();
        self.pending = (!self.clip.media.video.is_empty()).then_some(Request::Play(parts));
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
        Ok(take_due(rx, &mut self.next, now))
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
    let edited = matches!(request, Request::Play(_));
    let parts: Vec<_> = match request {
        Request::Seek(range) => std::iter::once(range).collect(),
        Request::Play(parts) => parts.iter().map(|part| part.first..part.last).collect(),
    };
    if parts.is_empty()
        || parts
            .iter()
            .any(|r| r.is_empty() || r.end > clip.media.video.len())
        || parts.windows(2).any(|p| p[0].end > p[1].start)
    {
        return Err(Error::Invalid("Choose a valid video preview range."));
    }
    // Reuse one bounded output queue, even across seeks. Job::stream joins
    // its readers and reaps the previous child before we start the next.
    for group in parts.chunk_by(|left, right| right.start - left.end <= MAX_SKIP) {
        stream_group(clip, group, edited, tx.clone(), job)?;
    }
    Ok(())
}

fn stream_group(
    clip: &Clip,
    group: &[Range<usize>],
    edited: bool,
    tx: SyncSender<Timed>,
    job: &Job,
) -> Result<()> {
    let table = &clip.media.video;
    let first = group.first().ok_or(Error::Worker)?.start;
    let mut args = if first == 0 {
        input(clip, &[])?
    } else {
        // Start just inside the preceding sample. Seeking to a rounded-up
        // microsecond could otherwise discard the requested picture.
        let previous = table.get(first - 1).ok_or(Error::Worker)?;
        let offset = previous.end_us - (previous.end_us - previous.start_us) / 4;
        input(clip, &["-ss".into(), format!("{offset}us").into()])?
    };
    let count: usize = group.iter().map(Range::len).sum();
    args.extend(["-frames:v".into(), count.to_string().into()]);
    let mut filter = String::new();
    if group.len() > 1 {
        // n is relative to the first picture after FFmpeg's accurate seek.
        let keep = group
            .iter()
            .map(|r| format!("between(n,{},{})", r.start - first, r.end - first - 1))
            .collect::<Vec<_>>()
            .join("+");
        filter = format!("select='{keep}',");
    }
    filter.push_str(
        "scale=640:360:force_original_aspect_ratio=decrease:reset_sar=1:flags=fast_bilinear,pad=640:360:(ow-iw)/2:(oh-ih)/2",
    );
    video_output(&mut args, &filter, "bgra");
    let ranges = group.to_vec();
    job.stream(&args, move |mut stdout| {
        for part in ranges {
            // Only edited playback has discontinuities. A still requested at
            // out-1 remains valid when the playhead rests on the exclusive out.
            let part_end = if edited { part.end } else { usize::MAX };
            for index in part {
                let mut pixels = vec![0; BYTES];
                stdout.read_exact(&mut pixels)?;
                tx.send(Timed {
                    index,
                    part_end,
                    frame: Frame { pixels },
                })
                .map_err(|_| Error::Cancelled)?;
            }
        }
        if stdout.read(&mut [0])? != 0 {
            return Err(Error::Invalid(
                "Unexpected preview timing. Reopen the clip.",
            ));
        }
        Ok(())
    })
}
