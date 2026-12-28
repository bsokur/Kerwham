//! Preview uses a source-time sample cursor, independent of the UI timer.
//! The UI replaces pending commands. One worker owns WASAPI and the PCM cache.
//! No transport lock is held during decoding, native calls or joins.
mod cache;
mod output;
#[cfg(test)]
mod tests;

use crate::{Error, Result, work::Clip};
use cache::Cache;
use output::Output;
use std::{
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

const SOURCES: usize = kerwham::Source::ALL.len();
const RATE: usize = 48_000;
const QUEUE: usize = RATE / 25; // At most 40 ms of already mixed sound.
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
    Play(i64, i64),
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

    pub(super) fn play(&mut self, start_us: i64, end_us: i64) {
        self.command(Action::Play(start_us, end_us));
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
    start_us: i64,
    end_us: i64,
    cursor: usize,
    attenuation: f32,
}

impl Playback {
    fn tick(&mut self, cache: &mut Cache, output: &mut Output, mix: Mix) -> Result<Option<i64>> {
        let padding = output.padding()?;
        let played = self.cursor.saturating_sub(padding);
        let end = sample(self.end_us);
        if played >= end {
            return Ok(Some(self.end_us));
        }
        let available = output
            .capacity()
            .saturating_sub(padding)
            .min(end - self.cursor);
        let stride = cache.stride();
        if available > 0
            && let Some(data) = cache.read(self.cursor, available, end)?
        {
            let frames = data.len() / stride;
            let mut buffer = [[0_i16; 2]; QUEUE];
            for (dest, src) in buffer.iter_mut().zip(data.chunks_exact(stride)) {
                *dest = mix.stereo(src, &mut self.attenuation);
            }
            output.write(&buffer[..frames])?;
            self.cursor += frames;
        }
        // Hold source time during a cache miss. Never advance by wall time.
        Ok((self.cursor > sample(self.start_us))
            .then(|| micros(played).clamp(self.start_us, self.end_us - 1)))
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
            Some(Action::Play(start_us, end_us)) => {
                playback = Some(Playback {
                    start_us,
                    end_us,
                    cursor: sample(start_us.clamp(0, duration)),
                    attenuation: 1.,
                });
                output = None;
            }
            None => {}
        }
        let Some(current) = playback.as_mut() else {
            thread::park();
            continue;
        };
        let result = (|| {
            if current.start_us < 0
                || current.end_us > duration
                || current.start_us >= current.end_us
            {
                return Err(Error::Invalid("Choose a valid preview range."));
            }
            if output.is_none() {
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
