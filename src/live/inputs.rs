//! A detected game may have no render stream when its window first appears.
//! On the test GPU, polling the video transform then held the coordinator
//! longer than Windows retained the process audio. Give these inputs a
//! dedicated MTA. Only encoded units cross back to the replay owner.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
};

#[derive(Default)]
struct Mixes {
    playback: Option<Levels>,
    sound: Option<Levels>,
}

struct Bank {
    streams: Vec<Stream>,
    mixer: Option<Mixer>,
    scratch: Vec<i16>,
}

impl Bank {
    fn open(
        devices: Vec<(Source, u32)>,
        mic: Option<&str>,
        mixes: Mixes,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, Error> {
        let mut streams = Vec::with_capacity(devices.len());
        let mixer = Mixer::for_saves(mixes.playback, mixes.sound)?;
        for (source, pid) in devices {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let input = match source {
                Source::Microphone => Input::microphone(mic.ok_or(Error::NoAudio)?)?,
                _ => Input::process(pid)?,
            };
            streams.push(Stream::open(source, input)?);
        }
        Ok(Self {
            streams,
            mixer,
            scratch: vec![0; 24_000],
        })
    }

    fn start(&mut self, cancelled: impl Fn() -> bool) -> Result<(), Error> {
        for stream in &mut self.streams {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            stream.start()?;
        }
        Ok(())
    }

    fn pump(
        &mut self,
        cancelled: impl Fn() -> bool,
        mut emit: impl FnMut(Track, i64, i64, &[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        for input in &mut self.streams {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            input.pump(&mut self.scratch, self.mixer.as_mut(), &mut emit)?;
        }
        Ok(())
    }
}

// Each AAC unit is checked against the encoder's 8 KiB ceiling. At most
// 512 KiB queued, plus one unit at each end, within the transient AAC allowance.
const SLOTS: usize = 64;
struct Unit {
    track: Track,
    pts: i64,
    duration: i64,
    data: Box<[u8]>,
}

struct Worker {
    retired: Arc<AtomicBool>,
    start: Option<SyncSender<()>>,
    ready: Receiver<()>,
    packets: Receiver<Unit>,
    thread: Option<JoinHandle<Result<(), Error>>>,
}

impl Worker {
    fn open(
        devices: Vec<(Source, u32)>,
        mic: Option<String>,
        mixes: Mixes,
        stop: Arc<AtomicBool>,
    ) -> Result<Self, Error> {
        let retired = Arc::new(AtomicBool::new(false));
        let retired_flag = Arc::clone(&retired);
        let (start, commands) = mpsc::sync_channel(1);
        let (ready, opened) = mpsc::sync_channel(1);
        let (send, packets) = mpsc::sync_channel(SLOTS);
        let thread = thread::Builder::new()
            .name("detected-game-audio".into())
            .spawn(move || {
                let _mta = crate::initialize()?;
                stop::scoped(stop, || {
                    let cancelled = || stop::cancelled() || retired_flag.load(Ordering::Acquire);
                    let mut bank = Bank::open(devices, mic.as_deref(), mixes, cancelled)?;
                    ready.send(()).map_err(|_| Error::Cancelled)?;
                    // The coordinator rechecks the pinned processes and source
                    // after activation, before giving permission to start.
                    commands.recv().map_err(|_| Error::Cancelled)?;
                    bank.start(cancelled)?;
                    ready.send(()).map_err(|_| Error::Cancelled)?;
                    drop(ready);
                    while !cancelled() {
                        bank.pump(cancelled, |track, pts, duration, bytes| {
                            enqueue(&send, track, pts, duration, bytes)
                        })?;
                        thread::sleep(Duration::from_millis(2));
                    }
                    Ok(())
                })
            })?;
        let mut owner = Self {
            retired,
            start: Some(start),
            ready: opened,
            packets,
            thread: Some(thread),
        };
        if owner.ready.recv().is_err() {
            return Err(owner.failure());
        }
        Ok(owner)
    }

    fn failure(&mut self) -> Error {
        self.retire();
        self.thread
            .take()
            .and_then(|worker| worker.join().ok())
            .and_then(Result::err)
            .unwrap_or(Error::NoAudio)
    }

    fn retire(&mut self) {
        // A rate change retires only this generation, never the session.
        self.retired.store(true, Ordering::Release);
        self.start = None;
    }
}

fn enqueue(
    send: &SyncSender<Unit>,
    track: Track,
    pts: i64,
    duration: i64,
    bytes: &[u8],
) -> Result<(), Error> {
    if bytes.len() > crate::aac::MAX_UNIT as usize {
        return Err(Error::AudioBacklog);
    }
    let unit = Unit {
        track,
        pts,
        duration,
        data: bytes.into(),
    };
    send.try_send(unit).map_err(|error| match error {
        TrySendError::Full(_) => Error::AudioBacklog,
        TrySendError::Disconnected(_) => Error::Cancelled,
    })
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Disconnect before joining. No producer send can block on a
        // stopped consumer. All clients and encoders retire on their MTA.
        self.retire();
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

enum Owner {
    Local(Box<Bank>),
    Background(Worker),
}

pub(super) struct Inputs(Owner);

impl Inputs {
    pub(super) fn open(
        session: &Session<'_>,
        game: &Process,
        peers: &AudioPeers,
        mic: Option<&str>,
    ) -> Result<Self, Error> {
        let opts = session.options;
        let enabled = opts.audio.enabled(opts.enabled);
        let mut devices = Vec::with_capacity(Source::ALL.len());
        for source in Source::ALL {
            if enabled[source as usize] {
                let pid = match source {
                    Source::Microphone => 0,
                    Source::Game => game.pid(),
                    _ => peers.pid(source)?,
                };
                devices.push((source, pid));
            }
        }
        let mixes = Mixes {
            playback: opts.contributors(),
            sound: opts.sound_levels(),
        };
        if let Some(ui) = session.desktop
            && ui.detected
            && !devices.is_empty()
        {
            return Worker::open(devices, mic.map(str::to_owned), mixes, Arc::clone(&ui.stop))
                .map(Owner::Background)
                .map(Self);
        }
        Ok(Self(Owner::Local(Box::new(Bank::open(
            devices,
            mic,
            mixes,
            || session.controls.stopped(),
        )?))))
    }

    pub(super) fn start(&mut self, controls: &Controls) -> Result<(), Error> {
        match &mut self.0 {
            Owner::Local(bank) => bank.start(|| controls.stopped()),
            Owner::Background(worker) => {
                if worker
                    .start
                    .as_ref()
                    .ok_or(Error::NoAudio)?
                    .try_send(())
                    .is_err()
                    || worker.ready.recv().is_err()
                {
                    return Err(worker.failure());
                }
                Ok(())
            }
        }
    }

    pub(super) fn pump(&mut self, session: &mut Session<'_>) -> Result<(), Error> {
        match &mut self.0 {
            Owner::Local(bank) => {
                bank.pump(stop::cancelled, |t, p, d, b| admit(session, t, p, d, b))
            }
            Owner::Background(worker) => {
                if worker.thread.as_ref().is_some_and(JoinHandle::is_finished) {
                    return Err(worker.failure());
                }
                for _ in 0..SLOTS {
                    match worker.packets.try_recv() {
                        Ok(unit) => {
                            admit(session, unit.track, unit.pts, unit.duration, &unit.data)?
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return Err(worker.failure()),
                    }
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_or_closed_audio_queue_never_waits_or_overwrites() -> Result<(), Error> {
        let (tx, rx) = mpsc::sync_channel(SLOTS);
        let send = |n| enqueue(&tx, Track::Audio(Source::Game), n, 1, &[n as u8]);
        for n in 0..SLOTS as i64 {
            send(n)?;
        }
        assert!(matches!(send(100), Err(Error::AudioBacklog)));
        for n in 0..SLOTS as i64 {
            let unit = rx.try_recv().map_err(|_| Error::NoAudio)?;
            assert_eq!(unit.pts, n);
            assert_eq!(&*unit.data, &[n as u8]);
        }
        drop(rx);
        assert!(matches!(send(101), Err(Error::Cancelled)));
        Ok(())
    }

    #[test]
    fn shutdown_before_start_joins_without_cancelling_the_next_generation() -> Result<(), Error> {
        let session = Arc::new(AtomicBool::new(false));
        let worker = Worker::open(vec![], None, Mixes::default(), Arc::clone(&session))?;
        let retired = Arc::clone(&worker.retired);
        drop(worker);
        assert!(retired.load(Ordering::Acquire));
        assert!(!session.load(Ordering::Acquire));
        assert!(matches!(
            Worker::open(vec![(Source::Game, 0)], None, Mixes::default(), session),
            Err(Error::Input(_))
        ));
        Ok(())
    }
}
