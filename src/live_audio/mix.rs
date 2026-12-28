//! Derive one playback track from the same clock-corrected stereo PCM that
//! feeds the independent AAC encoders. No device or new consent lives here.
use super::{Error, RATE, SECOND, Source, Track, aac, encode};
use std::collections::VecDeque;

/// No extra track for a single contributor. The mix preference can only
/// narrow the set of authorized inputs, never request another input.
pub(crate) fn mix_sources(mut enabled: [bool; 3], include_discord: bool) -> Option<[bool; 3]> {
    enabled[Source::Discord as usize] &= include_discord;
    (enabled.iter().filter(|&&on| on).count() >= 2).then_some(enabled)
}

// 10 complete blocks plus the input's unfinished block fit within 250 ms.
const FRAMES: usize = 1024;
const CAPACITY: usize = 10 * FRAMES;

struct Input {
    source: Source,
    first: Option<i64>,
    frames: VecDeque<[i16; 2]>,
}

struct Alignment {
    inputs: Vec<Input>,
    origin: Option<i64>,
}

impl Alignment {
    fn new(enabled: [bool; 3]) -> Result<Self, Error> {
        let inputs: Vec<_> = Source::BASE
            .into_iter()
            .filter(|s| enabled[*s as usize])
            .map(|source| Input {
                source,
                first: None,
                frames: VecDeque::with_capacity(CAPACITY),
            })
            .collect();
        if inputs.len() < 2 {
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
        let mut skips = [0; 3];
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
        // Equal weights bound even three coincident full-scale peaks. A silent
        // contributor keeps its weight so that the gain never pumps.
        let count = i32::try_from(self.inputs.len()).map_err(|_| Error::Size)?;
        for pair in output.as_chunks_mut::<2>().0 {
            let mut sum = [0i32; 2];
            for input in &mut self.inputs {
                let frame = input.frames.pop_front().ok_or(Error::MixSkew)?;
                sum[0] += i32::from(frame[0]);
                sum[1] += i32::from(frame[1]);
            }
            *pair = sum.map(|value| (value / count) as i16);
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
    pub(crate) fn new(enabled: [bool; 3]) -> Result<Self, Error> {
        Ok(Self {
            alignment: Alignment::new(enabled)?,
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
    fn mix_membership_never_enables_a_device_or_duplicates_one_track() {
        for mask in 0..8 {
            let enabled = std::array::from_fn(|i| mask & (1 << i) != 0);
            assert_eq!(
                mix_sources(enabled, false),
                (mask & 3 == 3).then_some([true, true, false])
            );
            assert_eq!(
                mix_sources(enabled, true),
                matches!(mask, 3 | 5 | 6 | 7).then_some(enabled)
            );
        }
    }

    #[test]
    fn staggered_origins_align_stereo_once_and_ignore_unselected_discord() -> Result<(), Error> {
        let mut align = Alignment::new([true, true, false])?;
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
        let mut align = Alignment::new([true; 3])?;
        let mut output = [0; 2048];
        for peak in [i16::MIN, i16::MAX] {
            for source in Source::BASE {
                let time = align.push(source, SECOND, &[peak; 2048], &mut output)?;
                assert_eq!(time, (source == Source::Discord).then_some(SECOND));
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
