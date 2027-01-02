//! One UI handle per selection. Media workers own their native resources.
//! The UI sees a small snapshot and can queue at most one save.
use super::*;
use crate::settings::Settings;
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicU8, AtomicU16, Ordering},
};

#[derive(Clone, Default)]
pub(crate) struct Status {
    pub(crate) automatic_apps: Vec<String>,
    pub(crate) automatic_full: bool,
    pub(crate) line: String,
    pub(crate) source: String,
    pub(crate) notice: String,
    pub(crate) video: bool,
    pub(crate) audio: bool,
    pub(crate) frozen: bool,
    pub(crate) recovering_audio: bool,
    pub(crate) generation: u64,
    pub(crate) published: u64,
    pub(crate) fps: u32,
    pub(crate) size: [u16; 2],
    pub(crate) mbps: u32,
    pub(crate) history: u16,
    pub(crate) metrics: Option<metrics::Sample>,
    pub(crate) game: Option<Arc<crate::approvals::Game>>,
    pub(crate) check_game_exit: bool,
}

impl Status {
    pub(crate) fn can_change_history(&self, seconds: u16) -> bool {
        self.fps != 0 && !self.frozen && (15..=300).contains(&seconds)
    }
}

#[derive(Default)]
pub(super) struct Bridge {
    #[cfg(test)]
    pub(super) allowed_app: Arc<Mutex<Option<Process>>>,
    pub(super) detected: bool,
    pub(super) stop: Arc<AtomicBool>,
    snapshot: Mutex<Status>,
    queued: AtomicU8,
    history: AtomicU16,
    sample: AtomicBool,
}

impl Bridge {
    pub(super) fn sample_if_requested(&self, session: &Session<'_>) {
        if self.sample.swap(false, Ordering::Acquire) {
            let metrics = metrics::Sample::read(session);
            self.status().metrics = Some(metrics);
        }
    }

    pub(super) fn take_history(&self) -> u16 {
        self.history.swap(0, Ordering::Acquire)
    }

    pub(super) fn published(&self) {
        let mut status = self.status();
        status.published = status.published.saturating_add(1);
    }

    pub(super) fn status(&self) -> MutexGuard<'_, Status> {
        self.snapshot.lock().unwrap_or_else(|poison| {
            self.stop.store(true, Ordering::Release);
            poison.into_inner()
        })
    }

    fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Acquire) || stop::cancelled()
    }

    #[cfg(test)]
    pub(super) fn save(&self, audio: bool, frozen: bool, fps: u32) -> bool {
        let generation = self.status().generation;
        self.queue_save(audio, frozen, fps, generation)
    }

    fn queue_save(&self, audio: bool, frozen: bool, fps: u32, generation: u64) -> bool {
        let Ok(mut status) = self.snapshot.try_lock() else {
            return false;
        };
        if status.generation != generation
            || status.fps != fps
            || status.frozen != frozen
            || self.cancelled()
            || !(if audio { status.audio } else { status.video })
        {
            return false;
        }
        status.video = false;
        status.audio = false;
        self.queued
            .store(if audio { 2 } else { 1 }, Ordering::Release);
        true
    }

    pub(super) fn take(&self) -> Option<Event> {
        match self.queued.swap(0, Ordering::Acquire) {
            1 => Some(Event::Video),
            2 => Some(Event::Audio),
            _ => None,
        }
    }

    pub(super) fn notice(&self, message: String) {
        self.status().notice = message;
    }

    pub(super) fn saving(&self, audio: bool) {
        let mut status = self.status();
        status.line = if audio {
            "Saving audio…"
        } else {
            "Saving video…"
        }
        .to_owned();
        status.video = false;
        status.audio = false;
    }

    pub(super) fn refresh(
        &self,
        session: &Session<'_>,
        now: Duration,
        still: bool,
    ) -> Result<(), Error> {
        let video = session.replay.coverage(Save::Video).ok();
        let frozen = matches!(session.replay.state(), State::Frozen { .. });
        let clock = qpc()?;
        let fresh =
            frozen || still || video.is_some_and(|v| v.end().0.saturating_add(SECOND / 4) >= clock);
        let audio = session
            .sound_save()
            .is_some_and(|kind| session.replay.coverage(kind).is_ok());
        let line = match session.replay.state() {
            State::Frozen { until } => format!(
                "Frozen · {} s remaining",
                until.saturating_sub(now).as_millis().div_ceil(1000)
            ),
            _ => video.map_or_else(
                || "Recording · buffering".into(),
                |r| {
                    let reason = match r.shortage() {
                        Some(kerwham::Shortage::Capacity) => " · memory limit",
                        Some(kerwham::Shortage::Gap) => " · gap",
                        Some(kerwham::Shortage::WarmingUp) => " · filling",
                        _ => "",
                    };
                    format!("Recording · {:.1} s{reason}", seconds(r.ticks()))
                },
            ),
        };
        let mut status = self.status();
        if self.queued.load(Ordering::Acquire) == 0 && !self.cancelled() {
            status.line = line;
            status.generation = session.key.generation();
            status.recovering_audio = false;
            status.fps = session.quality.fps();
            status.size = session.stats.size;
            status.mbps = session.stats.mbps;
            status.history = session.history;
            status.frozen = frozen;
            status.video = video.is_some() && fresh;
            status.audio = audio;
        }
        Ok(())
    }

    pub(super) fn end_live(&self) {
        self.invalidate(&mut self.status());
    }

    pub(super) fn restart(&self, recovering_audio: bool) -> u16 {
        let mut status = self.status();
        let history = self.invalidate(&mut status);
        status.automatic_apps.clear();
        status.automatic_full = false;
        status.metrics = None;
        if recovering_audio {
            status.recovering_audio = true;
            status.line = "Waiting for audio…".into();
        }
        history
    }

    fn invalidate(&self, status: &mut Status) -> u16 {
        // Serialize the transition with UI admission. Recovery publishes
        // new readiness only after its own immutable cutoffs are known.
        status.line = "Inputs off".into();
        status.recovering_audio = false;
        status.fps = 0;
        status.size = [0; 2];
        status.mbps = 0;
        status.video = false;
        status.audio = false;
        self.queued.store(0, Ordering::Release);
        self.take_history()
    }

    fn finish(&self) {
        let mut status = self.status();
        status.line = "Stopped".into();
        status.recovering_audio = false;
        status.source.clear();
        status.automatic_apps.clear();
        status.automatic_full = false;
        status.game = None;
        status.video = false;
        status.audio = false;
        self.queued.store(0, Ordering::Release);
    }
}

pub(crate) struct Recorder {
    ui: Arc<Bridge>,
    worker: Option<JoinHandle<Result<(), Error>>>,
}

pub(super) fn recording_options(settings: &Settings) -> Result<Options, Error> {
    let (enabled, audio) = settings.recording_inputs();
    Ok(Options {
        quality: settings.quality,
        adaptive: settings.adaptive,
        display_gpu: settings.display_gpu,
        verification: settings.verification,
        policy: Policy::new(settings.history, settings.grace)?,
        video_key: settings.video_key,
        audio_key: settings.audio_key,
        enabled,
        system: settings.system.clone(),
        automatic: settings.automatic,
        audio,
    })
}

fn pick(ui: &Bridge, controls: &Controls) -> Result<(picker::Source, ()), Error> {
    thread::scope(|scope| {
        let picker = thread::Builder::new()
            .name("desktop-picker".into())
            .spawn_scoped(scope, || picker::pick_desktop(|| ui.cancelled()))?;
        while !picker.is_finished() {
            if controls.stopped() {
                ui.stop.store(true, Ordering::Release);
            }
            thread::sleep(Duration::from_millis(10));
        }
        let source = picker
            .join()
            .map_err(|_| Error::PickerWorker)??
            .ok_or(Error::Cancelled)?;
        Ok((source, ()))
    })
}

impl Recorder {
    pub(crate) fn automatic(
        settings: Settings,
        mic: Option<String>,
        candidate: crate::approvals::Candidate,
    ) -> Result<Self, Error> {
        let policy = settings.clone();
        Self::launch(settings, mic, !cfg!(test), move |ui, _| {
            ui.status().line = "Checking game window…".into();
            Ok((candidate.bind(&policy)?, ()))
        })
    }

    pub(crate) fn start(mut settings: Settings, mic: Option<String>) -> Result<Self, Error> {
        // A picker session never waits for process exit to rearm detection.
        settings.mode = crate::settings::CaptureMode::Manual;
        Self::launch(settings, mic, true, pick)
    }

    fn launch<T>(
        settings: Settings,
        mic: Option<String>,
        shortcuts: bool,
        select: impl FnOnce(&Bridge, &Controls) -> Result<(picker::Source, T), Error> + Send + 'static,
    ) -> Result<Self, Error> {
        let options = recording_options(&settings)?;
        if options.enabled[1] != mic.is_some() {
            return Err(Error::NoAudio);
        }
        let ui = Arc::new(Bridge {
            detected: settings.mode == crate::settings::CaptureMode::Detected,
            ..Default::default()
        });
        ui.status().line = "Picking a window…".into();
        let bridge = Arc::clone(&ui);
        let worker = thread::Builder::new()
            .name("desktop-recorder".into())
            .spawn(move || {
                let result = (|| {
                    let _mta = crate::initialize()?;
                    let mut controls = Controls::notifications_only()?;
                    if bridge.cancelled() {
                        return Ok(());
                    }
                    // A lock, suspend or manual stop during selection wins
                    // over a possible retry, even before a source is bound.
                    let selection = select(&bridge, &controls);
                    if matches!(
                        selection,
                        Ok(_)
                            | Err(Error::GameFocusChanged | Error::Source(picker::Error::Minimized))
                    ) && (bridge.cancelled() || controls.stopped())
                    {
                        return Ok(());
                    }
                    let (source, _owner) = selection?;
                    if shortcuts
                        && let Err(error) = controls.bind(options.video_key, options.audio_key())
                    {
                        match error {
                            Error::Shortcut(_, _)
                                if !controls.shortcuts_enabled()
                                    && options.audio_key().is_some() =>
                            {
                                bridge.notice(format!(
                                    "F{} and F{} unavailable. Use the tray to save.",
                                    options.video_key, options.audio_key
                                ))
                            }
                            Error::Shortcut(key, _) => {
                                bridge.notice(format!("F{key} unavailable. Use the tray to save."))
                            }
                            other => return Err(other),
                        }
                    }
                    // Display only the selected name. Never send it to logs or files.
                    let label = source
                        .item()
                        .DisplayName()
                        .map_or_else(|_| String::from("Selected window"), |s| s.to_string_lossy())
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(100)
                        .collect();
                    {
                        let mut status = bridge.status();
                        status.line = "Starting capture…".into();
                        status.source = label;
                    }
                    let limit = settings.limit_bytes();
                    let game = crate::approvals::Game::selected(&source).ok().map(Arc::new);
                    bridge.status().game = game;
                    let mut session = Session::with_controls(&options, settings.folder, controls)?;
                    session.storage = limit;
                    session.desktop = Some(&bridge);
                    // A panic retires this selection permanently. Always join
                    // a sealed writer before returning to the UI thread.
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        stop::scoped(Arc::clone(&bridge.stop), || {
                            session.record(&source, mic.as_deref(), |_| Ok(()))
                        })
                    }));
                    // Retire requests before joining any already sealed writer.
                    bridge.stop.store(true, Ordering::Release);
                    session.close()?;
                    result.map_err(|_| Error::Device)?
                })();
                bridge.finish();
                match result {
                    Err(Error::Cancelled) => Ok(()),
                    other => other,
                }
            })?;
        Ok(Self {
            ui,
            worker: Some(worker),
        })
    }

    #[cfg(test)]
    pub(crate) fn synthetic(settings: Settings) -> Result<Self, Error> {
        Self::launch(settings, None, false, |_, _| {
            let child = crate::fixture_window::Window::silent_motion()?;
            Ok((child.source()?, child))
        })
    }

    pub(crate) fn stop(&self) {
        self.ui.stop.store(true, Ordering::Release);
    }

    #[cfg(test)]
    fn stop_and_count(self) -> Result<u64, Error> {
        // Stop ends capture. A sealed writer may still publish while
        // the coordinator shuts down, so count receipts only after join.
        let bridge = Arc::clone(&self.ui);
        self.stop();
        self.join()?;
        Ok(bridge.status().published)
    }
    pub(crate) fn sample(&self, requested: bool) {
        self.ui.sample.store(requested, Ordering::Release);
    }

    pub(crate) fn history(&self, seconds: u16) -> Result<(), Error> {
        let state = self.ui.status();
        if !state.can_change_history(seconds) || self.ui.cancelled() {
            return Err(Error::Settings(
                "Choose 15–300 seconds during live recording.",
            ));
        }
        // Last edit wins. End-of-input clears the slot under the same lock.
        self.ui.history.store(seconds, Ordering::Release);
        Ok(())
    }

    pub(crate) fn save_from(&self, audio: bool, seen: &Status) -> bool {
        self.ui
            .queue_save(audio, seen.frozen, seen.fps, seen.generation)
    }

    #[cfg(test)]
    pub(crate) fn save(&self, audio: bool, frozen: bool, fps: u32) -> bool {
        self.ui.save(audio, frozen, fps)
    }

    pub(crate) fn status(&self) -> Status {
        let mut status = self.ui.status().clone();
        if self.ui.cancelled() && !self.finished() && status.line != "Stopped" {
            status.video = false;
            status.audio = false;
            status.line = "Stopping…".into();
        }
        status
    }

    pub(crate) fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub(crate) fn join(mut self) -> Result<(), Error> {
        self.worker
            .take()
            .ok_or(Error::Device)?
            .join()
            .map_err(|_| Error::Device)?
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.stop();
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod system;

#[cfg(test)]
mod automatic;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        identity::Application,
        settings::{AppTrack, Permission},
    };

    #[test]
    fn recording_uses_the_selected_clip_verification() -> Result<(), Error> {
        let mut settings = Settings::defaults(std::env::temp_dir());
        let fast = recording_options(&settings)?;
        settings.verification = ClipVerification::Full;
        let full = recording_options(&settings)?;
        assert_eq!(fast.verification, ClipVerification::Fast);
        assert_eq!(full.verification, ClipVerification::Full);
        assert_eq!(fast.sound_save(), full.sound_save());
        Ok(())
    }

    #[test]
    fn both_shortcuts_follow_playback_even_if_every_source_is_muted() -> Result<(), Error> {
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings.enabled = [true, true, false];
        settings.audio.game.volume = 65;
        settings.audio.microphone.volume = 175;
        for (game, microphone, expected) in [
            (true, true, [Some(65), Some(175)]),
            (true, false, [Some(65), None]),
            (false, true, [None, Some(175)]),
            (false, false, [Some(0), None]),
        ] {
            settings.audio.game.mix = game;
            settings.audio.microphone.mix = microphone;
            let options = recording_options(&settings)?;
            let format = options.format(KEY, options.quality.size())?;
            assert_eq!(
                options.contributors(),
                Some([expected[0], expected[1], None, None, None])
            );
            assert!(format.has_mix());
            assert!(format.audio(Source::Game).is_some());
            assert!(format.audio(Source::Microphone).is_some());
            assert_eq!(options.sound_save(), Some(Save::SoundMix));
            assert_eq!(options.audio_key(), Some(9));
        }
        settings.audio.game.mix = true;
        settings.audio.game.volume = 100;
        settings.audio.microphone.mix = true;
        settings.audio.microphone.volume = 0;
        assert_eq!(recording_options(&settings)?.contributors(), None);
        Ok(())
    }

    #[test]
    fn f9_reuses_the_default_stream_and_never_falls_back_to_a_muted_input() -> Result<(), Error> {
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings.enabled = [true; 3];
        settings.audio.game.volume = 0;
        settings.audio.microphone.volume = 175;
        let options = recording_options(&settings)?;
        assert_eq!(options.sound_save(), Some(Save::SoundMix));
        assert_eq!(
            options.contributors(),
            Some([None, Some(175), None, None, None])
        );
        assert!(options.format(KEY, options.quality.size())?.has_mix());
        settings.audio.microphone.volume = 100;
        assert_eq!(
            recording_options(&settings)?.sound_save(),
            Some(Save::SoundMix)
        );
        settings.enabled[0] = false;
        let solo = recording_options(&settings)?;
        assert_eq!(solo.sound_save(), Some(Save::Audio(Source::Microphone)));
        assert!(!solo.format(KEY, solo.quality.size())?.has_mix());
        settings.enabled = [false; 3];
        assert_eq!(recording_options(&settings)?.audio_key(), None);
        // The already armed session remains immutable.
        assert_eq!(options.sound_save(), Some(Save::SoundMix));
        Ok(())
    }

    #[test]
    fn application_choice_follows_the_slot_without_enabling_it() -> Result<(), Error> {
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings.enabled = [false; 3];
        let mut second = AppTrack::selected(Application::fixture("Two.exe")?);
        second.volume = 40;
        second.mix = true;
        second.permission = Permission::Off;
        settings.audio.slots[1] = Some(second.clone());
        let disabled = recording_options(&settings)?;
        assert_eq!(disabled.audio_key(), None);
        assert_eq!(disabled.contributors(), None);
        second.permission = Permission::Remembered;
        settings.audio.slots[1] = Some(second);
        settings.audio.slots[0] = Some(AppTrack::selected(Application::fixture("One.exe")?));
        settings.enabled = [true; 3];
        settings.audio.discord.mix = true;
        settings.audio.discord.volume = 65;
        let options = recording_options(&settings)?;
        assert_eq!(options.audio_key(), Some(9));
        assert_eq!(
            options.contributors(),
            Some([Some(100), Some(100), Some(65), None, Some(40)])
        );
        let format = options.format(KEY, options.quality.size())?;
        assert_eq!(format.label(Source::App1), "App 1 - One.exe");
        assert_eq!(format.label(Source::App2), "App 2 - Two.exe");
        assert!(format.has_mix());
        assert!(Source::ALL.iter().all(|&s| format.audio(s).is_some()));
        Ok(())
    }

    #[test]
    #[ignore = "WGC of an owned test window and one generated FFplay process, no private inputs"]
    fn application_worker_saves_and_invalidates_on_process_exit() -> Result<(), Error> {
        application_worker(false)
    }

    #[test]
    #[ignore = "two silent generated processes and WGC, no private inputs or global keys"]
    fn f9_live_game_and_application_share_one_sound_file() -> Result<(), Error> {
        application_worker(true)
    }

    fn application_worker(mixed: bool) -> Result<(), Error> {
        use crate::fixture_window::Window;
        use std::fs;
        let _mta = crate::initialize()?;
        let exe = std::env::var_os("KERWHAM_M2_FAULT")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .ok_or(Error::Identity)?;
        let folder =
            std::env::temp_dir().join(format!("kerwham-app-worker-{}", std::process::id()));
        fs::create_dir(&folder)?;
        let mut peer = Window::silent_motion()?;
        let target = Application::running()?
            .into_iter()
            .find(|a| a.name().eq_ignore_ascii_case("ffplay.exe"))
            .ok_or(Error::Identity)?;
        let owner = peer.source()?.pid();
        assert_eq!(target.resolve()?.pid(), owner);
        let mut settings = Settings::defaults(folder.clone());
        settings.history = 18;
        settings.audio.game.mix = mixed;
        let mut track = AppTrack::selected(target.clone());
        track.mix = true;
        track.volume = 50;
        track.permission = Permission::Remembered;
        settings.audio.slots[1] = Some(track);
        let profile = folder.join("settings.v1");
        settings.save(&profile)?;
        let restored = Settings::load(&profile, folder.clone())?;
        fs::remove_file(profile)?;
        // Use only the generated static window. Never send a fault command.
        let recorder = Recorder::launch(restored, None, false, move |_, _| {
            let child = super::super::crash_tests::launch(&exe)?;
            Ok((child.source()?, child))
        })?;
        if let Err(error) = wait(&recorder, |s| s.video && s.audio) {
            recorder.stop();
            recorder.join()?;
            return Err(error);
        }
        assert_eq!(target.resolve()?.pid(), owner);
        thread::sleep(Duration::from_secs(if mixed { 20 } else { 2 }));
        for (audio, ext) in [(true, ".m4a"), (false, ".mp4")] {
            wait(&recorder, |s| s.video && s.audio)?;
            assert!(recorder.save(audio, false, 60));
            wait(&recorder, |s| {
                s.notice.starts_with("Saved ") && s.notice.contains(ext)
            })?;
            if mixed && audio {
                let notice = recorder.status().notice;
                assert!(notice.contains("audio mix"));
                println!("{notice}");
            }
        }
        peer.stop()?;
        wait(&recorder, |s| s.line == "Stopped")?;
        let state = recorder.status();
        assert_eq!(state.published, 2);
        assert!(!state.frozen && !state.audio && !state.video && !recorder.save(true, false, 60));
        assert!(matches!(
            recorder.join(),
            Err(Error::Identity | Error::Input(_))
        ));
        assert!(target.resolve().is_err());
        let mut sounds = 0;
        for file in fs::read_dir(&folder)? {
            let file = file?.path();
            if file.extension().is_some_and(|s| s == "m4a") {
                sounds += 1;
                if mixed {
                    verify_live_sound(&file)?;
                }
            }
            fs::remove_file(file)?;
        }
        assert_eq!(sounds, 1);
        fs::remove_dir(folder)?;
        Ok(())
    }

    fn verify_live_sound(file: &std::path::Path) -> Result<(), Error> {
        use std::{os::windows::process::CommandExt, process::Command};
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        let output = Command::new(PathBuf::from(env!("KERWHAM_TOOLS")).join("ffprobe.exe"))
            .creation_flags(CREATE_NO_WINDOW.0)
            .args([
                "-v", "error", "-protocol_whitelist", "file", "-f", "mov", "-show_entries",
                "stream=codec_name,profile,sample_rate,channels,duration,nb_frames:stream_tags=handler_name",
                "-of", "default=noprint_wrappers=1",
            ])
            .arg(file)
            .output()?;
        assert!(output.status.success() && output.stderr.is_empty());
        let lines = String::from_utf8_lossy(&output.stdout);
        println!("{lines}");
        assert_eq!(lines.matches("codec_name=").count(), 1);
        for field in [
            "codec_name=aac",
            "profile=LC",
            "sample_rate=48000",
            "channels=2",
            "TAG:handler_name=Sound Mix",
        ] {
            assert!(lines.lines().any(|s| s == field));
        }
        let duration = lines
            .lines()
            .find_map(|s| s.strip_prefix("duration="))
            .and_then(|s| s.parse::<f64>().ok())
            .ok_or(Error::Clock)?;
        assert!((17.95..=18.0).contains(&duration));
        Ok(())
    }

    #[test]
    fn playback_choice_never_grants_discord_or_changes_the_sound_key() -> Result<(), Error> {
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings.audio.discord.mix = true;
        let game_only = recording_options(&settings)?;
        assert_eq!(game_only.enabled, [true, false, false]);
        assert_eq!(game_only.contributors(), None);
        assert_eq!(game_only.sound_save(), Some(Save::Audio(Source::Game)));

        settings.enabled = [true; 3];
        for include in [false, true] {
            settings.audio.discord.mix = include;
            let options = recording_options(&settings)?;
            assert_eq!(options.enabled, [true; 3]);
            assert_eq!(
                options.contributors(),
                Some([Some(100), Some(100), include.then_some(100), None, None])
            );
            assert_eq!(options.audio_key(), Some(9));
            assert_eq!(options.sound_save(), Some(Save::SoundMix));
        }
        Ok(())
    }

    #[test]
    fn live_queue_cannot_cross_a_frozen_transition() {
        let ui = Bridge::default();
        ui.status().video = true;
        assert!(!ui.save(false, false, 60));
        assert!(ui.save(false, false, 0));
        ui.end_live();
        assert_eq!(ui.take(), None);
        assert!(!ui.save(true, false, 0) && !ui.save(false, false, 0));
        ui.status().audio = true;
        ui.status().frozen = true;
        assert!(!ui.save(true, false, 0));
        assert!(ui.save(true, true, 0));
        assert_eq!(ui.take(), Some(Event::Audio));
    }

    #[test]
    fn audio_retry_preserves_duration_and_rejects_old_clicks_at_the_same_fps() {
        let ui = Bridge::default();
        {
            let mut status = ui.status();
            status.fps = 60;
            status.generation = 1;
            status.video = true;
            status.automatic_apps.push("previous.exe".into());
        }
        assert!(ui.queue_save(false, false, 60, 1));
        ui.history.store(45, Ordering::Release);
        assert_eq!(ui.restart(true), 45);
        assert_eq!(ui.take_history(), 0);
        assert_eq!(ui.take(), None);
        {
            let mut status = ui.status();
            assert!(status.recovering_audio && status.automatic_apps.is_empty());
            assert!(!status.can_change_history(60));
            status.recovering_audio = false;
            status.fps = 60;
            status.generation = 2;
            status.video = true;
        }
        assert!(!ui.queue_save(false, false, 60, 1));
        assert!(ui.queue_save(false, false, 60, 2));
    }

    #[test]
    fn privacy_bypasses_a_full_save_slot_and_a_new_selection_starts_empty() {
        let ui = Bridge::default();
        assert!(!ui.save(true, false, 0));
        {
            let mut status = ui.status();
            status.video = true;
            status.audio = true;
        }
        assert!(ui.save(true, false, 0));
        assert!(!ui.save(false, false, 0));
        ui.stop.store(true, Ordering::Release);
        assert!(!ui.save(true, false, 0));
        stop::scoped(Arc::clone(&ui.stop), || {
            assert!(stop::cancelled());
            assert!(!thread::scope(|s| s
                .spawn(stop::cancelled)
                .join()
                .unwrap_or(true)));
        });
        ui.notice("Saved earlier.mp4 (2.000 s)".into());
        ui.finish();
        assert_eq!(ui.take(), None);
        assert!(ui.status().notice.contains("earlier.mp4"));
        let next = Bridge::default();
        assert!(!next.cancelled());
        assert!(!next.save(false, false, 0));
        assert!(next.status().notice.is_empty());
    }

    fn pending_stop(publish: bool) -> Recorder {
        let ui = Arc::new(Bridge::default());
        let observer = Arc::clone(&ui);
        let worker = thread::spawn(move || {
            let start = Instant::now();
            while !observer.cancelled() {
                if start.elapsed() > Duration::from_secs(2) {
                    return Err(Error::Clock);
                }
                thread::yield_now();
            }
            if publish {
                observer.published();
            }
            observer.finish();
            Ok(())
        });
        Recorder {
            ui,
            worker: Some(worker),
        }
    }

    #[test]
    fn count_includes_a_receipt_delivered_during_shutdown() -> Result<(), Error> {
        let recorder = pending_stop(true);
        assert_eq!(recorder.status().published, 0);
        assert_eq!(recorder.stop_and_count()?, 1);
        Ok(())
    }

    #[test]
    fn selection_cancel_joins_without_opening_a_picker_or_source() -> Result<(), Error> {
        let recorder = pending_stop(false);
        recorder.stop();
        assert!(!recorder.save(false, false, 60));
        recorder.join()
    }

    #[test]
    #[ignore = "private notification window, simulated lock and sleep, no media or shortcuts"]
    fn privacy_stop_during_selection_cancels_a_pending_return() -> Result<(), Error> {
        for suspend in [false, true] {
            for reason in [
                Error::GameFocusChanged,
                Error::Source(picker::Error::Minimized),
            ] {
                let settings = Settings::defaults(std::env::temp_dir());
                let worker = Recorder::launch::<()>(settings, None, false, move |_, controls| {
                    controls.post_privacy_stop(suspend)?;
                    Err(reason)
                })?;
                worker.join()?;
            }
        }
        Ok(())
    }

    fn wait(recorder: &Recorder, ready: impl Fn(&Status) -> bool) -> Result<(), Error> {
        let start = Instant::now();
        while !ready(&recorder.status()) {
            if recorder.finished() {
                return if ready(&recorder.status()) {
                    Ok(())
                } else {
                    Err(Error::Clock)
                };
            }
            if start.elapsed() > Duration::from_secs(15) {
                return Err(Error::Clock);
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    #[test]
    #[ignore = "silent generated window and process audio, no picker or hotkeys"]
    fn hidden_game_retires_capture_before_process_exit() -> Result<(), Error> {
        let _mta = crate::initialize()?;
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings.mode = crate::settings::CaptureMode::Detected;
        let child = crate::fixture_window::Window::silent_motion()?;
        let source = child.source()?;
        let process = Process::open(source.pid())?;
        let worker = Recorder::launch(settings, None, false, move |_, _| Ok((source, ())))?;
        wait(&worker, |s| s.video && s.audio)?;
        child.hide()?;
        wait(&worker, |s| s.line == "Stopped")?;
        let status = worker.status();
        worker.join()?;
        assert!(!status.video && !status.audio && status.game.is_none());
        assert!(status.check_game_exit && !process.exited()?);
        Ok(())
    }

    #[test]
    #[ignore = "generated window and nonexistent endpoint IDs, no recording or hotkeys"]
    fn missing_audio_wait_ends_on_stop_or_game_exit() -> Result<(), Error> {
        let _mta = crate::initialize()?;
        for output in [true, false] {
            let mut settings = Settings::defaults(std::env::temp_dir());
            settings.mode = crate::settings::CaptureMode::Detected;
            settings.grace = 0;
            settings.enabled = [output, !output, false];
            let missing = "{00000000-0000-0000-0000-000000000000}";
            settings.system = output.then(|| format!("{{0.0.0.00000000}}.{missing}"));
            let mic = (!output).then(|| format!("{{0.0.1.00000000}}.{missing}"));
            let mut child = crate::fixture_window::Window::silent_motion()?;
            let source = child.source()?;
            let worker = Recorder::launch(settings, mic, false, move |_, _| Ok((source, ())))?;
            wait(&worker, |status| status.recovering_audio)?;
            thread::sleep(Duration::from_millis(1200));
            let status = worker.status();
            assert!(status.recovering_audio && !status.video && !status.audio);
            assert_eq!(status.fps, 0);
            assert!(!worker.save_from(false, &status) && !worker.save_from(true, &status));
            if output {
                child.stop()?;
            } else {
                worker.stop();
            }
            wait(&worker, |status| status.line == "Stopped")?;
            let status = worker.status();
            worker.join()?;
            assert_eq!(status.check_game_exit, output);
            assert!(!status.recovering_audio && !status.frozen);
        }
        Ok(())
    }

    #[test]
    #[ignore = "generated silent WGC window and process audio, no picker, hotkeys or private inputs"]
    fn desktop_worker_saves_and_resets() -> Result<(), Error> {
        let folder = std::env::temp_dir().join(format!("kerwham-desktop-{}", std::process::id()));
        std::fs::create_dir(&folder)?;
        let mut settings = Settings::defaults(folder.clone());
        settings.enabled = [true, false, false];
        settings.history = 15;
        // Cancel a selection after the recorder has initialized the MTA
        // and its privacy window. No OS picker or capture item is opened.
        let (entered, waiting) = std::sync::mpsc::sync_channel(1);
        let selecting = Recorder::launch::<()>(settings.clone(), None, false, move |ui, _| {
            entered.send(()).map_err(|_| Error::Clock)?;
            let start = Instant::now();
            while !ui.cancelled() {
                if start.elapsed() > Duration::from_secs(5) {
                    return Err(Error::Clock);
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(Error::Cancelled)
        })?;
        waiting
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| Error::Clock)?;
        assert!(selecting.status().line.starts_with("Picking"));
        selecting.stop();
        selecting.join()?;
        for first in [true, false] {
            let recorder = Recorder::synthetic(settings.clone())?;
            assert!(recorder.status().notice.is_empty());
            wait(&recorder, |s| s.video && s.audio)?;
            if first {
                thread::sleep(Duration::from_secs(2));
                for (audio, ext) in [(false, ".mp4"), (true, ".m4a")] {
                    wait(&recorder, |s| s.video && s.audio)?;
                    assert!(recorder.save(audio, false, 60));
                    assert!(!recorder.save(!audio, false, 60));
                    wait(&recorder, |s| {
                        s.notice.starts_with("Saved ") && s.notice.contains(ext)
                    })?;
                }
            }
            recorder.stop();
            assert!(!recorder.save(true, false, 60));
            wait(&recorder, |s| s.line == "Stopped")?;
            let final_status = recorder.status();
            assert_eq!(final_status.notice.contains(".m4a"), first);
            assert!(!final_status.video && !final_status.audio && final_status.source.is_empty());
            recorder.join()?;
        }
        let files = std::fs::read_dir(&folder)?.collect::<Result<Vec<_>, _>>()?;
        assert_eq!(files.len(), 2);
        for file in files {
            assert!(file.metadata()?.len() > 0);
            std::fs::remove_file(file.path())?;
        }
        std::fs::remove_dir(folder)?;
        Ok(())
    }
}
