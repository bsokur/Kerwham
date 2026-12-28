//! Inspect a read-pinned clip. Use FFprobe for the demuxer's packet positions,
//! then check the original AVC bytes at those positions, not just key flags.
use crate::{Error, Job, Result, Tool};
use kerwham::{
    Source,
    edit::{Frame, Media, Plan, Track},
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[path = "../avc_sample.rs"]
mod avc_sample;

const INVALID: Error = Error::Invalid("The clip has invalid or unsupported stream timing.");
const UNSUPPORTED: Error = Error::Invalid(
    "Choose H.264 without B-frames, AAC, PCM 16-bit WAV or MP3 with up to five mono or stereo tracks.",
);
const PICTURE: Error = Error::Invalid(
    "The H.264 stream needs one stable SPS/PPS pair and an independent first frame.",
);
const LIMIT: Error = Error::Invalid("This clip exceeds the editor's size or duration limits.");
// One video, one playback mix and up to five editable sources.
pub(super) const MAX_STREAMS: &str = "7";

fn probe(path: &Path, job: &Job, packets: bool) -> Result<String> {
    let suffix = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or(UNSUPPORTED)?;
    let container = match suffix.to_ascii_lowercase().as_str() {
        "mp4" | "m4a" => "mov",
        "wav" => "wav",
        "mp3" => "mp3",
        _ => return Err(UNSUPPORTED),
    };
    let mut args: Vec<OsString> = [
        "-v",
        "error",
        "-max_alloc",
        "67108864",
        "-protocol_whitelist",
        "file",
        "-max_streams",
        MAX_STREAMS,
        "-codec_whitelist",
        "h264,aac,pcm_s16le,mp3,mp3float",
        "-f",
        container,
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    if container == "mov" {
        args.extend(["-enable_drefs", "0", "-use_absolute_path", "0"].map(OsString::from));
    }
    let cap = if packets {
        args.extend(
            [
                "-show_entries",
                "packet=stream_index,pts,dts,duration,size,pos,flags",
                "-of",
                "csv=p=0",
            ]
            .map(OsString::from),
        );
        8 * 1024 * 1024
    } else {
        // Flat output escapes newlines in untrusted tags. Never parse metadata
        // as commands or display unrecognized handler names.
        args.extend([
            "-show_entries",
            "stream=index,codec_name,codec_type,channels,width,height,has_b_frames,sample_rate,time_base,start_time,start_pts,duration_ts,extradata_size,extradata:stream_tags=handler_name:stream_disposition=default:format=start_time,duration",
            "-show_data", "-of", "flat",
        ].map(OsString::from));
        1024 * 1024
    };
    args.push("-i".into());
    args.push(path.into());
    String::from_utf8(job.run(Tool::Probe, &args, cap)?).map_err(|_| INVALID)
}

fn time(value: &str) -> Result<i64> {
    if value == "N/A" {
        return Ok(0);
    }
    let (s, us) = value.split_once('.').ok_or(INVALID)?;
    if us.len() != 6 || !us.bytes().all(|c| c.is_ascii_digit()) {
        return Err(INVALID);
    }
    let whole: i64 = s.parse().map_err(|_| INVALID)?;
    let part: i64 = us.parse().map_err(|_| INVALID)?;
    if !(-600..=600).contains(&whole) {
        return Err(LIMIT);
    }
    Ok(whole * 1_000_000 + if s.starts_with('-') { -part } else { part })
}

// FFprobe prints rows of 16 bytes in hex followed by an ASCII projection.
// Read only the hex columns, even when the projection contains escape sequences.
fn config(mut dump: &str, size: usize) -> Result<Vec<u8>> {
    if !(7..=131_083).contains(&size) {
        return Err(PICTURE);
    }
    let mut bytes = Vec::with_capacity(size);
    for at in (0..size).step_by(16) {
        let (_, row) = dump.split_once(&format!("\\n{at:08x}: ")).ok_or(PICTURE)?;
        let (hex, rest) = row.split_at_checked(39).ok_or(PICTURE)?;
        dump = rest;
        for pair in hex.split_ascii_whitespace() {
            if !pair.is_ascii() || !matches!(pair.len(), 2 | 4) {
                return Err(PICTURE);
            }
            for offset in (0..pair.len()).step_by(2) {
                bytes.push(u8::from_str_radix(&pair[offset..offset + 2], 16).map_err(|_| PICTURE)?);
            }
        }
    }
    if bytes.len() != size {
        return Err(PICTURE);
    }
    // libx264 can append the High profile extension for 4:2:0 8-bit with
    // zero additional SPSs. The replay parser takes just the base record.
    if !avc_sample::valid_config(&bytes) {
        if !bytes.ends_with(&[0xfd, 0xf8, 0xf8, 0]) {
            return Err(PICTURE);
        }
        bytes.truncate(bytes.len() - 4);
        if !avc_sample::valid_config(&bytes) {
            return Err(PICTURE);
        }
    }
    Ok(bytes)
}

enum Stream {
    PlaybackMix,
    Video {
        avcc: Vec<u8>,
        ticks_per_sec: i64,
    },
    Audio {
        index: usize,
        copy_span: Option<std::ops::Range<i64>>,
    },
}

struct Input {
    height: u32,
    media: Media,
    origin_us: i64,
    streams: Vec<Stream>,
}

// Flat output quotes $ and backtick even inside otherwise legal filenames.
// All remaining escapes (including control characters) fail label validation.
// Display these labels only. FFmpeg receives numeric stream ordinals.
fn original_label(name: &str) -> Option<(Source, String)> {
    let label = name.replace("\\$", "$").replace("\\`", "`");
    Some((Source::from_label(&label)?, label))
}

fn metadata(flat: &str) -> Result<Input> {
    let fields: BTreeMap<_, _> = flat
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k, v.trim_matches('"')))
        .collect();
    let origin_us = time(fields.get("format.start_time").ok_or(INVALID)?)?;
    let duration_us = time(fields.get("format.duration").ok_or(INVALID)?)?;
    if !(1..=600_000_000).contains(&duration_us) {
        return Err(LIMIT);
    }
    let mut streams = Vec::new();
    let mut audio = Vec::new();
    let mut picture = false;
    let mut height = 0;
    let mut mix = false;
    let mut source_order = Source::ALL.into_iter();
    for n in 0..Source::ALL.len() + 2 {
        let field = |key: &str| {
            fields
                .get(format!("streams.stream.{n}.{key}").as_str())
                .copied()
        };
        let Some(index) = field("index") else { break };
        if index.parse::<usize>() != Ok(n) {
            return Err(INVALID);
        }
        match (field("codec_type"), field("codec_name")) {
            (Some("video"), Some("h264")) if !picture => {
                let dimension = |key| field(key).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                if field("has_b_frames") != Some("0")
                    || !(1..=3840).contains(&dimension("width"))
                    || !(1..=2160).contains(&dimension("height"))
                {
                    return Err(UNSUPPORTED);
                }
                let ticks_per_sec = field("time_base")
                    .and_then(|v| v.strip_prefix("1/"))
                    .and_then(|v| v.parse::<i64>().ok())
                    .filter(|v| (1..=1_000_000_000).contains(v))
                    .ok_or(INVALID)?;
                let size = field("extradata_size")
                    .and_then(|s| s.parse().ok())
                    .ok_or(PICTURE)?;
                let avcc = config(field("extradata").ok_or(PICTURE)?, size)?;
                streams.push(Stream::Video {
                    avcc,
                    ticks_per_sec,
                });
                height = dimension("height");
                picture = true;
            }
            (Some("audio"), Some(codec @ ("aac" | "mp3" | "pcm_s16le")))
                if audio.len() < Source::ALL.len()
                    && matches!(field("sample_rate"), Some("44100" | "48000"))
                    && matches!(field("channels"), Some("1" | "2")) =>
            {
                let name = field("tags.handler_name");
                let aac = codec == "aac"
                    && field("sample_rate") == Some("48000")
                    && field("time_base") == Some("1/48000");
                // Reserve the mix label only for the recorder's complete
                // layout. Keep its packet slot, but never give it a gain.
                if name == Some("Playback Mix") {
                    if !picture
                        || n != 1
                        || !aac
                        || field("channels") != Some("2")
                        || field("disposition.default") != Some("1")
                    {
                        return Err(UNSUPPORTED);
                    }
                    mix = true;
                    streams.push(Stream::PlaybackMix);
                    continue;
                }
                let source = name.and_then(original_label);
                if mix
                    && (!aac
                        || field("channels") != Some("2")
                        || field("disposition.default") != Some("0")
                        || !source
                            .as_ref()
                            .is_some_and(|(id, _)| source_order.any(|expected| *id == expected)))
                {
                    return Err(UNSUPPORTED);
                }
                let index = audio.len();
                let label = if name == Some("Sound Mix") && !picture && n == 0 && aac {
                    "Sound Mix".to_owned()
                } else {
                    source.map_or_else(|| format!("Audio {}", index + 1), |(_, name)| name)
                };
                let start_us = time(field("start_time").ok_or(INVALID)?)? - origin_us;
                let copy_span = if aac {
                    let start = field("start_pts").and_then(|v| v.parse::<i64>().ok());
                    let duration = field("duration_ts").and_then(|v| v.parse::<i64>().ok());
                    start
                        .zip(duration)
                        .and_then(|(a, d)| Some(a..a.checked_add(d)?))
                } else {
                    None
                };
                streams.push(Stream::Audio { index, copy_span });
                audio.push(Track {
                    audio_index: index + usize::from(mix),
                    label,
                    start_us,
                    aac_samples: Vec::new(),
                });
            }
            _ => return Err(UNSUPPORTED),
        }
    }
    if streams.is_empty()
        || (mix && audio.is_empty())
        || fields.contains_key(format!("streams.stream.{MAX_STREAMS}.index").as_str())
    {
        return Err(UNSUPPORTED);
    }
    Ok(Input {
        height,
        origin_us,
        media: Media {
            duration_us,
            video: Vec::new(),
            audio,
        },
        streams,
    })
}

struct Packet<'a> {
    stream: usize,
    pts: i64,
    duration: i64,
    size: usize,
    pos: u64,
    flags: &'a str,
}

fn packet(line: &str) -> Result<Packet<'_>> {
    // The pinned FFprobe emits these seven numeric/flag fields in schema order.
    let mut fields = line.split(',');
    let mut next = || fields.next().ok_or(INVALID);
    let stream = next()?.parse().map_err(|_| INVALID)?;
    let pts = next()?.parse::<i64>().map_err(|_| INVALID)?;
    let dts = next()?.parse::<i64>().map_err(|_| INVALID)?;
    let duration = next()?.parse::<i64>().map_err(|_| INVALID)?;
    let size = next()?.parse::<usize>().map_err(|_| INVALID)?;
    let pos = next()?.parse::<u64>().map_err(|_| INVALID)?;
    let flags = next()?;
    if fields.next().is_some()
        || pts != dts
        || duration <= 0
        || flags.contains('C')
        || !(1..=8 * 1024 * 1024).contains(&size)
    {
        return Err(INVALID);
    }
    Ok(Packet {
        stream,
        pts,
        duration,
        size,
        pos,
        flags,
    })
}

fn clock(ticks: i64, rate: i64, origin: i64) -> Result<i64> {
    let us = (i128::from(ticks) * 1_000_000 + i128::from(ticks.signum()) * i128::from(rate) / 2)
        / i128::from(rate)
        - i128::from(origin);
    if !(0..=600_000_000).contains(&us) {
        return Err(INVALID);
    }
    i64::try_from(us).map_err(|_| INVALID)
}

// AAC packet durations can include encoder padding beyond the stream edit
// list. Admit a direct copy only inside the presented span, in whole packets.
fn audio_bounds(
    p: &Packet<'_>,
    span: &std::ops::Range<i64>,
    origin_us: i64,
    bounds: &mut Vec<i64>,
) -> Result<()> {
    if p.flags.contains('D')
        || p.duration != 1024
        || p.pts < span.start
        || p.pts.checked_add(1024).ok_or(INVALID)? > span.end
    {
        return Ok(());
    }
    let offset = (origin_us * 48 + origin_us.signum() * 500) / 1000;
    let pts = p.pts.checked_sub(offset).ok_or(INVALID)?;
    if bounds.is_empty() {
        bounds.push(pts);
    } else if bounds.last() != Some(&pts) {
        // Keep only the contiguous prefix. Gaps require an explicit mix.
        return Ok(());
    }
    bounds.push(pts.checked_add(1024).ok_or(INVALID)?);
    Ok(())
}

/// Source and containing directory remain pinned by the caller while the two
/// bounded probes and this sequential access-unit check run.
pub(super) fn inspect(path: &Path, job: &Job) -> Result<Media> {
    details(path, job).map(|(media, _)| media)
}

pub(super) fn details(path: &Path, job: &Job) -> Result<(Media, u32)> {
    let Input {
        height,
        mut media,
        origin_us,
        streams,
    } = metadata(&probe(path, job, false)?)?;
    if streams.iter().all(|s| {
        matches!(
            s,
            Stream::Audio {
                copy_span: None,
                ..
            }
        )
    }) {
        return Ok((media, height));
    }
    let packets = probe(path, job, true)?;
    let mut source = File::open(path)?;
    let mut buffer = Vec::new();
    for (count, line) in packets.lines().enumerate() {
        if count >= 131_072 {
            return Err(LIMIT);
        }
        job.check()?;
        let p = packet(line)?;
        match streams.get(p.stream).ok_or(INVALID)? {
            Stream::Audio {
                index,
                copy_span: Some(span),
            } => {
                audio_bounds(&p, span, origin_us, &mut media.audio[*index].aac_samples)?;
            }
            Stream::PlaybackMix | Stream::Audio { .. } => {}
            Stream::Video {
                avcc,
                ticks_per_sec,
            } => {
                let start_us = clock(p.pts, *ticks_per_sec, origin_us)?;
                let end_us = clock(
                    p.pts.checked_add(p.duration).ok_or(INVALID)?,
                    *ticks_per_sec,
                    origin_us,
                )?;
                if p.flags.contains('D')
                    || start_us >= end_us
                    || media.video.last().is_some_and(|f| f.end_us != start_us)
                {
                    return Err(INVALID);
                }
                buffer.resize(p.size, 0);
                source.seek(SeekFrom::Start(p.pos))?;
                source.read_exact(&mut buffer)?;
                let independent = avc_sample::inspect(avcc, &buffer).ok_or(PICTURE)?;
                if independent != p.flags.contains('K') || (media.video.is_empty() && !independent)
                {
                    return Err(PICTURE);
                }
                media.video.push(Frame {
                    start_us,
                    end_us,
                    independent,
                });
            }
        }
    }
    if streams.iter().any(|s| matches!(s, Stream::Video { .. })) {
        let end = media.video.last().ok_or(PICTURE)?.end_us;
        media.duration_us = media.duration_us.max(end);
    }
    Ok((media, height))
}

/// Drop unselected packets before moving the survivors onto a continuous
/// timeline. FFmpeg expression registers 0 and 1 hold the current and next
/// timestamps in the original time base, preserving variable frame durations.
pub(super) fn fast_filter(plan: &Plan) -> String {
    let keep = plan
        .intervals
        .iter()
        .map(|i| format!("between(n,{},{})", i.first, i.last.saturating_sub(1)))
        .collect::<Vec<_>>()
        .join("+");
    format!(
        "noise=drop='not({keep})',setts=ts='st(0,if(eq(N,0),0,ld(1)));st(1,ld(0)+DURATION);ld(0)'"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aac_copy_omits_priming_and_padded_tail() -> Result<()> {
        let mut bounds = Vec::new();
        let span = 0..2500;
        for line in [
            "0,-1024,-1024,1024,1,8,KD_",
            "0,0,0,1024,1,9,K__",
            "0,1024,1024,1024,1,10,K__",
            "0,2048,2048,1024,1,11,K__",
        ] {
            audio_bounds(&packet(line)?, &span, 0, &mut bounds)?;
        }
        assert_eq!(bounds, [0, 1024, 2048]);
        Ok(())
    }

    #[test]
    fn reject_corrupt_or_reordered_packets_and_bound_sizes() {
        assert!(packet("0,512,512,512,513,3364,K__").is_ok());
        for line in [
            "0,512,511,512,513,3364,K__",
            "0,0,0,1,8388609,0,___",
            "0,0,0,1,7,0,K_C",
            "0,0,0,1,7,N/A,K__",
        ] {
            assert!(packet(line).is_err());
        }
    }

    #[test]
    fn playback_mix_requires_ordered_original_sources_and_one_default() -> Result<()> {
        let mut flat = r#"format.start_time="0.000000"
format.duration="1.000000"
streams.stream.0.index=0
streams.stream.0.codec_name="h264"
streams.stream.0.codec_type="video"
streams.stream.0.width=1280
streams.stream.0.height=720
streams.stream.0.has_b_frames=0
streams.stream.0.time_base="1/10000000"
streams.stream.0.extradata_size=18
streams.stream.0.extradata="\n00000000: 0164 002a ffe1 0005 6764 002a 8001 0002\n00000010: 68c0                                    "
"#.to_owned();
        for (n, label) in [(1, "Playback Mix"), (2, "Game"), (3, "Microphone")] {
            let prefix = format!("streams.stream.{n}");
            flat.push_str(&format!(
                "{prefix}.index={n}\n{prefix}.codec_name=aac\n{prefix}.codec_type=audio\n\
                 {prefix}.sample_rate=48000\n{prefix}.channels=2\n{prefix}.time_base=1/48000\n\
                 {prefix}.start_time=0.000000\n{prefix}.tags.handler_name=\"{label}\"\n\
                 {prefix}.disposition.default={}\n",
                u8::from(n == 1)
            ));
            if n == 1 {
                assert!(metadata(&flat).is_err());
            } else if n == 2 {
                // A single application can have a non-unity playback level.
                let one = metadata(&flat.replace("Game", "App 2 - Solo.exe"))?;
                assert_eq!(one.media.audio[0].audio_index, 1);
            }
        }
        let tracks = metadata(&flat)?.media.audio;
        assert_eq!(tracks.len(), 2);
        assert_eq!((tracks[0].audio_index, tracks[1].audio_index), (1, 2));
        let system = metadata(&flat.replace("Game", "System audio"))?.media.audio;
        assert_eq!(system.len(), 2);
        assert_eq!(
            (system[0].label.as_str(), system[0].audio_index),
            ("System audio", 1)
        );
        assert_eq!(
            (system[1].label.as_str(), system[1].audio_index),
            ("Microphone", 2)
        );
        assert!(metadata(&flat.replace("Microphone", "Discord")).is_ok());
        let apps = flat
            .replace("Game", "App 1 - Notes & Calls.exe")
            .replace("Microphone", r"App 2 - 音\$.exe");
        let tracks = metadata(&apps)?.media.audio;
        assert_eq!(tracks[0].label, "App 1 - Notes & Calls.exe");
        assert_eq!(tracks[1].label, "App 2 - 音$.exe");
        let sparse = flat.replace("Microphone", "Auto 3 - chrome.exe");
        let tracks = metadata(&sparse)?.media.audio;
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[1].label, "Auto 3 - chrome.exe");
        assert_eq!(tracks[1].audio_index, 2);
        for changed in [
            sparse.replace("Auto 3", "Auto 4"),
            sparse.replace("Game", "Auto 3 - Player.exe"),
            sparse.replace("chrome.exe", r"profile\chrome.exe"),
            flat.replace("default=0", "default=1"),
            flat.replace("default=1", "default=0"),
            flat.replace("Game", "Microphone"),
            flat.replace("Game", "Discord"),
            flat.replace("Microphone", "Playback Mix"),
            flat.replace("Microphone", "Unknown"),
            flat.replace("channels=2", "channels=1"),
            apps.replace("App 2", "App 1"),
            apps.replace("App 2", "App 3"),
            apps.replace("Notes & Calls", r"folder\app"),
            apps.replace("Notes & Calls", r"bad\ntext"),
        ] {
            assert!(metadata(&changed).is_err());
        }
        Ok(())
    }

    #[test]
    fn handler_tags_cannot_create_streams_or_inject_labels() -> Result<()> {
        let flat = r#"streams.stream.0.index=0
streams.stream.0.codec_name="aac"
streams.stream.0.codec_type="audio"
streams.stream.0.sample_rate="48000"
streams.stream.0.channels=2
streams.stream.0.time_base="1/48000"
streams.stream.0.start_time="0.125000"
streams.stream.0.tags.handler_name="Game\nstreams.stream.1.index=1"
format.start_time="0.000000"
format.duration="6.000000""#;
        let info = metadata(flat)?;
        assert_eq!(info.streams.len(), 1);
        assert_eq!(info.media.audio[0].start_us, 125_000);
        assert_eq!(info.media.audio[0].label, "Audio 1");
        let sound = flat.replace(r"Game\nstreams.stream.1.index=1", "Sound Mix");
        let output = metadata(&sound.replace("Sound Mix", "System audio"))?
            .media
            .audio;
        assert_eq!(output[0].label, "System audio");
        let track = metadata(&sound)?.media.audio;
        assert_eq!(
            (track[0].label.as_str(), track[0].audio_index),
            ("Sound Mix", 0)
        );
        let app = flat.replace(r"Game\nstreams.stream.1.index=1", "App 2 - Chat.exe");
        let solo = metadata(&app)?.media.audio;
        assert_eq!(
            (solo[0].label.as_str(), solo[0].audio_index),
            ("App 2 - Chat.exe", 0)
        );
        assert!(metadata(&flat.replace("aac", "ac3")).is_err());
        assert!(metadata(&flat.replace("channels=2", "channels=6")).is_err());
        Ok(())
    }
}
