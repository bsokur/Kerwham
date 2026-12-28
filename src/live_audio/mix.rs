//! Derive one playback track from the same clock-corrected stereo PCM that
//! feeds the independent AAC encoders. No device or new consent lives here.
use super::{Error, RATE, SECOND, Source, Track, aac, encode};
use std::collections::VecDeque;

use crate::settings::Applications;

/// Percent of each equal-weight contribution. None excludes that source.
pub(crate) type Levels = [Option<u8>; Source::ALL.len()];

/// A full-level original can play directly only if it is first in the file.
/// Excluding every app must not make one of them audible by default.
pub(crate) fn mix_sources(
    base: [bool; 3],
    include_discord: bool,
    apps: &Applications,
) -> Option<Levels> {
    let enabled = apps.enabled(base);
    let first = enabled.iter().position(|&on| on)?;
    let mut levels = Source::ALL.map(|s| {
        if !enabled[s as usize] {
            return None;
        }
        match s {
            Source::Game | Source::Microphone => Some(100),
            Source::Discord => include_discord.then_some(apps.discord_volume),
            Source::App1 | Source::App2 => apps.active(s).filter(|a| a.mix).map(|a| a.volume),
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

struct Input {
    source: Source,
    level: i32,
    first: Option<i64>,
    frames: VecDeque<[i16; 2]>,
}

struct Alignment {
    inputs: Vec<Input>,
    origin: Option<i64>,
}

impl Alignment {
    fn new(levels: Levels) -> Result<Self, Error> {
        if levels.iter().flatten().any(|&level| level > 100) {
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
            origin: None,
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
        // Equal weights bound even five coincident full-scale peaks. A silent
        // contributor keeps its weight so that the gain never pumps.
        let count = i32::try_from(self.inputs.len()).map_err(|_| Error::Size)?;
        for pair in output.as_chunks_mut::<2>().0 {
            let mut sum = [0i32; 2];
            for input in &mut self.inputs {
                let frame = input.frames.pop_front().ok_or(Error::MixSkew)?;
                sum[0] += i32::from(frame[0]) * input.level;
                sum[1] += i32::from(frame[1]) * input.level;
            }
            *pair = sum.map(|value| (value / (count * 100)) as i16);
        }
        Ok(self.origin)
    }
}

/// Same MTA and lifetime as the contributing pipelines. Drop partial PCM
/// and the encoder on every generation change, including a privacy stop.
pub(crate) struct Mixer {
    alignment: Alignment,
    encoder: aac::Encoder,
}

impl Mixer {
    pub(crate) fn new(levels: Levels) -> Result<Self, Error> {
        Ok(Self {
            alignment: Alignment::new(levels)?,
            encoder: aac::Encoder::playback()?,
        })
    }

    pub(super) fn push(
        &mut self,
        source: Source,
        origin: i64,
        pcm: &[i16; 2048],
        emit: &mut impl FnMut(Track, i64, i64, &[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut mixed = [0; 2048];
        if let Some(start) = self.alignment.push(source, origin, pcm, &mut mixed)? {
            encode(&mut self.encoder, Track::Mix, start, &mixed, emit)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_mix_uses_saved_levels_without_changing_the_originals() -> Result<(), Error> {
        use crate::{
            identity::Application,
            settings::{AppTrack, Permission},
        };
        let mut apps = Applications::default();
        let mut app = AppTrack::selected(Application::fixture("Radio.exe")?);
        app.volume = 25;
        apps.slots[1] = Some(app.clone());
        assert_eq!(mix_sources([true, false, false], false, &apps), None);
        let mut output = [100; 2048];
        let samples = [-12000; 2048];
        for (include, level, expected) in [(false, 25, 0), (true, 25, -3000), (true, 0, 0)] {
            app.mix = include;
            app.volume = level;
            apps.slots[1] = Some(app.clone());
            let mix = mix_sources([false; 3], false, &apps).ok_or(Error::NoAudio)?;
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
        assert_eq!(mix_sources([false; 3], false, &apps), None);
        assert_eq!(
            mix_sources([false, false, true], false, &apps),
            Some([None, None, None, None, Some(100)])
        );
        app.permission = Permission::Off;
        apps.slots[1] = Some(app);
        assert_eq!(mix_sources([false; 3], false, &apps), None);
        assert!(Alignment::new([Some(101); 5]).is_err());
        Ok(())
    }

    #[test]
    fn mix_membership_never_enables_a_device_or_duplicates_one_track() {
        for mask in 0..8 {
            let enabled = std::array::from_fn(|i| mask & (1 << i) != 0);
            assert_eq!(
                mix_sources(enabled, false, &Applications::default()),
                match mask {
                    3 | 7 => Some([Some(100), Some(100), None, None, None]),
                    4 => Some([None, None, Some(0), None, None]),
                    _ => None,
                }
            );
            assert_eq!(
                mix_sources(enabled, true, &Applications::default()),
                matches!(mask, 3 | 5 | 6 | 7).then_some(std::array::from_fn(|i| (mask & (1 << i)
                    != 0)
                    .then_some(100)))
            );
        }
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
