//! One Annex B access unit in, one length-prefixed AVC sample out.
//! Only a single immutable SPS/PPS pair is supported for this fixed SDR proof.
use crate::Error;
const INVALID: Error = Error::Avc;
const MAX_SAMPLE: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Avc {
    sps: Vec<u8>,
    pps: Vec<u8>,
    started: bool,
}
fn parameter_set(stored: &mut Vec<u8>, nal: &[u8], started: bool) -> Result<(), Error> {
    if nal.len() > u16::MAX as usize || nal.len() < 2 {
        return Err(INVALID);
    }
    if stored.is_empty() && !started {
        stored.extend_from_slice(nal);
    }
    if stored != nal {
        return Err(INVALID);
    }
    Ok(())
}
impl Avc {
    pub(crate) fn config(&self) -> Result<Vec<u8>, Error> {
        let &[_, profile, compatibility, level, ..] = self.sps.as_slice() else {
            return Err(INVALID);
        };
        if self.pps.is_empty() {
            return Err(INVALID);
        }
        let mut data = vec![1, profile, compatibility, level, 255, 225];
        data.extend_from_slice(
            &u16::try_from(self.sps.len())
                .map_err(|_| INVALID)?
                .to_be_bytes(),
        );
        data.extend_from_slice(&self.sps);
        data.push(1);
        data.extend_from_slice(
            &u16::try_from(self.pps.len())
                .map_err(|_| INVALID)?
                .to_be_bytes(),
        );
        data.extend_from_slice(&self.pps);
        Ok(data)
    }

    /// Reuse the scratch buffer only after av_write_frame returns.
    pub(crate) fn convert(&mut self, bytes: &[u8], sample: &mut Vec<u8>) -> Result<bool, Error> {
        sample.clear();
        if bytes.len() > MAX_SAMPLE {
            return Err(INVALID);
        }
        let mut prefixes = bytes
            .windows(3)
            .enumerate()
            .filter_map(|(i, b)| (b == [0, 0, 1]).then_some(i))
            .peekable();
        let first = prefixes.peek().copied().ok_or(INVALID)?;
        if bytes[..first].iter().any(|b| *b != 0) {
            return Err(INVALID);
        }
        let mut idr = None;
        while let Some(i) = prefixes.next() {
            let next = prefixes.peek().copied().unwrap_or(bytes.len());
            let mut nal = bytes.get(i + 3..next).ok_or(INVALID)?;
            while let Some((&0, rest)) = nal.split_last() {
                nal = rest;
            }
            let header = *nal.first().ok_or(INVALID)?;
            if header & 128 != 0 {
                return Err(INVALID);
            }
            let kind = header & 31;
            match kind {
                7 => {
                    parameter_set(&mut self.sps, nal, self.started)?;
                    continue;
                }
                8 => {
                    parameter_set(&mut self.pps, nal, self.started)?;
                    continue;
                }
                1 | 5 => {
                    let refresh = kind == 5;
                    if nal.len() < 2 || idr.replace(refresh).is_some_and(|was| was != refresh) {
                        return Err(INVALID);
                    }
                }
                6 | 9..=12 => {}
                _ => return Err(INVALID),
            }
            let needed = sample.len() + 4 + nal.len();
            if needed > MAX_SAMPLE {
                return Err(INVALID);
            }
            // A three-byte start code becomes a four-byte length. Grow for
            // the converted size and never double past the staging budget.
            if needed > sample.capacity() {
                sample
                    .try_reserve_exact(needed.next_power_of_two() - sample.len())
                    .map_err(|_| INVALID)?;
            }
            sample.extend_from_slice(&u32::try_from(nal.len()).map_err(|_| INVALID)?.to_be_bytes());
            sample.extend_from_slice(nal);
        }
        let idr = idr.ok_or(INVALID)?;
        if !self.started && (!idr || self.sps.len() < 4 || self.pps.is_empty()) {
            return Err(INVALID);
        }
        self.started = true;
        Ok(idr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const START: &[u8] = &[
        0, 0, 0, 1, 103, 100, 0, 42, 0, 0, 1, 104, 8, 0, 0, 1, 101, 32,
    ];
    #[test]
    fn extracts_config_and_rejects_parameter_changes() -> Result<(), Error> {
        let mut avc = Avc::default();
        let mut sample = Vec::new();
        assert!(avc.convert(START, &mut sample)?);
        assert_eq!(sample, [0, 0, 0, 2, 101, 32]);
        assert_eq!(
            avc.config()?,
            [
                1, 100, 0, 42, 255, 225, 0, 4, 103, 100, 0, 42, 1, 0, 2, 104, 8
            ]
        );
        assert!(!avc.convert(&[0, 0, 1, 65, 5], &mut sample)?);
        assert!(
            avc.convert(&[0, 0, 1, 104, 3, 0, 0, 1, 65, 5], &mut sample)
                .is_err()
        );
        Ok(())
    }
    #[test]
    fn large_keyframes_grow_once_per_size_class_within_the_staging_budget() -> Result<(), Error> {
        let mut avc = Avc::default();
        let mut sample = Vec::with_capacity(64 * 1024);
        avc.convert(START, &mut sample)?;
        assert_eq!(sample.capacity(), 64 * 1024);
        let mut keyframe = vec![0, 0, 1, 101];
        keyframe.resize(100_000, 42);
        assert!(avc.convert(&keyframe, &mut sample)?);
        assert_eq!(sample.capacity(), 128 * 1024);
        assert_eq!(&sample[4..], &keyframe[3..]);
        avc.convert(START, &mut sample)?;
        assert_eq!(sample.capacity(), 128 * 1024);
        keyframe.resize(MAX_SAMPLE - 1, 42);
        assert!(avc.convert(&keyframe, &mut sample)?);
        assert_eq!((sample.len(), sample.capacity()), (MAX_SAMPLE, MAX_SAMPLE));
        keyframe.push(42);
        assert!(avc.convert(&keyframe, &mut sample).is_err());
        assert_eq!(sample.capacity(), MAX_SAMPLE);
        Ok(())
    }
    #[test]
    fn rejects_truncation_missing_configuration_and_non_idr_start() {
        for end in 0..START.len() {
            assert!(
                Avc::default()
                    .convert(&START[..end], &mut Vec::new())
                    .is_err()
            );
        }
        for bad in [
            &[0, 0, 1, 101, 32][..],
            &[0, 0, 1, 1, 12],
            &[0, 0, 1, 0, 0, 1],
            &[0, 0, 1, 255],
        ] {
            assert!(Avc::default().convert(bad, &mut Vec::new()).is_err());
        }
        let mut predictive = START.to_vec();
        predictive[16] = 65;
        assert!(
            Avc::default()
                .convert(&predictive, &mut Vec::new())
                .is_err()
        );
    }
}
