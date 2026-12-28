//! Resolve the same half-open selection for preview and export.
//!
//! Microseconds are relative to the start of the clip, including any silence
//! before a late source. Audio is mixed on one 48 kHz timeline.
//!
//! ```
//! use kerwham::edit::{Format, Frame, Media, Mode, Request, resolve};
//! let clip = Media {
//!     duration_us: 40_000,
//!     video: vec![Frame { start_us: 0, end_us: 40_000, independent: true }],
//!     audio: vec![],
//! };
//! let plan = resolve(&clip, &Request {
//!     start_us: 0, end_us: 40_000, cuts: vec![],
//!     mode: Mode::Fast, format: Format::Mp4, gains: vec![],
//! })?;
//! assert_eq!(plan.intervals[0].last, 1);
//! # Ok::<(), kerwham::edit::EditError>(())
//! ```

/// A complete picture in decode and presentation order.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// Presentation time, rounded to microseconds.
    pub start_us: i64,
    /// End of the sample, rounded to microseconds.
    pub end_us: i64,
    /// True only for an independently decodable start.
    pub independent: bool,
}

/// Audio in source stream order.
#[derive(Clone, Debug)]
pub struct Track {
    /// Zero-based audio stream ordinal in the file. A playback-only mix
    /// occupies ordinal zero when present and has no editing controls.
    pub audio_index: usize,
    /// Name shown by the source switch and gain control.
    pub label: String,
    /// First presentation time, excluding codec priming.
    pub start_us: i64,
    /// Ordered boundaries of consecutive full 48 kHz AAC packets, in samples.
    /// Leave empty for all other audio.
    pub aac_samples: Vec<i64>,
}

/// Inspection of the immutable input file.
#[derive(Clone, Debug)]
pub struct Media {
    /// End of selectable media on the clip timeline.
    pub duration_us: i64,
    /// Continuous video samples, or empty for an audio file.
    pub video: Vec<Frame>,
    /// Up to five separately selectable originals, excluding the playback mix.
    pub audio: Vec<Track>,
}

/// Treatment of selected pictures. Audio-only output ignores this setting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// Copy complete samples from independent starts.
    Fast,
    /// Re-encode the selected frames.
    Precise,
}

/// Stream layout requested for the copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    /// H.264, with a stereo AAC mix if any audio is selected.
    Mp4,
    /// AAC audio.
    M4a,
    /// Uncompressed PCM audio.
    Wav,
    /// MPEG Layer III audio.
    Mp3,
}

/// Maximum number of disjoint removals in an edit. Caps the number of
/// retained ranges, audio filter branches and video timestamp expressions.
pub const MAX_CUTS: usize = 32;

/// Editable controls, before snapping.
#[derive(Clone, Debug)]
pub struct Request {
    /// How to handle video.
    pub mode: Mode,
    /// Output stream layout.
    pub format: Format,
    /// Earliest allowed start.
    pub start_us: i64,
    /// Latest allowed end.
    pub end_us: i64,
    /// Removed half-open ranges in source microseconds, in increasing order.
    /// Merge overlapping or touching ranges before resolving the request.
    pub cuts: Vec<(i64, i64)>,
    /// Percent per source, from zero (mute) to 200.
    pub gains: Vec<u16>,
}

/// Effective clip boundaries. All ends are exclusive.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Interval {
    /// Displayed start on the original timeline.
    pub start_us: i64,
    /// Displayed end on the original timeline.
    pub end_us: i64,
    /// Index of first retained picture, or zero for audio alone.
    pub first: usize,
    /// Index just after the last retained picture, or zero for audio alone.
    pub last: usize,
    /// First retained sample on the common 48 kHz timeline.
    pub start_sample: i64,
    /// Sample just after the last retained sample.
    pub end_sample: i64,
}

/// Validated recipe for a single immutable source.
#[derive(Clone, Debug)]
pub struct Plan {
    /// Treatment of video.
    pub mode: Mode,
    /// Output stream layout.
    pub format: Format,
    /// One retained interval per gap between removals, including both ends.
    pub intervals: Vec<Interval>,
    /// Percent per input source, in stream order.
    pub gains: Vec<u16>,
    /// The only active source may be remuxed directly to M4A.
    pub copy_audio: bool,
}

/// Refusals shown before export starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditError {
    /// Invalid timing, overlap or source count.
    Media,
    /// Empty, reversed or out-of-bounds handles.
    Range,
    /// The number of separate removals exceeds [`MAX_CUTS`].
    TooManyCuts,
    /// A source is missing or a gain exceeds 200 percent.
    Gains,
    /// Cannot produce MP4 without pictures.
    NoVideo,
    /// Audio-only output requires a selected track.
    NoAudio,
    /// No complete samples remain.
    Empty,
    /// The interval has no suitable independent video start.
    NoRefresh,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Media => "This clip has unsupported timing or too many tracks.",
            Self::Range => "Keep the removed sections in order and inside the trim points.",
            Self::TooManyCuts => return write!(f,"A clip supports up to {MAX_CUTS} separate cuts. Restore a cut or join two sections."),
            Self::Gains => "Set each track level between 0 and 200 percent.",
            Self::NoVideo => "Choose an audio format for a clip without video.",
            Self::NoAudio => "Enable at least one audio track to extract sound.",
            Self::Empty => "Keep at least one complete frame or audio sample in every remaining section.",
            Self::NoRefresh => "No independent frame fits this range. Try Precise.",
        })
    }
}

impl std::error::Error for EditError {}

// The duration guard in resolve bounds all scaled values. Round each absolute
// boundary once, so fractional frame durations cannot accumulate timing drift.
fn sample(us: i64) -> i64 {
    (us * 48 + 500) / 1000
}

fn micros(sample: i64) -> i64 {
    (sample * 1000 + 24) / 48
}

fn audio_range(start: i64, end: i64) -> Result<Interval, EditError> {
    let first = sample(start);
    let last = sample(end);
    // Snap inward but accept an exact sample rounded to the nearest µs.
    let start_sample = first + i64::from(micros(first) < start);
    let end_sample = last - i64::from(micros(last) > end);
    if end_sample <= start_sample {
        return Err(EditError::Empty);
    }
    Ok(Interval {
        first: 0,
        last: 0,
        start_us: micros(start_sample),
        end_us: micros(end_sample),
        start_sample,
        end_sample,
    })
}

fn video_range(frames: &[Frame], mode: Mode, start: i64, end: i64) -> Result<Interval, EditError> {
    let last = frames.partition_point(|frame| frame.end_us <= end);
    let first = frames.partition_point(|frame| frame.start_us < start);
    if first >= last {
        return Err(EditError::Empty);
    }
    let first = match mode {
        Mode::Fast => {
            first
                + frames[first..last]
                    .iter()
                    .position(|frame| frame.independent)
                    .ok_or(EditError::NoRefresh)?
        }
        Mode::Precise => first,
    };
    let start_us = frames[first].start_us;
    let end_us = frames[last - 1].end_us;
    Ok(Interval {
        first,
        last,
        start_us,
        end_us,
        start_sample: sample(start_us),
        end_sample: sample(end_us),
    })
}

fn aligned_aac(media: &Media, gains: &[u16], ranges: &[Interval]) -> bool {
    let [range] = ranges else { return false };
    let mut active = media
        .audio
        .iter()
        .zip(gains)
        .filter(|(_, gain)| **gain != 0);
    let Some((track, 100)) = active.next() else {
        return false;
    };
    let boundaries = &track.aac_samples;
    active.next().is_none()
        && boundaries
            .windows(2)
            .all(|pair| pair[1].checked_sub(pair[0]) == Some(1024))
        && boundaries.binary_search(&range.start_sample).is_ok()
        && boundaries.binary_search(&range.end_sample).is_ok()
}

/// Snap each retained section independently, using absolute source times.
/// Reject the whole edit if any section would disappear at a frame, sample
/// or independent-start boundary.
///
/// # Errors
/// Returns a specific refusal for invalid source timing, controls or an empty
/// result after applying frame, independent-start or sample constraints.
pub fn resolve(media: &Media, request: &Request) -> Result<Plan, EditError> {
    if !(1..=i64::MAX / 1000).contains(&media.duration_us)
        || media.audio.len() > crate::Source::ALL.len()
        || media
            .video
            .iter()
            .any(|f| f.start_us < 0 || f.end_us <= f.start_us || f.end_us > media.duration_us)
        || media.video.windows(2).any(|w| w[0].end_us != w[1].start_us)
    {
        return Err(EditError::Media);
    }
    if request.gains.len() != media.audio.len() || request.gains.iter().any(|&gain| gain > 200) {
        return Err(EditError::Gains);
    }
    if request.format == Format::Mp4 {
        if media.video.is_empty() {
            return Err(EditError::NoVideo);
        }
    } else if request.gains.iter().all(|&gain| gain == 0) {
        return Err(EditError::NoAudio);
    }
    let (start, end) = (request.start_us, request.end_us);
    if start < 0 || start >= end || end > media.duration_us {
        return Err(EditError::Range);
    }
    let keep = |a, b| match request.format {
        Format::Mp4 => video_range(&media.video, request.mode, a, b),
        Format::M4a | Format::Wav | Format::Mp3 => audio_range(a, b),
    };
    if request.cuts.len() > MAX_CUTS {
        return Err(EditError::TooManyCuts);
    }
    let mut intervals = Vec::with_capacity(request.cuts.len() + 1);
    let mut next = start;
    for &(a, b) in &request.cuts {
        if !(next < a && a < b && b < end) {
            return Err(EditError::Range);
        }
        intervals.push(keep(next, a)?);
        next = b;
    }
    intervals.push(keep(next, end)?);
    Ok(Plan {
        mode: request.mode,
        format: request.format,
        copy_audio: request.format == Format::M4a && aligned_aac(media, &request.gains, &intervals),
        intervals,
        gains: request.gains.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> (Media, Request) {
        let video = (0..10)
            .map(|n| Frame {
                start_us: n * 100_000,
                end_us: (n + 1) * 100_000,
                independent: n % 3 == 0,
            })
            .collect();
        let media = Media {
            duration_us: 1_000_000,
            video,
            audio: vec![Track {
                audio_index: 0,
                label: "Game".into(),
                start_us: 0,
                aac_samples: vec![0, 1024, 2048],
            }],
        };
        let request = Request {
            mode: Mode::Fast,
            format: Format::Mp4,
            start_us: 1,
            end_us: 999_999,
            cuts: vec![(450_000, 500_000)],
            gains: vec![0],
        };
        (media, request)
    }

    #[test]
    fn each_side_snaps_inward_and_fast_never_keeps_preroll() -> Result<(), EditError> {
        let (media, mut request) = example();
        let plan = resolve(&media, &request)?;
        let ranges = |plan: Plan| {
            plan.intervals
                .into_iter()
                .map(|v| (v.first, v.last))
                .collect::<Vec<_>>()
        };
        assert_eq!(ranges(plan), [(3, 4), (6, 9)]);
        request.mode = Mode::Precise;
        let plan = resolve(&media, &request)?;
        assert_eq!(plan.intervals[1].start_sample, 24_000);
        assert_eq!(ranges(plan), [(1, 4), (5, 9)]);
        Ok(())
    }

    #[test]
    fn every_retained_section_needs_its_own_decodable_start() -> Result<(), EditError> {
        let (media, mut request) = example();
        request.start_us = 0;
        request.end_us = media.duration_us;
        request.cuts = vec![(199_999, 230_000), (501_000, 599_999), (710_000, 880_000)];
        let plan = resolve(&media, &request)?;
        let ranges: Vec<_> = plan.intervals.iter().map(|r| (r.first, r.last)).collect();
        assert_eq!(ranges, [(0, 1), (3, 5), (6, 7), (9, 10)]);
        request.cuts[0].1 = 301_000;
        assert_eq!(resolve(&media, &request).err(), Some(EditError::NoRefresh));
        request.mode = Mode::Precise;
        assert_eq!(resolve(&media, &request)?.intervals[1].first, 4);
        request.cuts[1].0 = 499_999;
        assert_eq!(resolve(&media, &request).err(), Some(EditError::Empty));
        Ok(())
    }

    #[test]
    fn ranges_must_be_disjoint_ordered_and_inside_both_trim_points() {
        let (media, mut request) = example();
        request.mode = Mode::Precise;
        for cuts in [
            [(400_000, 500_000), (200_000, 300_000)],
            [(200_000, 400_000), (300_000, 500_000)],
            [(200_000, 400_000), (400_000, 500_000)],
            [(200_000, 400_000), (600_000, 600_000)],
            [(200_000, 400_000), (700_000, 600_000)],
            [(200_000, 400_000), (600_000, 999_999)],
        ] {
            request.cuts = cuts.to_vec();
            assert_eq!(resolve(&media, &request).err(), Some(EditError::Range));
        }
    }

    #[test]
    fn maximum_cuts_on_the_sample_clock_do_not_accumulate_rounding() -> Result<(), EditError> {
        let (media, mut request) = example();
        request.format = Format::M4a;
        request.gains[0] = 100;
        request.start_us = 0;
        request.end_us = media.duration_us;
        request.cuts = (1..=MAX_CUTS as i64)
            .map(|i| (micros(i * 1_201), micros(i * 1_201 + 301)))
            .collect();
        let plan = resolve(&media, &request)?;
        assert!(!plan.copy_audio);
        assert_eq!(plan.intervals.len(), MAX_CUTS + 1);
        assert_eq!(
            plan.intervals
                .iter()
                .map(|r| r.end_sample - r.start_sample)
                .sum::<i64>(),
            48_000 - 301 * MAX_CUTS as i64
        );
        request.cuts.push((950_000, 990_000));
        assert_eq!(
            resolve(&media, &request).err(),
            Some(EditError::TooManyCuts)
        );
        Ok(())
    }

    #[test]
    fn refuse_unusable_cut_or_missing_track() {
        let (mut media, mut request) = example();
        request.cuts = vec![(300_000, 400_000)];
        assert_eq!(resolve(&media, &request).err(), Some(EditError::NoRefresh));
        request.cuts = vec![(1, 2)];
        assert_eq!(resolve(&media, &request).err(), Some(EditError::Range));
        request.cuts.clear();
        media.video.clear();
        assert_eq!(resolve(&media, &request).err(), Some(EditError::NoVideo));
        request.format = Format::Wav;
        assert_eq!(resolve(&media, &request).err(), Some(EditError::NoAudio));
        request.gains[0] = 201;
        assert_eq!(resolve(&media, &request).err(), Some(EditError::Gains));
        media.duration_us = i64::MAX;
        assert_eq!(resolve(&media, &request).err(), Some(EditError::Media));
    }

    #[test]
    fn app_gains_are_independent_and_the_playback_mix_has_no_control() -> Result<(), EditError> {
        let (mut media, mut request) = example();
        media.audio = [
            "Game",
            "Microphone",
            "Discord",
            "App 1 - Talk.exe",
            "App 2 - Call.exe",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, label)| Track {
            audio_index: i + 1,
            label: label.into(),
            ..media.audio[0].clone()
        })
        .collect();
        request.gains = vec![0, 50, 0, 125, 200];
        assert_eq!(resolve(&media, &request)?.gains, request.gains);
        request.gains[4] = 201;
        assert_eq!(resolve(&media, &request).err(), Some(EditError::Gains));
        request.gains[4] = 100;
        request.gains.insert(0, 100);
        assert_eq!(resolve(&media, &request).err(), Some(EditError::Gains));
        media.audio.push(media.audio[0].clone());
        assert_eq!(resolve(&media, &request).err(), Some(EditError::Media));
        Ok(())
    }

    #[test]
    fn audio_snaps_to_samples_and_only_unchanged_aac_can_copy() -> Result<(), EditError> {
        let (mut media, mut request) = example();
        request.gains[0] = 100;
        request.format = Format::M4a;
        request.cuts.clear();
        request.start_us = 1;
        request.end_us = 42_667;
        let trimmed = resolve(&media, &request)?;
        assert_eq!(
            (
                trimmed.intervals[0].start_sample,
                trimmed.intervals[0].end_sample
            ),
            (1, 2048)
        );
        assert!(!trimmed.copy_audio);
        request.start_us = 21_333;
        assert!(resolve(&media, &request)?.copy_audio);
        request.gains[0] = 99;
        assert!(!resolve(&media, &request)?.copy_audio);
        media.audio.push(media.audio[0].clone());
        request.gains = vec![100, 100];
        assert!(!resolve(&media, &request)?.copy_audio);
        request.gains[0] = 0;
        request.start_us = 0;
        request.cuts = vec![(100, 200)];
        assert!(!resolve(&media, &request)?.copy_audio);
        request.cuts.clear();
        media.audio[1].aac_samples.remove(1);
        assert!(!resolve(&media, &request)?.copy_audio);
        Ok(())
    }
}
