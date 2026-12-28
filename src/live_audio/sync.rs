//! Synthetic PCM at the WASAPI packet boundary. No endpoint or window is
//! opened. A five-second hardware-encoded fixture is repeated from its IDR.
use super::{Mixer, Pipeline, SECOND, mix_sources};
use crate::{Error, avc::Avc, hardware, qpc, replay_writer};
use kerwham::{Format, Key, Limits, Outcome, Policy, Replay, Sample, Save, Source, Time, Track};
use std::{
    env, fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

mod apps;

const KEY: Key = Key::new(1, 1);
const PERIOD: i64 = 5 * SECOND;
const PACKET: i64 = SECOND / 100;

fn realtime_requested() -> bool {
    env::var_os("KERWHAM_M2_SYNC_REALTIME").as_deref() == Some(std::ffi::OsStr::new("1800"))
}

fn retain_fixtures() -> bool {
    realtime_requested() || env::var_os("KERWHAM_KEEP_SYNTHETIC").is_some()
}

struct Pattern {
    avcc: Vec<u8>,
    frames: Vec<Vec<u8>>,
}

fn pattern() -> Result<Pattern, Error> {
    let mut avc = Avc::default();
    let mut frames = Vec::with_capacity(300);
    let result = hardware::synthetic(Some(330), |packet| {
        if frames.len() < 300 {
            let mut unit = Vec::new();
            let idr = avc.convert(&packet.bytes, &mut unit)?;
            if frames.is_empty() && !idr {
                return Err(Error::Avc);
            }
            frames.push(unit);
        }
        Ok(())
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(frames.len(), 300);
    Ok(Pattern {
        avcc: avc.config()?,
        frames,
    })
}

struct Device {
    path: Pipeline,
    amplitude: [f64; 2],
    period: i64,
    time: i64,
    units: u64,
}

impl Device {
    fn new(source: Source) -> Result<Self, Error> {
        let n = source as usize;
        Ok(Self {
            path: Pipeline::new(source)?,
            amplitude: [12_000.; 2],
            time: [0, 30_000, 60_000, 90_000, 120_000][n],
            period: PACKET + [-20, 0, 20, -10, 10][n], // -200, 0 and +200 ppm
            units: 0,
        })
    }

    fn ingest(
        &mut self,
        replay: &mut Replay,
        mut mixer: Option<&mut Mixer>,
        origin: i64,
        until: i64,
        now: i64,
    ) -> Result<(), Error> {
        while self.time + self.period <= until {
            // Synthetic inputs timestamp the same physical instant using
            // different clocks. Generate PCM from those instants, never from
            // the resampled output index being checked.
            let mut pcm = [[0i16; 2]; 480];
            let frequency = [600., 1200., 2400., 3000., 3600.][self.path.source as usize];
            let phase = self.time % PERIOD;
            if phase + self.period >= SECOND && phase < SECOND + SECOND / 10 {
                for (n, value) in pcm.iter_mut().enumerate() {
                    let t = phase + n as i64 * self.period / 480 - SECOND;
                    if (0..SECOND / 10).contains(&t) {
                        let angle = std::f64::consts::TAU * frequency * t as f64 / SECOND as f64;
                        let wave = angle.sin();
                        *value = self.amplitude.map(|level| (wave * level) as i16);
                    }
                }
            }
            self.path.accept(
                origin + self.time,
                now,
                &pcm,
                mixer.as_deref_mut(),
                |track, pts, duration, bytes| {
                    self.units += u64::from(matches!(track, Track::Audio(_)));
                    let t = Time(pts);
                    replay.push(Sample::new(KEY, track, t, t, duration, bytes))?;
                    Ok(())
                },
            )?;
            self.time += self.period;
        }
        Ok(())
    }
}

fn save(
    replay: &mut Replay,
    folder: &Path,
    kind: Save,
    end: i64,
    now: Duration,
) -> Result<thread::JoinHandle<Result<(), Error>>, Error> {
    fs::create_dir(folder)?;
    let dir = folder.to_owned();
    replay.request(kind, Time(end), now)?;
    let mut job = replay.seal(now)?;
    println!("{kind:?} span={} ticks", job.range().ticks());
    Ok(thread::Builder::new().spawn(move || {
        let name = replay_writer::save(&dir, &mut job)?;
        job.finish();
        if !retain_fixtures() {
            // Remove only this job's published file and its now empty
            // directory. Never enumerate or delete unrelated files.
            fs::remove_file(dir.join(name))?;
            fs::remove_dir(dir)?;
        }
        Ok(())
    })?)
}

fn finished(
    replay: &mut Replay,
    writer: thread::JoinHandle<Result<(), Error>>,
) -> Result<(), Error> {
    writer.join().map_err(|_| Error::Writer)??;
    assert_eq!(
        replay.take_receipt().map(|r| r.outcome()),
        Some(Outcome::Drained)
    );
    Ok(())
}

fn run(
    root: &Path,
    video: &Pattern,
    mask: u8,
    realtime: bool,
    mix_discord: bool,
) -> Result<(), Error> {
    let mut replay = Replay::new(Limits::new(100 * 1024 * 1024, 65_536)?);
    let asc = std::array::from_fn(|i| (mask & (1 << i) != 0).then_some([0x11, 0x90]));
    // Preserve the original three-input diagnostic matrix, including its
    // Discord-only file without a derived playback stream.
    let mut audio = crate::settings::AudioSettings::default();
    audio.discord.mix = mix_discord || mask == 4;
    let contributors = mix_sources(asc.map(|a| a.is_some()), &audio);
    let mut mixer = contributors.map(Mixer::new).transpose()?;
    let format = Format::new(KEY, [1920, 1080], &video.avcc, asc)?;
    replay.start(
        if mixer.is_some() {
            format.with_mix()?
        } else {
            format
        },
        Policy::new(15, 0)?,
    )?;
    let mut devices = Source::BASE
        .into_iter()
        .filter(|s| asc[*s as usize].is_some())
        .map(Device::new)
        .collect::<Result<Vec<_>, _>>()?;
    let length = if realtime { 1800 } else { 30 };
    let origin = qpc()?;
    let start = Instant::now();
    let mut warm = None;
    let mut frame = 0;
    let mut max_late = 0;
    // Feed another 200 ms of audio to expose finalized units at the cutoff.
    // Never drain the continuous transforms to force a complete selection.
    for step in 1..=length * 100 + 20 {
        let horizon = step * PACKET;
        let now = if realtime {
            let mut t = qpc()?;
            while t < origin + horizon {
                thread::sleep(Duration::from_millis(1));
                t = qpc()?;
            }
            max_late = max_late.max(t - origin - horizon);
            t
        } else {
            origin + horizon
        };
        while frame < length * 60 && (frame + 1) * SECOND / 60 <= horizon {
            let at = frame * SECOND / 60;
            let t = Time(origin + at);
            let duration = (frame + 1) * SECOND / 60 - at;
            replay.push(Sample::new(
                KEY,
                Track::Video,
                t,
                t,
                duration,
                &video.frames[(frame % 300) as usize],
            ))?;
            frame += 1;
        }
        for device in &mut devices {
            device.ingest(&mut replay, mixer.as_mut(), origin, horizon, now)?;
        }
        if step == 1220 && mask == 7 && !mix_discord {
            warm = Some(save(
                &mut replay,
                &root.join("warm"),
                Save::Video,
                origin + 12 * SECOND,
                start.elapsed(),
            )?);
        }
        if step % 6000 == 0 {
            println!(
                "Synthetic clock {} s, {} charged bytes, peak late {} ticks",
                step / 100,
                replay.usage().bytes(),
                max_late
            );
        }
    }
    if let Some(writer) = warm {
        finished(&mut replay, writer)?;
    }
    let end = origin + length * SECOND;
    println!(
        "mask={mask}, elapsed={:?}, AAC units={:?}",
        start.elapsed(),
        devices.iter().map(|d| d.units).collect::<Vec<_>>()
    );
    let case = if mix_discord {
        format!("mix{mask}")
    } else {
        mask.to_string()
    };
    let video_save = save(
        &mut replay,
        &root.join(case),
        Save::Video,
        end,
        start.elapsed(),
    )?;
    finished(&mut replay, video_save)?;
    if mask == 7 && !mix_discord {
        for source in Source::BASE {
            let audio_save = save(
                &mut replay,
                &root.join(format!("{source:?}")),
                Save::Audio(source),
                end,
                start.elapsed(),
            )?;
            finished(&mut replay, audio_save)?;
        }
    }
    replay.shutdown();
    assert_eq!((replay.usage().records(), replay.usage().bytes()), (0, 0));
    Ok(())
}

#[test]
#[ignore = "hardware H.264 and synthetic PCM. Set KERWHAM_KEEP_SYNTHETIC=1 for Verify-M2Sync.ps1"]
fn synthetic_sync_matrix() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let dir = env::temp_dir().join(format!("kerwham-sync-{}", std::process::id()));
    fs::create_dir(&dir)?;
    if retain_fixtures() {
        println!("Synthetic sync directory {}", dir.display());
    }
    let video = pattern()?;
    run(&dir, &video, 7, realtime_requested(), false)?;
    for mask in 0..7 {
        run(&dir, &video, mask, false, false)?;
    }
    for mask in [5, 6, 7] {
        run(&dir, &video, mask, false, true)?;
    }
    if !retain_fixtures() {
        fs::remove_dir(dir)?;
    }
    Ok(())
}
