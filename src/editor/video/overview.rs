//! Twelve representative images plus one peak envelope per original.
//! The single timeline job runs tools sequentially. Scratch memory for a
//! 10-minute track is one bin (under 57 KiB), independent of channel count.

use super::{Clip, Error, Job, Result, input, video_output};
use crate::Tool;
use std::{ffi::OsString, io::Read, sync::Arc};

const STRIP_BYTES: usize = 1152 * 54 * 4;
const BINS: usize = 2048;

pub(crate) struct Overview {
    /// Twelve 96 × 54 BGRA thumbnails, left to right in a single bitmap.
    pub strip: Arc<[u8]>,
    /// Linear peak over both channels. The bins share the full clip timeline.
    pub waves: Vec<Vec<u8>>,
}

pub(super) fn build(clip: &Clip, job: &Job, cache: &super::scrub::Cache) -> Result<Overview> {
    let strip = if clip.media.video.is_empty() {
        Arc::default()
    } else {
        // Make the whole timeline available before processing the audio tracks.
        let images: Arc<[u8]> = thumbnails(clip, job)?.into();
        cache
            .strip
            .set(Arc::clone(&images))
            .map_err(|_| Error::Worker)?;
        images
    };
    let mut waves = Vec::new();
    for track in &clip.media.audio {
        job.check()?;
        let mut args = input(clip, &[])?;
        // Preserve source offsets. Keep silence before late tracks and after
        // short tracks in the same bins that the video ruler uses.
        let samples = usize::try_from((clip.media.duration_us * 48 + 999) / 1000)
            .map_err(|_| Error::Worker)?;
        let filter = format!(
            "aresample=48000:async=1:first_pts=0:min_hard_comp=0.00001,\
             aformat=sample_fmts=fltp:channel_layouts=stereo,\
             apad=whole_len={samples},atrim=end_sample={samples}"
        );
        args.extend(
            [
                "-map",
                &format!("0:a:{}", track.audio_index),
                "-vn",
                "-sn",
                "-dn",
                "-af",
                &filter,
                "-ac",
                "2",
                "-f",
                "s16le",
                "pipe:1",
            ]
            .map(OsString::from),
        );
        waves.push(job.stream(&args, move |stdout| peaks(stdout, samples))?);
    }
    Ok(Overview { strip, waves })
}

fn thumbnails(clip: &Clip, job: &Job) -> Result<Vec<u8>> {
    let duration = clip.media.duration_us;
    // Prefer keyframes for early coverage of the full timeline. For short
    // clips with too few independent pictures retain all source samples.
    let mut args = if duration > 24_000_000
        || clip
            .media
            .video
            .iter()
            .filter(|f| f.independent)
            .take(4)
            .count()
            == 4
    {
        input(clip, &["-skip_frame".into(), "nokey".into()])?
    } else {
        input(clip, &[])?
    };
    args.extend(["-frames:v".into(), "1".into()]);
    video_output(
        &mut args,
        &format!(
            "fps=12000000/{duration}:round=up:start_time=0,\
             scale=96:54:force_original_aspect_ratio=decrease:reset_sar=1:flags=fast_bilinear,\
             pad=96:54:(ow-iw)/2:(oh-ih)/2,tpad=stop_mode=clone:stop=12,tile=12x1"
        ),
        "bgra",
    );
    let strip = job.run(Tool::Ffmpeg, &args, STRIP_BYTES)?;
    if strip.len() != STRIP_BYTES {
        return Err(Error::Invalid("Could not read the video timeline."));
    }
    Ok(strip)
}

fn peaks(mut stereo: impl Read, samples: usize) -> Result<Vec<u8>> {
    let mut peaks = Vec::with_capacity(BINS);
    let mut buf = vec![0; samples.div_ceil(BINS) * 4];
    let mut start = 0;
    for i in 1..=BINS {
        let end = i * samples / BINS;
        let bin = &mut buf[..(end - start) * 4];
        stereo.read_exact(bin)?;
        let peak = bin
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| i16::from_le_bytes(pair).unsigned_abs())
            .max()
            .unwrap_or(0);
        peaks.push((peak / 128).min(255) as u8);
        start = end;
    }
    Ok(peaks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_peak_preserves_silence_and_partial_final_bin() -> Result<()> {
        let mut data = vec![0; (BINS + 1) * 4];
        data[4..6].copy_from_slice(&i16::MIN.to_le_bytes());
        data[BINS * 4 + 2..].copy_from_slice(&16384_i16.to_le_bytes());
        let result = peaks(data.as_slice(), BINS + 1)?;
        assert_eq!(result.len(), BINS);
        assert_eq!(result[1], 255);
        assert_eq!(result[BINS - 1], 128);
        assert_eq!(result.iter().filter(|&&x| x != 0).count(), 2);
        assert!(peaks(&data[..4], BINS + 1).is_err());
        Ok(())
    }
}
