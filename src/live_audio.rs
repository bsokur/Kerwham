//! Per-input clock and AAC state. No packet, endpoint or partial block is
//! retained across a privacy stop. All native calls run on the capture MTA.
use crate::{Error, aac, timing::Fault, wasapi::Input};
use kerwham::{SECOND, Source, Track};
mod mix;
pub(crate) use mix::{Levels, Mixer, mix_sources};
const RATE: i64 = 48_000;
const BLOCK: i64 = 1024;

pub(crate) fn validate_age(time: i64, now: i64, output: bool) -> Result<(), Error> {
    // The render engine can queue a packet ahead of its presentation time.
    // Bound that lead by the 40 ms clock tolerance without shifting its QPC
    // position. Process and microphone inputs retain the 10 ms lead limit.
    let lead = if output { SECOND / 25 } else { SECOND / 100 };
    if !(-lead..=SECOND / 4).contains(&now.saturating_sub(time)) {
        return Err(Error::ReplayTiming(Fault::AudioAge(
            now.saturating_sub(time),
        )));
    }
    Ok(())
}

pub(crate) fn ticks(frames: i64) -> Result<i64, Error> {
    i64::try_from(i128::from(frames) * i128::from(SECOND) / i128::from(RATE))
        .map_err(|_| Error::Clock)
}

#[derive(Default)]
struct Clock {
    origin: Option<i64>,
    previous: Option<i64>,
    frames: i64,
}
impl Clock {
    fn align(&mut self, time: i64, frames: usize) -> Result<(i64, usize), Error> {
        if time <= 0
            || self.previous.is_some_and(|prev| time <= prev)
            || !(1..=12_000).contains(&frames)
        {
            return Err(Error::ReplayTiming(Fault::AudioSequence));
        }
        let origin = *self.origin.get_or_insert(time);
        let delta = (time - origin) - ticks(self.frames)?;
        // Beyond 40 ms the source cannot be vouched for. Never pad missing
        // packets. Ignore sub-millisecond jitter. Slew at most a frame per
        // ordinary 10 ms packet using both channels on the same timeline.
        if delta.abs() > SECOND / 25 {
            return Err(Error::ReplayTiming(Fault::AudioDrift(delta)));
        }
        let output = if frames >= 3 && delta.abs() > SECOND / 1000 {
            frames
                .checked_add_signed(delta.signum() as isize)
                .ok_or(Error::Clock)?
        } else {
            frames
        };
        self.previous = Some(time);
        self.frames = self.frames.checked_add(output as i64).ok_or(Error::Clock)?;
        Ok((origin, output))
    }
}

fn interpolate(pcm: &[[i16; 2]], index: usize, count: usize) -> [i16; 2] {
    if pcm.len() == count {
        return pcm[index];
    }
    // Both counts are <= 12,001, and endpoints map exactly to endpoints.
    let numerator = index * (pcm.len() - 1);
    let base = numerator / (count - 1);
    let next = (base + 1).min(pcm.len() - 1);
    let w = (numerator % (count - 1)) as i32;
    let d = (count - 1) as i32;
    std::array::from_fn(|ch| {
        ((i32::from(pcm[base][ch]) * (d - w) + i32::from(pcm[next][ch]) * w) / d) as i16
    })
}

pub(crate) struct Stream {
    input: Input,
    pipeline: Pipeline,
    started: i64,
}

// Keep packet processing independent of the endpoint. The clock, partial
// block and AAC transform still have exactly one owner per active input.
struct Pipeline {
    source: Source,
    output: bool,
    encoder: aac::Encoder,
    clock: Clock,
    block: [i16; 2048],
    used: usize,
}

impl Stream {
    pub(crate) fn open(source: Source, input: Input) -> Result<Self, Error> {
        let mut pipeline = Pipeline::new(source)?;
        pipeline.output = input.is_output();
        Ok(Self {
            input,
            pipeline,
            started: 0,
        })
    }

    pub(crate) fn start(&mut self) -> Result<(), Error> {
        self.input.start()?;
        self.started = crate::qpc()?;
        Ok(())
    }

    pub(crate) fn wait(&self) -> Result<(), Error> {
        self.input.wait()?;
        Ok(())
    }

    pub(crate) fn pump(
        &mut self,
        scratch: &mut [i16],
        mut mixer: Option<&mut Mixer>,
        mut emit: impl FnMut(Track, i64, i64, &[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        for _ in 0..8 {
            if crate::stop::cancelled() {
                return Err(Error::Cancelled);
            }
            let Some((time, frames)) = self.input.poll(scratch)? else {
                let last = self.pipeline.clock.previous.unwrap_or(self.started);
                if crate::qpc()?.saturating_sub(last) > SECOND / 2 {
                    return Err(Error::ReplayTiming(Fault::AudioStall));
                }
                break;
            };
            let pcm = &scratch.as_chunks::<2>().0[..frames];
            self.pipeline
                .accept(time, crate::qpc()?, pcm, mixer.as_deref_mut(), &mut emit)?;
        }
        Ok(())
    }
}

impl Pipeline {
    fn new(source: Source) -> Result<Self, Error> {
        Ok(Self {
            source,
            output: false,
            encoder: aac::Encoder::new()?,
            clock: Clock::default(),
            block: [0; 2048],
            used: 0,
        })
    }

    fn accept(
        &mut self,
        time: i64,
        now: i64,
        pcm: &[[i16; 2]],
        mut mixer: Option<&mut Mixer>,
        mut emit: impl FnMut(Track, i64, i64, &[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        validate_age(time, now, self.output)?;
        let (origin, count) = self.clock.align(time, pcm.len())?;
        for n in 0..count {
            self.block[self.used..self.used + 2].copy_from_slice(&interpolate(pcm, n, count));
            self.used += 2;
            if self.used == self.block.len() {
                encode(
                    &mut self.encoder,
                    Track::Audio(self.source),
                    origin,
                    &self.block,
                    &mut emit,
                )?;
                if let Some(mixer) = mixer.as_deref_mut() {
                    mixer.push(self.source, origin, &self.block, &mut emit)?;
                }
                self.used = 0;
            }
        }
        Ok(())
    }
}

// Each encoder counts its own complete blocks from its own QPC origin.
pub(crate) fn encode(
    encoder: &mut aac::Encoder,
    track: Track,
    origin: i64,
    block: &[i16; 2048],
    emit: &mut impl FnMut(Track, i64, i64, &[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut result = Ok(());
    encoder.push(block, |index, unit| {
        if result.is_ok() {
            result = (|| {
                let frame = i64::from(index) * BLOCK;
                let pts = ticks(frame)?;
                let duration = ticks(frame + BLOCK)? - pts;
                emit(
                    track,
                    origin.checked_add(pts).ok_or(Error::Clock)?,
                    duration,
                    &unit,
                )
            })();
        }
    })?;
    result
}

#[cfg(test)]
mod isolation;
#[cfg(test)]
mod sync;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_missing_game_packets_still_stop_the_clock() -> Result<(), Error> {
        let mut clock = Clock::default();
        clock.align(SECOND, 480)?;
        // Two 10 ms packets with starts 60 ms apart leave a real 50 ms hole.
        // A busy video coordinator must never be fixed by accepting this gap.
        assert!(matches!(
            clock.align(SECOND + 600_000, 480),
            Err(Error::ReplayTiming(Fault::AudioDrift(500_000)))
        ));
        assert_eq!((clock.previous, clock.frames), (Some(SECOND), 480));
        Ok(())
    }

    #[test]
    fn gradual_drift_is_bounded_and_clock_jumps_stop_intake() -> Result<(), Error> {
        for drift in [-20, 20] {
            let mut clock = Clock::default();
            for n in 0..180_000 {
                let t = SECOND + n * (100_000 + drift);
                let (_, count) = clock.align(t, 480)?;
                assert!((479..=481).contains(&count));
                assert!((ticks(clock.frames)? - t + SECOND - 100_000).abs() < 11_000);
            }
            assert!(matches!(
                clock.align(SECOND, 480),
                Err(Error::ReplayTiming(Fault::AudioSequence))
            ));
            assert!(matches!(
                clock.align(2000 * SECOND, 480),
                Err(Error::ReplayTiming(Fault::AudioDrift(_)))
            ));
        }
        Ok(())
    }
    #[test]
    fn absolute_offsets_and_small_packets() -> Result<(), Error> {
        assert!(validate_age(40 * SECOND, 10 * SECOND, false).is_err());
        assert!(matches!(
            validate_age(9 * SECOND, 10 * SECOND, false),
            Err(Error::ReplayTiming(Fault::AudioAge(SECOND)))
        ));
        let mut clock = Clock::default();
        for n in 0..100_000 {
            let time = SECOND + n * 25_005;
            clock.align(time, 120)?;
            assert!((ticks(clock.frames)? - time + SECOND - 25_000).abs() < 11_000);
        }
        Ok(())
    }

    #[test]
    fn only_playback_accepts_render_ahead_within_the_clock_tolerance() -> Result<(), Error> {
        let packet = SECOND + 100_201;
        assert!(validate_age(packet, SECOND, false).is_err());
        validate_age(packet, SECOND, true)?;
        validate_age(SECOND + 400_000, SECOND, true)?;
        assert!(validate_age(SECOND + 400_001, SECOND, true).is_err());
        assert!(validate_age(SECOND, SECOND + 2_500_001, true).is_err());
        Ok(())
    }

    #[test]
    fn resampling_preserves_channel_order_and_endpoints() {
        let data = [[i16::MIN, i16::MAX], [0, 0], [i16::MAX, i16::MIN]];
        assert_eq!(interpolate(&data, 0, 4), data[0]);
        assert_eq!(interpolate(&data, 3, 4), data[2]);
        assert_eq!(interpolate(&data, 1, 5), [-16384, 16383]);
    }

    #[test]
    #[ignore = "requires fresh explicit consent for both the default microphone and desktop Discord"]
    fn private_inputs_in_memory_only() -> Result<(), Error> {
        use crate::{identity::Process, wasapi};
        use std::{
            env,
            ffi::OsString,
            thread,
            time::{Duration, Instant},
        };
        if env::var_os("KERWHAM_M2_INPUT_TEST") != Some(OsString::from("allow-mic-and-discord")) {
            println!("Skipped private input check. No opt-in.");
            return Ok(());
        }
        let _mta = crate::initialize()?;
        let id = wasapi::default_microphone()?;
        assert!(wasapi::microphones()?.iter().any(|(item, _)| *item == id));
        let discord = Process::discord(std::process::id())?;
        let mut units = [0; 3];
        let mut scratch = vec![0i16; 24_000];
        println!("Short local microphone and desktop Discord check active.");
        let mut streams = [
            Stream::open(Source::Discord, Input::process(discord.pid())?)?,
            Stream::open(Source::Microphone, Input::microphone(&id)?)?,
        ];
        for stream in &mut streams {
            stream.start()?;
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if discord.exited()? {
                return Err(Error::Identity);
            }
            for s in &mut streams {
                s.pump(&mut scratch, None, |track, _, _, _| {
                    let Track::Audio(source) = track else {
                        return Err(Error::NoAudio);
                    };
                    units[source as usize] += 1;
                    Ok(())
                })?;
            }
            thread::sleep(Duration::from_millis(1));
        }
        drop(streams);
        println!("Inputs stopped. AAC units by slot {units:?}.");
        assert!(units[0] == 0 && units[1] >= 110 && units[2] >= 110);
        Ok(())
    }
}
