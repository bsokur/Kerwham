//! Single-session replay coordinator. Only this MTA updates replay state.
//! A separate worker consumes sealed packet references without blocking capture.
use crate::{
    Error,
    avc::Avc,
    controls::{Controls, Event},
    encoder::Packet,
    identity::Process,
    live_audio::{Levels, Mixer, Stream, mix_sources},
    live_video, picker, qpc,
    quality::{Profile, Quality},
    replay_writer,
    settings::{AudioSettings, ClipVerification},
    stop,
    wasapi::{self, Input},
};
use kerwham::{
    Exit, Format, Key, Limits, Policy, Replay, SECOND, Sample, Save, Source, State, Time, Track,
};
use std::{
    cell::Cell,
    ffi::OsString,
    io::{self, BufRead},
    path::PathBuf,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const KEY: Key = Key::new(1, 1);
const MIB: usize = 1024 * 1024;
// Withhold the maximum input AU, a possible prefixed AU, AVCC staging,
// codec configuration and transient AAC, in addition to the worker's reserve.
pub(crate) const PAYLOAD: usize = 176 * MIB - 13 * MIB - replay_writer::RESERVE;
pub(crate) mod desktop;
mod inputs;
pub(crate) mod metrics;
mod recovery;

struct Options {
    quality: Quality,
    adaptive: bool,
    display_gpu: bool,
    verification: ClipVerification,
    enabled: [bool; 3],
    // Stored only in the recorder configuration. Never include an endpoint
    // ID in replay packets, the save worker, diagnostics or a media file.
    system: Option<String>,
    automatic: bool,
    audio: AudioSettings,
    video_key: u8,
    audio_key: u8,
    policy: Policy,
}

fn key(s: &str) -> Result<u8, Error> {
    s.strip_prefix('F')
        .and_then(|v| v.parse().ok())
        .filter(|n| (1..=11).contains(n))
        .ok_or(Error::Usage)
}
impl Options {
    fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self, Error> {
        let mut enabled = [true, false, false];
        let mut audio = AudioSettings::default();
        let (mut video_key, mut audio_key, mut history, mut grace) = (8, 9, 120, 30);
        while let Some(arg) = args.next() {
            let mut next = || {
                args.next()
                    .and_then(|s| s.into_string().ok())
                    .ok_or(Error::Usage)
            };
            match arg.to_str().ok_or(Error::Usage)? {
                "--mic" => enabled[1] = true,
                "--discord" => enabled[2] = true,
                "--mix-discord" => audio.discord.mix = true,
                "--no-game" => enabled[0] = false,
                "--history" => history = next()?.parse().map_err(|_| Error::Usage)?,
                "--grace" => grace = next()?.parse().map_err(|_| Error::Usage)?,
                "--video-key" => video_key = key(&next()?)?,
                "--audio-key" => audio_key = key(&next()?)?,
                _ => return Err(Error::Usage),
            }
        }
        if enabled.contains(&true) && video_key == audio_key {
            return Err(Error::Usage);
        }
        // The console probe has no per-app mixer. Its Discord-only case has
        // always played the sole original directly, with no derived stream.
        if enabled == [false, false, true] {
            audio.discord.mix = true;
        }
        Ok(Self {
            quality: Quality::Standard,
            adaptive: false,
            display_gpu: false,
            verification: ClipVerification::default(),
            enabled,
            system: None,
            automatic: false,
            audio,
            video_key,
            audio_key,
            policy: Policy::new(history, grace)?,
        })
    }

    fn contributors(&self) -> Option<Levels> {
        if self.automatic {
            let game = self.audio.game;
            let mic = self.audio.microphone;
            return Some([
                (game.mix && game.volume != 0).then_some(game.volume),
                (self.enabled[1] && mic.mix && mic.volume != 0).then_some(mic.volume),
                Some(100),
                Some(100),
                Some(100),
            ]);
        }
        mix_sources(self.enabled, &self.audio)
    }

    // F9 reuses the first playback stream of the MP4. Without a derived
    // mix the first original is already the complete, unity-gain mix.
    fn sound_save(&self) -> Option<Save> {
        if self.contributors().is_some() {
            return Some(Save::SoundMix);
        }
        let enabled = self.audio.enabled(self.enabled);
        Source::ALL
            .into_iter()
            .find(|&s| enabled[s as usize])
            .map(Save::Audio)
    }

    fn format(&self, key: Key, size: [u16; 2]) -> Result<Format, Error> {
        let audio = self.enabled.map(|on| on.then_some([0x11, 0x90]));
        let mut format = Format::awaiting_video(key, size, audio)?;
        if self.automatic {
            if self.system.is_some()
                || !self.enabled[0]
                || self.audio.enabled(self.enabled)[2..].contains(&true)
            {
                return Err(Error::NoAudio);
            }
            format = format.with_automatic()?;
        }
        if self.system.is_some() {
            format = format.with_system_audio()?;
        }
        for source in Source::APPS {
            if let Some(app) = self.audio.active(source) {
                format = format.with_application(source, app.target.name())?;
            }
        }
        if self.contributors().is_some() {
            format = format.with_mix()?;
        }
        Ok(format)
    }

    fn limited_history(&self) -> Result<Option<i64>, Error> {
        let estimate = self.policy.estimate_replay(
            self.quality.mbps().try_into().map_err(|_| Error::Size)?,
            if self.automatic {
                4 + u8::from(self.enabled[1])
            } else {
                self.audio
                    .enabled(self.enabled)
                    .into_iter()
                    .map(u8::from)
                    .sum()
            },
            self.contributors().is_some(),
            self.quality.fps(),
            Limits::new(PAYLOAD, 65_536)?,
        )?;
        Ok((estimate < self.policy.history_ticks()).then_some(estimate))
    }

    fn audio_key(&self) -> Option<u8> {
        self.sound_save().map(|_| self.audio_key)
    }
}

// Pin the selected process objects through final teardown. Resolve only at
// startup, never by basename or via system audio after a source exits.
struct AudioPeers(Vec<(Source, Process)>);

impl AudioPeers {
    fn open(options: &Options, game: &Process) -> Result<Self, Error> {
        let mut peers = Vec::with_capacity(3);
        if options.enabled[2] {
            peers.push((Source::Discord, Process::discord(game.pid())?));
        }
        for s in Source::APPS {
            if let Some(app) = options.audio.active(s) {
                peers.push((s, app.target.resolve()?));
            }
        }
        Ok(Self(peers))
    }

    fn pid(&self, source: Source) -> Result<u32, Error> {
        self.0
            .iter()
            .find(|(s, _)| *s == source)
            .map(|(_, p)| p.pid())
            .ok_or(Error::Identity)
    }

    fn check(&self, game: &Process) -> Result<(), Error> {
        if self.0.is_empty() {
            return Ok(());
        }
        let roots = std::iter::once(game)
            .chain(self.0.iter().map(|(_, p)| p))
            .collect::<Vec<_>>();
        Process::separate(&roots)
    }

    fn live(&self) -> Result<bool, Error> {
        for (_, peer) in &self.0 {
            if peer.exited()? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn choose_microphone() -> Result<String, Error> {
    let list = wasapi::microphones()?;
    if list.is_empty() {
        return Err(Error::NoAudio);
    }
    println!(
        "Select a microphone. Nearby voices may be recorded. Enter a number or press Enter to cancel."
    );
    for (i, (_, name)) in list.iter().enumerate() {
        println!("{}  {name}", i + 1);
    }
    let mut line = String::new();
    std::io::Read::take(io::stdin().lock(), 32).read_line(&mut line)?;
    let n = line
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .ok_or(Error::Cancelled)?;
    let (id, label) = list.into_iter().nth(n).ok_or(Error::Cancelled)?;
    println!("Microphone selected. {label}");
    Ok(id)
}

pub(crate) fn start(args: impl Iterator<Item = OsString>) -> Result<(), Error> {
    let options = Options::parse(args)?;
    let _mta = crate::initialize()?;
    println!("Kerwham M2. Capture off. Ctrl+C stops all inputs and discards history.");
    if let Some(ticks) = options.limited_history()? {
        println!(
            "Requested {:.0} s. At the maximum output size, memory holds about {:.1} s. Live status shows actual history.",
            seconds(options.policy.history_ticks()),
            seconds(ticks)
        );
    }
    if options.enabled[0] {
        println!("Game audio includes child processes and in-game voice.");
    }
    if options.enabled[2] {
        println!("Desktop Discord includes conversations, alerts and other app sounds.");
    }
    let mic = options.enabled[1].then(choose_microphone).transpose()?;
    println!("Choose one SDR game window. Cancel to leave capture off.");
    let source = crate::choose()?;
    let mut session = Session::new(&options, std::env::current_dir()?)?;
    let outcome = session.record(&source, mic.as_deref(), |_| Ok(()));
    session.close()?;
    outcome
}

#[derive(Default)]
struct Video {
    avc: Avc,
    unit: Vec<u8>,
    pending: Option<i64>,
}

fn admit(
    session: &mut Session<'_>,
    track: Track,
    pts: i64,
    duration: i64,
    bytes: &[u8],
) -> Result<(), Error> {
    if stop::cancelled() {
        return Err(Error::Cancelled);
    }
    session.counters.observe(track, pts, duration, bytes.len());
    match session.replay.push(Sample::new(
        session.key,
        track,
        Time(pts),
        Time(pts),
        duration,
        bytes,
    )) {
        Ok(()) | Err(kerwham::Error::Waiting) => Ok(()),
        Err(e @ (kerwham::Error::Gap | kerwham::Error::Bytes | kerwham::Error::Records)) => {
            if session.drops == 0 {
                eprintln!("Replay continuity lost. {e}. Buffering again.");
            }
            session.drops = session.drops.saturating_add(1);
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}
impl Video {
    fn push(&mut self, session: &mut Session<'_>, packet: &Packet) -> Result<(), Error> {
        if let Some(last) = self.pending {
            admit(
                session,
                Track::Video,
                last,
                packet.pts.checked_sub(last).ok_or(Error::Clock)?,
                &self.unit,
            )?;
        }
        self.avc.convert(&packet.bytes, &mut self.unit)?;
        if self.pending.is_none() {
            session
                .replay
                .configure_video(session.key, &self.avc.config()?)?;
        }
        self.pending = Some(packet.pts);
        Ok(())
    }
}

struct Session<'a> {
    counters: metrics::Counters,
    assigned: [bool; 3],
    key: Key,
    quality: Quality,
    stats: live_video::Stats,
    history: u16,
    #[cfg(test)]
    force_pressure: Cell<bool>,
    desktop: Option<&'a desktop::Bridge>,
    next_update: Duration,
    options: &'a Options,
    controls: Controls,
    replay: Replay,
    start: Instant,
    dir: PathBuf,
    storage: Option<u64>,
    worker: Option<JoinHandle<Result<replay_writer::Saved, Error>>>,
    pending: Option<Time>,
    last_status: Duration,
    drops: u64,
    #[cfg(test)]
    busy: u32,
    #[cfg(test)]
    saved: Vec<String>,
    #[cfg(test)]
    posted: Cell<Option<Instant>>,
    #[cfg(test)]
    acknowledged: Vec<Duration>,
}
impl<'a> Session<'a> {
    // A reserved track supplies silence for seeks before an app joins.
    // It cannot by itself make the apps-only shortcut available.
    fn sound_save(&self) -> Option<Save> {
        if self.options.automatic
            && self
                .options
                .contributors()
                .is_some_and(|levels| levels[..2].iter().all(Option::is_none))
            && !self.assigned.contains(&true)
        {
            return None;
        }
        self.options.sound_save()
    }

    fn new(options: &'a Options, dir: PathBuf) -> Result<Self, Error> {
        let controls = Controls::open(options.video_key, options.audio_key())?;
        Self::with_controls(options, dir, controls)
    }

    fn with_controls(
        options: &'a Options,
        dir: PathBuf,
        controls: Controls,
    ) -> Result<Self, Error> {
        let replay = Replay::new(Limits::new(PAYLOAD, 65_536)?);
        Ok(Self {
            counters: metrics::Counters::default(),
            assigned: [false; 3],
            key: KEY,
            quality: options.quality,
            stats: live_video::Stats::default(),
            history: u16::try_from(options.policy.history_ticks() / SECOND)
                .map_err(|_| Error::Clock)?,
            #[cfg(test)]
            force_pressure: Cell::new(false),
            desktop: None,
            next_update: Duration::ZERO,
            options,
            controls,
            replay,
            start: Instant::now(),
            dir,
            storage: None,
            worker: None,
            pending: None,
            last_status: Duration::ZERO,
            drops: 0,
            #[cfg(test)]
            busy: 0,
            #[cfg(test)]
            saved: Vec::new(),
            #[cfg(test)]
            posted: Cell::new(None),
            #[cfg(test)]
            acknowledged: Vec::new(),
        })
    }

    fn notify(&mut self, complete: bool) -> Result<(), Error> {
        let mut saved = None;
        let mut failure = None;
        if let Some(worker) = &self.worker {
            if !complete && !worker.is_finished() {
                return Ok(());
            }
            let result = self
                .worker
                .take()
                .ok_or(Error::Writer)?
                .join()
                .map_err(|_| Error::Writer)?;
            match result {
                Ok(result) => saved = Some(result),
                Err(e) => {
                    eprintln!("Save failed. {e}");
                    failure = Some(e);
                }
            }
        }
        if let Some(receipt) = self.replay.take_receipt() {
            self.counters.finished(saved.as_ref().map(|s| s.stages));
            let file = saved.map(|s| s.name);
            self.pending = None;
            self.next_update = Duration::ZERO;
            if let Some(ui) = self.desktop {
                ui.notice(match (&file, receipt.range(), failure) {
                    (Some(name), Some(range), _) => {
                        ui.published();
                        let track = match receipt.kind() {
                            Save::Video => "video",
                            Save::SoundMix => "audio mix",
                            Save::Audio(Source::Game) if self.options.system.is_some() => {
                                "system audio"
                            }
                            Save::Audio(Source::Game) => "game audio",
                            Save::Audio(Source::Microphone) => "microphone",
                            Save::Audio(Source::Discord) => "Discord audio",
                            Save::Audio(source @ (Source::App1 | Source::App2)) => self
                                .options
                                .audio
                                .active(source)
                                .map_or("application audio", |a| a.target.name()),
                        };
                        format!("Saved {name} · {track} · {:.3} s", seconds(range.ticks()))
                    }
                    (_, _, Some(error)) => format!("Save failed. {error}"),
                    _ => format!("No file saved ({:?})", receipt.outcome()),
                });
            }
            if let (Some(name), Some(range)) = (file, receipt.range()) {
                let label = match receipt.kind() {
                    Save::Audio(Source::Game) if self.options.system.is_some() => {
                        Source::SYSTEM_LABEL.into()
                    }
                    kind => format!("{kind:?}"),
                };
                println!("Saved {name} ({:.3} s, {label}).", seconds(range.ticks()));
                #[cfg(test)]
                if self.saved.len() < 128 {
                    self.saved.push(name);
                }
            } else {
                eprintln!(
                    "Request {} ended {:?}. No file saved.",
                    receipt.id(),
                    receipt.outcome()
                );
            }
        }
        Ok(())
    }

    fn seal(&mut self) -> Result<(), Error> {
        if self.pending.is_none() {
            return Ok(());
        }
        let mut job = match self.replay.seal(self.start.elapsed()) {
            Ok(job) => job,
            Err(kerwham::Error::Pending) => return Ok(()),
            Err(e) => {
                self.pending = None;
                eprintln!("Cannot seal. {e}");
                return self.notify(false);
            }
        };
        self.pending = None;
        let dir = self.dir.clone();
        let limit = self.storage;
        let verification = self.options.verification;
        self.worker = Some(thread::Builder::new().name("replay-writer".into()).spawn(
            move || {
                use windows::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                };
                // SAFETY: only this dedicated, single-job thread changes
                // priority. It exits after verification, even on failure.
                // Scheduling is a hint. Never skip validation if denied.
                let _ =
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
                let saved = replay_writer::save_limited(&dir, &mut job, limit, verification)?;
                job.finish();
                Ok(saved)
            },
        )?);
        Ok(())
    }

    fn service(&mut self, still: bool) -> Result<bool, Error> {
        self.replay.tick(self.start.elapsed())?;
        self.notify(false)?;
        if self.replay.state() == State::Idle {
            return Ok(false);
        }
        if let Some(ui) = self.desktop {
            let seconds = ui.take_history();
            if seconds != 0 && matches!(self.replay.state(), State::Ready | State::Buffering) {
                self.replay.set_history(seconds)?;
                self.history = seconds;
                self.next_update = Duration::ZERO;
            }
        }
        let event = if self.desktop.is_some() && self.controls.stopped() {
            Some(Event::Stop)
        } else {
            self.desktop
                .and_then(desktop::Bridge::take)
                .or_else(|| self.controls.poll())
        };
        if let Some(event) = event {
            if event == Event::Stop {
                self.replay.pause();
                return Ok(false);
            }
            let h = Time(qpc()?);
            let now = self.start.elapsed();
            let request = match event {
                Event::Stop => return Ok(false),
                Event::Video if still => self.replay.request_static(h, now),
                Event::Video => self.replay.request(Save::Video, h, now),
                Event::Audio => {
                    let Some(kind) = self.sound_save() else {
                        if self.options.automatic
                            && let Some(ui) = self.desktop
                        {
                            ui.notice("Waiting for an app to play audio.".into());
                        }
                        return Ok(true);
                    };
                    self.replay.request(kind, h, now)
                }
            };
            match request {
                Ok(id) => {
                    self.counters.accepted();
                    self.pending = Some(h);
                    if let Some(ui) = self.desktop {
                        ui.saving(event == Event::Audio);
                    }
                    println!("Saving {event:?} (request {id}).");
                    #[cfg(test)]
                    if self.acknowledged.len() >= 128 {
                        self.posted.set(None);
                    } else if let Some(start) = self.posted.take() {
                        self.acknowledged.push(start.elapsed());
                    } else {
                        // SAFETY: MSG.time and this zero-argument tick counter
                        // share a wrapping millisecond time base. Only the
                        // registered command's timestamp is inspected.
                        let now =
                            unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
                        let ms = now.wrapping_sub(self.controls.message_time.get());
                        self.acknowledged.push(Duration::from_millis(u64::from(ms)));
                    }
                }
                Err(e) => {
                    #[cfg(test)]
                    if e == kerwham::Error::Busy {
                        self.busy += 1;
                    }
                    eprintln!("{event:?} unavailable. {e}");
                    if let Some(ui) = self.desktop {
                        ui.notice(format!("{event:?} unavailable. {e}"));
                        self.next_update = Duration::ZERO;
                    }
                }
            }
        }
        if self.pending.is_some() && self.controls.stopped() {
            self.replay.pause();
            return Ok(false);
        }
        self.seal()?;
        let now = self.start.elapsed();
        if let Some(ui) = self.desktop {
            ui.sample_if_requested(self);
        }
        if let Some(ui) = self.desktop
            && now >= self.next_update
            && self.worker.is_none()
            && self.pending.is_none()
        {
            ui.refresh(self, now, still)?;
            self.next_update = now + Duration::from_millis(200);
        }
        if now.saturating_sub(self.last_status) >= Duration::from_secs(1) {
            self.last_status = now;
            if self.drops > 0 {
                eprintln!(
                    "Discarded {} encoded units this interval.",
                    std::mem::take(&mut self.drops)
                );
            }
            match self.replay.state() {
                State::Frozen { until } => println!(
                    "Inputs off. Frozen for {} more seconds. Ctrl+C discards.",
                    until.saturating_sub(now).as_secs() + 1
                ),
                State::Buffering | State::Ready => {
                    let usage = self.replay.usage();
                    match self.replay.coverage(Save::Video) {
                        Ok(r) => println!(
                            "Live. {:.2} s history ({:?}), {} KiB, {} packets.",
                            seconds(r.ticks()),
                            r.shortage(),
                            usage.bytes() / 1024,
                            usage.records()
                        ),
                        Err(_) => println!("Live. Buffering."),
                    }
                }
                _ => {}
            }
        }
        Ok(true)
    }

    // Resolve before audio opens. Both the writer and the encoder use this
    // exact size, including on the optional 60 -> 30 fps restart.
    fn begin_generation(&mut self, input: [u32; 2]) -> Result<Profile, Error> {
        let profile = self.quality.resolve(input).ok_or(Error::Size)?;
        self.replay.start(
            self.options.format(self.key, profile.size())?,
            Policy::new(self.history, self.options.policy.grace_seconds())?,
        )?;
        Ok(profile)
    }

    fn record(
        &mut self,
        source: &picker::Source,
        mic: Option<&str>,
        mut drive: impl FnMut(&Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let opts = self.options;
        let game = Process::open(source.pid())?;
        let peers = AudioPeers::open(opts, &game)?;
        if opts.enabled[1] != mic.is_some() {
            return Err(Error::NoAudio);
        }
        source.check()?;
        if self.controls.stopped() {
            return Err(Error::Cancelled);
        }
        if self.desktop.is_some() {
            println!("Capture active. Save using the desktop controls.");
        } else if self.controls.shortcuts_enabled() {
            println!(
                "Capture active. F{} saves video. Ctrl+C stops and clears history.",
                opts.video_key
            );
            if opts.sound_save().is_some() {
                println!(
                    "F{} saves up to {} s of the playback mix.",
                    opts.audio_key,
                    opts.policy.history_ticks() / SECOND
                );
            } else {
                println!("Audio shortcut disabled. No audio inputs are enabled.");
            }
        } else {
            println!("Capture active. Saving disabled.");
        }
        let size = source.item().Size()?;
        let input = [
            u32::try_from(size.Width).map_err(|_| Error::Size)?,
            u32::try_from(size.Height).map_err(|_| Error::Size)?,
        ];
        let mut last_live = self.start.elapsed();
        let mut retry = Duration::ZERO;
        let result = loop {
            let profile = self.begin_generation(input)?;
            if !retry.is_zero() {
                #[cfg(test)]
                drive(self)?;
                if let Err(error) = self.wait_for_audio(retry, source, &peers, mic) {
                    break Err(error);
                }
            }
            let attempt = Instant::now();
            let heartbeat = Cell::new(None);
            let still = Cell::new(false);
            let mut audio_teardown = Ok(());
            let result = (|| {
                source.check()?;
                peers.check(&game)?;
                if self.controls.stopped() {
                    return Err(Error::Cancelled);
                }
                let mut audio =
                    inputs::Inputs::open(self, &game, &peers, mic, &mut audio_teardown)?;
                source.check()?;
                peers.check(&game)?;
                let mut started = false;
                let (session, game, peers, last_live) = (&mut *self, &game, &peers, &mut last_live);
                let (heartbeat, still) = (&heartbeat, &still);
                let mut video = Video {
                    // Grow on larger access units. PAYLOAD still reserves
                    // the full 4 MiB ceiling even for a small first IDR.
                    unit: Vec::with_capacity(64 * 1024),
                    ..Default::default()
                };
                let drive = &mut drive;
                live_video::run(
                    source,
                    profile,
                    opts.display_gpu,
                    move |packet, stats| {
                        if session.controls.stopped() {
                            session.replay.pause();
                            return Ok(false);
                        }
                        if game.exited()? {
                            return Err(picker::Error::ProcessExited.into());
                        }
                        if !peers.live()? {
                            return Err(Error::Identity);
                        }
                        #[cfg(test)]
                        let stats = live_video::Stats {
                            overloaded: stats.overloaded || session.force_pressure.get(),
                            ..stats
                        };
                        if session.observe_load(stats) {
                            return Ok(false);
                        }
                        if !started {
                            audio.start(&session.controls)?;
                            if !retry.is_zero()
                                && let Some(ui) = session.desktop
                            {
                                session.controls.discard_hotkeys();
                                // Publish that inputs are running even if an
                                // earlier sealed save delays normal refresh.
                                // The new replay has no savable packets yet.
                                ui.refresh(session, session.start.elapsed(), false)?;
                            }
                            started = true;
                        }
                        if let Some(packet) = packet {
                            video.push(session, packet)?;
                        }
                        audio.pump(session)?;
                        drive(session)?;
                        // Don't dequeue a save if a peer exited during an
                        // encoder call. Its loss never qualifies for grace.
                        if !peers.live()? {
                            return Err(Error::Identity);
                        }
                        let keep = session.service(still.get())?;
                        *last_live = session.start.elapsed();
                        heartbeat.set(
                            session
                                .pending
                                .filter(|_| session.replay.needs_heartbeat())
                                .map(|h| h.0),
                        );
                        Ok(keep)
                    },
                    heartbeat,
                    still,
                )
            })();
            // Only retry a primary audio failure. A late join failure must
            // never turn a failed video teardown or source loss into a retry.
            if let Err(error) = audio_teardown {
                break Err(error);
            }
            if let Err(error) = &result
                && self.desktop.is_some()
                && recovery::recoverable(error)
                && !self.controls.stopped()
            {
                retry = recovery::next_delay(retry, attempt.elapsed());
                self.restart_generation(true)?;
                continue;
            }
            if result.is_err() || !self.should_reduce() || self.controls.stopped() {
                break result;
            }
            source.check()?;
            if game.exited()? || !peers.live()? {
                return Err(Error::Identity);
            }
            self.reduce_rate()?;
            retry = Duration::ZERO;
        };
        if let Some(ui) = self.desktop {
            ui.end_live();
        }
        println!("Capture off.");
        if self.controls.stopped() || matches!(result, Err(Error::Cancelled)) {
            return clear_after_stop(&mut self.replay, result);
        }
        if let Err(Error::Source(
            cause @ (picker::Error::SourceLost
            // Windows can hide the dying HWND before WER finishes. Visibility
            // loss alone still fails the pinned-process and crash checks.
            | picker::Error::Hidden
            | picker::Error::ItemClosed
            | picker::Error::ProcessExited),
        )) = &result
        {
            println!("Capture ended because {cause}.");
            let other_live = peers.live()?;
            let confirmed = other_live
                && opts.policy.grace_seconds() > 0
                && game.exited()?
                && game.crash_confirmed();
            let exit = if confirmed && !self.controls.stopped() {
                Exit::ConfirmedCrash
            } else {
                Exit::Discard
            };
            self.replay.exit(self.key, exit, last_live)?;
            self.next_update = Duration::ZERO;
            if let State::Frozen { .. } = self.replay.state() {
                // A key pressed before loss or during classification belongs
                // to the old live interval. Never replay it against Frozen.
                self.controls.discard_hotkeys();
                println!("Game crash confirmed. Frozen history only. Ctrl+C discards.");
                while self.service(false)? {
                    #[cfg(test)]
                    drive(self)?;
                    thread::sleep(Duration::from_millis(5));
                }
                return Ok(());
            }
            println!("No confirmed crash. History discarded.");
            // The window may disappear long before the game process exits.
            // Retire the worker now. Only the desktop's pinned process handle
            // can confirm a clean exit, after the writer has also retired.
            if let Some(ui) = self.desktop
                && ui.detected
                && other_live
                && !confirmed
                && !self.controls.stopped()
                && !stop::cancelled()
            {
                ui.status().check_game_exit = true;
            }
            return Ok(());
        }
        result
    }

    fn should_reduce(&self) -> bool {
        self.stats.overloaded && self.options.adaptive && self.quality.fps() == 60
    }

    fn observe_load(&mut self, stats: live_video::Stats) -> bool {
        let rising = stats.overloaded && !self.stats.overloaded;
        self.stats = stats;
        if rising
            && !self.should_reduce()
            && let Some(ui) = self.desktop
        {
            ui.notice(if self.quality.fps() == 60 {
                "Encoder busy. Frames skipped. Pause and choose 30 fps in Advanced.".into()
            } else {
                "Encoder busy. Frames skipped. Close other GPU workloads.".into()
            });
        }
        self.should_reduce()
    }

    fn reduce_rate(&mut self) -> Result<(), Error> {
        if !self.should_reduce() {
            return Err(Error::Device);
        }
        self.restart_generation(false)?;
        if let Some(ui) = self.desktop {
            ui.notice("Encoder busy. Switched to 30 fps and cleared replay history.".into());
        }
        self.quality = Quality::Custom {
            resolution: self.quality.resolution(),
            fps: 30,
            bitrate: self.quality.bitrate(),
        };
        Ok(())
    }

    // Keep the allocation, replay duration and any sealed writer. No unsealed
    // samples, requests or automatic track assignments can cross the gap.
    fn restart_generation(&mut self, recovering_audio: bool) -> Result<(), Error> {
        if let Some(ui) = self.desktop {
            let seconds = ui.restart(recovering_audio);
            if seconds != 0 {
                self.history = seconds;
            }
        }
        self.controls.discard_hotkeys();
        self.replay.pause();
        self.pending = None;
        self.notify(false)?;
        let next = self.key.generation().checked_add(1).ok_or(Error::Clock)?;
        self.key = Key::new(next, next);
        self.stats = live_video::Stats::default();
        self.counters.restart();
        self.assigned = [false; 3];
        self.next_update = Duration::ZERO;
        Ok(())
    }

    fn close(&mut self) -> Result<(), Error> {
        if stop::cancelled() {
            self.replay.shutdown();
        } else {
            self.replay.pause();
        }
        self.notify(true)?;
        self.replay.shutdown();
        Ok(())
    }
}

fn clear_after_stop(replay: &mut Replay, result: Result<(), Error>) -> Result<(), Error> {
    replay.pause();
    match result {
        // A simultaneous stop (including lock or power loss) wins over
        // minimization. The desktop must not schedule a return in this case.
        Err(Error::Cancelled | Error::Source(picker::Error::Minimized)) => Ok(()),
        other => other,
    }
}

fn seconds(ticks: i64) -> f64 {
    ticks as f64 / SECOND as f64
}

#[cfg(test)]
mod crash_tests;
#[cfg(test)]
pub(crate) mod endurance;
#[cfg(test)]
mod keyboard;
#[cfg(test)]
mod m3_tests;
#[cfg(test)]
mod pressure;
#[cfg(test)]
mod privacy;
#[cfg(test)]
mod real_inputs;
#[cfg(test)]
mod tests;
