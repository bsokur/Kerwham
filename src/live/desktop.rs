//! One UI handle per selection. The media MTA owns all native resources.
//! The UI sees a small snapshot and can queue at most one save.
use super::*;
use crate::settings::Settings;
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicU8, AtomicU16, Ordering},
};

#[derive(Clone, Default)]
pub(crate) struct Status {
    pub(crate) line: String,
    pub(crate) source: String,
    pub(crate) notice: String,
    pub(crate) video: bool,
    pub(crate) audio: bool,
    pub(crate) frozen: bool,
    pub(crate) published: u64,
    pub(crate) fps: u32,
    pub(crate) history: u16,
    pub(crate) metrics: Option<metrics::Sample>,
    pub(crate) game: Option<Arc<crate::approvals::Game>>,
}

#[derive(Default)]
pub(super) struct Bridge {
    stop: Arc<AtomicBool>,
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

    pub(super) fn save(&self, audio: bool, frozen: bool, fps: u32) -> bool {
        let Ok(mut status) = self.snapshot.try_lock() else {
            return false;
        };
        if status.fps != fps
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
            .replay
            .coverage(Save::Audio(session.options.chosen))
            .is_ok();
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
            status.fps = session.quality.fps();
            status.history = session.history;
            status.frozen = frozen;
            status.video = video.is_some() && fresh;
            status.audio = audio && session.options.audio_key().is_some();
        }
        Ok(())
    }

    pub(super) fn end_live(&self) {
        // Serialize the transition with UI admission. Recovery publishes
        // new readiness only after its own immutable cutoffs are known.
        let mut status = self.status();
        status.line = "Inputs off".into();
        status.fps = 0;
        self.history.store(0, Ordering::Release);
        status.video = false;
        status.audio = false;
        self.queued.store(0, Ordering::Release);
    }

    fn finish(&self) {
        let mut status = self.status();
        status.line = "Stopped".into();
        status.source.clear();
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

fn recording_options(settings: &Settings) -> Result<Options, Error> {
    Ok(Options {
        quality: settings.quality,
        adaptive: settings.adaptive,
        policy: Policy::new(settings.history, settings.grace)?,
        video_key: settings.video_key,
        audio_key: settings.audio_key,
        enabled: settings.enabled,
        mix_discord: settings.mix_discord,
        chosen: settings.chosen,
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
    pub(crate) fn approved(
        settings: Settings,
        mic: Option<String>,
        candidate: crate::approvals::Candidate,
    ) -> Result<Self, Error> {
        let games = settings.games.clone();
        Self::launch(settings, mic, !cfg!(test), move |_, _| {
            Ok((candidate.bind(&games)?, ()))
        })
    }

    pub(crate) fn start(settings: Settings, mic: Option<String>) -> Result<Self, Error> {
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
        let ui = Arc::new(Bridge::default());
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
                    let (source, _owner) = select(&bridge, &controls)?;
                    if bridge.cancelled() || controls.stopped() {
                        return Ok(());
                    }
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
    pub(crate) fn sample(&self, requested: bool) {
        self.ui.sample.store(requested, Ordering::Release);
    }

    pub(crate) fn history(&self, seconds: u16) -> Result<(), Error> {
        let state = self.ui.status();
        if state.frozen || state.fps == 0 || self.ui.cancelled() || !(15..=300).contains(&seconds) {
            return Err(Error::Settings(
                "Choose 15–300 seconds during live recording.",
            ));
        }
        // Last edit wins. End-of-input clears the slot under the same lock.
        self.ui.history.store(seconds, Ordering::Release);
        Ok(())
    }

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
mod tests {
    use super::*;

    #[test]
    fn playback_choice_never_grants_discord_or_changes_the_sound_key() -> Result<(), Error> {
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings.chosen = Source::Discord;
        settings.mix_discord = true;
        let game_only = recording_options(&settings)?;
        assert_eq!(game_only.enabled, [true, false, false]);
        assert_eq!(game_only.contributors(), None);
        assert_eq!(game_only.audio_key(), None);

        settings.enabled = [true; 3];
        for include in [false, true] {
            settings.mix_discord = include;
            let options = recording_options(&settings)?;
            assert_eq!(options.enabled, [true; 3]);
            assert_eq!(options.contributors(), Some([true, true, include]));
            assert_eq!(options.audio_key(), Some(9));
            assert_eq!(options.chosen, Source::Discord);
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

    #[test]
    fn selection_cancel_joins_without_opening_a_picker_or_source() -> Result<(), Error> {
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
            observer.finish();
            Ok(())
        });
        let recorder = Recorder {
            ui,
            worker: Some(worker),
        };
        recorder.stop();
        assert!(!recorder.save(false, false, 60));
        recorder.join()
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
    #[ignore = "generated silent WGC window and process audio, no picker, hotkeys or private inputs"]
    fn desktop_worker_saves_and_resets() -> Result<(), Error> {
        let folder = std::env::temp_dir().join(format!("kerwham-desktop-{}", std::process::id()));
        std::fs::create_dir(&folder)?;
        let mut settings = Settings::defaults(folder.clone());
        settings.enabled = [true, false, false];
        settings.chosen = Source::Game;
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
