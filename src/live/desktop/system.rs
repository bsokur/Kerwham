//! The live test uses one generated window and a separate quiet tone process.
//! Only an explicit test grant can activate the Windows playback endpoint.
use super::*;
use crate::{fixture_window::Window, identity::Application, settings::AppTrack};
use std::{fs, os::windows::process::CommandExt, path::Path, process::Command};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

#[test]
fn system_session_maps_both_shortcuts_and_preserves_individual_choices() -> Result<(), Error> {
    let mut settings = Settings::defaults(std::env::temp_dir());
    settings.enabled = [false, true, true];
    settings.audio.slots[0] = Some(AppTrack::selected(Application::fixture("Chat.exe")?));
    settings.chosen = [false, false, true, true, false];
    settings.system = Some("output A".into());
    settings.audio.system.volume = 50;
    settings.audio.microphone.volume = 150;
    for (selected, kind) in [
        ([true, false], Save::Audio(Source::Game)),
        ([false, true], Save::Audio(Source::Microphone)),
        ([true, true], Save::SoundMix),
    ] {
        settings.system_chosen = selected;
        let opts = recording_options(&settings)?;
        let format = opts.format(KEY, opts.quality.size())?;
        assert_eq!(opts.enabled, [true, true, false]);
        assert_eq!(opts.sound_save(), Some(kind));
        assert_eq!(
            opts.contributors(),
            Some([Some(50), Some(150), None, None, None])
        );
        assert_eq!(opts.audio_key(), Some(9));
        assert_eq!(format.label(Source::Game), "System audio");
        assert!(format.has_mix());
        assert_eq!(format.has_sound_mix(), kind == Save::SoundMix);
        assert!(format.audio(Source::Microphone).is_some());
        assert!(format.audio(Source::Discord).is_none() && format.audio(Source::App1).is_none());
    }
    settings.enabled[1] = false;
    settings.system_chosen = [false, true];
    assert_eq!(recording_options(&settings)?.audio_key(), None);
    settings.system = None;
    let apps = recording_options(&settings)?;
    assert_eq!(apps.enabled, [false, false, true]);
    assert_eq!(
        apps.sound_levels(),
        Some([None, None, Some(100), Some(100), None])
    );
    assert_eq!(
        apps.format(KEY, apps.quality.size())?.label(Source::App1),
        "App 1 - Chat.exe"
    );
    Ok(())
}

pub(super) struct Temporary(pub(super) PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        // This directory was created exclusively for this test. Restrict
        // cleanup to Kerwham media even on cancellation or a failed check.
        if let Ok(files) = fs::read_dir(&self.0) {
            for file in files.flatten() {
                let path = file.path();
                if file.file_name().to_string_lossy().starts_with("Kerwham-")
                    && matches!(
                        path.extension().and_then(|v| v.to_str()),
                        Some("mp4" | "m4a")
                    )
                {
                    let _ = fs::remove_file(path);
                }
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
#[ignore = "requires explicit consent for brief system output capture, no microphone"]
fn system_output_live_saves() -> Result<(), Error> {
    if std::env::var("KERWHAM_TEST_SYSTEM_AUDIO").as_deref() != Ok("1") {
        return Err(Error::Cancelled);
    }
    let _mta = crate::initialize()?;
    let root =
        std::env::temp_dir().join(format!("kerwham-output-{}-{}", std::process::id(), qpc()?));
    fs::create_dir(&root)?;
    let cleanup = Temporary(root.clone());
    let mut settings = Settings::defaults(root.clone());
    settings.system = Some(wasapi::default_output()?);
    assert!(!settings.enabled[1]);
    let tone = Window::output_marker()?;
    let started = Instant::now();
    // The captured process plays silence. Only endpoint capture can hear
    // the other process's 997 Hz tone. Never register global keys here.
    let recorder = Recorder::synthetic(settings)?;
    let mut sent = 0;
    let mut ready = None;
    while started.elapsed() < Duration::from_secs(9) {
        let state = recorder.status();
        if state.published == 2 || recorder.finished() {
            break;
        }
        if state.video
            && state.audio
            && ready.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(2)
            && state.published == sent
            && recorder.save(sent == 0, false, state.fps)
        {
            sent += 1;
        }
        thread::sleep(Duration::from_millis(10));
    }
    recorder.stop();
    let status = recorder.status();
    recorder.join()?;
    // Confirm the independent renderer remained alive throughout both saves.
    drop(tone.source()?);
    drop(tone);
    println!(
        "System test elapsed through teardown {:.3} s",
        started.elapsed().as_secs_f64()
    );
    assert_eq!(status.published, 2);
    let mut saved = [false; 2];
    for file in fs::read_dir(&root)? {
        let path = file?.path();
        let video = path.extension().is_some_and(|s| s == "mp4");
        assert!(video || path.extension().is_some_and(|s| s == "m4a"));
        verify_tone(&path, video)?;
        saved[usize::from(video)] = true;
    }
    drop(cleanup);
    assert!(!root.exists());
    assert_eq!(saved, [true, true]);
    Ok(())
}

fn verify_tone(file: &Path, video: bool) -> Result<(), Error> {
    let tool = |exe: &str| {
        let mut command = Command::new(Path::new(env!("KERWHAM_TOOLS")).join(exe));
        command.creation_flags(CREATE_NO_WINDOW.0).args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
        ]);
        command
    };
    let meta = tool("ffprobe.exe")
        .args([
            "-show_entries",
            "stream=codec_name,sample_rate,channels,duration:stream_tags=handler_name",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(file)
        .output()?;
    assert!(meta.status.success() && meta.stderr.is_empty());
    let report = String::from_utf8_lossy(&meta.stdout);
    assert_eq!(
        report.matches("codec_name=").count(),
        1 + usize::from(video)
    );
    assert_eq!(report.contains("codec_name=h264"), video);
    for expected in [
        "codec_name=aac",
        "sample_rate=48000",
        "channels=2",
        "TAG:handler_name=System audio",
    ] {
        assert!(report.lines().any(|s| s == expected));
    }
    let pcm = tool("ffmpeg.exe")
        .args(["-nostdin", "-xerror", "-i"])
        .arg(file)
        .args([
            "-map", "0:a:0", "-t", "3", "-ac", "1", "-ar", "48000", "-f", "s16le", "pipe:1",
        ])
        .output()?;
    assert!(pcm.status.success() && pcm.stderr.is_empty());
    let samples = pcm.stdout.as_chunks::<2>().0;
    // Taper each 100 ms window to reduce spectral leakage from unrelated
    // playback. Measure only the generated frequency and two control bins.
    let mut hits = 0;
    for chunk in samples.as_chunks::<4800>().0 {
        let level = |hz: f64| {
            let (mut x, mut y) = (0., 0.);
            for (i, &pair) in chunk.iter().enumerate() {
                let phase = std::f64::consts::TAU * hz * i as f64 / 48_000.;
                let weight = 1. - (std::f64::consts::TAU * i as f64 / 4800.).cos();
                let sample = weight * f64::from(i16::from_le_bytes(pair));
                x += sample * phase.sin();
                y += sample * phase.cos();
            }
            x.hypot(y) / 2400.
        };
        let marker = level(997.);
        hits += usize::from(marker > 1. && marker > 3. * level(957.).max(level(1037.)));
    }
    println!(
        "{} marker windows {hits}/{}",
        if video { "F8" } else { "F9" },
        samples.len() / 4800
    );
    assert!(hits >= 5);
    Ok(())
}
