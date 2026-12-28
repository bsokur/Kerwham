//! The scanner only resolves process identities. Each automatic client lives
//! on a private MTA so device enumeration and a slow activation cannot stall
//! the game's audio clock. The existing audio owner encodes all three lanes.
use super::{Message, enqueue, post};
use crate::{
    Error, aac,
    approvals::unlocked,
    identity::{
        Process,
        automatic::{Candidate, Watch},
    },
    live::desktop::Bridge,
    live_audio::{Mixer, encode, ticks, validate_age},
    qpc, stop,
    wasapi::Input,
};
use kerwham::{SECOND, Source, Track};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const BLOCK: usize = 1024;
const RATE: i64 = 48_000;
// At most 250 ms per app. Render 50 ms behind QPC to allow the corresponding
// loopback packets to arrive. Never retimestamp game or microphone samples.
const CAP: usize = RATE as usize / 4;
const DELAY: i64 = SECOND / 20;

pub(super) struct Config {
    game: Arc<Process>,
    stop: Arc<AtomicBool>,
    #[cfg(test)]
    allowed: Arc<Mutex<Option<Process>>>,
}

impl Config {
    pub(super) fn new(game: &Process, ui: &Bridge) -> Result<Self, Error> {
        let pinned = Process::open(game.pid())?;
        if !game.matches_instance(pinned.pid(), pinned.created())? {
            return Err(Error::Identity);
        }
        Ok(Self {
            game: Arc::new(pinned),
            stop: Arc::clone(&ui.stop),
            #[cfg(test)]
            allowed: Arc::clone(&ui.allowed_app),
        })
    }
}

// One writer and one reader. An unoccupied region is silence. The only
// shared critical sections copy PCM or move a single executable basename.
struct Timeline {
    next: i64,
    samples: Vec<[i16; 2]>,
    label: Option<String>,
    assigned: bool,
}

impl Timeline {
    fn new() -> Self {
        Self {
            next: 0,
            samples: vec![[0; 2]; CAP],
            label: None,
            assigned: false,
        }
    }

    fn insert(&mut self, at: i64, frames: &[[i16; 2]]) -> Result<(), Error> {
        let ahead = usize::try_from(at.checked_sub(self.next).ok_or(Error::Clock)?)
            .map_err(|_| Error::AudioBacklog)?;
        if frames.len() > CAP || ahead > CAP - frames.len() {
            return Err(Error::AudioBacklog);
        }
        let pos = at.rem_euclid(CAP as i64) as usize;
        let n = frames.len().min(CAP - pos);
        self.samples[pos..pos + n].copy_from_slice(&frames[..n]);
        self.samples[..frames.len() - n].copy_from_slice(&frames[n..]);
        Ok(())
    }

    fn take(&mut self, pcm: &mut [i16; 2048]) {
        let pos = self.next.rem_euclid(CAP as i64) as usize;
        let n = BLOCK.min(CAP - pos);
        let out = pcm.as_chunks_mut::<2>().0;
        out[..n].copy_from_slice(&self.samples[pos..pos + n]);
        self.samples[pos..pos + n].fill([0; 2]);
        out[n..].copy_from_slice(&self.samples[..BLOCK - n]);
        self.samples[..BLOCK - n].fill([0; 2]);
        self.next += BLOCK as i64;
    }
}

struct Shared {
    origin: i64,
    retired: AtomicBool,
    ports: [Mutex<Timeline>; 3],
    full: AtomicBool,
    unavailable: AtomicBool,
}

struct Reader {
    process: Arc<Process>,
    end: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), Error>>>,
}

impl Reader {
    fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn join(&mut self) -> Result<(), Error> {
        self.end.store(true, Ordering::Release);
        self.worker
            .take()
            .map_or(Ok(()), |t| t.join().map_err(|_| Error::NoAudio)?)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.join();
    }
}

// Keep the basename and full path reserved after process exit. The local
// path participates in a restart match but never leaves this worker.
#[derive(Default)]
struct Reservation {
    identity: Option<(String, PathBuf)>,
    reader: Option<Reader>,
}

enum Choice {
    Open(usize),
    AlreadyOpen,
    Conflict,
    Full,
}

fn choose(slots: &[Reservation; 3], candidate: &Candidate) -> Choice {
    let key = candidate.name.to_lowercase();
    for (i, slot) in slots.iter().enumerate() {
        if let Some((name, path)) = &slot.identity
            && name == &key
        {
            if *path != candidate.path {
                return Choice::Conflict;
            }
            return match &slot.reader {
                None => Choice::Open(i),
                Some(r)
                    if r.process.pid() == candidate.process.pid()
                        && r.process.created() == candidate.process.created() =>
                {
                    Choice::AlreadyOpen
                }
                Some(_) => Choice::Conflict,
            };
        }
    }
    slots
        .iter()
        .position(|s| s.identity.is_none())
        .map_or(Choice::Full, Choice::Open)
}

fn scan(
    watch: &mut Watch,
    config: &Config,
    slots: &mut [Reservation; 3],
    shared: &Arc<Shared>,
) -> Result<(), Error> {
    for (i, slot) in slots.iter_mut().enumerate() {
        if slot.reader.as_ref().is_some_and(Reader::finished)
            && let Some(mut reader) = slot.reader.take()
        {
            watch.invalidate();
            if reader.join().is_err() {
                shared.unavailable.store(true, Ordering::Release);
            }
            if !shared.ports[i].lock().map_err(|_| Error::NoAudio)?.assigned {
                slot.identity = None;
            }
        }
    }
    let bound = slots
        .each_ref()
        .map(|slot| slot.reader.as_ref().map(|r| r.process.as_ref()));
    for app in watch.discover(&config.game, bound)? {
        if stop::cancelled() || shared.retired.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        // A test build can open only a fixture explicitly pinned by the test.
        #[cfg(test)]
        if !config
            .allowed
            .lock()
            .map_err(|_| Error::Identity)?
            .as_ref()
            .is_some_and(|p| {
                p.matches_instance(app.process.pid(), app.process.created())
                    .unwrap_or(false)
            })
        {
            continue;
        }
        let index = match choose(slots, &app) {
            Choice::AlreadyOpen => continue,
            Choice::Conflict => {
                shared.unavailable.store(true, Ordering::Release);
                continue;
            }
            Choice::Full => {
                shared.full.store(true, Ordering::Release);
                continue;
            }
            Choice::Open(i) => i,
        };
        // A spawn or activation failure may leave the exact same bound
        // roots by the next tick. Retry on that tick even in this case.
        watch.invalidate();
        let process = Arc::new(app.process);
        let mut roots = vec![Arc::clone(&process), Arc::clone(&config.game)];
        roots.extend(
            slots
                .iter()
                .filter_map(|s| s.reader.as_ref().map(|r| Arc::clone(&r.process))),
        );
        let announce = slots[index].identity.is_none().then(|| app.name.clone());
        let end = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&end);
        let output = Arc::clone(shared);
        let stop = Arc::clone(&config.stop);
        let worker = thread::Builder::new()
            .name("app-loopback".into())
            .spawn(move || {
                let _mta = crate::initialize()?;
                stop::scoped(stop, || read(&roots, &done, &output, index, announce))
            })?;
        slots[index] = Reservation {
            identity: Some((app.name.to_lowercase(), app.path)),
            reader: Some(Reader {
                process,
                end,
                worker: Some(worker),
            }),
        };
    }
    Ok(())
}

fn read(
    roots: &[Arc<Process>],
    end: &AtomicBool,
    shared: &Shared,
    index: usize,
    mut announce: Option<String>,
) -> Result<(), Error> {
    let pinned: Vec<_> = roots.iter().map(Arc::as_ref).collect();
    let target = pinned[0];
    let cancelled = || {
        stop::cancelled() || end.load(Ordering::Acquire) || shared.retired.load(Ordering::Acquire)
    };
    Process::separate(&pinned)?;
    if cancelled() || !unlocked() {
        return Ok(());
    }
    let mut input = Input::notified_process(target.pid())?;
    Process::separate(&pinned)?;
    if cancelled() || !unlocked() {
        return Ok(());
    }
    input.start()?;
    let mut pcm = vec![0; 2 * CAP];
    let mut previous = None;
    let mut last = qpc()?;
    while !cancelled() && !target.exited()? {
        let Some((t, frames)) = input.poll(&mut pcm)? else {
            if qpc()?.saturating_sub(last) > SECOND / 2 {
                return Err(Error::NoAudio);
            }
            input.wait()?;
            continue;
        };
        last = qpc()?;
        validate_age(t, last, false)?;
        let start = sample_position(t, shared.origin)?;
        // Loopback QPC packet positions are rounded. Snap sub-millisecond
        // jitter to the previous end, never close an actual pause in the app.
        let at = previous
            .filter(|&n| start.abs_diff(n) < 48)
            .unwrap_or(start);
        previous = Some(at + frames as i64);
        let mut port = shared.ports[index].lock().map_err(|_| Error::NoAudio)?;
        port.insert(at, &pcm.as_chunks::<2>().0[..frames])?;
        if let Some(name) = announce.take() {
            port.label = Some(name);
            port.assigned = true;
        }
    }
    Ok(())
}

fn sample_position(t: i64, origin: i64) -> Result<i64, Error> {
    let elapsed = t.checked_sub(origin).ok_or(Error::Clock)?;
    i64::try_from(
        (i128::from(elapsed) * i128::from(RATE) + i128::from(SECOND / 2)) / i128::from(SECOND),
    )
    .map_err(|_| Error::Clock)
}

// Three 1,024-frame blocks at 48 kHz span exactly 64 ms (no fractional
// QPC tick) and 1,024 bytes at the source bitrate. Keep the first cycle
// produced by this very transform, leaving its real lookahead intact.
const PERIOD: usize = 3;
const SPAN: i64 = BLOCK as i64 * PERIOD as i64 * SECOND / RATE;
const BYTES: usize = (kerwham::Policy::SOURCE_BPS as i64 * SPAN / SECOND / 8) as usize;

#[derive(Default)]
struct Silence {
    units: Vec<(i64, i64, Arc<[u8]>)>,
    phase: usize,
}

struct AppEncoder {
    codec: aac::Encoder,
    silence: Option<Silence>,
    shift: i64,
}

impl AppEncoder {
    fn new() -> Result<Self, Error> {
        Ok(Self {
            codec: aac::Encoder::new()?,
            silence: Some(Silence::default()),
            shift: 0,
        })
    }

    fn push(
        &mut self,
        track: Track,
        origin: i64,
        pcm: Option<&[i16; 2048]>,
        emit: &mut impl FnMut(Track, i64, i64, Arc<[u8]>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if pcm.is_some() {
            // Once assigned (including app restarts) always encode the real
            // timeline. Advance a partial cycle of already emitted silence
            // so the resumed native stream has the same fractional phase.
            if let Some(cache) = self.silence.take() {
                for _ in 0..cache.phase {
                    let mut count = 0;
                    self.codec.push(&[0; 2048], |_, _| count += 1)?;
                    if count != 1 {
                        return Err(Error::NoAudio);
                    }
                }
            }
        } else if let Some(cache) = &mut self.silence {
            if cache.units.len() == PERIOD {
                let (pts, duration, bytes) = &cache.units[cache.phase];
                let offset = self.shift.checked_add(SPAN).ok_or(Error::Clock)?;
                emit(
                    track,
                    pts.checked_add(offset).ok_or(Error::Clock)?,
                    *duration,
                    Arc::clone(bytes),
                )?;
                cache.phase = (cache.phase + 1) % PERIOD;
                if cache.phase == 0 {
                    self.shift = offset;
                }
                return Ok(());
            }
            // A different transform can buffer or packetize differently.
            // Fall back to continuous encoding unless, after priming, each
            // push returns one unit and a cycle has the expected size.
            let before = cache.units.len();
            let mut count = 0;
            encode(
                &mut self.codec,
                track,
                origin,
                &[0; 2048],
                &mut |t, p, d, bytes| {
                    count += 1;
                    let bytes: Arc<[u8]> = bytes.into();
                    if count == 1 && bytes.len() <= BYTES {
                        cache.units.push((p, d, Arc::clone(&bytes)));
                    }
                    emit(t, p, d, bytes)
                },
            )?;
            if (before != 0 || count != 0) && (count != 1 || cache.units.len() == before)
                || cache.units.len() == PERIOD
                    && cache.units.iter().map(|u| u.2.len()).sum::<usize>() != BYTES
            {
                self.silence = None;
            }
            return Ok(());
        }
        let start = origin.checked_add(self.shift).ok_or(Error::Clock)?;
        encode(
            &mut self.codec,
            track,
            start,
            pcm.unwrap_or(&[0; 2048]),
            &mut |t, p, d, bytes| emit(t, p, d, bytes.into()),
        )
    }
}

pub(super) struct Apps {
    shared: Arc<Shared>,
    encoders: Vec<AppEncoder>,
    next: i64,
    reported_full: bool,
    reported_error: bool,
    close: Option<SyncSender<()>>,
    watcher: Option<JoinHandle<Result<(), Error>>>,
}

impl Apps {
    pub(super) fn start(config: Config, mixer: &mut Mixer) -> Result<Self, Error> {
        let encoders = Source::AUTOMATIC
            .into_iter()
            .map(|_| AppEncoder::new())
            .collect::<Result<_, _>>()?;
        mixer.reserve_apps();
        let shared = Arc::new(Shared {
            origin: qpc()?,
            retired: AtomicBool::new(false),
            ports: std::array::from_fn(|_| Mutex::new(Timeline::new())),
            full: AtomicBool::new(false),
            unavailable: AtomicBool::new(false),
        });
        let output = Arc::clone(&shared);
        let (close, closed) = mpsc::sync_channel(0);
        let watcher = thread::Builder::new()
            .name("audio-sessions".into())
            .spawn(move || {
                let _mta = crate::initialize()?;
                stop::scoped(Arc::clone(&config.stop), || {
                    let mut slots = std::array::from_fn(|_| Reservation::default());
                    let mut watch = Watch::default();
                    while !stop::cancelled() {
                        if scan(&mut watch, &config, &mut slots, &output).is_err() {
                            output.unavailable.store(true, Ordering::Release);
                        }
                        if !matches!(
                            closed.recv_timeout(Duration::from_millis(350)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        ) {
                            break;
                        }
                    }
                    Ok(())
                })
            })?;
        Ok(Self {
            shared,
            encoders,
            next: 0,
            reported_full: false,
            reported_error: false,
            close: Some(close),
            watcher: Some(watcher),
        })
    }

    pub(super) fn pump(
        &mut self,
        mixer: &mut Mixer,
        send: &SyncSender<Message>,
    ) -> Result<(), Error> {
        if self.watcher.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err(if stop::cancelled() {
                Error::Cancelled
            } else {
                Error::NoAudio
            });
        }
        if !self.reported_full && self.shared.full.load(Ordering::Acquire) {
            post(send, Message::Full)?;
            self.reported_full = true;
        }
        if !self.reported_error && self.shared.unavailable.load(Ordering::Acquire) {
            post(send, Message::Unavailable)?;
            self.reported_error = true;
        }
        let elapsed = qpc()?
            .saturating_sub(self.shared.origin)
            .saturating_sub(DELAY);
        while ticks(self.next + BLOCK as i64)? <= elapsed {
            if stop::cancelled() {
                return Err(Error::Cancelled);
            }
            for (i, source) in Source::AUTOMATIC.into_iter().enumerate() {
                let mut pcm = [0; 2048];
                let (assigned, name) = {
                    let mut port = self.shared.ports[i].lock().map_err(|_| Error::NoAudio)?;
                    if port.assigned {
                        port.take(&mut pcm);
                    } else {
                        port.next += BLOCK as i64;
                    }
                    (port.assigned, port.label.take())
                };
                if let Some(name) = name {
                    post(send, Message::Assigned(source, name))?;
                    mixer.assign_app(source);
                }
                self.encoders[i].push(
                    Track::Audio(source),
                    self.shared.origin,
                    assigned.then_some(&pcm),
                    &mut |t, p, d, bytes| enqueue(send, t, p, d, bytes),
                )?;
                mixer.push(source, self.shared.origin, &pcm, &mut |t, p, d, bytes| {
                    enqueue(send, t, p, d, bytes)
                })?;
            }
            self.next += BLOCK as i64;
        }
        Ok(())
    }
}

impl Drop for Apps {
    fn drop(&mut self) {
        self.shared.retired.store(true, Ordering::Release);
        self.close = None;
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Probe {
        boundaries: Vec<(Track, i64, i64)>,
        adts: Vec<u8>,
    }

    impl Probe {
        fn add(&mut self, t: Track, p: i64, d: i64, unit: &[u8]) -> Result<(), Error> {
            self.boundaries.push((t, p, d));
            // Test-only ADTS framing for raw AAC-LC, stereo, 48 kHz.
            let len = unit.len() + 7;
            assert!(!unit.is_empty() && len < (1 << 13));
            self.adts.extend_from_slice(&[
                0xff,
                0xf1,
                0x4c,
                0x80 | (len >> 11) as u8,
                (len >> 3) as u8,
                ((len << 5) as u8) | 0x1f,
                0xfc,
            ]);
            self.adts.extend_from_slice(unit);
            Ok(())
        }

        fn onsets(&self, start: usize) -> Result<[[usize; 2]; 2], Error> {
            use std::{
                io::Write,
                os::windows::process::CommandExt,
                process::{Command, Stdio},
            };
            use windows::Win32::System::Threading::CREATE_NO_WINDOW;

            let mut child = Command::new(PathBuf::from(env!("KERWHAM_TOOLS")).join("ffmpeg.exe"))
                .creation_flags(CREATE_NO_WINDOW.0)
                .args([
                    "-v",
                    "error",
                    "-xerror",
                    "-err_detect",
                    "explode",
                    "-protocol_whitelist",
                    "pipe",
                    "-f",
                    "aac",
                    "-i",
                    "pipe:0",
                    "-f",
                    "s16le",
                    "pipe:1",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            let mut pipe = child.stdin.take().ok_or(Error::NoAudio)?;
            let decoded = thread::scope(|s| {
                let writer = s.spawn(move || pipe.write_all(&self.adts));
                let output = child.wait_with_output()?;
                writer.join().map_err(|_| Error::NoAudio)??;
                Ok::<_, Error>(output)
            })?;
            assert!(decoded.status.success() && decoded.stderr.is_empty());
            assert_eq!(decoded.stdout.len(), self.boundaries.len() * BLOCK * 4);
            let frames = decoded.stdout.as_chunks::<4>().0;
            assert!(frames[..(start - 2) * BLOCK].iter().all(|f| *f == [0; 4]));
            let mut hits = [[0; 2]; 2];
            for (pair, at) in hits.iter_mut().zip([start, start + 20]) {
                for (onset, channel) in pair.iter_mut().zip([0, 2]) {
                    *onset = frames[(at - 1) * BLOCK..(at + 1) * BLOCK]
                        .iter()
                        .position(|f| {
                            i16::from_le_bytes([f[channel], f[channel + 1]]).unsigned_abs() > 6000
                        })
                        .ok_or(Error::NoAudio)?;
                }
            }
            Ok(hits)
        }
    }

    #[test]
    #[ignore = "uses Windows AAC and FFmpeg with generated PCM only"]
    fn late_assignment_preserves_native_priming_and_every_packet_boundary() -> Result<(), Error> {
        let track = Track::Audio(Source::App1);
        let origin = 123_456_789;
        // Start before warmup, then after many cycles at each possible
        // phase. A second pulse after silence models an app restart.
        for start in [0, 1, 3, 300, 301, 302] {
            let mut reference = aac::Encoder::new()?;
            let mut lane = AppEncoder::new()?;
            let mut expected = Probe::default();
            let mut actual = Probe::default();
            for n in 0..start + 35 {
                let mut pcm = [0; 2048];
                if (start..start + 8).contains(&n) || (start + 20..start + 25).contains(&n) {
                    for (j, pair) in pcm.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        let angle = std::f64::consts::TAU * (j + n * BLOCK) as f64 / 48.;
                        pair.fill((12_000. * angle.cos()) as i16);
                    }
                }
                encode(
                    &mut reference,
                    track,
                    origin,
                    &pcm,
                    &mut |t, p, d, bytes| expected.add(t, p, d, bytes),
                )?;
                lane.push(
                    track,
                    origin,
                    (n >= start).then_some(&pcm),
                    &mut |t, p, d, unit| actual.add(t, p, d, &unit),
                )?;
                assert_eq!(actual.boundaries.len(), expected.boundaries.len());
                if n >= start {
                    assert!(lane.silence.is_none());
                }
            }
            assert_eq!(actual.boundaries, expected.boundaries);
            assert_eq!(lane.shift > 0, start >= 300);
            if start >= 300 {
                assert_eq!(actual.onsets(start)?, expected.onsets(start)?);
            }
        }
        Ok(())
    }

    #[test]
    fn app_clock_preserves_late_starts_and_clears_pcm_after_wrap() -> Result<(), Error> {
        let mut ring = Timeline::new();
        let mut block = [0; 2048];
        let t = 12_345_678_901;
        assert_eq!(sample_position(t + SECOND * 300, t)?, 14_400_000);
        let offset = sample_position(t + ticks(CAP as i64 - 20)?, t)?;
        assert_eq!(offset, CAP as i64 - 20);
        assert!(ring.insert(offset, &[[1; 2]; 40]).is_err());
        ring.take(&mut block);
        assert_eq!(block, [0; 2048]);
        assert!(ring.insert(100, &[[1; 2]; 4]).is_err());
        ring.insert(offset, &[[321, -123]; 40])?;
        for _ in 0..24 {
            let at = ring.next;
            ring.take(&mut block);
            for (n, &sample) in block.as_chunks::<2>().0.iter().enumerate() {
                let present = (offset..offset + 40).contains(&(at + n as i64));
                assert_eq!(sample, if present { [321, -123] } else { [0, 0] });
            }
        }
        assert_eq!(ring.samples.len(), CAP);
        Ok(())
    }

    #[test]
    fn same_path_can_resume_but_new_apps_never_take_an_old_slot() -> Result<(), Error> {
        let mut slots = std::array::from_fn(|_| Reservation::default());
        let mut candidate = Candidate {
            process: Process::open(std::process::id())?,
            name: "Chrome.exe".into(),
            path: PathBuf::from("Browser/Chrome.exe"),
        };
        assert!(matches!(choose(&slots, &candidate), Choice::Open(0)));
        slots[0].identity = Some(("chrome.exe".into(), candidate.path.clone()));
        slots[1].identity = Some(("talk.exe".into(), "Talk.exe".into()));
        slots[2].identity = Some(("music.exe".into(), "Music.exe".into()));
        assert!(matches!(choose(&slots, &candidate), Choice::Open(0)));
        candidate.path = "Other/Chrome.exe".into();
        assert!(matches!(choose(&slots, &candidate), Choice::Conflict));
        candidate.name = "New.exe".into();
        assert!(matches!(choose(&slots, &candidate), Choice::Full));
        Ok(())
    }
}
