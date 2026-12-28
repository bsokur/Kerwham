//! Generated PCM only. Check published F8 and F9 mixes through a fresh decoder,
//! including the gains and the untouched F8 originals on both channels.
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

#[test]
#[ignore = "five generated PCM sources, Media Foundation AAC and local FFmpeg, no device inputs"]
fn f9_selected_tones() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let all = [Some(100); 5];
    let game_discord_app2 = [Some(100), None, Some(100), None, Some(100)];
    let mic_app1 = [None, Some(100), None, Some(100), None];
    // Two independent mixes, shared identical mixes, then F9 alone.
    for (playback, sound, expected) in [
        (
            Some(mic_app1),
            game_discord_app2,
            [4000., 0., 4000., 0., 4000.],
        ),
        (Some(all), all, [2400.; 5]),
        (None, mic_app1, [0., 6000., 0., 6000., 0.]),
    ] {
        println!("F8 {playback:?}, F9 {sound:?}");
        let mut replay = Replay::new(Limits::default());
        // F9 can save while still awaiting the first video configuration.
        let mut format = Format::awaiting_video(KEY, [1920, 1080], [Some([0x11, 0x90]); 3])?
            .with_application(Source::App1, "Chat.exe")?
            .with_application(Source::App2, "Talk.exe")?
            .with_sound_mix()?;
        if playback.is_some() {
            format = format.with_mix()?;
        }
        replay.start(format, Policy::new(15, 0)?)?;
        let mut mixer = Mixer::for_saves(playback, Some(sound))?.ok_or(Error::NoAudio)?;
        let origin = qpc()?;
        feed_tones(&mut replay, &mut mixer, origin, [12_000.; 2], Source::ALL)?;
        replay.request(Save::SoundMix, Time(origin + PERIOD), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let dir = env::temp_dir().join(format!("kerwham-f9-tones-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let clip = dir.join(replay_writer::save(&dir, &mut job)?);
        job.finish();
        let levels = measure(&clip, 0, false);
        fs::remove_file(clip)?;
        fs::remove_dir(dir)?;
        check_mix(&levels?, [expected; 2]);
        replay.shutdown();
        assert_eq!(replay.usage().records(), 0);
    }
    Ok(())
}

#[test]
#[ignore = "generated output and microphone PCM, hardware H.264 and FFmpeg, no endpoint access"]
fn system_and_microphone_remain_separate_with_independent_f8_and_f9_levels() -> Result<(), Error> {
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
    .with_mix()?
    .with_sound_mix()?;
    replay.start(format, Policy::new(15, 0)?)?;
    let mut mixer = Mixer::for_saves(
        Some([Some(50), Some(150), None, None, None]),
        Some([Some(100), Some(100), None, None, None]),
    )?
    .ok_or(Error::NoAudio)?;
    let origin = qpc()?;
    push_video(&mut replay, &video, origin)?;
    feed_tones(
        &mut replay,
        &mut mixer,
        origin,
        [12_000.; 2],
        [Source::Game, Source::Microphone],
    )?;
    let dir = env::temp_dir().join(format!("kerwham-output-tones-{}", std::process::id()));
    fs::create_dir(&dir)?;
    for (kind, expected) in [
        (Save::Video, [3000., 9000., 0., 0., 0.]),
        (Save::Audio(Source::Game), [12_000., 0., 0., 0., 0.]),
        (Save::Audio(Source::Microphone), [0., 12_000., 0., 0., 0.]),
        (Save::SoundMix, [6000., 6000., 0., 0., 0.]),
    ] {
        replay.request(kind, Time(origin + PERIOD), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let clip = dir.join(replay_writer::save(&dir, &mut job)?);
        job.finish();
        assert_eq!(
            replay.take_receipt().map(|r| r.outcome()),
            Some(Outcome::Drained)
        );
        println!("{kind:?}");
        let count = if kind == Save::Video { 3 } else { 1 };
        let tracks = (0..count)
            .map(|i| measure(&clip, i, false))
            .collect::<Result<Vec<_>, _>>();
        fs::remove_file(clip)?;
        check(&tracks?, [12_000.; 2], [expected; 2]);
    }
    fs::remove_dir(dir)?;
    replay.shutdown();
    assert_eq!(replay.usage().records(), 0);
    Ok(())
}

#[test]
#[ignore = "generated five-track test, hardware H.264, Media Foundation AAC and FFmpeg"]
fn automatic_originals_and_both_mixes_decode_in_isolation() -> Result<(), Error> {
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
    .with_mix()?
    .with_sound_mix()?;
    replay.start(format, Policy::new(15, 0)?)?;
    let mut mixer = Mixer::for_saves(
        Some([Some(50), Some(150), Some(100), Some(100), Some(100)]),
        Some([None, None, Some(100), Some(100), Some(100)]),
    )?
    .ok_or(Error::NoAudio)?;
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
    feed_tones(&mut replay, &mut mixer, origin, [12_000.; 2], Source::ALL)?;
    let dir = env::temp_dir().join(format!(
        "kerwham-auto-tones-{}-{}",
        std::process::id(),
        origin
    ));
    fs::create_dir(&dir)?;
    for (kind, count, expected) in [
        (Save::Video, 6, [1200., 3600., 2400., 2400., 2400.]),
        (Save::SoundMix, 1, [0., 0., 4000., 4000., 4000.]),
    ] {
        replay.request(kind, Time(origin + PERIOD), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let clip = dir.join(replay_writer::save(&dir, &mut job)?);
        job.finish();
        assert_eq!(
            replay.take_receipt().map(|r| r.outcome()),
            Some(Outcome::Drained)
        );
        let tracks = (0..count)
            .map(|i| measure(&clip, i, false))
            .collect::<Result<Vec<_>, _>>();
        fs::remove_file(clip)?;
        check(&tracks?, [12_000.; 2], [expected; 2]);
    }
    fs::remove_dir(dir)?;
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
    feed_tones(&mut replay, &mut mixer, origin, microphone, Source::ALL)?;
    let now = Duration::ZERO;
    replay.request(Save::Video, Time(origin + PERIOD), now)?;
    let mut job = replay.seal(now)?;
    let writer = thread::Builder::new().spawn(move || {
        let dir = env::temp_dir().join(format!("kerwham-app-tones-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let clip = dir.join(replay_writer::save(&dir, &mut job)?);
        job.finish();
        let tracks = (0..=HZ.len())
            .map(|i| measure(&clip, i, expected == [[0.; 5]; 2]))
            .collect::<Result<Vec<_>, _>>();
        fs::remove_file(clip)?;
        fs::remove_dir(dir)?;
        check(&tracks?, microphone, expected);
        Ok(())
    })?;
    finished(&mut replay, writer)?;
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
) -> Result<(), Error> {
    let mut devices = sources
        .into_iter()
        .map(Device::new)
        .collect::<Result<Vec<_>, _>>()?;
    devices[Source::Microphone as usize].amplitude = microphone;
    // Feed 200 ms beyond the save cutoff without draining the AAC encoders.
    for step in 1..=520 {
        let horizon = step * PACKET;
        for device in &mut devices {
            device.ingest(replay, Some(mixer), origin, horizon, origin + horizon)?;
        }
    }
    Ok(())
}
