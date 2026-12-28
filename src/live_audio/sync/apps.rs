//! Generated PCM only. Check the published F8 file through a fresh decoder,
//! including the gains in the mix and the untouched originals on both channels.
use super::*;
use std::{os::windows::process::CommandExt, process::Command};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const HZ: [f64; 5] = [600., 1200., 2400., 3000., 3600.];
type Levels = [[f64; 5]; 2];

fn measure(clip: &Path, stream: usize) -> Result<Levels, Error> {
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

fn check(tracks: &[Levels]) {
    let (mix, originals) = (&tracks[0], &tracks[1..]);
    let mut leakage = 0.0_f64;
    for (source, stereo) in originals.iter().enumerate() {
        println!(
            "{} Hz original peaks {:.1} {:.1}",
            HZ[source], stereo[0][source], stereo[1][source]
        );
        for bins in stereo {
            let own = bins[source];
            assert!((9_600.0..14_400.0).contains(&own), "{source}: {bins:?}");
            for (i, &other) in bins.iter().enumerate() {
                if i != source {
                    leakage = leakage.max(other / own);
                    assert!(other < own * 0.01, "{source}: {bins:?}");
                }
            }
        }
    }
    println!("Maximum foreign / own amplitude {leakage:.6}");
    for &[game, mic, discord, first, second] in mix {
        println!(
            "Mix peaks {game:.1} {mic:.1} {discord:.1} {first:.1} {second:.1}, app ratio {:.3}",
            first / second
        );
        assert!(second > 2000.);
        assert!((0.85..1.15).contains(&(game / second)));
        assert!((0.85..1.15).contains(&(mic / second)));
        assert!(discord < 0.01 * second);
        assert!((0.42..0.58).contains(&(first / second)));
    }
}

#[test]
#[ignore = "hardware H.264, five generated PCM sources and local FFmpeg, no device inputs"]
fn application_tracks_and_playback_levels() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let video = pattern()?;
    let mut replay = Replay::new(Limits::new(100 * 1024 * 1024, 65_536)?);
    let format = Format::new(KEY, [1920, 1080], &video.avcc, [Some([0x11, 0x90]); 3])?
        .with_application(Source::App1, "Chat.exe")?
        .with_application(Source::App2, "Talk.exe")?
        .with_mix()?;
    replay.start(format, Policy::new(15, 0)?)?;
    let mut mixer = Mixer::new([Some(100), Some(100), None, Some(50), Some(100)])?;
    let mut devices = Source::ALL
        .into_iter()
        .map(Device::new)
        .collect::<Result<Vec<_>, _>>()?;
    let origin = qpc()?;
    for (index, bytes) in video.frames.iter().enumerate() {
        let start = index as i64 * SECOND / 60;
        let at = Time(origin + start);
        let duration = (index as i64 + 1) * SECOND / 60 - start;
        replay.push(Sample::new(KEY, Track::Video, at, at, duration, bytes))?;
    }
    // Feed 200 ms beyond the video cutoff without draining the AAC encoders.
    for step in 1..=520 {
        let horizon = step * PACKET;
        for device in &mut devices {
            device.ingest(
                &mut replay,
                Some(&mut mixer),
                origin,
                horizon,
                origin + horizon,
            )?;
        }
    }
    let now = Duration::ZERO;
    replay.request(Save::Video, Time(origin + PERIOD), now)?;
    let mut job = replay.seal(now)?;
    let writer = thread::Builder::new().spawn(move || {
        let dir = env::temp_dir().join(format!("kerwham-app-tones-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let clip = dir.join(replay_writer::save(&dir, &mut job)?);
        job.finish();
        let tracks = (0..=HZ.len())
            .map(|i| measure(&clip, i))
            .collect::<Result<Vec<_>, _>>();
        fs::remove_file(clip)?;
        fs::remove_dir(dir)?;
        check(&tracks?);
        Ok(())
    })?;
    finished(&mut replay, writer)?;
    replay.shutdown();
    assert_eq!(replay.usage().records(), 0);
    Ok(())
}
