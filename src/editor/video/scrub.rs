//! A bounded, read-only set of pictures for the moving playhead. The UI
//! reads only completed slots. It never waits for the producer or copies pixels.
use super::{Clip, Error, Job, Picture, Result, input, video_output};
use std::{
    io::Read,
    sync::{Arc, OnceLock},
};

pub(crate) const WIDTH: i32 = 256;
pub(crate) const HEIGHT: i32 = 144;
const MAX: usize = 600;
const BYTES: usize = (WIDTH * HEIGHT * 3) as usize;
const _: () = assert!(MAX * BYTES <= 64 * 1024 * 1024);

struct Slot {
    start: i64,
    image: OnceLock<Box<[u8]>>,
}

pub(crate) struct Cache {
    slots: Box<[Slot]>,
    pub(super) strip: OnceLock<Arc<[u8]>>,
}

impl Cache {
    pub(super) fn new(table: &[Picture]) -> Self {
        let count = table.len().min(MAX);
        let slots = (0..count)
            .map(|i| {
                // Same integer sampling rule as select below. The packet table
                // supplies each sample's actual time, including VFR input.
                let index = i * (table.len() - 1) / (count - 1).max(1);
                Slot {
                    start: table[index].start_us,
                    image: OnceLock::new(),
                }
            })
            .collect();
        Self {
            slots,
            strip: OnceLock::new(),
        }
    }

    pub fn strip(&self) -> Option<&[u8]> {
        self.strip.get().map(AsRef::as_ref)
    }

    pub(super) fn progress(&self) -> (bool, usize) {
        // Only the decoder installs slots, strictly in order. No wait on a
        // slot still being filled. A concurrent publication can be seen on
        // the next tick, and the UI never sees partially written pixels.
        let n = self.slots.partition_point(|s| s.image.get().is_some());
        (self.strip.get().is_some(), n)
    }

    /// Playback can use a lower resolution on a slow join, but the source
    /// frame must match. Sparse scrub slots may be on the far side of a cut.
    pub fn has_frame(&self, start_us: i64) -> bool {
        self.slots
            .binary_search_by_key(&start_us, |s| s.start)
            .is_ok_and(|i| self.slots[i].image.get().is_some())
    }

    pub fn at(&self, us: i64) -> Option<&[u8]> {
        let n = self.slots.partition_point(|s| s.start <= us);
        self.slots
            .get(n.saturating_sub(1))?
            .image
            .get()
            .map(AsRef::as_ref)
    }

    pub(super) fn build(self: Arc<Self>, clip: &Clip, job: &Job) -> Result<()> {
        let count = self.slots.len();
        if count == 0 {
            return Ok(());
        }
        let mut args = input(clip, &[])?;
        args.extend(["-frames:v".into(), count.to_string().into()]);
        let mut filter = String::new();
        if count < clip.media.video.len() {
            filter = format!(
                "select='eq(n,floor(selected_n*{}/{}))',",
                clip.media.video.len() - 1,
                count - 1
            );
        }
        filter.push_str(&format!(
            "scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=decrease:reset_sar=1:flags=fast_bilinear,pad={WIDTH}:{HEIGHT}:(ow-iw)/2:(oh-ih)/2"
        ));
        video_output(&mut args, &filter, "bgr24");
        job.stream(&args, move |mut pipe| {
            for slot in &self.slots {
                let mut bytes = vec![0; BYTES];
                pipe.read_exact(&mut bytes)?;
                slot.image.set(bytes.into()).map_err(|_| Error::Worker)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progressive_lookup_uses_source_times_and_caps_long_clips() -> Result<()> {
        let mut time = 0;
        let frames: Vec<_> = (0..36_000)
            .map(|i| {
                let start_us = time;
                time += if i % 2 == 0 { 10_000 } else { 23_333 };
                Picture {
                    start_us,
                    end_us: time,
                    independent: i % 60 == 0,
                }
            })
            .collect();
        assert!(Cache::new(&[]).at(0).is_none());
        assert_eq!(Cache::new(&frames[..1]).slots.len(), 1);
        let cache = Cache::new(&frames);
        assert_eq!(cache.progress(), (false, 0));
        assert_eq!(cache.slots.len(), MAX);
        assert!(cache.slots.len() * BYTES <= 64 * 1024 * 1024);
        assert_eq!(cache.slots[MAX - 1].start, frames[35_999].start_us);
        let at = cache.slots[1].start;
        cache.slots[0]
            .image
            .set(Box::new([1]))
            .map_err(|_| Error::Worker)?;
        assert_eq!(cache.at(at - 1), Some([1].as_slice()));
        assert!(cache.has_frame(0));
        assert!(!cache.has_frame(at - 1));
        assert!(!cache.has_frame(at));
        assert_eq!(cache.at(at), None);
        assert_eq!(cache.progress(), (false, 1));
        cache.strip.set(Arc::default()).map_err(|_| Error::Worker)?;
        assert_eq!(cache.progress(), (true, 1));
        cache.slots[1]
            .image
            .set(Box::new([2]))
            .map_err(|_| Error::Worker)?;
        assert_eq!(cache.at(at), Some([2].as_slice()));
        assert!(cache.has_frame(at));
        assert_eq!(cache.progress(), (true, 2));
        Ok(())
    }
}
