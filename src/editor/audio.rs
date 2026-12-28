//! One gapless output sample cursor maps back to the retained source intervals.
//! The UI replaces pending commands. One worker owns WASAPI and the PCM cache.
//! No transport lock is held during decoding, native calls or joins.
mod cache;
mod output;
#[cfg(test)]
mod tests;

use crate::{Error, Result, work::Clip};
use cache::Cache;
use kerwham::edit::{Interval, MAX_CUTS};
use output::Output;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

const SOURCES: usize = kerwham::Source::ALL.len();
const RATE: usize = 48_000;
const QUEUE: usize = RATE / 25; // At most 40 ms of already mixed sound.
const LOOKAHEAD: usize = RATE / 4; // 250 ms of separate tracks, even across cuts.
const FRAME: usize = 2 * size_of::<f32>();

// Match the absolute rounding used by edit::resolve. Inspection limits source
// times to ten minutes. Never add rounded durations across a cut.
fn sample(us: i64) -> usize {
    ((us * 48 + 500) / 1000) as usize
}

fn micros(samples: usize) -> i64 {
    (samples as i64 * 1000 + 24) / 48
}

#[derive(Clone, Copy)]
struct Mix {
    levels: [f32; SOURCES],
    protect: bool,
}

impl Mix {
    fn new(gains: &[u16], protect: bool) -> Self {
        let mut levels = [0.; SOURCES];
        for (level, gain) in levels.iter_mut().zip(gains) {
            *level = f32::from((*gain).min(200)) / 100.;
        }
        Self { levels, protect }
    }

    fn stereo(self, frame: &[u8], attenuation: &mut f32) -> [i16; 2] {
        let mut pair = [0.0_f32; 2];
        for (source, gain) in frame.as_chunks::<FRAME>().0.iter().zip(self.levels) {
            if gain != 0. {
                for (dest, bytes) in pair.iter_mut().zip(source.as_chunks::<4>().0) {
                    *dest += f32::from_le_bytes(*bytes) * gain;
                }
            }
        }
        // Same unnormalized sum and ceiling as export. No look-ahead for
        // preview. Attack immediately and recover over 50 ms, stereo linked.
        if self.protect {
            let peak = pair[0].abs().max(pair[1].abs());
            *attenuation = (*attenuation + 1. / 2400.).min(1.).min(0.95 / peak);
        } else {
            *attenuation = 1.;
        }
        pair.map(|s| (s * *attenuation * 32767.).round() as i16)
    }
}

enum Action {
    Prepare(i64),
    Play(Arc<[Interval]>),
    Pause,
    Quit,
}

struct State {
    pending: Option<Action>,
    mix: Mix,
    position: Result<Option<i64>>,
}

pub(super) struct Player {
    state: Arc<Mutex<State>>,
    worker: Option<JoinHandle<()>>,
}

impl Player {
    pub(super) fn new(clip: Arc<Clip>) -> Result<Self> {
        if !(1..=SOURCES).contains(&clip.media.audio.len()) {
            return Err(Error::Invalid("No audio sources to preview."));
        }
        let state = Arc::new(Mutex::new(State {
            pending: None,
            mix: Mix::new(&[100; SOURCES], true),
            position: Ok(None),
        }));
        let control = Arc::clone(&state);
        let duration = clip.media.duration_us;
        let cache = Cache::new(clip)?;
        let worker = thread::Builder::new()
            .name("editor audio".into())
            .spawn(move || run(duration, cache, &control))?;
        Ok(Self {
            state,
            worker: Some(worker),
        })
    }

    fn command(&self, action: Action) {
        if let Ok(mut state) = self.state.lock() {
            state.pending = Some(action);
            state.position = Ok(None);
        }
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
    }

    pub(super) fn play(&mut self, parts: Arc<[Interval]>) {
        self.command(Action::Play(parts));
    }

    /// Stop any old transport and warm PCM while the first picture decodes.
    /// Only Play may open the output device or submit sound.
    pub(super) fn prepare(&mut self, start_us: i64) {
        self.command(Action::Prepare(start_us));
    }

    pub(super) fn pause(&mut self) {
        self.command(Action::Pause);
    }

    pub(super) fn set_gains(&mut self, gains: &[u16], protect: bool) {
        if let Ok(mut state) = self.state.lock() {
            state.mix = Mix::new(gains, protect);
        }
    }

    pub(super) fn position(&mut self) -> Result<Option<i64>> {
        if self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err(Error::Worker);
        }
        let mut state = self.state.lock().map_err(|_| Error::Worker)?;
        match state.position {
            Ok(pos) => Ok(pos),
            Err(_) => std::mem::replace(&mut state.position, Ok(None)),
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.command(Action::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Playback {
    parts: Arc<[Interval]>,
    end_us: i64,
    submitted: usize,
    // Keep the originals separate until the last moment for live gain and mute.
    ready: VecDeque<[u8; FRAME * SOURCES]>,
    attenuation: f32,
}

impl Playback {
    fn new(parts: Arc<[Interval]>) -> Self {
        Self {
            end_us: parts.last().map_or(0, |p| p.end_us),
            parts,
            submitted: 0,
            ready: VecDeque::with_capacity(LOOKAHEAD),
            attenuation: 1.,
        }
    }

    fn validate(&self, duration: i64) -> Result<()> {
        if !(1..=MAX_CUTS + 1).contains(&self.parts.len())
            || self.parts.iter().any(|p| {
                p.start_us < 0
                    || p.start_us >= p.end_us
                    || p.end_us > duration
                    || p.start_sample < 0
                    || p.start_sample >= p.end_sample
                    || p.end_sample > sample(duration) as i64
            })
            || self
                .parts
                .windows(2)
                .any(|w| w[0].end_us > w[1].start_us || w[0].end_sample > w[1].start_sample)
        {
            return Err(Error::Invalid("Choose a valid preview range."));
        }
        Ok(())
    }

    // Source sample numbers can jump at every join. Subtract WASAPI padding
    // in *output* samples before mapping, even when it spans several joins.
    fn source(&self, mut offset: usize) -> Option<(Interval, usize)> {
        for part in self.parts.iter() {
            let frames = (part.end_sample - part.start_sample) as usize;
            if offset < frames {
                return Some((*part, part.start_sample as usize + offset));
            }
            offset -= frames;
        }
        None
    }

    fn position(&self, padding: usize) -> i64 {
        self.source(self.submitted.saturating_sub(padding))
            .map_or(self.end_us, |(part, pos)| {
                micros(pos).clamp(part.start_us, part.end_us - 1)
            })
    }

    fn wanted(&self) -> Option<(usize, usize)> {
        let space = LOOKAHEAD - self.ready.len();
        if space == 0 {
            return None;
        }
        let (part, pos) = self.source(self.submitted + self.ready.len())?;
        Some((pos, space.min(part.end_sample as usize - pos)))
    }

    fn append(&mut self, data: &[u8], stride: usize) {
        self.ready.extend(data.chunks_exact(stride).map(|src| {
            let mut frame = [0; FRAME * SOURCES];
            frame[..stride].copy_from_slice(src);
            frame
        }));
    }

    fn render(&mut self, mix: Mix, buffer: &mut [[i16; 2]]) -> usize {
        let count = buffer.len().min(self.ready.len());
        for (dest, src) in buffer.iter_mut().zip(self.ready.drain(..count)) {
            *dest = mix.stereo(&src, &mut self.attenuation);
        }
        self.submitted += count;
        count
    }

    fn tick(&mut self, cache: &mut Cache, output: &mut Output, mix: Mix) -> Result<Option<i64>> {
        let stride = cache.stride();
        while let Some((pos, count)) = self.wanted() {
            let Some(data) = cache.read(pos, count, &self.parts)? else {
                // Prime the short lead before the first device write. Later
                // misses can use staged PCM as the next window decodes.
                if self.submitted == 0 {
                    return Ok(None);
                }
                break;
            };
            self.append(data, stride);
        }
        let padding = output.padding()?;
        let time = self.position(padding);
        let available = output.capacity().saturating_sub(padding);
        let mut buffer = [[0_i16; 2]; QUEUE];
        let frames = self.render(mix, &mut buffer[..available]);
        if frames > 0 {
            output.write(&buffer[..frames])?;
        }
        Ok(Some(time))
    }
}

fn run(duration: i64, mut cache: Cache, control: &Mutex<State>) {
    let mut output = None;
    let mut playback = None;
    loop {
        let (pending, mix) = match control.lock() {
            Ok(mut state) => (state.pending.take(), state.mix),
            Err(_) => return,
        };
        match pending {
            Some(Action::Quit) => return,
            Some(Action::Prepare(start_us)) => {
                playback = None;
                output = None;
                if (0..duration).contains(&start_us)
                    && let Err(error) = cache.prepare(sample(start_us))
                    && let Ok(mut state) = control.lock()
                    && state.pending.is_none()
                {
                    state.position = Err(error);
                }
                continue;
            }
            Some(Action::Pause) => {
                playback = None;
                output = None;
                continue;
            }
            Some(Action::Play(parts)) => {
                playback = Some(Playback::new(parts));
                output = None;
            }
            None => {}
        }
        let Some(current) = playback.as_mut() else {
            thread::park();
            continue;
        };
        let result = (|| {
            if output.is_none() {
                current.validate(duration)?;
                output = Some(Output::open()?);
                // Opening the endpoint may be slower than a quick seek or
                // pause. Check the latest command and gains before writing.
                return Ok(None);
            }
            current.tick(&mut cache, output.as_mut().ok_or(Error::Worker)?, mix)
        })();
        if result.is_err() || matches!(result, Ok(Some(time)) if time == current.end_us) {
            playback = None;
            output = None;
        }
        if let Ok(mut state) = control.lock()
            && state.pending.is_none()
        {
            state.position = result;
        }
        thread::park_timeout(Duration::from_millis(4));
    }
}
