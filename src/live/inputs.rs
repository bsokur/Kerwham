//! A video transform can block the coordinator longer than Windows retains
//! process audio, regardless of how the window was selected. All live inputs
//! own their WASAPI clients and encoders on a dedicated MTA. Only encoded
//! units and bounded track metadata cross back to the replay owner.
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
                Device::Process(source, pid) if streams.is_empty() => {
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

struct Worker<'a> {
    retired: Arc<AtomicBool>,
    start: Option<SyncSender<()>>,
    ready: Receiver<()>,
    packets: Receiver<Message>,
    thread: Option<JoinHandle<Result<(), Error>>>,
    // Borrowed only by the coordinator. The video pump drops its callback
    // (and this owner) before returning the result of the generation.
    teardown: &'a mut Result<(), Error>,
}

impl<'a> Worker<'a> {
    fn open(
        devices: Vec<Device>,
        mut plan: AudioPlan,
        stop: Arc<AtomicBool>,
        teardown: &'a mut Result<(), Error>,
    ) -> Result<Self, Error> {
        let retired = Arc::new(AtomicBool::new(false));
        let retired_flag = Arc::clone(&retired);
        let (start, commands) = mpsc::sync_channel(1);
        let (ready, opened) = mpsc::sync_channel(1);
        let (send, packets) = mpsc::sync_channel(SLOTS);
        #[cfg(test)]
        let invalidate = wasapi::INVALIDATE_NEXT_POLL.with_borrow(Arc::clone);
        let thread = thread::Builder::new()
            .name("replay-audio".into())
            .spawn(move || {
                let _mta = crate::initialize()?;
                #[cfg(test)]
                wasapi::INVALIDATE_NEXT_POLL.set(invalidate);
                stop::scoped(stop, || {
                    let cancelled = || stop::cancelled() || retired_flag.load(Ordering::Acquire);
                    let config = plan.automatic.take();
                    let mut bank = Bank::open(devices, plan, cancelled)?;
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
            teardown,
        };
        if owner.ready.recv().is_err() {
            return Err(owner.failure());
        }
        Ok(owner)
    }

    fn failure(&mut self) -> Error {
        self.join().err().unwrap_or(Error::NoAudio)
    }

    fn join(&mut self) -> Result<(), Error> {
        // A rate change retires only this generation, never the session.
        self.retired.store(true, Ordering::Release);
        self.start = None;
        match self.thread.take() {
            Some(worker) => worker.join().unwrap_or(Err(Error::NoAudio)),
            None => Ok(()), // The pump already took and reported the fault.
        }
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

impl Drop for Worker<'_> {
    fn drop(&mut self) {
        // Closing the start channel or retiring a running stream can return
        // Cancelled normally. Preserve any other failure after the last pump.
        if let Err(error) = self.join()
            && !matches!(error, Error::Cancelled)
        {
            *self.teardown = Err(error);
        }
    }
}

pub(super) struct Inputs<'a>(Option<Worker<'a>>);

impl<'a> Inputs<'a> {
    pub(super) fn open(
        session: &Session<'_>,
        game: &Process,
        peers: &AudioPeers,
        mic: Option<&str>,
        teardown: &'a mut Result<(), Error>,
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
        if devices.is_empty() {
            return Ok(Self(None));
        }
        // Console cancellation is process-wide. Desktop workers also
        // observe the stop flag for their particular selection.
        let stop = session
            .desktop
            .map(|ui| Arc::clone(&ui.stop))
            .unwrap_or_default();
        Ok(Self(Some(Worker::open(devices, plan, stop, teardown)?)))
    }

    pub(super) fn start(&mut self, controls: &Controls) -> Result<(), Error> {
        if controls.stopped() {
            return Err(Error::Cancelled);
        }
        let Some(worker) = &mut self.0 else {
            return Ok(());
        };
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

    pub(super) fn pump(&mut self, session: &mut Session<'_>) -> Result<(), Error> {
        let Some(worker) = &mut self.0 else {
            return Ok(());
        };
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
                        ui.notice("Some app audio was unavailable. Check Audio mixer.".into());
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err(worker.failure()),
            }
        }
        Ok(())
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
        let mut teardown = Ok(());
        let worker = Worker::open(
            vec![],
            AudioPlan::default(),
            Arc::clone(&session),
            &mut teardown,
        )?;
        let retired = Arc::clone(&worker.retired);
        drop(worker);
        teardown?;
        assert!(retired.load(Ordering::Acquire));
        assert!(!session.load(Ordering::Acquire));
        let mut teardown = Ok(());
        assert!(matches!(
            Worker::open(
                vec![Device::Process(Source::Game, 0)],
                AudioPlan::default(),
                session,
                &mut teardown,
            ),
            Err(Error::Input(_))
        ));
        teardown
    }

    fn late_fault(teardown: &mut Result<(), Error>) -> Result<Worker<'_>, Error> {
        let (start, closing) = mpsc::sync_channel(1);
        // No timing assumptions or live devices. The final poll fails only
        // once the video owner has requested shutdown and can no longer pump.
        let thread = thread::Builder::new().spawn(move || {
            assert!(closing.recv().is_err());
            Err(Error::Input(wasapi::Error::Discontinuity))
        })?;
        Ok(Worker {
            retired: Arc::new(AtomicBool::new(false)),
            start: Some(start),
            ready: mpsc::channel().1,
            packets: mpsc::channel().1,
            thread: Some(thread),
            teardown,
        })
    }

    #[test]
    fn late_audio_fault_prevents_crash_recovery_and_rate_restart() -> Result<(), Error> {
        for video in [Err(Error::Source(picker::Error::ProcessExited)), Ok(())] {
            let mut teardown = Ok(());
            drop(late_fault(&mut teardown)?);
            assert!(matches!(
                crate::capture::retired(video, teardown),
                Err(Error::Input(wasapi::Error::Discontinuity))
            ));
        }
        // An error returned directly by the pump must not be reported again.
        let mut teardown = Ok(());
        let mut worker = late_fault(&mut teardown)?;
        assert!(matches!(
            worker.failure(),
            Error::Input(wasapi::Error::Discontinuity)
        ));
        drop(worker);
        teardown
    }
}
