//! One synchronous worker consumes a sealed replay. No duplicate snapshot,
//! hardware handles, interleave queue, live inputs or publication on failure.
use crate::{
    Error,
    mux::{self, AUDIO_LIMIT, Audio, Mux, PLAYBACK_MIX, SOUND_MIX},
    output::Temp,
    settings::ClipVerification,
    stop,
    storage::Reservation,
};
use kerwham::{Job, SECOND, Save, Source, Time, Track};
use std::{
    path::Path,
    time::{Duration, Instant, SystemTime},
};

/// Successful writer timings only. No path, packet data or per-frame sampling.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stages {
    pub(crate) setup: Duration,
    pub(crate) packets: Duration,
    pub(crate) finish: Duration,
    pub(crate) sync: Duration,
    pub(crate) verify: Duration,
    pub(crate) publish: Duration,
}

impl Stages {
    pub(crate) fn elapsed(self) -> Duration {
        self.setup + self.packets + self.finish + self.sync + self.verify + self.publish
    }
}

#[derive(Debug)]
pub(crate) struct Saved {
    pub(crate) name: String,
    pub(crate) stages: Stages,
}

/// Withhold one maximum padded AVC access unit and one AVIO buffer from the
/// live M2 quota. Muxing and verification are sequential on this worker.
pub(crate) const RESERVE: usize = 4 * 1024 * 1024 + 64 + 65_536;
const RATE: i64 = 48_000;
const UNIT: i64 = 1_024;

fn relative(time: Time, origin: Time) -> Result<i64, Error> {
    time.0
        .checked_sub(origin.0)
        .filter(|t| (0..=302 * SECOND).contains(t))
        .ok_or(Error::Clock)
}

fn headers(job: &Job) -> Result<(u32, Vec<Audio>), Error> {
    let origin = job.range().start();
    let video = match job.kind() {
        Save::Video => {
            let (first, count) = job.track_info(Track::Video).ok_or(Error::Avc)?;
            if first != origin {
                return Err(Error::Clock);
            }
            u32::try_from(count).map_err(|_| Error::Avc)?
        }
        Save::Audio(_) | Save::SoundMix => 0,
    };
    let mut tracks = Vec::with_capacity(AUDIO_LIMIT);
    // Both containers read the same packets. Only the MP4 carries originals
    // alongside this track. Keep the existing M4A stream identifier on disk.
    let (id, label) = if job.kind() == Save::SoundMix {
        (SOUND_MIX, "Sound Mix")
    } else {
        (PLAYBACK_MIX, "Playback Mix")
    };
    let mix = (
        Track::Mix,
        id,
        label,
        job.format().has_mix().then_some([0x11, 0x90]),
    );
    let sources = Source::ALL.map(|s| {
        (
            Track::Audio(s),
            s as u32,
            job.format().label(s),
            job.format().audio(s),
        )
    });
    for (track, id, label, asc) in std::iter::once(mix).chain(sources) {
        let enabled = match job.kind() {
            Save::Video => asc.is_some(),
            Save::Audio(chosen) => track == Track::Audio(chosen),
            Save::SoundMix => track == Track::Mix,
        };
        let info = job.track_info(track);
        if enabled != info.is_some() {
            return Err(Error::NoAudio);
        }
        if let Some((first, count)) = info {
            let offset = relative(first, origin)?;
            tracks.push(Audio::new(
                id,
                label,
                u32::try_from((offset * RATE + SECOND / 2) / SECOND).map_err(|_| Error::Clock)?,
                u32::try_from(count).map_err(|_| Error::NoAudio)?,
                asc.ok_or(Error::NoAudio)?,
            )?);
        }
    }
    Ok((video, tracks))
}

// Round the first AAC offset once, then stay on the 1,024-sample grid.
// Independently rounding 100 ns deltas near a half-sample boundary can
// introduce spurious 1,023 and 1,025 sample packets. Reject real drift.
fn audio_time(header: &Audio, index: u32, pts: i64, end: i64) -> Result<(i64, i64), Error> {
    if index >= header.units {
        return Err(Error::NoAudio);
    }
    let sample = i64::from(header.start_sample) + i64::from(index) * UNIT;
    let start = sample * SECOND / RATE;
    let stop = (sample + UNIT) * SECOND / RATE;
    let tolerance = (SECOND / (2 * RATE) + 2) as u64;
    if pts.abs_diff(start) > tolerance || end.abs_diff(stop) > tolerance {
        return Err(Error::Clock);
    }
    Ok((start, stop - start))
}

fn check_cancel(job: &Job) -> Result<(), Error> {
    if job.cancelled() || stop::cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn save(dir: &Path, job: &mut Job) -> Result<String, Error> {
    Ok(save_limited(dir, job, None, ClipVerification::default())?.name)
}

/// Return a generated basename only after successful no-replacement publication.
/// The coordinator finishes the job on success and drops it on any error.
pub(crate) fn save_limited(
    dir: &Path,
    job: &mut Job,
    limit: Option<u64>,
    verification: ClipVerification,
) -> Result<Saved, Error> {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| Error::Clock)?
        .as_millis();
    save_at(dir, job, stamp, limit, verification)
}

fn save_at(
    dir: &Path,
    job: &mut Job,
    stamp: u128,
    limit: Option<u64>,
    verification: ClipVerification,
) -> Result<Saved, Error> {
    let started = Instant::now();
    check_cancel(job)?;
    let payload = u64::try_from(job.payload_bytes()).map_err(|_| Error::Storage)?;
    let slot = Reservation::acquire(dir, limit, payload)?;
    let output = prepare(dir, job)?;
    let setup = started.elapsed();
    let verified = write_and_verify(output, job, verification)?;
    let publishing = Instant::now();
    slot.check_final(verified.bytes)?;
    let name = verified.temp.publish_replay(stamp, job)?;
    drop(slot);
    Ok(Saved {
        name,
        stages: Stages {
            setup,
            publish: publishing.elapsed(),
            ..verified.stages
        },
    })
}

struct Output {
    // Drop in this order on early return. The muxer owns the exclusive
    // file handle that must close before the cleanup guard can reopen it.
    mux: Mux,
    temp: Temp,
    video: u32,
    tracks: Vec<Audio>,
}

fn prepare(dir: &Path, job: &Job) -> Result<Output, Error> {
    check_cancel(job)?;
    let (video, tracks) = headers(job)?;
    let avcc = if video > 0 { job.format().avcc() } else { &[] };
    let (temp, file) = Temp::create_replay(dir, job.payload_bytes())?;
    let mux = Mux::replay(file, avcc, &tracks, job.format().size())?;
    Ok(Output {
        mux,
        temp,
        video,
        tracks,
    })
}

struct Verified {
    temp: Temp,
    bytes: u64,
    stages: Stages,
}

fn write_and_verify(
    mut output: Output,
    job: &mut Job,
    verification: ClipVerification,
) -> Result<Verified, Error> {
    let started = Instant::now();
    let origin = job.range().start();
    let mut sent = [0; AUDIO_LIMIT];
    while let Some(packet) = job.front() {
        check_cancel(job)?;
        let pts = relative(packet.pts(), origin)?;
        let end = relative(packet.end(), origin)?;
        let audio_id = match packet.track() {
            Track::Video => None,
            Track::Audio(s) => Some(s as u32),
            Track::Mix => Some(if output.video == 0 {
                SOUND_MIX
            } else {
                PLAYBACK_MIX
            }),
        };
        if let Some(id) = audio_id {
            let (i, header) = output
                .tracks
                .iter()
                .enumerate()
                .find(|(_, h)| h.source == id)
                .ok_or(Error::NoAudio)?;
            let stream = u32::from(output.video > 0) + i as u32;
            let (start, duration) = audio_time(header, sent[i], pts, end)?;
            output
                .mux
                .write(stream, packet.bytes(), start, duration, true)?;
            sent[i] += 1;
        } else {
            output
                .mux
                .write(0, packet.bytes(), pts, end - pts, packet.idr())?;
        }
        // av_write_frame has returned. Only the writer's independent, bounded
        // staging allocation can be reused on the next iteration.
        job.advance();
    }
    check_cancel(job)?;
    let written = Instant::now();
    let sync = output.mux.finish()?;
    let closed = Instant::now();
    check_cancel(job)?;
    // Use the same exclusive identity-checked handle for size and verification.
    // Publication still checks the identity again before the final move.
    let file = output.temp.reopen()?;
    let bytes = file.metadata()?.len();
    let checked = mux::verify_replay(file, output.video, &output.tracks, job, verification);
    check_cancel(job)?;
    checked?;
    Ok(Verified {
        temp: output.temp,
        bytes,
        stages: Stages {
            packets: written - started,
            finish: (closed - written).saturating_sub(sync),
            sync,
            verify: closed.elapsed(),
            ..Stages::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        avc::Avc,
        hardware,
        quality::{Bitrate, Quality, Resolution},
    };
    use ClipVerification::{Fast, Full};
    use kerwham::{Format, Key, Limits, Outcome, Policy, Replay, Sample};
    use std::{fs, time::Duration};

    type Test = Result<(), Box<dyn std::error::Error>>;
    const KEY: Key = Key::new(1, 1);
    const CONFIG: &[u8] = &[
        1, 100, 0, 42, 255, 225, 0, 5, 103, 100, 0, 42, 128, 1, 0, 2, 104, 192,
    ];
    const ASC: [u8; 2] = [0x11, 0x90];
    const SILENCE: &[u8] = &[0x21, 0x10, 0, 0, 0, 0x1c];

    fn new_replay(avcc: &[u8], mask: u8) -> Result<Replay, kerwham::Error> {
        let audio = std::array::from_fn(|i| (mask & (1 << i) != 0).then_some(ASC));
        let mut replay = Replay::new(Limits::new(176 * 1024 * 1024 - RESERVE, 65_536)?);
        replay.start(
            Format::new(KEY, [1920, 1080], avcc, audio)?,
            Policy::new(300, 30)?,
        )?;
        Ok(replay)
    }

    fn audio(replay: &mut Replay, mask: u8, end: i64) -> Test {
        for s in Source::BASE {
            if mask & (1 << s as u8) == 0 {
                continue;
            }
            let base = [0, 900_104, 1_200_000][s as usize];
            let tick = |i| base + i * UNIT * SECOND / RATE;
            for i in 0..=end * RATE / (SECOND * UNIT) {
                let at = Time(tick(i));
                replay.push(Sample::new(
                    KEY,
                    Track::Audio(s),
                    at,
                    at,
                    tick(i + 1) - at.0,
                    SILENCE,
                ))?;
            }
        }
        Ok(())
    }

    fn two_seconds_of_silence(replay: &mut Replay, track: Track) -> Test {
        let tick = |i| i * UNIT * SECOND / RATE;
        for i in 0..94_i64 {
            let at = Time(tick(i));
            replay.push(Sample::new(KEY, track, at, at, tick(i + 1) - at.0, SILENCE))?;
        }
        Ok(())
    }

    fn application_audio(replay: &mut Replay, full: bool) -> Test {
        if full {
            audio(replay, 7, 2 * SECOND)?;
        }
        // Include a non-contiguous selection where only the second app and
        // its adjusted playback mix are present. Keep App2's original ID.
        for track in [
            Track::Audio(Source::App1),
            Track::Audio(Source::App2),
            Track::Mix,
        ] {
            if !full && track == Track::Audio(Source::App1) {
                continue;
            }
            two_seconds_of_silence(replay, track)?;
        }
        Ok(())
    }

    #[test]
    fn automatic_headers_omit_unassigned_streams_and_preserve_slot_ids() -> Test {
        let mut replay = Replay::new(Limits::default());
        replay.start(
            Format::new(KEY, [1920, 1080], CONFIG, [Some(ASC), None, Some(ASC)])?
                .with_automatic()?
                .with_mix()?,
            Policy::default(),
        )?;
        replay.push(Sample::new(
            KEY,
            Track::Video,
            Time(0),
            Time(0),
            SECOND,
            &[0, 0, 0, 2, 0x65, 0xb8],
        ))?;
        for source in [Source::Game, Source::Discord, Source::App1, Source::App2] {
            two_seconds_of_silence(&mut replay, Track::Audio(source))?;
        }
        two_seconds_of_silence(&mut replay, Track::Mix)?;
        for expected in [&[PLAYBACK_MIX, 0][..], &[PLAYBACK_MIX, 0, 4]] {
            replay.request(Save::Video, Time(SECOND), Duration::ZERO)?;
            let mut job = replay.seal(Duration::ZERO)?;
            if expected.len() == 2 {
                replay.assign_application(Source::App2, "chrome.exe")?;
            }
            let (video, tracks) = headers(&job)?;
            assert_eq!(video, 1);
            assert_eq!(
                tracks.iter().map(|t| t.source).collect::<Vec<_>>(),
                expected
            );
            assert!(tracks.iter().all(|t| t.units == 46));
            while job.front().is_some() {
                job.advance();
            }
            job.finish();
            assert_eq!(
                replay.take_receipt().map(|r| r.outcome()),
                Some(Outcome::Drained)
            );
        }
        Ok(())
    }

    #[test]
    fn f9_publishes_the_full_five_minute_mix_without_a_video_frame() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-long-mix-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut replay = Replay::new(Limits::default());
        replay.start(
            Format::awaiting_video(KEY, [1920, 1080], [Some(ASC), Some(ASC), None])?.with_mix()?,
            Policy::new(300, 0)?,
        )?;
        // Feed whole silent access units, no wall-clock wait or live input.
        let tick = |i| i * UNIT * SECOND / RATE;
        for i in 0..14_063_i64 {
            let at = Time(tick(i));
            replay.push(Sample::new(
                KEY,
                Track::Mix,
                at,
                at,
                tick(i + 1) - at.0,
                SILENCE,
            ))?;
        }
        replay.request(Save::SoundMix, Time(tick(14_063)), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        assert_eq!(job.track_info(Track::Mix), Some((Time(tick(1)), 14_062)));
        let path = dir.join(save(&dir, &mut job)?);
        job.finish();
        let sound = Audio::new(SOUND_MIX, "Sound Mix", 0, 14_062, ASC)?;
        mux::verify(fs::File::open(&path)?, 0, &[sound])?;
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn mixed_f9_publishes_one_verified_sound_mix_without_video_or_originals() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-f9-mix-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut replay = Replay::new(Limits::default());
        replay.start(
            Format::awaiting_video(KEY, [1920, 1080], [Some(ASC), Some(ASC), None])?.with_mix()?,
            Policy::default(),
        )?;
        audio(&mut replay, 3, 2 * SECOND)?;
        two_seconds_of_silence(&mut replay, Track::Mix)?;
        replay.request(Save::SoundMix, Time(2 * SECOND), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let path = dir.join(save(&dir, &mut job)?);
        job.finish();
        assert_eq!(path.extension().and_then(|ext| ext.to_str()), Some("m4a"));
        let sound = Audio::new(SOUND_MIX, "Sound Mix", 0, 93, ASC)?;
        mux::verify(fs::File::open(&path)?, 0, &[sound])?;
        let game = Audio::new(Source::Game as u32, "Game", 0, 93, ASC)?;
        assert!(mux::verify(fs::File::open(&path)?, 0, &[game]).is_err());
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn application_f9_preserves_the_specific_second_app_label() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-app-sound-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut replay = Replay::new(Limits::default());
        replay.start(
            Format::awaiting_video(KEY, [1920, 1080], [None; 3])?
                .with_application(Source::App2, "Réunion.exe")?
                .with_mix()?,
            Policy::default(),
        )?;
        application_audio(&mut replay, false)?;
        replay.request(Save::Audio(Source::App2), Time(2 * SECOND), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let path = dir.join(save(&dir, &mut job)?);
        job.finish();
        assert_eq!(path.extension().and_then(|ext| ext.to_str()), Some("m4a"));
        let header = |label| Audio::new(Source::App2 as u32, label, 0, 93, ASC);
        mux::verify(fs::File::open(&path)?, 0, &[header("App 2 - Réunion.exe")?])?;
        assert!(mux::verify(fs::File::open(&path)?, 0, &[header("App 2 - Other.exe")?]).is_err());
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn audio_collision_retries_and_cancellation_keeps_the_original() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-save-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut replay = new_replay(CONFIG, 1)?;
        audio(&mut replay, 1, SECOND)?;
        let kind = Save::Audio(Source::Game);
        let now = Duration::ZERO;
        let id = replay.request(kind, Time(213_333), now)?;
        let mut job = replay.seal(now)?;
        let original = dir.join(format!("Kerwham-42-{id}-0.m4a"));
        fs::write(&original, b"existing")?;
        let name = save_at(&dir, &mut job, 42, None, Fast)?.name;
        job.finish();
        assert_eq!(name, format!("Kerwham-42-{id}-1.m4a"));
        assert_eq!(
            replay.take_receipt().map(|r| r.outcome()),
            Some(Outcome::Drained)
        );
        assert!(fs::metadata(dir.join(&name))?.len() > 0);
        fs::remove_file(dir.join(name))?;

        let id = replay.request(kind, Time(SECOND), now)?;
        let mut job = replay.seal(now)?;
        replay.cancel(id);
        assert!(matches!(save(&dir, &mut job), Err(Error::Cancelled)));
        drop(job);
        assert_eq!(
            replay.take_receipt().map(|r| r.outcome()),
            Some(Outcome::Cancelled)
        );
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        assert_eq!(fs::read(&original)?, b"existing");
        fs::remove_file(original)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn folder_limit_checks_both_payload_and_muxed_size_and_accepts_exact_fit() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-budget-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut replay = new_replay(CONFIG, 1)?;
        audio(&mut replay, 1, SECOND)?;
        let kind = Save::Audio(Source::Game);
        let now = Duration::ZERO;
        replay.request(kind, Time(SECOND), now)?;
        let mut job = replay.seal(now)?;
        let payload = u64::try_from(job.payload_bytes())?;
        let name = save(&dir, &mut job)?;
        job.finish();
        let file = dir.join(name);
        let size = fs::metadata(&file)?.len();
        assert!(size > payload);
        assert_eq!(
            replay.take_receipt().map(|r| r.outcome()),
            Some(Outcome::Drained)
        );
        for extra in [payload - 1, size - 1] {
            replay.request(kind, Time(SECOND), now)?;
            let mut job = replay.seal(now)?;
            assert!(matches!(
                save_limited(&dir, &mut job, Some(size + extra), Fast),
                Err(Error::Storage)
            ));
            // Reject on admission before draining or after verification as appropriate.
            assert_eq!(job.front().is_some(), extra < payload);
            drop(job);
            assert_eq!(
                replay.take_receipt().map(|r| r.outcome()),
                Some(Outcome::Failed)
            );
            assert_eq!(fs::read_dir(&dir)?.count(), 1);
        }
        replay.request(kind, Time(SECOND), now)?;
        let mut job = replay.seal(now)?;
        let second = save_limited(&dir, &mut job, Some(size * 2), Fast)?.name;
        job.finish();
        assert_eq!(crate::storage::usage(&dir)?, size * 2);
        fs::remove_file(dir.join(second))?;
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn full_disk_then_shutdown_after_verification_publish_nothing() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-full-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let original = dir.join("earlier.m4a");
        fs::write(&original, b"previous")?;
        let mut replay = new_replay(CONFIG, 1)?;
        audio(&mut replay, 1, SECOND)?;
        let usage = replay.usage();
        let kind = Save::Audio(Source::Game);
        let now = Duration::ZERO;
        let id = replay.request(kind, Time(SECOND), now)?;
        let mut job = replay.seal(now)?;
        let mut output = prepare(&dir, &job)?;
        output.mux.simulate_full_disk();
        assert!(matches!(
            write_and_verify(output, &mut job, Fast),
            Err(Error::Mux(_))
        ));
        drop(job);
        assert_eq!(
            replay.take_receipt().map(|r| (r.id(), r.outcome())),
            Some((id, Outcome::Failed))
        );
        assert!(replay.take_receipt().is_none());
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        assert_eq!(replay.usage(), usage);

        // A retry can still verify the same history. Shut down just before
        // the move, after the decoder and file handles have both closed.
        let id = replay.request(kind, Time(SECOND), now)?;
        let mut job = replay.seal(now)?;
        let verified = write_and_verify(prepare(&dir, &job)?, &mut job, Full)?;
        replay.shutdown();
        assert!(matches!(
            verified.temp.publish_replay(37, &job),
            Err(Error::Cancelled)
        ));
        drop(job);
        assert_eq!(
            replay.take_receipt().map(|r| (r.id(), r.outcome())),
            Some((id, Outcome::Cancelled))
        );
        assert!(replay.take_receipt().is_none());
        assert_eq!(replay.usage(), kerwham::Usage::default());
        assert_eq!(fs::read(&original)?, b"previous");
        fs::remove_file(original)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn exhausting_all_final_names_leaves_every_file_intact() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-collisions-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut replay = new_replay(CONFIG, 1)?;
        audio(&mut replay, 1, SECOND)?;
        let kind = Save::Audio(Source::Game);
        let id = replay.request(kind, Time(SECOND), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let name = |n| dir.join(format!("Kerwham-37-{id}-{n}.m4a"));
        for n in 0..32u8 {
            fs::write(name(n), [n])?;
        }
        assert!(matches!(
            save_at(&dir, &mut job, 37, None, Fast),
            Err(Error::Move(_))
        ));
        drop(job);
        assert_eq!(
            replay.take_receipt().map(|r| r.outcome()),
            Some(Outcome::Failed)
        );
        assert!(replay.take_receipt().is_none());
        for n in 0..32u8 {
            assert_eq!(fs::read(name(n))?, [n]);
            fs::remove_file(name(n))?;
        }
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn stalled_writer_retains_pins_until_its_owner_returns() -> Test {
        use std::sync::mpsc::sync_channel;
        const LIMIT: usize = 4 * SILENCE.len();
        let dir = std::env::temp_dir().join(format!("kerwham-stall-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut replay = Replay::new(Limits::new(LIMIT, 4)?);
        replay.start(
            Format::new(KEY, [1920, 1080], CONFIG, [Some(ASC), None, None])?,
            Policy::default(),
        )?;
        let kind = Save::Audio(Source::Game);
        audio(&mut replay, 1, 426_666)?;
        let pinned = replay.usage();
        let id = replay.request(kind, Time(426_666), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let (opened, ready) = sync_channel(1);
        let (resume, blocked) = sync_channel(1);
        let folder = dir.clone();
        let writer = std::thread::spawn(move || -> Result<(), Error> {
            let output = prepare(&folder, &job)?;
            // Hold a real open muxer and file on the writer thread, without
            // depending on scheduler timing or an actually unresponsive disk.
            opened.send(()).map_err(|_| Error::Writer)?;
            blocked
                .recv_timeout(Duration::from_secs(10))
                .map_err(|_| Error::Writer)?;
            let verified = write_and_verify(output, &mut job, Fast)?;
            verified.temp.publish_replay(37, &job)?;
            job.finish();
            Ok(())
        });
        ready.recv_timeout(Duration::from_secs(10))?;
        let later = Duration::from_secs(1);
        replay.tick(later)?; // past the pending deadline, but already sealed
        assert_eq!(
            replay.request(kind, Time(426_666), later),
            Err(kerwham::Error::Busy)
        );
        let sample = |at, duration, bytes| {
            Sample::new(
                KEY,
                Track::Audio(Source::Game),
                Time(at),
                Time(at),
                duration,
                bytes,
            )
        };
        replay.push(sample(426_666, 213_334, SILENCE))?;
        replay.push(sample(640_000, 213_333, SILENCE))?;
        assert_eq!(replay.usage().bytes(), LIMIT);
        // Even after eviction there is one byte too little for the burst.
        assert_eq!(
            replay.push(sample(853_333, 213_333, &[0; 13])),
            Err(kerwham::Error::Bytes)
        );
        assert_eq!(replay.usage(), pinned);
        replay.shutdown();
        assert_eq!(replay.usage(), pinned);
        assert!(replay.take_receipt().is_none());
        resume.send(())?;
        assert!(matches!(
            writer.join().map_err(|_| Error::Writer)?,
            Err(Error::Cancelled)
        ));
        assert_eq!(replay.usage(), kerwham::Usage::default());
        assert_eq!(
            replay.take_receipt().map(|r| (r.id(), r.outcome())),
            Some((id, Outcome::Cancelled))
        );
        assert!(replay.take_receipt().is_none());
        fs::remove_dir(dir)?;
        Ok(())
    }

    fn trial(replay: &mut Replay, dir: &Path, kind: Save, end: i64) -> Test {
        let now = Duration::ZERO;
        let id = replay.request(kind, Time(end), now)?;
        assert_eq!(
            replay.request(kind, Time(end), now),
            Err(kerwham::Error::Busy)
        );
        let mut job = replay.seal(now)?;
        let range = job.range();
        let name = save_limited(dir, &mut job, None, Full)?.name;
        assert!(job.front().is_none());
        job.finish();
        assert_eq!(
            replay
                .take_receipt()
                .map(|r| (r.id(), r.range(), r.outcome())),
            Some((id, Some(range), Outcome::Drained))
        );
        assert!(replay.take_receipt().is_none());
        assert!(fs::metadata(dir.join(&name))?.len() > 0);
        fs::remove_file(dir.join(&name))?;
        Ok(())
    }

    fn generated_video(replay: &mut Replay, quality: Quality, source: [u32; 2]) -> Test {
        generated_video_with(replay, quality, source, |_, _| {})
    }

    fn generated_video_with(
        replay: &mut Replay,
        quality: Quality,
        source: [u32; 2],
        mut edit: impl FnMut(i64, &mut Vec<u8>),
    ) -> Test {
        let mut avc = Avc::default();
        let mut bytes = Vec::new();
        let mut frame = 0_i64;
        hardware::synthetic_profile(quality, source, 2, None, |mut packet| {
            edit(frame, &mut packet.bytes);
            avc.convert(&packet.bytes, &mut bytes)?;
            if frame == 0 {
                replay.configure_video(KEY, &avc.config()?)?;
            }
            let at = Time(packet.pts);
            frame += 1;
            let duration = frame * SECOND / i64::from(quality.fps()) - at.0;
            replay.push(Sample::new(KEY, Track::Video, at, at, duration, &bytes))?;
            Ok(())
        })?;
        assert_eq!(frame, 2 * i64::from(quality.fps()));
        Ok(())
    }

    #[test]
    #[ignore = "requires hardware H.264 on the capture adapter"]
    fn interleaved_aac_damage_fails_both_modes_before_publication() -> Test {
        let mut replay = Replay::new(Limits::default());
        replay.start(
            Format::awaiting_video(KEY, [1920, 1080], [Some(ASC), Some(ASC), None])?,
            Policy::new(15, 0)?,
        )?;
        generated_video(&mut replay, Quality::Standard, [1920, 1080])?;
        two_seconds_of_silence(&mut replay, Track::Audio(Source::Game))?;
        let tick = |i| i * UNIT * SECOND / RATE;
        for i in 0..94_i64 {
            let at = Time(tick(i));
            // Truncate one AAC unit away from both audio seek targets.
            let bytes = if i == 12 { &SILENCE[..1] } else { SILENCE };
            replay.push(Sample::new(
                KEY,
                Track::Audio(Source::Microphone),
                at,
                at,
                tick(i + 1) - at.0,
                bytes,
            ))?;
        }
        let dir = std::env::temp_dir().join(format!("kerwham-bad-aac-{}", std::process::id()));
        fs::create_dir(&dir)?;
        for mode in [Fast, Full] {
            replay.request(Save::Video, Time(2 * SECOND), Duration::ZERO)?;
            let mut job = replay.seal(Duration::ZERO)?;
            let result = save_limited(&dir, &mut job, None, mode);
            drop(job);
            assert!(
                matches!(
                    result,
                    Err(Error::Mux(mux::Error::Native(
                        "AAC metadata, timing or decode",
                        _
                    )))
                ),
                "{result:?}"
            );
            assert_eq!(
                replay.take_receipt().map(|r| r.outcome()),
                Some(Outcome::Failed)
            );
            assert_eq!(replay.pinned_bytes(), 0);
            assert_eq!(fs::read_dir(&dir)?.count(), 0);
        }
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    #[ignore = "requires hardware H.264 on the capture adapter"]
    fn damaged_slice_fails_sequential_decode_before_publication() -> Test {
        // A predicted frame outside the seek ranges requires Full verification.
        reject_damaged_slice(Full, 5..30, 1, "full H.264 decode or timing")
    }

    #[test]
    #[ignore = "requires hardware H.264 on the capture adapter"]
    fn fast_verification_rejects_damaged_keyframes_before_publication() -> Test {
        reject_damaged_slice(Fast, 0..1, 5, "H.264 packet timing or keyframe decode")
    }

    fn reject_damaged_slice(
        verification: ClipVerification,
        frames: std::ops::Range<i64>,
        nal_type: u8,
        stage: &str,
    ) -> Test {
        let mut replay = Replay::new(Limits::default());
        replay.start(
            Format::awaiting_video(KEY, [1920, 1080], [None; 3])?,
            Policy::new(15, 0)?,
        )?;
        // Preserve the header and let Avc write a valid length for the shortened NAL.
        let mut damaged = false;
        generated_video_with(&mut replay, Quality::Standard, [1920, 1080], |i, unit| {
            if !damaged
                && frames.contains(&i)
                && let Some(start) = unit
                    .windows(4)
                    .position(|b| matches!(b, [0, 0, 1, n] if n & 31 == nal_type))
                && unit.len() > start + 3 + 32
            {
                unit.truncate(start + 3 + 16);
                damaged = true;
            }
        })?;
        assert!(damaged);
        let id = replay.request(Save::Video, Time(2 * SECOND), Duration::ZERO)?;
        let mut job = replay.seal(Duration::ZERO)?;
        let dir =
            std::env::temp_dir().join(format!("kerwham-damaged-{nal_type}-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let result = save_limited(&dir, &mut job, None, verification);
        drop(job);
        assert!(
            matches!(
                result,
                Err(Error::Mux(mux::Error::Native(failed, _))) if failed == stage
            ),
            "{result:?}"
        );
        assert_eq!(
            replay.take_receipt().map(|r| (r.id(), r.outcome())),
            Some((id, Outcome::Failed))
        );
        assert_eq!(replay.pinned_bytes(), 0);
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    #[ignore = "requires hardware H.264 on the capture adapter, generated video and AAC only"]
    fn application_mp4_decodes_and_seeks_full_and_sparse_mixes() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-app-video-{}", std::process::id()));
        fs::create_dir(&dir)?;
        for full in [false, true] {
            let quality = Quality::Standard;
            let mut format = Format::awaiting_video(KEY, quality.size(), [full.then_some(ASC); 3])?
                .with_application(Source::App2, "Réunion.exe")?;
            if full {
                format = format.with_application(Source::App1, "Chat.exe")?;
            }
            let mut replay = Replay::new(Limits::default());
            replay.start(format.with_mix()?, Policy::default())?;
            generated_video(&mut replay, quality, [1920, 1080])?;
            application_audio(&mut replay, full)?;
            if full {
                trial(&mut replay, &dir, Save::SoundMix, 2 * SECOND)?;
            }
            trial(&mut replay, &dir, Save::Video, 2 * SECOND)?;
            trial(&mut replay, &dir, Save::Audio(Source::App2), 2 * SECOND)?;
        }
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    #[ignore = "requires same-adapter D3D11 video processing and H.264 hardware"]
    fn hardware_quality_matrix_decodes_all_tracks_and_seeks() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-presets-{}", std::process::id()));
        fs::create_dir(&dir)?;
        for quality in [
            Quality::Standard,
            Quality::Economy,
            Quality::Custom {
                resolution: Resolution::P1080,
                fps: 30,
                bitrate: Bitrate::Manual(1),
            },
            Quality::Custom {
                resolution: Resolution::P720,
                fps: 60,
                bitrate: Bitrate::Manual(20),
            },
        ] {
            // The fixture renders exactly two seconds. The writer independently
            // checks MP4 dimensions and every decoded frame against this job.
            let mut replay = Replay::new(Limits::new(176 * 1024 * 1024 - RESERVE, 65_536)?);
            replay.start(
                Format::awaiting_video(KEY, quality.size(), [Some(ASC); 3])?,
                Policy::new(15, 0)?,
            )?;
            generated_video(&mut replay, quality, [1920, 1080])?;
            audio(&mut replay, 7, 2 * SECOND)?;
            trial(&mut replay, &dir, Save::Video, 2 * SECOND)?;
            println!(
                "Verified {quality:?}, {} video frames, three AAC tracks",
                2 * quality.fps()
            );
        }
        fs::remove_dir(dir)?;
        Ok(())
    }

    fn check_dynamic_clip(file: &Path, [width, height]: [u16; 2], frames: u32) -> Test {
        use std::{os::windows::process::CommandExt, process::Command};
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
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
        let probe = tool("ffprobe.exe")
            .args([
                "-show_entries",
                "stream=codec_name,width,height,has_b_frames,nb_frames",
                "-of",
                "csv=p=0",
            ])
            .arg(file)
            .output()?;
        let found = String::from_utf8_lossy(&probe.stdout);
        let expected = format!("h264,{width},{height},0,{frames}");
        if !probe.status.success() || !probe.stderr.is_empty() || found.trim() != expected {
            return Err(format!("Expected {expected}, got {found:?}").into());
        }
        let decode = tool("ffmpeg.exe")
            .args(["-nostdin", "-xerror", "-err_detect", "explode", "-i"])
            .arg(file)
            .args(["-map", "0", "-f", "null", "-"])
            .status()?;
        if !decode.success() {
            return Err(Error::Writer.into());
        }
        println!("Decoded {expected}");
        Ok(())
    }

    #[test]
    #[ignore = "generated textures only, requires 4K60 hardware H.264 and staged media tools"]
    fn dynamic_resolution_decodes_generated_windows() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-resolution-{}", std::process::id()));
        let uhd = [3840, 2160];
        for (source, resolution, fps, expected) in [
            ([1367, 769], Resolution::Native, 60, [1366, 768]),
            ([3440, 1440], Resolution::P1080, 60, [1920, 804]),
            (uhd, Resolution::P720, 30, [1280, 720]),
            (uhd, Resolution::P1080, 60, [1920, 1080]),
            (uhd, Resolution::P1440, 60, [2560, 1440]),
            (uhd, Resolution::P2160, 60, [3840, 2160]),
            ([3440, 1440], Resolution::Native, 60, [3440, 1440]),
            ([1280, 720], Resolution::P2160, 60, [1280, 720]),
        ] {
            let quality = Quality::Custom {
                resolution,
                fps,
                bitrate: Bitrate::Auto,
            };
            let profile = quality.resolve(source).ok_or(Error::Size)?;
            assert_eq!(profile.size(), expected);
            println!(
                "Source {source:?} · {resolution:?} · {} Mb/s",
                profile.mbps()
            );
            let mut replay = Replay::new(Limits::new(176 * 1024 * 1024 - RESERVE, 65_536)?);
            replay.start(
                Format::awaiting_video(KEY, profile.size(), [None; 3])?,
                Policy::new(15, 0)?,
            )?;
            generated_video(&mut replay, quality, source)?;
            replay.request(Save::Video, Time(2 * SECOND), Duration::ZERO)?;
            let mut job = replay.seal(Duration::ZERO)?;
            fs::create_dir(&dir)?;
            let checked = match save(&dir, &mut job) {
                Ok(name) => {
                    job.finish();
                    let file = dir.join(name);
                    let result = check_dynamic_clip(&file, expected, 2 * fps);
                    fs::remove_file(file)?;
                    result
                }
                Err(error) => Err(error.into()),
            };
            fs::remove_dir(&dir)?;
            checked?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires hardware H.264 on the capture adapter"]
    fn randomized_saves_from_hardware_video() -> Test {
        let dir = std::env::temp_dir().join(format!("kerwham-matrix-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut avc = Avc::default();
        let mut frames = Vec::new();
        hardware::synthetic(None, |packet| {
            if frames.len() < 120 {
                let mut bytes = Vec::new();
                avc.convert(&packet.bytes, &mut bytes)?;
                frames.push(bytes);
            }
            Ok(())
        })?;
        let avcc = avc.config()?;
        let mut seed = 0x4d32_u32;
        let mut counts = [0; 2];
        for mask in 0..8 {
            let mut replay = new_replay(&avcc, mask)?;
            let tick = |i: i64| i * SECOND / 60 + (i % 2) * 13_579;
            for (i, bytes) in frames.iter().enumerate() {
                let i = i as i64;
                let at = Time(tick(i));
                replay.push(Sample::new(
                    KEY,
                    Track::Video,
                    at,
                    at,
                    tick(i + 1) - at.0,
                    bytes,
                ))?;
            }
            audio(&mut replay, mask, 2 * SECOND)?;
            let sources = Source::BASE
                .into_iter()
                .filter(|s| mask & (1 << *s as u8) != 0)
                .collect::<Vec<_>>();
            for _ in (mask..100).step_by(8) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let kind = if sources.is_empty() || seed & 1 == 0 {
                    counts[0] += 1;
                    Save::Video
                } else {
                    counts[1] += 1;
                    Save::Audio(sources[(seed >> 16) as usize % sources.len()])
                };
                let end = SECOND / 5 + i64::from(seed) % (9 * SECOND / 5);
                trial(&mut replay, &dir, kind, end)?;
            }
            replay.pause();
            assert_eq!(replay.usage().records(), 0);
        }
        println!(
            "Randomized replay saves MP4={} M4A={}",
            counts[0], counts[1]
        );

        // A repeating, independently decodable still exercises version-1
        // MP4 durations and the largest legal window at the tick boundary.
        let mut long = new_replay(&avcc, 7)?;
        let end = 302 * SECOND - 1;
        for i in 0..151 {
            let at = Time(i * 2 * SECOND);
            let duration = (end - at.0).min(2 * SECOND);
            long.push(Sample::new(KEY, Track::Video, at, at, duration, &frames[0]))?;
        }
        audio(&mut long, 7, end)?;
        assert_eq!(long.range(Save::Video, Time(end))?.ticks(), end);
        trial(&mut long, &dir, Save::Video, end)?;
        trial(&mut long, &dir, Save::Audio(Source::Discord), end)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
