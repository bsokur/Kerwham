//! Opt-in desktop worker exercise. Bind only our silent child. No picker,
//! global shortcut registration or interaction with other applications.
use super::*;
use crate::{fixture_window::Window, storage};
use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const PER_PRESET: usize = 15;

fn decode(bin: &Path, clip: &Path, quality: Quality, audio_only: bool) -> Result<(), Error> {
    // Inspect the published path with a fresh demuxer, independent of the
    // writer's handles and counters. The fixture has exactly one AAC track.
    let probe = Command::new(bin.join("ffprobe.exe"))
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(clip)
        .output()?;
    if !probe.status.success() {
        return Err(Error::Writer);
    }
    let [width, height] = quality.size();
    let video = format!("h264,{width},{height}");
    let streams = String::from_utf8_lossy(&probe.stdout);
    let names = streams.lines().collect::<Vec<_>>();
    let valid = if audio_only {
        names == ["aac"]
    } else {
        names == [video.as_str(), "aac"]
    };
    if !valid {
        eprintln!("Unexpected {quality:?} streams {names:?}");
        return Err(Error::Writer);
    }
    let decoded = Command::new(bin.join("ffmpeg.exe"))
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-err_detect",
            "explode",
            "-i",
        ])
        .arg(clip)
        .args(["-map", "0", "-f", "null", "-"])
        .status()?;
    if !decoded.success() {
        eprintln!("Full decode failed for {quality:?}");
        return Err(Error::Writer);
    }
    Ok(())
}

#[derive(Default)]
struct Timings {
    accepted: Vec<Duration>,
    published: Vec<Duration>,
}

fn preset(quality: Quality, bin: &Path, all: &mut Timings) -> Result<(), Error> {
    let child = Window::silent_motion()?;
    let source = child.source()?;
    let mut options = Options::parse(["--history", "15"].into_iter().map(Into::into))?;
    options.quality = quality;
    assert_eq!(options.enabled, [true, false, false]);
    let dir = env::temp_dir().join(format!("kerwham-m3-saves-{}", std::process::id()));
    let bridge = desktop::Bridge::default();
    let mut session =
        Session::with_controls(&options, dir.clone(), Controls::notifications_only()?)?;
    session.desktop = Some(&bridge);
    session.storage = Some(storage::GIB);
    fs::create_dir(&dir)?;
    let mut started = None;
    let mut sent: Option<Instant> = None;
    let mut completed = 0;
    let mut peak_pinned = 0;
    let audio = |i: usize| (i % 2 == 1) ^ (quality == Quality::Economy);
    let run = session.record(&source, None, |s| {
        let elapsed = started.get_or_insert_with(Instant::now).elapsed();
        peak_pinned = peak_pinned.max(s.replay.pinned_bytes());
        if elapsed > Duration::from_secs(60) {
            return Err(Error::Clock);
        }
        if let Some(posted) = sent {
            if s.saved.len() > completed {
                // The first callback after the coordinator collected the
                // receipt gives an upper bound on post-to-publication.
                all.published.push(posted.elapsed());
                completed += 1;
                sent = None;
                if completed == PER_PRESET {
                    return Err(Error::Cancelled);
                }
            } else if posted.elapsed() > Duration::from_secs(6) {
                return Err(Error::Writer);
            }
        }
        if sent.is_none() && elapsed.as_secs() >= 2 + completed as u64 {
            let posted = Instant::now();
            if bridge.save(audio(completed), false, options.quality.fps()) {
                s.posted.set(Some(posted));
                sent = Some(posted);
            }
        }
        Ok(())
    });
    let closed = session.close();
    drop(source);
    drop(child);
    // Remove only names returned by the writer, also on capture or probe
    // errors. Decode after capture so it cannot affect the timing samples.
    let checked = (|| {
        closed?;
        run?;
        if completed != PER_PRESET || session.saved.len() != PER_PRESET {
            return Err(Error::Writer);
        }
        for (i, name) in session.saved.iter().enumerate() {
            if !name.ends_with(if audio(i) { ".m4a" } else { ".mp4" }) {
                return Err(Error::Writer);
            }
            decode(bin, &dir.join(name), quality, audio(i))?;
        }
        Ok(())
    })();
    for file in &session.saved {
        fs::remove_file(dir.join(file))?;
    }
    fs::remove_dir(&dir)?;
    checked?;
    assert_eq!(session.acknowledged.len(), PER_PRESET);
    assert_eq!(session.quality, quality);
    assert_eq!(session.replay.usage(), kerwham::Usage::default());
    assert_eq!(session.replay.pinned_bytes(), 0);
    assert_eq!(session.busy, 0);
    println!(
        "{quality:?} verified {completed} saves, peak sampled pins {peak_pinned} bytes, {:?}",
        session.stats
    );
    all.accepted.extend(session.acknowledged);
    Ok(())
}

#[test]
#[ignore = "generated moving WGC child, game loopback, two hardware presets, 30 local saves"]
fn thirty_desktop_saves_and_full_decodes() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let bin = env::var_os("KERWHAM_FFMPEG")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Error::Destination)?
        .join("bin");
    let mut all = Timings::default();
    for quality in [Quality::Standard, Quality::Economy] {
        preset(quality, &bin, &mut all)?;
    }
    assert_eq!((all.accepted.len(), all.published.len()), (30, 30));
    all.accepted.sort_unstable();
    all.published.sort_unstable();
    // Nearest rank p95 is the 29th sample out of 30.
    println!(
        "30 saves, MP4 15, M4A 15. Posted to acknowledgment p95 {:?}, max {:?}. Posted to receipt p95 {:?}, max {:?}.",
        all.accepted[28], all.accepted[29], all.published[28], all.published[29]
    );
    assert!(all.accepted[28] <= Duration::from_millis(100));
    assert!(all.published[28] <= Duration::from_secs(3));
    Ok(())
}

#[test]
#[ignore = "generated WGC window, injects the sustained pressure signal after warm-up"]
fn overload_restarts_only_with_consent_and_preserves_the_source() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let child = Window::silent_motion()?;
    let source = child.source()?;
    for allow in [false, true] {
        let mut options = Options::parse(std::iter::empty())?;
        options.adaptive = allow;
        let bridge = desktop::Bridge::default();
        let mut session =
            Session::with_controls(&options, env::temp_dir(), Controls::notifications_only()?)?;
        session.desktop = Some(&bridge);
        let mut switched = None;
        let mut ready = false;
        let run = session.record(&source, None, |s| {
            if s.start.elapsed() > Duration::from_secs(12) {
                return Err(Error::Clock);
            }
            if switched.is_none() && s.replay.coverage(Save::Video).is_ok() {
                switched = Some(qpc()?);
                s.force_pressure.set(true);
            } else if let Some(at) = switched
                && s.stats.overloaded
            {
                if allow {
                    assert_eq!(
                        s.quality,
                        Quality::Custom {
                            height: 1080,
                            fps: 30,
                            mbps: 10
                        }
                    );
                    assert_eq!(s.key, Key::new(2, 2));
                    if let Ok(range) = s.replay.coverage(Save::Video) {
                        assert!(range.start().0 >= at);
                        s.replay.coverage(Save::Audio(Source::Game))?;
                        ready = true;
                    }
                } else {
                    assert_eq!(s.quality, Quality::Standard);
                    assert_eq!(s.key, KEY);
                    ready = true;
                }
            }
            if ready {
                return Err(Error::Cancelled);
            }
            Ok(())
        });
        session.close()?;
        run?;
        assert!(ready);
        assert_eq!(session.replay.usage(), kerwham::Usage::default());
    }
    Ok(())
}
