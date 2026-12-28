//! Up to two two-second windows, one read-pinned source and one cancelable
//! decoder. Retain independent float stereo samples to remix on demand.
use super::{FRAME, RATE, micros, sample};
use crate::{Error, Job, Result, Tool, render, work::Clip};
use kerwham::edit::Interval;
use std::{
    ffi::OsString,
    sync::Arc,
    thread::{self, JoinHandle},
};

const WINDOW: usize = 2 * RATE;

struct Decode {
    first: usize,
    job: Arc<Job>,
    worker: Option<JoinHandle<Result<Vec<u8>>>>,
}

impl Decode {
    fn start(clip: Arc<Clip>, first: usize) -> Result<Self> {
        let job = Arc::new(Job::default());
        let cancel = Arc::clone(&job);
        let worker = thread::Builder::new()
            .name("editor PCM".into())
            .spawn(move || decode(&clip, &cancel, first))?;
        Ok(Self {
            first,
            job,
            worker: Some(worker),
        })
    }
}

impl Drop for Decode {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.job.cancel();
            let _ = worker.join();
        }
    }
}

pub(super) struct Cache {
    clip: Arc<Clip>,
    first: usize,
    pcm: Vec<u8>,
    pending: Option<Decode>,
}

impl Cache {
    pub(super) fn new(clip: Arc<Clip>) -> Result<Self> {
        let pending = Some(Decode::start(Arc::clone(&clip), 0)?);
        Ok(Self {
            clip,
            first: 0,
            pcm: Vec::new(),
            pending,
        })
    }

    pub(super) fn stride(&self) -> usize {
        self.clip.media.audio.len() * FRAME
    }

    pub(super) fn prepare(&mut self, cursor: usize) -> Result<()> {
        if cursor >= sample(self.clip.media.duration_us) {
            return Ok(());
        }
        let next = self.first + self.pcm.len() / self.stride();
        let queued = self
            .pending
            .as_ref()
            .is_some_and(|p| (p.first..p.first + WINDOW).contains(&cursor));
        if !(self.first..next).contains(&cursor) && !queued {
            // A seek displaced the pending decode. Reap it before starting
            // another process. The window thread never waits for this.
            self.pending = None;
            self.pending = Some(Decode::start(Arc::clone(&self.clip), cursor)?);
        }
        Ok(())
    }

    pub(super) fn read(
        &mut self,
        cursor: usize,
        count: usize,
        parts: &[Interval],
    ) -> Result<Option<&[u8]>> {
        let stride = self.stride();
        let next = self.first + self.pcm.len() / stride;
        if !(self.first..next).contains(&cursor) {
            self.prepare(cursor)?;
            if let Some(worker) = self.pending.as_ref().and_then(|p| p.worker.as_ref())
                && !worker.is_finished()
            {
                return Ok(None);
            }
            let mut ready = self.pending.take().ok_or(Error::Worker)?;
            let worker = ready.worker.take().ok_or(Error::Worker)?;
            self.pcm = worker.join().map_err(|_| Error::Worker)??;
            self.first = ready.first;
        }
        let next = self.first + self.pcm.len() / stride;
        // Prefetch the first sample still needed beyond this source window.
        // A long deletion may cover several complete windows.
        if let Some(first) = next_window(parts, next)
            && self.pending.as_ref().is_none_or(|p| p.first != first)
        {
            self.pending = None;
            self.pending = Some(Decode::start(Arc::clone(&self.clip), first)?);
        }
        let start = (cursor - self.first) * stride;
        let limit = (start + count * stride).min(self.pcm.len());
        Ok(Some(&self.pcm[start..limit]))
    }
}

pub(super) fn next_window(parts: &[Interval], end: usize) -> Option<usize> {
    parts
        .iter()
        .find(|p| p.end_sample as usize > end)
        .map(|p| end.max(p.start_sample as usize))
}

fn decode(clip: &Clip, job: &Job, first: usize) -> Result<Vec<u8>> {
    let count = WINDOW.min(sample(clip.media.duration_us).saturating_sub(first));
    let sources = &clip.media.audio;
    let path = &clip.entry.path;
    let mut args = Vec::from(
        [
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-xerror",
            "-copyts",
            "-start_at_zero",
            "-filter_complex_threads",
            "1",
            "-filter_buffered_frames",
            "128",
            "-threads",
            "1",
        ]
        .map(OsString::from),
    );
    // Leave half a second of decoder preroll. Rebase on the requested
    // sample in 48 kHz units before resampling. first_pts uses the input
    // sample rate, so a nonzero first_pts would drift on 44.1 kHz audio.
    let seek = first.saturating_sub(RATE / 2);
    if seek != 0 {
        args.extend(["-ss".into(), format!("{}us", micros(seek)).into()]);
    }
    args.extend(render::input_args(render::demuxer(path)?, path));
    let mut graph = String::new();
    let mut pads = String::new();
    for source in sources {
        let i = source.audio_index;
        graph.push_str(&format!(
            "[0:a:{i}]asettb=1/48000,asetpts=PTS-{first},\
             aresample=48000:async=1:first_pts=0:min_hard_comp=0.00001,\
             aformat=sample_fmts=flt:channel_layouts=stereo,asetpts=N/SR/TB,\
             apad=whole_len={count},atrim=end_sample={count}[s{i}];"
        ));
        pads.push_str(&format!("[s{i}]"));
    }
    // All inputs share the stereo layout, so amerge retains source order.
    // The pinned playback mix is never in media.audio.
    graph.push_str(&format!("{pads}amerge=inputs={}[sources]", sources.len()));
    args.extend(
        [
            "-filter_complex",
            &graph,
            "-map",
            "[sources]",
            "-c:a",
            "pcm_f32le",
            "-f",
            "f32le",
            "pipe:1",
        ]
        .map(OsString::from),
    );
    let expected = count * sources.len() * FRAME;
    let pcm = job.run(Tool::Ffmpeg, &args, expected)?;
    if pcm.len() != expected {
        return Err(Error::Invalid("Incomplete audio preview."));
    }
    Ok(pcm)
}
