//! The test recorder only accepts the pinned process of the local tone
//! fixture. No device loopback, global shortcuts or microphone.
use super::*;
use crate::{identity::Application, settings::AppTrack};
use std::{
    fs,
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

#[test]
fn automatic_options_keep_the_microphone_independent_and_ignore_individual_grants()
-> Result<(), Error> {
    let mut s = Settings::defaults(std::env::temp_dir());
    s.enabled = [false, true, true];
    s.audio.slots[1] = Some(AppTrack::selected(Application::fixture("Talk.exe")?));
    s.automatic = true;
    s.audio.game.volume = 75;
    s.audio.microphone.volume = 125;
    let options = recording_options(&s)?;
    assert!(options.automatic);
    assert!(options.system.is_none());
    assert_eq!(options.enabled, [true, true, false]);
    assert_eq!(
        options.audio.enabled(options.enabled),
        [true, true, false, false, false]
    );
    assert_eq!(
        options.contributors(),
        Some([Some(75), Some(125), Some(100), Some(100), Some(100)])
    );
    assert_eq!(
        options.sound_levels(),
        Some([Some(100), None, Some(100), Some(100), Some(100)])
    );
    let format = options.format(KEY, options.quality.size())?;
    assert!(format.has_mix() && format.has_sound_mix());
    assert_eq!(format.label(Source::Game), "Game");
    for slot in Source::AUTOMATIC {
        assert!(format.audio(slot).is_none());
    }
    s.automatic_chosen = [false, true, false];
    assert_eq!(
        recording_options(&s)?.sound_save(),
        Some(Save::Audio(Source::Microphone))
    );
    s.enabled[1] = false;
    assert_eq!(recording_options(&s)?.sound_save(), None);
    s.automatic_chosen = [false, false, true];
    assert_eq!(
        recording_options(&s)?.sound_levels(),
        Some([None, None, Some(100), Some(100), Some(100)])
    );
    let mut bad = recording_options(&s)?;
    bad.system = Some("other".into());
    assert!(bad.format(KEY, bad.quality.size()).is_err());
    Ok(())
}

#[test]
#[ignore = "native notification window, no global keys or media"]
fn automatic_apps_only_waits_for_a_real_track() -> Result<(), Error> {
    let mut s = Settings::defaults(std::env::temp_dir());
    s.automatic = true;
    s.automatic_chosen = [false, false, true];
    let opts = recording_options(&s)?;
    let mut session =
        Session::with_controls(&opts, std::env::temp_dir(), Controls::notifications_only()?)?;
    assert_eq!(session.sound_save(), None);
    session.assigned[1] = true;
    assert_eq!(session.sound_save(), Some(Save::SoundMix));
    session.close()
}

struct Browser {
    child: Option<Child>,
    profile: PathBuf,
}

impl Drop for Browser {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Only the fresh test directory owned by this fixture. Chrome
        // helpers can hold files briefly while their parent retires.
        for _ in 0..40 {
            if fs::remove_dir_all(&self.profile).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Browser {
    fn tone(dir: &Path) -> Result<Self, Error> {
        let exe = std::env::var_os("KERWHAM_TEST_CHROME")
            .map(PathBuf::from)
            .filter(|p| {
                p.is_absolute()
                    && p.file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case("chrome.exe"))
            })
            .ok_or(Error::Cancelled)?;
        let profile = dir.join("test-profile");
        fs::create_dir(&profile)?;
        let mut browser = Self {
            child: None,
            profile,
        };
        let page = browser.profile.join("marker.html");
        fs::write(
            &page,
            r#"<!doctype html><title>Kerwham test</title>
<body style="background:#151821;color:white">Kerwham local audio test
<script>
const ctx=new AudioContext(), oscillator=ctx.createOscillator(), gain=ctx.createGain();
oscillator.frequency.value=1000;
gain.gain.value=0.006;
oscillator.connect(gain).connect(ctx.destination);
oscillator.start();
oscillator.stop(ctx.currentTime+4);
setTimeout(()=>window.close(),5500);
</script>"#,
        )?;
        let uri = page.to_str().ok_or(Error::Identity)?.replace('\\', "/");
        browser.child = Some(
            Command::new(exe)
                .creation_flags(CREATE_NO_WINDOW.0)
                .arg(format!("--user-data-dir={}", browser.profile.display()))
                .args([
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--disable-background-networking",
                    "--disable-sync",
                    "--disable-extensions",
                    "--disable-background-mode",
                    "--window-position=440,36",
                    "--window-size=320,180",
                    "--autoplay-policy=no-user-gesture-required",
                ])
                .arg(format!("--app=file:///{uri}"))
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .stdout(Stdio::null())
                .spawn()?,
        );
        Ok(browser)
    }
}

#[test]
#[ignore = "local Chrome path in KERWHAM_TEST_CHROME, disposable profile, generated quiet tone and game"]
fn automatic_chrome_joins_and_leaves_live_replay() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let root = std::env::temp_dir().join(format!("kerwham-auto-{}-{}", std::process::id(), qpc()?));
    fs::create_dir(&root)?;
    let cleanup = system::Temporary(root.clone());
    let mut settings = Settings::defaults(root.clone());
    settings.automatic = true;
    assert!(!settings.enabled[1] && settings.system.is_none());
    let recorder = Recorder::synthetic(settings)?;
    let mut browser = None;
    let mut joined = None;
    let mut left = None;
    let mut sent = 0;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        let state = recorder.status();
        if state.published == 2 || recorder.finished() {
            break;
        }
        if state.video
            && state.audio
            && browser.is_none()
            && left.is_none()
            && started.elapsed() > Duration::from_millis(850)
        {
            assert!(state.automatic_apps.is_empty());
            let chrome = Browser::tone(&root)?;
            let process = Process::open(chrome.child.as_ref().ok_or(Error::Identity)?.id())?;
            *recorder
                .ui
                .allowed_app
                .lock()
                .map_err(|_| Error::Identity)? = Some(process);
            browser = Some(chrome);
        }
        if !state.automatic_apps.is_empty() {
            assert_eq!(state.automatic_apps, ["chrome.exe"]);
            joined.get_or_insert_with(Instant::now);
        }
        if joined.is_some_and(|at| at.elapsed() >= Duration::from_secs(2))
            && sent == 0
            && recorder.save(true, false, state.fps)
        {
            sent = 1;
        }
        if sent == 1 && state.published == 1 && left.is_none() {
            drop(browser.take());
            left = Some(Instant::now());
        }
        if sent == 1
            && left.is_some_and(|at| at.elapsed() >= Duration::from_millis(850))
            && recorder.save(false, false, state.fps)
        {
            sent = 2;
        }
        thread::sleep(Duration::from_millis(10));
    }
    recorder.stop();
    let status = recorder.status();
    recorder.join()?;
    drop(browser);
    println!(
        "Chrome joined {}, saved {} files, elapsed {:.2}s",
        joined.is_some(),
        status.published,
        started.elapsed().as_secs_f64()
    );
    assert_eq!(status.published, 2);
    let mut saved = [false; 2];
    for entry in fs::read_dir(&root)? {
        let path = entry?.path();
        let video = path.extension().is_some_and(|e| e == "mp4");
        assert!(video || path.extension().is_some_and(|e| e == "m4a"));
        verify(&path, video)?;
        saved[usize::from(video)] = true;
    }
    drop(cleanup);
    assert!(!root.exists());
    assert_eq!(saved, [true, true]);
    Ok(())
}

fn verify(file: &Path, video: bool) -> Result<(), Error> {
    let tool = |exe: &str| {
        let mut cmd = Command::new(Path::new(env!("KERWHAM_TOOLS")).join(exe));
        cmd.creation_flags(CREATE_NO_WINDOW.0).args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
        ]);
        cmd
    };
    let meta = tool("ffprobe.exe")
        .args([
            "-show_entries",
            "stream=codec_name:stream_tags=handler_name",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(file)
        .output()?;
    assert!(meta.status.success() && meta.stderr.is_empty());
    let report = String::from_utf8_lossy(&meta.stdout);
    let expected: &[_] = if video {
        &["Playback Mix", "Game", "Auto 1 - chrome.exe"]
    } else {
        &["Sound Mix"]
    };
    assert_eq!(report.matches("codec_name=aac").count(), expected.len());
    for (i, name) in expected.iter().enumerate() {
        assert!(
            report
                .lines()
                .any(|l| l == format!("TAG:handler_name={name}")),
            "{report}"
        );
        let pcm = tool("ffmpeg.exe")
            .args(["-nostdin", "-xerror", "-i"])
            .arg(file)
            .args([
                "-map",
                &format!("0:a:{i}"),
                "-ac",
                "1",
                "-ar",
                "48000",
                "-t",
                "15",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .output()?;
        assert!(pcm.status.success() && pcm.stderr.is_empty());
        let windows = pcm.stdout.as_chunks::<9600>().0;
        let hits: Vec<_> = windows
            .iter()
            .map(|window| {
                let (mut x, mut y) = (0., 0.);
                for (n, &pair) in window.as_chunks::<2>().0.iter().enumerate() {
                    let (s, c) = (std::f64::consts::TAU * n as f64 / 48.).sin_cos();
                    let sample = f64::from(i16::from_le_bytes(pair));
                    x += s * sample;
                    y += c * sample;
                }
                x.hypot(y) / 2400. > 3.
            })
            .collect();
        let count = hits.iter().filter(|&&v| v).count();
        println!("{name}: {count}/{} windows with 1 kHz", hits.len());
        if *name == "Game" {
            assert_eq!(count, 0);
        } else {
            assert!(count >= 10);
            assert!(hits.starts_with(&[false; 3]));
            if video {
                assert!(hits.ends_with(&[false; 3]));
            }
        }
    }
    Ok(())
}
