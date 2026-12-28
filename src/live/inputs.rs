//! A detected game may have no render stream when its window first appears.
//! On the test GPU, polling the video transform then held the coordinator
//! longer than Windows retained the process audio. Give these inputs a
//! dedicated MTA. Only encoded units and bounded track metadata cross
//! back to the replay owner, in the same FIFO.
mod automatic;
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
};

#[derive(Default)]
struct AudioPlan {
    playback: Option<Levels>,
    automatic: Option<automatic::Config>,
}

// Decide the route before crossing to the audio MTA. System loopback is
// never inferred from a special PID or tried after a process open fails.
enum Device {
    Process(Source, u32),
    Microphone(String),
    System(String),
}

fn devices(
    opts: &Options,
    game: u32,
    peers: &AudioPeers,
    mic: Option<&str>,
) -> Result<Vec<Device>, Error> {
    let enabled = opts.audio.enabled(opts.enabled);
    if opts.system.is_some() && (!enabled[0] || enabled[2..].contains(&true)) {
        return Err(Error::NoAudio);
    }
    let mut devices = Vec::with_capacity(Source::ALL.len());
    for source in Source::ALL {
        if enabled[source as usize] {
            devices.push(match source {
                Source::Game => match &opts.system {
                    Some(id) => Device::System(id.clone()),
                    None => Device::Process(source, game),
                },
                Source::Microphone => Device::Microphone(mic.ok_or(Error::NoAudio)?.to_owned()),
                _ => Device::Process(source, peers.pid(source)?),
            });
        }
    }
    Ok(devices)
}

struct Bank {
    streams: Vec<Stream>,
    mixer: Option<Mixer>,
    scratch: Vec<i16>,
}

impl Bank {
    fn open(
        devices: Vec<Device>,
        plan: AudioPlan,
        background: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, Error> {
        let mut streams = Vec::with_capacity(devices.len());
        let mixer = plan.playback.map(Mixer::new).transpose()?;
        for device in devices {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let (source, input) = match device {
                Device::Microphone(id) => (Source::Microphone, Input::microphone(&id)?),
                Device::System(id) => (Source::Game, Input::system(&id)?),
                Device::Process(source, pid) if background && streams.is_empty() => {
                    (source, Input::notified_process(pid)?)
                }
                Device::Process(source, pid) => (source, Input::process(pid)?),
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
    // A reserved lane can post many timestamps for the same immutable
    // AAC unit. Replay owns a separate, budgeted copy of each template.
    data: Arc<[u8]>,
}

enum Message {
    Packet(Unit),
    Assigned(Source, String),
    Full,
    Unavailable,
}

struct Worker {
    retired: Arc<AtomicBool>,
    start: Option<SyncSender<()>>,
    ready: Receiver<()>,
    packets: Receiver<Message>,
    thread: Option<JoinHandle<Result<(), Error>>>,
}

impl Worker {
    fn open(
        devices: Vec<Device>,
        mut plan: AudioPlan,
        stop: Arc<AtomicBool>,
    ) -> Result<Self, Error> {
        let retired = Arc::new(AtomicBool::new(false));
        let retired_flag = Arc::clone(&retired);
        let (start, commands) = mpsc::sync_channel(1);
        let (ready, opened) = mpsc::sync_channel(1);
        let (send, packets) = mpsc::sync_channel(SLOTS);
        let thread = thread::Builder::new()
            .name("replay-audio".into())
            .spawn(move || {
                let _mta = crate::initialize()?;
                stop::scoped(stop, || {
                    let cancelled = || stop::cancelled() || retired_flag.load(Ordering::Acquire);
                    let config = plan.automatic.take();
                    let mut bank = Bank::open(devices, plan, true, cancelled)?;
                    ready.send(()).map_err(|_| Error::Cancelled)?;
                    // The coordinator rechecks the pinned processes and source
                    // after activation, before giving permission to start.
                    commands.recv().map_err(|_| Error::Cancelled)?;
                    let mut apps = config
                        .map(|config| {
                            automatic::Apps::start(
                                config,
                                bank.mixer.as_mut().ok_or(Error::NoAudio)?,
                            )
                        })
                        .transpose()?;
                    bank.start(cancelled)?;
                    ready.send(()).map_err(|_| Error::Cancelled)?;
                    drop(ready);
                    while !cancelled() {
                        bank.pump(cancelled, |track, pts, duration, bytes| {
                            enqueue(&send, track, pts, duration, bytes)
                        })?;
                        if let Some(apps) = &mut apps {
                            apps.pump(bank.mixer.as_mut().ok_or(Error::NoAudio)?, &send)?;
                        }
                        // One wake source per worker. Always drain all streams,
                        // even when the primary one has no render session yet.
                        bank.streams.first().ok_or(Error::NoAudio)?.wait()?;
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
    send: &SyncSender<Message>,
    track: Track,
    pts: i64,
    duration: i64,
    bytes: impl AsRef<[u8]> + Into<Arc<[u8]>>,
) -> Result<(), Error> {
    if bytes.as_ref().len() > crate::aac::MAX_UNIT as usize {
        return Err(Error::AudioBacklog);
    }
    let unit = Unit {
        track,
        pts,
        duration,
        data: bytes.into(),
    };
    post(send, Message::Packet(unit))
}

fn post(send: &SyncSender<Message>, message: Message) -> Result<(), Error> {
    send.try_send(message).map_err(|error| match error {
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
        let devices = devices(opts, game.pid(), peers, mic)?;
        let plan = AudioPlan {
            playback: opts.contributors(),
            automatic: opts
                .automatic
                .then(|| automatic::Config::new(game, session.desktop.ok_or(Error::NoAudio)?))
                .transpose()?,
        };
        if let Some(ui) = session.desktop
            && (ui.detected || opts.system.is_some() || opts.automatic)
            && !devices.is_empty()
        {
            return Worker::open(devices, plan, Arc::clone(&ui.stop))
                .map(Owner::Background)
                .map(Self);
        }
        Ok(Self(Owner::Local(Box::new(Bank::open(
            devices,
            plan,
            false,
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
                        Ok(Message::Packet(unit)) => {
                            admit(session, unit.track, unit.pts, unit.duration, &unit.data)?
                        }
                        Ok(Message::Assigned(source, name)) => {
                            session.replay.assign_application(source, &name)?;
                            let index = Source::AUTOMATIC
                                .iter()
                                .position(|s| *s == source)
                                .ok_or(Error::NoAudio)?;
                            session.assigned[index] = true;
                            if let Some(ui) = session.desktop {
                                let row = session.assigned[..index]
                                    .iter()
                                    .filter(|&&assigned| assigned)
                                    .count();
                                ui.status().automatic_apps.insert(row, name);
                            }
                        }
                        Ok(Message::Full) => {
                            if let Some(ui) = session.desktop {
                                ui.status().automatic_full = true;
                            }
                        }
                        Ok(Message::Unavailable) => {
                            if let Some(ui) = session.desktop {
                                ui.notice(
                                    "Some app audio was unavailable. Check Audio mixer.".into(),
                                );
                            }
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
    fn system_route_never_opens_an_app_or_implies_a_microphone() -> Result<(), Error> {
        let mut settings = crate::settings::Settings::defaults(std::env::temp_dir());
        let peers = AudioPeers(Vec::new());
        let individual = desktop::recording_options(&settings)?;
        assert!(matches!(
            devices(&individual, 23, &peers, None)?.as_slice(),
            [Device::Process(Source::Game, 23)]
        ));
        settings.system = Some("output A".into());
        settings.enabled = [false, false, true];
        let system = desktop::recording_options(&settings)?;
        assert!(
            matches!(devices(&system, 23, &peers, None)?.as_slice(), [Device::System(id)] if id == "output A")
        );
        settings.enabled[1] = true;
        let mut both = desktop::recording_options(&settings)?;
        assert!(matches!(
            devices(&both, 23, &peers, None),
            Err(Error::NoAudio)
        ));
        assert!(
            matches!(devices(&both, 23, &peers, Some("mic B"))?.as_slice(),
            [Device::System(id), Device::Microphone(mic)] if id == "output A" && mic == "mic B")
        );
        both.enabled[2] = true;
        assert!(matches!(
            devices(&both, 23, &peers, Some("mic B")),
            Err(Error::NoAudio)
        ));
        Ok(())
    }

    #[test]
    fn full_or_closed_audio_queue_never_waits_or_overwrites() -> Result<(), Error> {
        let (tx, rx) = mpsc::sync_channel(SLOTS);
        let send = |n| enqueue(&tx, Track::Audio(Source::Game), n, 1, &[n as u8][..]);
        for n in 0..SLOTS as i64 {
            send(n)?;
        }
        assert!(matches!(send(100), Err(Error::AudioBacklog)));
        for n in 0..SLOTS as i64 {
            let Message::Packet(unit) = rx.try_recv().map_err(|_| Error::NoAudio)? else {
                return Err(Error::NoAudio);
            };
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
        let worker = Worker::open(vec![], AudioPlan::default(), Arc::clone(&session))?;
        let retired = Arc::clone(&worker.retired);
        drop(worker);
        assert!(retired.load(Ordering::Acquire));
        assert!(!session.load(Ordering::Acquire));
        assert!(matches!(
            Worker::open(
                vec![Device::Process(Source::Game, 0)],
                AudioPlan::default(),
                session
            ),
            Err(Error::Input(_))
        ));
        Ok(())
    }
}
