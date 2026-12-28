//! Derive F8 and F9 mixes from the same clock-corrected stereo PCM that
//! feeds the independent AAC encoders. No device or new consent lives here.
use super::{Error, RATE, SECOND, Source, Track, aac, encode};
use std::collections::VecDeque;

use crate::settings::{AudioSettings, MAX_VOLUME};

/// Percent of each equal-weight contribution. None excludes that source.
pub(crate) type Levels = [Option<u8>; Source::ALL.len()];

/// A full-level original can play directly only if it is first in the file.
/// Excluding every recorded source still needs a silent default track.
pub(crate) fn mix_sources(base: [bool; 3], audio: &AudioSettings) -> Option<Levels> {
    let enabled = audio.enabled(base);
    let first = enabled.iter().position(|&on| on)?;
    let mut levels = Source::ALL.map(|s| {
        if !enabled[s as usize] {
            return None;
        }
        match s {
            Source::Game => audio.game.mix.then_some(audio.game.volume),
            Source::Microphone => audio.microphone.mix.then_some(audio.microphone.volume),
            Source::Discord => audio.discord.mix.then_some(audio.discord.volume),
            Source::App1 | Source::App2 => audio.active(s).filter(|a| a.mix).map(|a| a.volume),
        }
        .filter(|&level| level != 0)
    });
    match levels.iter().flatten().count() {
        // Use one recorded clock for a silent default when every source was excluded.
        0 => levels[first] = Some(0),
        1 if levels[first] == Some(100) => return None,
        _ => {}
    }
    Some(levels)
}

// 10 complete blocks plus the input's unfinished block fit within 250 ms.
const FRAMES: usize = 1024;
const CAPACITY: usize = 10 * FRAMES;

// Leave about 1 dB of sample headroom before AAC on boosted mixes. Inspect
// only the block we already need for encoding. Both channels share one gain.
const CEILING: i32 = 29_200;
const RELEASE_STEP: f64 = 1.0 / (RATE / 5) as f64;

struct Limiter {
    gain: f64,
}

impl Limiter {
    fn apply(&mut self, frames: &[[i32; 2]; FRAMES], output: &mut [i16; 2048]) {
        let peak = frames.iter().flatten().fold(CEILING, |p, v| p.max(v.abs()));
        let target = f64::from(CEILING) / f64::from(peak);
        // Ramp down before the first overload if there is room. Release
        // gradually across blocks, never exceeding this block's safe gain.
        let attack = if target < self.gain {
            frames
                .iter()
                .take_while(|pair| {
                    pair.iter()
                        .all(|v| f64::from(v.abs()) * self.gain <= f64::from(CEILING))
                })
                .count()
        } else {
            0
        };
        let initial = self.gain;
        for (i, (pair, out)) in frames.iter().zip(output.as_chunks_mut::<2>().0).enumerate() {
            self.gain = if i < attack {
                initial + (target - initial) * (i + 1) as f64 / attack as f64
            } else {
                (self.gain + RELEASE_STEP).min(target)
            };
            *out = pair.map(|v| (f64::from(v) * self.gain).round() as i16);
        }
    }
}

struct Input {
    source: Source,
    level: i32,
    first: Option<i64>,
    frames: VecDeque<[i16; 2]>,
}

struct Alignment {
    inputs: Vec<Input>,
    // Reserved app lanes have a clock but no signal before discovery.
    reserved: [bool; Source::ALL.len()],
    origin: Option<i64>,
    limiter: Option<Limiter>,
}

impl Alignment {
    fn new(levels: Levels) -> Result<Self, Error> {
        if levels.iter().flatten().any(|&level| level > MAX_VOLUME) {
            return Err(Error::NoAudio);
        }
        let inputs: Vec<_> = Source::ALL
            .into_iter()
            .filter_map(|source| {
                Some(Input {
                    source,
                    level: i32::from(levels[source as usize]?),
                    first: None,
                    frames: VecDeque::with_capacity(CAPACITY),
                })
            })
            .collect();
        if inputs.is_empty() {
            return Err(Error::NoAudio);
        }
        Ok(Self {
            inputs,
            reserved: [false; Source::ALL.len()],
            origin: None,
            limiter: levels
                .iter()
                .flatten()
                .any(|&level| level > 100)
                .then_some(Limiter { gain: 1.0 }),
        })
    }

    // Match the latest origin once. Thereafter, each input supplies contiguous
    // resampled frames at 48 kHz. Never pad a late or missing input with silence.
    fn align(&mut self) -> Result<(), Error> {
        let Some(start) = self
            .inputs
            .iter()
            .map(|i| i.first)
            .try_fold(0, |a, b| Some(a.max(b?)))
        else {
            return Ok(());
        };
        let mut skips = [0; Source::ALL.len()];
        for (input, skip) in self.inputs.iter().zip(&mut skips) {
            let ticks = start - input.first.ok_or(Error::Clock)?;
            *skip = usize::try_from(
                (i128::from(ticks) * i128::from(RATE) + i128::from(SECOND / 2))
                    / i128::from(SECOND),
            )
            .map_err(|_| Error::MixSkew)?;
            if *skip > CAPACITY {
                return Err(Error::MixSkew);
            }
            if *skip > input.frames.len() {
                return Ok(());
            }
        }
        for (input, skip) in self.inputs.iter_mut().zip(skips) {
            input.frames.drain(..skip);
        }
        self.origin = Some(start);
        Ok(())
    }

    fn push(
        &mut self,
        source: Source,
        first: i64,
        pcm: &[i16; 2048],
        output: &mut [i16; 2048],
    ) -> Result<Option<i64>, Error> {
        let Some(input) = self.inputs.iter_mut().find(|i| i.source == source) else {
            return Ok(None);
        };
        if first <= 0 || *input.first.get_or_insert(first) != first {
            return Err(Error::Clock);
        }
        if input.frames.len() > CAPACITY - FRAMES {
            return Err(Error::MixSkew);
        }
        input.frames.extend(pcm.as_chunks::<2>().0.iter().copied());
        if self.origin.is_none() {
            self.align()?;
        }
        if self.origin.is_none() || self.inputs.iter().any(|i| i.frames.len() < FRAMES) {
            return Ok(None);
        }
        // Only one input gained one block. At most one block can be ready.
        // Five full-scale inputs at 200% sum to at most 32,768,000 in
        // magnitude. Stay wide through averaging and limiting.
        let count = self
            .inputs
            .iter()
            .filter(|i| !self.reserved[i.source as usize])
            .count()
            .max(1) as i32;
        let mut frames = [[0i32; 2]; FRAMES];
        for pair in &mut frames {
            let mut sum = [0i32; 2];
            for input in &mut self.inputs {
                let frame = input.frames.pop_front().ok_or(Error::MixSkew)?;
                sum[0] += i32::from(frame[0]) * input.level;
                sum[1] += i32::from(frame[1]) * input.level;
            }
            *pair = sum.map(|value| value / (count * 100));
        }
        if let Some(limiter) = &mut self.limiter {
            limiter.apply(&frames, output);
        } else {
            // At or below unity the weighted average fits PCM16 exactly.
            for (dst, &sample) in output.iter_mut().zip(frames.iter().flatten()) {
                *dst = sample as i16;
            }
        }
        Ok(self.origin)
    }
}

struct Bus {
    track: Track,
    alignment: Alignment,
    encoder: aac::Encoder,
}

/// Same MTA and lifetime as the contributing pipelines. Drop partial PCM
/// and encoders on every generation change, including a privacy stop.
pub(crate) struct Mixer {
    buses: Vec<Bus>,
    shared: bool,
}

impl Mixer {
    pub(crate) fn reserve_apps(&mut self) {
        for bus in &mut self.buses {
            for source in Source::AUTOMATIC {
                bus.alignment.reserved[source as usize] = true;
            }
        }
    }

    pub(crate) fn assign_app(&mut self, source: Source) {
        for bus in &mut self.buses {
            bus.alignment.reserved[source as usize] = false;
        }
    }

    #[cfg(test)]
    pub(crate) fn new(levels: Levels) -> Result<Self, Error> {
        Self::for_saves(Some(levels), None)?.ok_or(Error::NoAudio)
    }

    pub(crate) fn for_saves(
        playback: Option<Levels>,
        sound: Option<Levels>,
    ) -> Result<Option<Self>, Error> {
        if playback.is_none() && sound.is_none() {
            return Ok(None);
        }
        // Identical mixes share alignment and one AAC encoder. The replay
        // index still gives F9 its own short retention window and cutoff.
        let shared = playback == sound;
        let mut buses = Vec::with_capacity(2);
        for (track, levels) in [
            (Track::Mix, playback),
            (Track::SoundMix, sound.filter(|_| !shared)),
        ] {
            if let Some(levels) = levels {
                buses.push(Bus {
                    track,
                    alignment: Alignment::new(levels)?,
                    encoder: aac::Encoder::playback()?,
                });
            }
        }
        Ok(Some(Self { buses, shared }))
    }

    pub(crate) fn push(
        &mut self,
        source: Source,
        origin: i64,
        pcm: &[i16; 2048],
        emit: &mut impl FnMut(Track, i64, i64, &[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut mixed = [0; 2048];
        for bus in &mut self.buses {
            if let Some(start) = bus.alignment.push(source, origin, pcm, &mut mixed)? {
                encode(
                    &mut bus.encoder,
                    bus.track,
                    start,
                    &mixed,
                    &mut |track, pts, duration, data| {
                        emit(track, pts, duration, data)?;
                        if self.shared {
                            emit(Track::SoundMix, pts, duration, data)?;
                        }
                        Ok(())
                    },
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_silent_lanes_do_not_attenuate_game_audio() -> Result<(), Error> {
        let mut alignment = Alignment::new([Some(100), None, Some(100), Some(100), Some(100)])?;
        alignment.reserved = [false, false, true, true, true];
        let mut out = [0; 2048];
        for count in 0..=3 {
            alignment.push(Source::Game, SECOND, &[12000; 2048], &mut out)?;
            for source in Source::AUTOMATIC {
                alignment.push(source, SECOND, &[0; 2048], &mut out)?;
            }
            assert_eq!(out, [12000 / (count + 1) as i16; 2048]);
            if count < 3 {
                alignment.reserved[2 + count] = false;
            }
        }
        Ok(())
    }

    #[test]
    fn application_mix_uses_saved_levels_without_changing_the_originals() -> Result<(), Error> {
        use crate::{
            identity::Application,
            settings::{AppTrack, Permission},
        };
        let mut apps = AudioSettings::default();
        let mut app = AppTrack::selected(Application::fixture("Radio.exe")?);
        app.volume = 25;
        apps.slots[1] = Some(app.clone());
        assert_eq!(mix_sources([true, false, false], &apps), None);
        let mut output = [100; 2048];
        let samples = [-12000; 2048];
        for (include, level, expected) in [
            (false, 25, 0),
            (true, 25, -3000),
            (true, 0, 0),
            (true, 200, -24000),
        ] {
            app.mix = include;
            app.volume = level;
            apps.slots[1] = Some(app.clone());
            let mix = mix_sources([false; 3], &apps).ok_or(Error::NoAudio)?;
            let mut align = Alignment::new(mix)?;
            assert_eq!(
                align.push(Source::App2, SECOND, &samples, &mut output)?,
                Some(SECOND)
            );
            assert_eq!(output, [expected; 2048]);
            assert_eq!(samples, [-12000; 2048]);
        }
        app.volume = 100;
        apps.slots[1] = Some(app.clone());
        assert_eq!(mix_sources([false; 3], &apps), None);
        assert_eq!(
            mix_sources([false, false, true], &apps),
            Some([None, None, None, None, Some(100)])
        );
        app.permission = Permission::Off;
        apps.slots[1] = Some(app);
        assert_eq!(mix_sources([false; 3], &apps), None);
        assert!(Alignment::new([Some(201); 5]).is_err());
        Ok(())
    }

    #[test]
    fn mix_membership_never_enables_a_device_or_duplicates_one_track() {
        for mask in 0..8 {
            let enabled = std::array::from_fn(|i| mask & (1 << i) != 0);
            let mut audio = AudioSettings::default();
            assert_eq!(
                mix_sources(enabled, &audio),
                match mask {
                    3 | 7 => Some([Some(100), Some(100), None, None, None]),
                    4 => Some([None, None, Some(0), None, None]),
                    _ => None,
                }
            );
            audio.discord.mix = true;
            assert_eq!(
                mix_sources(enabled, &audio),
                matches!(mask, 3 | 5 | 6 | 7).then_some(std::array::from_fn(|i| (mask & (1 << i)
                    != 0)
                    .then_some(100)))
            );
        }
    }

    #[test]
    fn limiter_links_stereo_and_recovers_without_flattening_quiet_audio() -> Result<(), Error> {
        let mut align = Alignment::new([None, Some(200), None, None, None])?;
        let mut output = [0; 2048];
        let quiet = [8000; 2048];
        let mut send = |pcm: &[i16; 2048], out: &mut [i16; 2048]| {
            align.push(Source::Microphone, SECOND, pcm, out)
        };
        send(&quiet, &mut output)?;
        assert_eq!(output, [16000; 2048]);
        let mut pulse = quiet;
        pulse[2046] = 16384;
        pulse[2047] = i16::MIN;
        send(&pulse, &mut output)?;
        assert!(output[0] > output[2044]);
        assert_eq!(&output[2046..], &[14600, -29200]);
        for _ in 0..6 {
            send(&quiet, &mut output)?;
            assert!(output.windows(2).all(|s| (0..=2).contains(&(s[1] - s[0]))));
        }
        assert_eq!(output[2047], 16000);
        Ok(())
    }

    #[test]
    fn boosted_full_scale_inputs_never_wrap_or_clip() -> Result<(), Error> {
        let mut align = Alignment::new([Some(MAX_VOLUME); 5])?;
        let pcm = std::array::from_fn(|i| if i % 2 == 0 { i16::MAX } else { i16::MIN });
        let mut output = [0; 2048];
        for source in Source::ALL {
            let time = align.push(source, SECOND, &pcm, &mut output)?;
            assert_eq!(time, (source == Source::App2).then_some(SECOND));
        }
        for pair in output.as_chunks::<2>().0 {
            assert_eq!(*pair, [29199, -29200]);
        }
        Ok(())
    }

    #[test]
    fn staggered_origins_align_stereo_once_and_ignore_unselected_discord() -> Result<(), Error> {
        let mut align = Alignment::new([Some(100), Some(100), None, None, None])?;
        let mut output = [0; 2048];
        let game = std::array::from_fn(|i| (i as i16) * 2);
        let voice = [600; 2048];
        let start = SECOND + 30_000; // 3 ms = 144 stereo frames
        assert_eq!(
            align.push(Source::Microphone, start, &voice, &mut output)?,
            None
        );
        assert_eq!(
            align.push(Source::Discord, SECOND, &[i16::MAX; 2048], &mut output)?,
            None
        );
        assert_eq!(align.push(Source::Game, SECOND, &game, &mut output)?, None);
        for _ in 0..3 {
            assert_eq!(
                align.push(Source::Game, SECOND, &game, &mut output)?,
                Some(start)
            );
            for (i, value) in output.iter().enumerate() {
                assert_eq!(*value, ((i + 288) % 2048) as i16 + 300);
            }
            assert_eq!(
                align.push(Source::Microphone, start, &voice, &mut output)?,
                None
            );
        }
        Ok(())
    }

    #[test]
    fn peak_bounds_and_stalled_source_do_not_wrap_or_grow() -> Result<(), Error> {
        let mut align = Alignment::new([Some(100); 5])?;
        let mut output = [0; 2048];
        for peak in [i16::MIN, i16::MAX] {
            for source in Source::ALL {
                let time = align.push(source, SECOND, &[peak; 2048], &mut output)?;
                assert_eq!(time, (source == Source::App2).then_some(SECOND));
            }
            assert_eq!(output, [peak; 2048]);
        }
        for _ in 0..CAPACITY / FRAMES {
            assert!(
                align
                    .push(Source::Game, SECOND, &[0; 2048], &mut output)?
                    .is_none()
            );
        }
        assert!(matches!(
            align.push(Source::Game, SECOND, &[0; 2048], &mut output),
            Err(Error::MixSkew)
        ));
        Ok(())
    }
}
