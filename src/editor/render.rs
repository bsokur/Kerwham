//! Render the editor's resolved selection to a new copy. Paths are separate OS arguments.
//! Only checked stream ordinals and numbers from a resolved plan enter filter syntax.

use std::ffi::OsString;
use std::path::Path;

use kerwham::edit::{Format, Interval, MAX_CUTS, Media, Mode, Plan};

use crate::{Error, Job, Result, Tool, inspect};

#[cfg(test)]
mod tests;

const BAD_PLAN: &str = "Resolve the edit again before rendering.";
const BAD_OUTPUT: &str = "The rendered streams or duration failed verification. Try Precise.";
const CODECS: &str = "h264,aac,pcm_s16le,mp3,mp3float";

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

pub(super) fn demuxer(input: &Path) -> Result<&'static str> {
    match input
        .extension()
        .and_then(|x| x.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp4" | "m4a") => Ok("mov"),
        Some("wav") => Ok("wav"),
        Some("mp3") => Ok("mp3"),
        _ => Err(Error::Invalid("Unsupported input container.")),
    }
}

pub(super) fn input_args(container: &str, path: &Path) -> Vec<OsString> {
    let mut input = args(&[
        "-max_alloc",
        "67108864",
        "-max_streams",
        inspect::MAX_STREAMS,
        "-protocol_whitelist",
        "file",
        "-codec_whitelist",
        CODECS,
        "-f",
        container,
    ]);
    if container == "mov" {
        input.extend(args(&["-enable_drefs", "0", "-use_absolute_path", "0"]));
    }
    input.push("-i".into());
    input.push(path.into());
    input
}

fn duration_us(plan: &Plan) -> i64 {
    plan.intervals
        .iter()
        .map(|range| range.end_us - range.start_us)
        .sum()
}

fn frame_count(plan: &Plan) -> usize {
    plan.intervals
        .iter()
        .map(|range| range.last - range.first)
        .sum()
}

fn precise_video(
    media: &Media,
    plan: &Plan,
    filters: &mut Vec<String>,
    options: &mut Vec<OsString>,
) -> Result<()> {
    let ranges = &plan.intervals;
    let start = ranges.first().ok_or(Error::Invalid(BAD_PLAN))?.first;
    let end = ranges.last().ok_or(Error::Invalid(BAD_PLAN))?.last;
    // One video decode. select counts input pictures after trim (n), while
    // setpts counts survivors (N). Subtract each gap only after its join,
    // preserving the original variable frame durations within every range.
    let mut video = format!("[0:v:0]trim=start_frame={start}:end_frame={end}");
    if ranges.len() > 1 {
        let keep = ranges
            .iter()
            .map(|r| format!("between(n,{},{})", r.first - start, r.last - start - 1))
            .collect::<Vec<_>>()
            .join("+");
        video.push_str(&format!(",select='{keep}'"));
    }
    video.push_str(",settb=1/1000000,setpts='PTS-STARTPTS");
    let mut retained = 0;
    for pair in ranges.windows(2) {
        retained += pair[0].last - pair[0].first;
        let gap = pair[1].start_us - pair[0].end_us;
        video.push_str(&format!("-gte(N,{retained})*{gap}"));
    }
    video.push_str("'[video]");
    filters.push(video);
    // There is no next PTS to infer the last frame's duration from. The source
    // sample table, not the encoder's nominal rate, determines the retained end.
    let last = media
        .video
        .get(end.checked_sub(1).ok_or(Error::Invalid(BAD_PLAN))?)
        .ok_or(Error::Invalid(BAD_PLAN))?;
    let duration = last.end_us - last.start_us;
    let last_index = frame_count(plan)
        .checked_sub(1)
        .ok_or(Error::Invalid(BAD_PLAN))?;
    options.extend(args(&[
        "-map",
        "[video]",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "18",
        "-maxrate",
        "20M",
        "-bufsize",
        "40M",
        "-bf",
        "0",
        // Scene changes can otherwise be marked as sync samples without an
        // actual IDR. Keep Precise outputs eligible for a later Fast trim.
        "-sc_threshold",
        "0",
        "-forced-idr",
        "1",
        "-force_key_frames",
        "expr:gte(t,n_forced)",
        "-threads:v",
        "4",
        "-pix_fmt",
        "yuv420p",
        "-fps_mode",
        "passthrough",
        "-enc_time_base:v",
        "filter",
        "-video_track_timescale",
        "1000000",
        "-bsf:v",
        &format!("setts=duration='if(eq(N,{last_index}),{duration},DURATION)'"),
    ]));
    Ok(())
}

fn audio_trim(range: &Interval) -> String {
    format!(
        "atrim=start_sample={}:end_sample={},asetpts=N/SR/TB",
        range.start_sample, range.end_sample
    )
}

fn mixed_audio(
    plan: &Plan,
    selected: &[(usize, u16)],
    protect: bool,
    filters: &mut Vec<String>,
    options: &mut Vec<OsString>,
) -> Result<()> {
    let end = plan
        .intervals
        .last()
        .ok_or(Error::Invalid(BAD_PLAN))?
        .end_sample;
    let mut pads = String::new();
    for &(index, gain) in selected {
        // Keep original timestamps through resampling. first_pts inserts silence
        // before a late source. Bound the tail explicitly for shorter inputs.
        let pad = format!("[source{index}]");
        filters.push(format!(
            "[0:a:{index}]aresample=48000:async=1:first_pts=0:min_hard_comp=0.00001,\
             aformat=sample_fmts=fltp:channel_layouts=stereo,volume={gain}/100:precision=float,\
             apad=whole_len={end},atrim=end_sample={end}{pad}"
        ));
        pads.push_str(&pad);
    }
    let sum = format!(
        "{pads}amix=inputs={}:duration=shortest:normalize=0",
        selected.len()
    );
    // Gain and the unnormalized floating-point sum are linear. Limit *after*
    // trimming so an excluded transient cannot duck the retained audio.
    let joined = if let [only] = plan.intervals.as_slice() {
        format!("{sum},{}", audio_trim(only))
    } else {
        let count = plan.intervals.len();
        let mut split = format!("{sum},asplit={count}");
        let mut join = String::new();
        for i in 0..count {
            split.push_str(&format!("[part{i}]"));
            join.push_str(&format!("[kept{i}]"));
        }
        filters.push(split);
        for (i, range) in plan.intervals.iter().enumerate() {
            filters.push(format!("[part{i}]{}[kept{i}]", audio_trim(range)));
        }
        format!("{join}concat=n={count}:v=0:a=1,asetpts=N/SR/TB")
    };
    let limiter = if protect {
        ",alimiter=limit=0.95:level=0:latency=1"
    } else {
        ""
    };
    filters.push(format!("{joined}{limiter}[mix]"));
    options.extend(args(&["-map", "[mix]", "-ar", "48000", "-ac", "2", "-c:a"]));
    options.extend(match plan.format {
        Format::Mp4 | Format::M4a => args(&["aac", "-b:a", "160k"]),
        Format::Wav => args(&["pcm_s16le"]),
        Format::Mp3 => args(&["libmp3lame", "-b:a", "192k"]),
    });
    Ok(())
}

fn audio(
    media: &Media,
    protect: bool,
    plan: &Plan,
    filters: &mut Vec<String>,
    options: &mut Vec<OsString>,
) -> Result<()> {
    if media.audio.len() != plan.gains.len() {
        return Err(Error::Invalid(BAD_PLAN));
    }
    // Both the mixer and the direct AAC copy must address the original
    // source, even when the file starts with a separate playback mix.
    let selected: Vec<_> = plan
        .gains
        .iter()
        .copied()
        .zip(&media.audio)
        .map(|(gain, track)| (track.audio_index, gain))
        .filter(|(_, gain)| *gain != 0)
        .collect();
    if plan.copy_audio {
        let (Format::M4a, [(index, 100)], [range]) =
            (plan.format, selected.as_slice(), plan.intervals.as_slice())
        else {
            return Err(Error::Invalid(BAD_PLAN));
        };
        // Drop whole AAC packets, including any negative priming packet. Compare
        // in 48 kHz samples with half a sample of rounding tolerance.
        options.extend(args(&[
            "-map", &format!("0:a:{index}"), "-c:a", "copy", "-bsf:a",
            &format!(
                "noise=drop='lt(pts*tb*48000,{}-0.5)+gte(pts*tb*48000,{}-0.5)',setts=ts=TS-STARTPTS",
                range.start_sample, range.end_sample
            ),
        ]));
    } else if !selected.is_empty() {
        mixed_audio(plan, &selected, protect, filters, options)?;
    } else if plan.format != Format::Mp4 {
        return Err(Error::Invalid("Select a sound track first."));
    }
    Ok(())
}

/// Render only to the caller's fresh private temporary destination.
pub fn render(
    input: &Path,
    media: &Media,
    plan: &Plan,
    protect: bool,
    output: &Path,
    job: &Job,
) -> Result<()> {
    // Bound filter size and audio fan-out before constructing the child command.
    if !(1..=MAX_CUTS + 1).contains(&plan.intervals.len())
        || plan.intervals.iter().any(|r| {
            r.start_us < 0
                || r.start_us >= r.end_us
                || r.end_us > media.duration_us
                || (plan.format == Format::Mp4 && (r.first >= r.last || r.last > media.video.len()))
        })
        || plan
            .intervals
            .windows(2)
            .any(|pair| pair[0].end_us > pair[1].start_us || pair[0].last > pair[1].first)
    {
        return Err(Error::Invalid(BAD_PLAN));
    }
    let mut command = args(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-n",
        "-xerror",
        "-copyts",
        "-start_at_zero",
        "-filter_complex_threads",
        "2",
        "-filter_buffered_frames",
        "128",
        "-threads",
        "2",
    ]);
    command.extend(input_args(demuxer(input)?, input));
    let mut options = Vec::new();
    let mut filters = Vec::new();
    if plan.format == Format::Mp4 {
        match plan.mode {
            Mode::Fast => options.extend(args(&[
                "-map",
                "0:v:0",
                "-c:v",
                "copy",
                "-bsf:v",
                &inspect::fast_filter(plan),
            ])),
            Mode::Precise => precise_video(media, plan, &mut filters, &mut options)?,
        }
    }
    audio(media, protect, plan, &mut filters, &mut options)?;
    if !filters.is_empty() {
        command.extend(args(&["-filter_complex", &filters.join(";")]));
    }
    command.extend(options);
    command.extend(args(&[
        "-map_metadata",
        "-1",
        "-map_metadata:s",
        "-1",
        "-map_chapters",
        "-1",
        "-fflags",
        "+bitexact",
    ]));
    command.extend(match plan.format {
        Format::Mp4 => args(&["-f", "mp4", "-movie_timescale", "48000"]),
        Format::M4a => args(&["-f", "ipod", "-movie_timescale", "48000"]),
        Format::Wav => args(&["-f", "wav"]),
        Format::Mp3 => args(&["-f", "mp3"]),
    });
    command.push(output.into());
    job.progress(&command, duration_us(plan))
}

fn field<'a>(line: &'a str, key: &str) -> Result<&'a str> {
    line.split('|')
        .filter_map(|s| s.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
        .ok_or(Error::Invalid(BAD_OUTPUT))
}

// Fast copies retain the source time base. The difference between two
// separately rounded endpoints can accumulate 1 µs per retained range.
fn tolerance_us(mode: Mode, ranges: usize) -> i64 {
    match mode {
        Mode::Fast => ranges.max(4) as i64,
        Mode::Precise => 4,
    }
}

fn check_streams(list: &[u8], plan: &Plan) -> Result<()> {
    let fail = || Error::Invalid(BAD_OUTPUT);
    let mut streams = std::str::from_utf8(list).map_err(|_| fail())?.lines();
    if plan.format == Format::Mp4 {
        let video = streams.next().ok_or_else(fail)?;
        let frames = field(video, "nb_frames")?
            .parse::<usize>()
            .map_err(|_| fail())?;
        let seconds = field(video, "duration")?
            .parse::<f64>()
            .map_err(|_| fail())?;
        let tolerance = tolerance_us(plan.mode, plan.intervals.len()) as f64;
        if field(video, "codec_name")? != "h264"
            || field(video, "start_pts")? != "0"
            || frames != frame_count(plan)
            || !seconds.is_finite()
            || ((seconds * 1_000_000.0).round() - duration_us(plan) as f64).abs() > tolerance
        {
            return Err(fail());
        }
    }
    if plan.gains.iter().any(|&gain| gain != 0) {
        let sound = streams.next().ok_or_else(fail)?;
        let samples: i64 = plan
            .intervals
            .iter()
            .map(|range| range.end_sample - range.start_sample)
            .sum();
        let (codec, time_base, ticks) = match plan.format {
            Format::Mp4 | Format::M4a => ("aac", "1/48000", samples),
            Format::Wav => ("pcm_s16le", "1/48000", samples),
            // FFmpeg's MP3 demuxer removes encoder delay and padding from duration.
            Format::Mp3 => (
                "mp3",
                "1/14112000",
                samples.checked_mul(294).ok_or_else(fail)?,
            ),
        };
        let channels = field(sound, "channels")?;
        if field(sound, "codec_name")? != codec
            || field(sound, "sample_rate")? != "48000"
            || field(sound, "time_base")? != time_base
            || field(sound, "duration_ts")?
                .parse::<i64>()
                .map_err(|_| fail())?
                != ticks
            || (channels != "2" && !(plan.copy_audio && channels == "1"))
            || (codec == "aac" && field(sound, "start_pts")? != "0")
        {
            return Err(fail());
        }
    }
    if streams.next().is_some() {
        return Err(fail());
    }
    Ok(())
}

fn check_pictures(output: &Path, plan: &Plan, job: &Job) -> Result<()> {
    // Inspect actual AVC access units. Precise has one continuous encoded
    // sequence. Fast must restart independently at each copied segment.
    let copy = inspect::inspect(output, job)?;
    if copy.video.len() != frame_count(plan) {
        return Err(Error::Invalid(BAD_OUTPUT));
    }
    let mut index = 0;
    let mut end_us = 0;
    for (i, range) in plan.intervals.iter().enumerate() {
        let frame = copy.video.get(index).ok_or(Error::Invalid(BAD_OUTPUT))?;
        index += range.last - range.first;
        end_us += range.end_us - range.start_us;
        let last = copy
            .video
            .get(index.checked_sub(1).ok_or(Error::Invalid(BAD_OUTPUT))?)
            .ok_or(Error::Invalid(BAD_OUTPUT))?;
        // inspect already verified continuity. Check both the local duration
        // and the running endpoint, so rounding never masks a bad join.
        if (i == 0 && frame.start_us != 0)
            || (last.end_us - end_us).abs() > tolerance_us(plan.mode, i + 1)
            || ((last.end_us - frame.start_us) - (range.end_us - range.start_us)).abs() > 4
            || ((i == 0 || plan.mode == Mode::Fast) && !frame.independent)
        {
            return Err(Error::Invalid(BAD_OUTPUT));
        }
    }
    Ok(())
}

/// Check the exact stream set, sample count and video boundaries, then strictly
/// decode every stream to EOF while the caller keeps the output pinned.
pub fn verify(output: &Path, plan: &Plan, job: &Job) -> Result<()> {
    let container = match plan.format {
        Format::Mp4 | Format::M4a => "mov",
        Format::Wav => "wav",
        Format::Mp3 => "mp3",
    };
    let input = input_args(container, output);
    let mut probe = args(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-show_entries",
        "stream=codec_name,channels,sample_rate,time_base,start_pts,duration_ts,duration,nb_frames",
        "-of",
        "compact",
    ]);
    probe.extend_from_slice(&input);
    check_streams(&job.run(Tool::Probe, &probe, 4096)?, plan)?;
    if plan.format == Format::Mp4 {
        check_pictures(output, plan, job)?;
    }
    let mut decode = args(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-n",
        "-xerror",
        "-err_detect",
        "explode",
        "-abort_on",
        "empty_output+empty_output_stream",
        "-threads",
        "2",
    ]);
    decode.extend(input);
    decode.extend(args(&["-map", "0", "-f", "null", "-"]));
    job.run(Tool::Ffmpeg, &decode, 0)?;
    Ok(())
}
