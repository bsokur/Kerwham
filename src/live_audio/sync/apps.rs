//! Generated PCM only. Check the shared F8 and F9 playback packets, decoded
//! levels and untouched F8 originals on both channels.
use super::*;
use std::{os::windows::process::CommandExt, process::Command};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const HZ: [f64; 5] = [600., 1200., 2400., 3000., 3600.];
type Levels = [[f64; 5]; 2];

fn measure(clip: &Path, stream: usize, silent_mix: bool) -> Result<Levels, Error> {
    // The build selects this absolute SDK directory. Decode only a local MOV
    // stream and limit output to 1.25 seconds of stereo PCM16 (240,000 bytes).
    let output = Command::new(Path::new(env!("KERWHAM_TOOLS")).join("ffmpeg.exe"))
        .creation_flags(CREATE_NO_WINDOW.0)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-err_detect",
            "explode",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
            "-i",
        ])
        .arg(clip)
        .args([
            "-map",
            &format!("0:a:{stream}"),
            // Drop each stream's empty leading edit for the sample count.
            // The mux verifier checks the original per-stream offsets.
            "-af",
            "asetpts=PTS-STARTPTS",
            "-ac",
            "2",
            "-ar",
            "48000",
            "-t",
            "1.25",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()?;
    if !output.status.success() || !output.stderr.is_empty() || output.stdout.len() != 240_000 {
        eprintln!(
            "Unexpected decode on audio {stream}, {} bytes, status {}",
            output.stdout.len(),
            output.status
        );
        return Err(Error::Writer);
    }
    let (frames, _) = output.stdout.as_chunks::<4>();
    let mut levels = [[0.; 5]; 2];
    for (channel, bins) in levels.iter_mut().enumerate() {
        let at = 2 * channel;
        let sample = |frame: &[u8; 4]| f64::from(i16::from_le_bytes([frame[at], frame[at + 1]]));
        if stream == 0 {
            let peak = frames.iter().map(|f| sample(f).abs()).fold(0., f64::max);
            println!("Decoded mix channel {channel} absolute sample peak {peak}");
            if silent_mix {
                assert_eq!(peak, 0.);
                continue;
            }
            if peak >= f64::from(i16::MAX) {
                return Err(Error::Writer);
            }
        }
        let onset = frames
            .iter()
            .position(|f| sample(f).abs() > 1500.)
            .filter(|&n| n.abs_diff(48_000) <= 2400)
            .ok_or(Error::NoAudio)?;
        // Start 20 ms inside the pulse to skip AAC transitions and priming.
        // Exactly 50 ms spans whole cycles of all five independent tones.
        let window = &frames[onset + 960..onset + 3360];
        for (level, hz) in bins.iter_mut().zip(HZ) {
            let (mut x, mut y) = (0., 0.);
            for (i, frame) in window.iter().enumerate() {
                let (s, c) = (std::f64::consts::TAU * hz * i as f64 / 48_000.).sin_cos();
                x += sample(frame) * s;
                y += sample(frame) * c;
            }
            *level = x.hypot(y) * 2. / window.len() as f64;
        }
    }
    Ok(levels)
}

fn check(tracks: &[Levels], microphone: [f64; 2], expected: Levels) {
    let (mix, originals) = (&tracks[0], &tracks[1..]);
    let mut leakage = 0.0_f64;
    for (source, stereo) in originals.iter().enumerate() {
        println!(
            "{} Hz original peaks {:.1} {:.1}",
            HZ[source], stereo[0][source], stereo[1][source]
        );
        for (channel, bins) in stereo.iter().enumerate() {
            let input = if source == Source::Microphone as usize {
                microphone[channel]
            } else {
                12_000.
            };
            let own = bins[source];
            assert!((own - input).abs() < input * 0.06, "{source}: {bins:?}");
            for (i, &other) in bins.iter().enumerate() {
                if i != source {
                    leakage = leakage.max(other / own);
                    assert!(other < own * 0.01, "{source}: {bins:?}");
                }
            }
        }
    }
    println!("Maximum foreign / own amplitude {leakage:.6}");
    check_mix(mix, expected);
}

fn check_mix(mix: &Levels, expected: Levels) {
    for (bins, targets) in mix.iter().zip(expected) {
        println!("Mix peaks {bins:.1?}");
        for (&actual, target) in bins.iter().zip(targets) {
            let tolerance = if target == 0. { 30. } else { target * 0.06 };
            assert!(
                (actual - target).abs() < tolerance,
                "{bins:?} vs {targets:?}"
            );
        }
    }
}

// Stream copy compares the actual AAC payloads without container timestamps.
// For F9 map every stream so extra video or audio also fails the check.
fn playback_hash(clip: &Path, kind: Save) -> Result<Vec<u8>, Error> {
    let output = Command::new(Path::new(env!("KERWHAM_TOOLS")).join("ffmpeg.exe"))
        .creation_flags(CREATE_NO_WINDOW.0)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
            "-i",
        ])
        .arg(clip)
        .args([
            "-map",
            if kind == Save::Video { "0:a:0" } else { "0" },
            "-c",
            "copy",
            "-f",
            "streamhash",
            "-format_version",
            "1",
            "pipe:1",
        ])
        .output()?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(Error::Writer);
    }
    assert!(output.stdout.starts_with(b"0,a,SHA256="));
    assert_eq!(output.stdout.iter().filter(|&&c| c == b'\n').count(), 1);
    Ok(output.stdout)
}

// Both commands use one cutoff before the history target has filled, so
// the video starts at its first IDR and both use identical whole AAC units.
fn check_both(
    replay: &mut Replay,
    origin: i64,
    originals: usize,
    microphone: [f64; 2],
    expected: Levels,
) -> Result<(), Error> {
    let dir = env::temp_dir().join(format!("kerwham-pair-{}-{origin}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut reference = None;
    for kind in [Save::Video, Save::SoundMix] {
        replay.request(kind, Time(origin + PERIOD), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let clip = dir.join(replay_writer::save(&dir, &mut job)?);
        job.finish();
        assert_eq!(
            replay.take_receipt().map(|r| r.outcome()),
            Some(Outcome::Drained)
        );
        let count = if kind == Save::Video {
            1 + originals
        } else {
            1
        };
        let tracks = (0..count)
            .map(|i| measure(&clip, i, expected == [[0.; 5]; 2]))
            .collect::<Result<Vec<_>, _>>();
        let hash = playback_hash(&clip, kind);
        fs::remove_file(clip)?;
        check(&tracks?, microphone, expected);
        if kind == Save::Video {
            reference = Some(hash?);
        } else {
            assert_eq!(Some(hash?), reference);
        }
    }
    fs::remove_dir(dir)?;
    Ok(())
}

#[test]
#[ignore = "generated PCM, Media Foundation AAC and local FFmpeg, no device inputs"]
fn f9_shared_mix_before_video() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let mut replay = Replay::new(Limits::default());
    let format = Format::awaiting_video(KEY, [1920, 1080], [Some([0x11, 0x90]); 3])?
        .with_application(Source::App1, "Chat.exe")?
        .with_application(Source::App2, "Talk.exe")?
        .with_mix()?;
    replay.start(format, Policy::new(20, 0)?)?;
    let mut mixer = Mixer::new([Some(100); 5])?;
    let origin = qpc()?;
    // Supply more than the 20-second target while still awaiting the first IDR.
    feed_tones(
        &mut replay,
        &mut mixer,
        origin,
        [12_000.; 2],
        Source::ALL,
        4 * PERIOD,
    )?;
    let cutoff = replay.coverage(Save::SoundMix)?.end();
    assert!(cutoff.0 > origin + 20 * SECOND);
    replay.request(Save::SoundMix, cutoff, Duration::ZERO)?;
    let mut job = replay.seal(Duration::ZERO)?;
    let (_, count) = job.track_info(Track::Mix).ok_or(Error::NoAudio)?;
    assert_eq!(count, 20 * 48_000 / 1024);
    assert!(job.track_info(Track::Video).is_none());
    for source in Source::ALL {
        assert!(job.track_info(Track::Audio(source)).is_none());
    }
    println!(
        "F9 warm-up: {count} AAC packets, {} ticks",
        job.range().ticks()
    );
    let dir = env::temp_dir().join(format!("kerwham-f9-tones-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let clip = dir.join(replay_writer::save(&dir, &mut job)?);
    job.finish();
    let result = playback_hash(&clip, Save::SoundMix);
    fs::remove_file(clip)?;
    fs::remove_dir(dir)?;
    result?;
    replay.shutdown();
    assert_eq!(replay.usage().records(), 0);
    Ok(())
}

#[test]
#[ignore = "generated output and microphone PCM, hardware H.264 and FFmpeg, no endpoint access"]
fn system_and_microphone_share_playback_mix() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let video = pattern()?;
    let mut replay = Replay::new(Limits::default());
    let format = Format::new(
        KEY,
        [1920, 1080],
        &video.avcc,
        [Some([0x11, 0x90]), Some([0x11, 0x90]), None],
    )?
    .with_system_audio()?
    .with_mix()?;
    replay.start(format, Policy::new(15, 0)?)?;
    let mut mixer = Mixer::new([Some(50), Some(150), None, None, None])?;
    let origin = qpc()?;
    push_video(&mut replay, &video, origin)?;
    feed_tones(
        &mut replay,
        &mut mixer,
        origin,
        [12_000.; 2],
        [Source::Game, Source::Microphone],
        PERIOD,
    )?;
    check_both(
        &mut replay,
        origin,
        2,
        [12_000.; 2],
        [[3000., 9000., 0., 0., 0.]; 2],
    )?;
    replay.shutdown();
    assert_eq!(replay.usage().records(), 0);
    Ok(())
}

#[test]
#[ignore = "generated five-track test, hardware H.264, Media Foundation AAC and FFmpeg"]
fn automatic_originals_and_shared_mix_decode_in_isolation() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let video = pattern()?;
    let mut replay = Replay::new(Limits::default());
    let format = Format::new(
        KEY,
        [1920, 1080],
        &video.avcc,
        [Some([0x11, 0x90]), Some([0x11, 0x90]), None],
    )?
    .with_automatic()?
    .with_mix()?;
    replay.start(format, Policy::new(15, 0)?)?;
    let mut mixer = Mixer::new([Some(50), Some(150), Some(100), Some(100), Some(100)])?;
    mixer.reserve_apps();
    for (source, name) in
        Source::AUTOMATIC
            .into_iter()
            .zip(["chrome.exe", "Discord.exe", "Radio.exe"])
    {
        replay.assign_application(source, name)?;
        mixer.assign_app(source);
    }
    let origin = qpc()?;
    push_video(&mut replay, &video, origin)?;
    feed_tones(
        &mut replay,
        &mut mixer,
        origin,
        [12_000.; 2],
        Source::ALL,
        PERIOD,
    )?;
    check_both(
        &mut replay,
        origin,
        5,
        [12_000.; 2],
        [[1200., 3600., 2400., 2400., 2400.]; 2],
    )?;
    replay.shutdown();
    assert_eq!(replay.usage().records(), 0);
    Ok(())
}

#[test]
#[ignore = "hardware H.264, five generated PCM sources and local FFmpeg, no device inputs"]
fn application_tracks_and_playback_levels() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let video = pattern()?;
    record(
        &video,
        [Some(100), Some(100), None, Some(50), Some(100)],
        [12_000.; 2],
        [[3000., 3000., 0., 1500., 3000.]; 2],
    )?;
    // Four contributors, with both attenuation and boosts below the ceiling.
    record(
        &video,
        [Some(50), Some(200), Some(150), Some(175), None],
        [12_000.; 2],
        [[1500., 6000., 4500., 5250., 0.]; 2],
    )?;
    // Only the left channel would overflow at 200%. Both must be reduced
    // together, retaining the original 2:1 balance and a clean sinusoid.
    record(
        &video,
        [None, Some(200), None, None, None],
        [24_000., 12_000.],
        [[0., 29_200., 0., 0., 0.], [0., 14_600., 0., 0., 0.]],
    )?;
    // A silent default must still carry all five audible originals.
    record(
        &video,
        [Some(0), None, None, None, None],
        [12_000.; 2],
        [[0.; 5]; 2],
    )
}

fn record(
    video: &Pattern,
    gains: [Option<u8>; 5],
    microphone: [f64; 2],
    expected: Levels,
) -> Result<(), Error> {
    let mut replay = Replay::new(Limits::new(100 * 1024 * 1024, 65_536)?);
    let format = Format::new(KEY, [1920, 1080], &video.avcc, [Some([0x11, 0x90]); 3])?
        .with_application(Source::App1, "Chat.exe")?
        .with_application(Source::App2, "Talk.exe")?
        .with_mix()?;
    replay.start(format, Policy::new(15, 0)?)?;
    let mut mixer = Mixer::new(gains)?;
    let origin = qpc()?;
    push_video(&mut replay, video, origin)?;
    feed_tones(
        &mut replay,
        &mut mixer,
        origin,
        microphone,
        Source::ALL,
        PERIOD,
    )?;
    check_both(&mut replay, origin, 5, microphone, expected)?;
    replay.shutdown();
    assert_eq!(replay.usage().records(), 0);
    Ok(())
}

fn push_video(replay: &mut Replay, video: &Pattern, origin: i64) -> Result<(), Error> {
    for (index, bytes) in video.frames.iter().enumerate() {
        let start = index as i64 * SECOND / 60;
        let at = Time(origin + start);
        let duration = (index as i64 + 1) * SECOND / 60 - start;
        replay.push(Sample::new(KEY, Track::Video, at, at, duration, bytes))?;
    }
    Ok(())
}

fn feed_tones(
    replay: &mut Replay,
    mixer: &mut Mixer,
    origin: i64,
    microphone: [f64; 2],
    sources: impl IntoIterator<Item = Source>,
    duration: i64,
) -> Result<(), Error> {
    let mut devices = sources
        .into_iter()
        .map(Device::new)
        .collect::<Result<Vec<_>, _>>()?;
    devices[Source::Microphone as usize].amplitude = microphone;
    // Feed 200 ms beyond the save cutoff without draining the AAC encoders.
    for step in 1..=duration / PACKET + 20 {
        let horizon = step * PACKET;
        for device in &mut devices {
            device.ingest(replay, Some(mixer), origin, horizon, origin + horizon)?;
        }
    }
    Ok(())
}
