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

mod f8;
mod standard;

fn decode(
    bin: &Path,
    clip: &Path,
    [width, height]: [u16; 2],
    audio_only: bool,
    automatic: bool,
) -> Result<(), Error> {
    // Inspect the published path with a fresh demuxer, independent of the
    // writer's handles and counters. Unassigned apps must stay out of F8.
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
    let video = format!("h264,{width},{height}");
    let streams = String::from_utf8_lossy(&probe.stdout);
    let names = streams.lines().collect::<Vec<_>>();
    let valid = if audio_only {
        names == ["aac"]
    } else if automatic {
        names == [video.as_str(), "aac", "aac"]
    } else {
        names == [video.as_str(), "aac"]
    };
    if !valid {
        eprintln!("Unexpected {video} streams {names:?}");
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
        eprintln!("Full decode failed for {video}");
        return Err(Error::Writer);
    }
    Ok(())
}

#[derive(Default)]
struct Timings {
    accepted: Vec<Duration>,
    published: Vec<Duration>,
}

enum Workload {
    Quick,
    DisplayGpu,
    Automatic,
    FullBuffer,
    F8(u16, ClipVerification),
}

fn preset(
    child: Window,
    quality: Quality,
    expected: ([u16; 2], u32),
    count: usize,
    all: &mut Timings,
    workload: Workload,
) -> Result<(), Error> {
    let source = child.source()?;
    let automatic = matches!(workload, Workload::Automatic);
    let full = matches!(workload, Workload::FullBuffer);
    let video_only_requests = matches!(workload, Workload::F8(..));
    let (history, timeout) = match workload {
        Workload::Quick | Workload::Automatic | Workload::DisplayGpu => (15, 60),
        Workload::FullBuffer => (120, 2400),
        Workload::F8(seconds, _) => (seconds, 420),
    };
    let mut options = Options::parse(["--history".into(), history.to_string().into()].into_iter())?;
    options.quality = quality;
    if let Workload::F8(_, verification) = workload {
        options.verification = verification;
    }
    let display_gpu = matches!(workload, Workload::DisplayGpu);
    options.display_gpu = display_gpu;
    options.automatic = automatic;
    assert_eq!(options.enabled, [true, false, false]);
    let dir = env::temp_dir().join(format!("kerwham-m3-saves-{}", std::process::id()));
    let bridge = desktop::Bridge::default();
    let mut session =
        Session::with_controls(&options, dir.clone(), Controls::notifications_only()?)?;
    session.desktop = Some(&bridge);
    session.storage = Some(if full { 4 * storage::GIB } else { storage::GIB });
    fs::create_dir(&dir)?;
    let mut started = None;
    let mut sent: Option<Instant> = None;
    let mut completed = 0;
    let mut peak_pinned = 0;
    let mut trace = Trace::default();
    let mut standard = standard::Trace::default();
    let mut video = f8::Trace::default();
    let audio = |i: usize| !video_only_requests && ((i % 2 == 1) ^ (quality == Quality::Economy));
    let run = session.record(&source, None, |s| {
        let elapsed = started.get_or_insert_with(Instant::now).elapsed();
        if automatic {
            trace.sample(elapsed, s)?;
        }
        if full {
            standard.sample(elapsed, s)?;
        }
        if video_only_requests {
            video.sample(elapsed, s)?;
        }
        peak_pinned = peak_pinned.max(s.replay.pinned_bytes());
        if elapsed > Duration::from_secs(timeout) {
            return Err(Error::Clock);
        }
        if let Some(posted) = sent {
            if s.saved.len() > completed {
                // The first callback after the coordinator collected the
                // receipt gives an upper bound on post-to-publication.
                let latency = posted.elapsed();
                all.published.push(latency);
                if full {
                    standard.receipt(elapsed, completed, latency)?;
                }
                if video_only_requests {
                    video.receipt(elapsed, s, latency)?;
                }
                completed += 1;
                sent = None;
                if completed == count {
                    return Err(Error::Cancelled);
                }
            } else if posted.elapsed()
                > Duration::from_secs(if full || video_only_requests || display_gpu {
                    90
                } else {
                    6
                })
            {
                return Err(Error::Writer);
            }
        }
        let warmup = if automatic || display_gpu { 18 } else { 2 };
        if sent.is_none()
            && elapsed.as_secs() >= warmup + completed as u64
            && (!full || standard.ready(elapsed, s)?)
            && (!video_only_requests || video.ready(elapsed, s)?)
        {
            let posted = Instant::now();
            if bridge.save(audio(completed), false, options.quality.fps()) {
                if display_gpu {
                    assert!(s.stats.encoder.is_none());
                    assert!(metrics::Sample::read(s).retained >= 14 * SECOND);
                }
                let snapshot = bridge.status();
                assert_eq!((snapshot.size, snapshot.mbps), expected);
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
        if completed != count || session.saved.len() != count {
            return Err(Error::Writer);
        }
        for (i, name) in session.saved.iter().enumerate() {
            if !name.ends_with(if audio(i) { ".m4a" } else { ".mp4" }) {
                return Err(Error::Writer);
            }
            decode(
                Path::new(env!("KERWHAM_TOOLS")),
                &dir.join(name),
                expected.0,
                audio(i),
                automatic,
            )?;
        }
        Ok(())
    })();
    for file in &session.saved {
        fs::remove_file(dir.join(file))?;
    }
    fs::remove_dir(&dir)?;
    checked?;
    assert_eq!(session.acknowledged.len(), count);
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

// Test process only, excluding the generated game. Sample once a second
// from 3 s to 18 s, before saves and external decode start.
#[derive(Default)]
struct Trace {
    start: Option<(Duration, u64, u64)>,
    samples: usize,
    peak: usize,
    passes: usize,
}

impl Trace {
    fn sample(&mut self, elapsed: Duration, session: &Session<'_>) -> Result<(), Error> {
        self.passes += 1;
        if elapsed.as_secs() < 3 + self.samples as u64 || self.samples == 16 {
            return Ok(());
        }
        let (cpu, private) = crate::desktop::process_sample()?;
        let (time, ticks, inputs) = *self
            .start
            .get_or_insert((elapsed, cpu, session.stats.inputs));
        self.peak = self.peak.max(private);
        self.samples += 1;
        if self.samples == 1 {
            self.passes = 0;
        } else if self.samples == 16 {
            let seconds = (elapsed - time).as_secs_f64();
            let cores = thread::available_parallelism()?.get();
            let percent = (cpu - ticks) as f64 / 100_000. / seconds / cores as f64;
            let fps = (session.stats.inputs - inputs) as f64 / seconds;
            let sample = metrics::Sample::read(session);
            println!(
                "Trace cpu={percent:.4}% private_peak={} passes={} fps={fps:.2} retained={} bytes={} skips={} repeats={}",
                self.peak,
                self.passes,
                sample.retained,
                sample.total,
                session.stats.skips,
                session.stats.repeats
            );
            assert_eq!(session.assigned, [false; 3]);
            assert!(sample.retained >= 14 * SECOND);
        }
        Ok(())
    }
}

#[test]
#[ignore = "generated motion, 1080p60, game audio and three empty automatic slots, no global keys"]
fn automatic_replay_trace() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let mut times = Timings::default();
    preset(
        Window::silent_qhd()?,
        Quality::Standard,
        ([1920, 1080], 10),
        2,
        &mut times,
        Workload::Automatic,
    )?;
    println!(
        "F8/F9 ack {:?} receipt {:?}",
        times.accepted, times.published
    );
    Ok(())
}

#[test]
#[ignore = "generated 2560x1440 WGC window and silent game track, no global keys"]
fn larger_window_keeps_native_or_scales_to_the_default() -> Result<(), Error> {
    use crate::quality::{Bitrate, Resolution};
    let _mta = crate::initialize()?;
    let mut all = Timings::default();
    let native = Quality::Custom {
        resolution: Resolution::Native,
        fps: 60,
        bitrate: Bitrate::Auto,
    };
    for (quality, expected) in [
        (Quality::Standard, ([1920, 1080], 10)),
        (native, ([2560, 1440], 18)),
    ] {
        let child = Window::silent_qhd()?;
        let size = child.source()?.item().Size()?;
        assert_eq!([size.Width, size.Height], [2560, 1440]);
        preset(child, quality, expected, 1, &mut all, Workload::Quick)?;
    }
    Ok(())
}

#[test]
#[ignore = "display GPU D3D12 H.264, generated QHD child, silent game loopback, F8 and F9"]
fn display_gpu_preserves_video_and_sound_replays() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    preset(
        Window::silent_qhd()?,
        Quality::Standard,
        ([1920, 1080], 10),
        2,
        &mut Timings::default(),
        Workload::DisplayGpu,
    )
}

#[test]
#[ignore = "generated moving WGC child, game loopback, two hardware presets, 30 local saves"]
fn thirty_desktop_saves_and_full_decodes() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let mut all = Timings::default();
    for quality in [Quality::Standard, Quality::Economy] {
        preset(
            Window::silent_motion()?,
            quality,
            ([320, 180], 1),
            15,
            &mut all,
            Workload::Quick,
        )?;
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
#[ignore = "generated WGC window and silent game audio, no global keys"]
fn desktop_game_audio_survives_a_video_thread_stall() -> Result<(), Error> {
    game_audio_during_stall(true, 75)
}

#[test]
#[ignore = "console replay of generated WGC motion and silent process audio, no global keys"]
fn console_game_audio_survives_a_video_thread_stall() -> Result<(), Error> {
    game_audio_during_stall(false, 175)
}

fn game_audio_during_stall(desktop: bool, hold_ms: u64) -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let child = Window::silent_motion()?;
    let source = child.source()?;
    let options = Options::parse(std::iter::empty())?;
    // Manual and approved games use this bridge, without detection or app tracks.
    let bridge = desktop::Bridge::default();
    let mut session =
        Session::with_controls(&options, env::temp_dir(), Controls::notifications_only()?)?;
    session.desktop = desktop.then_some(&bridge);
    let mut before = None;
    let mut resumed = false;
    let run = session.record(&source, None, |s| {
        if s.start.elapsed() > Duration::from_secs(10) {
            return Err(Error::Clock);
        }
        if let Ok(audio) = s.replay.coverage(Save::Audio(Source::Game)) {
            if let Some(end) = before {
                if audio.end().0 >= end + SECOND / 10 && s.replay.coverage(Save::Video).is_ok() {
                    assert_eq!(s.drops, 0);
                    assert_eq!(s.key, KEY);
                    resumed = true;
                    return Err(Error::Cancelled);
                }
            } else {
                before = Some(audio.end().0);
                // Block only the video coordinator, just after it drains audio.
                // Use real WASAPI packets and keep the normal 40 ms drift guard.
                thread::sleep(Duration::from_millis(hold_ms));
            }
        }
        Ok(())
    });
    session.close()?;
    run?;
    assert!(resumed);
    assert_eq!(session.replay.usage(), kerwham::Usage::default());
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
                            resolution: crate::quality::Resolution::P1080,
                            fps: 30,
                            bitrate: crate::quality::Bitrate::Auto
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
