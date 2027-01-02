//! Game and sign-in permissions are independent immediate actions. Only
//! the selected policy may authorize a candidate. Manual is the default.
use super::*;
use crate::approvals::{self, Exclusion, Game, Watch};
use CaptureMode::{Approved, Detected, Manual};
use std::sync::Arc;

pub(super) const UNSAVED: &str = "Game rules not saved. Manual for now. Check file access and list size, then Save settings before restarting.";

const MODES: [(CaptureMode, &str); 3] = [
    (Manual, "Manual"),
    (Approved, "Approved games"),
    (Detected, "All detected games"),
];

pub(super) enum GameWatch {
    Windows(Watch),
    // No game hooks or capture clients while a remembered device is absent.
    Audio {
        output: Option<String>,
        mic: Option<String>,
    },
    // No window hooks. Only a verified clean process exit can release us.
    Exit,
}

impl App {
    pub(super) fn confirm(&self, title: &str, text: &str) -> bool {
        // SAFETY: STA-owned form and terminated strings live through this
        // synchronous dialog. Its nested pump never references the App.
        unsafe {
            MessageBoxW(
                Some(self.form.hwnd),
                &HSTRING::from(text),
                &HSTRING::from(title),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) == IDYES
        }
    }

    pub(super) fn detection(&self) -> &'static str {
        if self.waiting_for_audio() {
            return "Waiting for saved audio devices";
        }
        if matches!(self.watch, Some(GameWatch::Exit)) {
            return "Waiting for the game to close";
        }
        if self.waiting_for_game() {
            return "Waiting for the same game";
        }
        match (self.watch.is_some(), self.draft.mode) {
            (true, Detected) => "Watching for a detected game",
            (true, Approved) => "Watching for an approved game",
            (false, Approved) if self.draft.games.is_empty() => "Waiting for your first approval",
            (false, Approved | Detected) => "Automatic detection paused",
            _ => "Manual window selection",
        }
    }

    pub(super) fn waiting_for_game(&self) -> bool {
        self.auto_target.is_some() && self.worker.is_none()
    }

    pub(super) fn waiting_for_audio(&self) -> bool {
        matches!(self.watch, Some(GameWatch::Audio { .. }))
    }

    pub(super) fn next_action(&self) -> Result<Action, Error> {
        let process = self
            .auto_target
            .as_ref()
            .filter(|_| self.worker.is_none())
            .map(|target| target.wait_handle());
        self.form.next_with_game(process)
    }

    fn approval_audio(&self) -> String {
        if self.draft.automatic {
            return format!(
                "This launch · {}. {}. Up to three apps on any output, including browser tabs, calls and alerts.",
                enabled_names(&self.draft),
                self.voice_scope()
            );
        }
        if self.draft.system.is_some() {
            return format!(
                "This launch · {}. {}. All sound on the selected output includes calls and notifications.",
                enabled_names(&self.draft),
                self.voice_scope()
            );
        }
        let remembered = self
            .saved
            .audio
            .slots
            .iter()
            .flatten()
            .filter(|a| a.enabled())
            .map(|a| a.target.name())
            .collect::<Vec<_>>();
        let apps = if remembered.is_empty() {
            String::new()
        } else {
            format!(" · Saved apps · {}", remembered.join(", "))
        };
        format!(
            "This launch · {}. {}{apps}",
            enabled_names(&self.draft),
            self.voice_scope()
        )
    }

    pub(super) fn games_status(&mut self) -> Result<(), Error> {
        let active = self.worker.is_some();
        let armed = self.watch.is_some();
        let count = self.draft.games.len();
        let mode = self.draft.mode;
        let excluded = self.draft.exclusions.len();
        if !active {
            let mode = self.detection();
            self.form.text(
                START,
                if self.waiting_for_game() {
                    "Pause and clear"
                } else {
                    "Choose window"
                },
            )?;
            self.form
                .text(INPUTS, &format!("{}\t{mode}", enabled_names(&self.draft)))?;
            if self.tray.available() {
                self.tray
                    .update(&format!("Kerwham · Capture off\n{mode}"))?;
            }
        }
        let entry = approvals::sign_in().map_or("Check Windows", on);
        self.form
            .text(SIGN_IN, &format!("Start at Windows sign-in    {entry}"))?;
        let name = MODES
            .iter()
            .find(|&&(id, _)| id == mode)
            .ok_or(Error::Identity)?
            .1;
        self.form.text(AUTO, &format!("Recording mode    {name}"))?;
        self.form
            .text(REVIEW, &format!("Review approved games    ({count})"))?;
        self.form.text(
            EXCLUDE,
            if active {
                "Stop and exclude this game"
            } else {
                "Exclude a game…"
            },
        )?;
        self.form.enable(
            EXCLUDE,
            !active || (self.status.game.is_some() && !self.status.frozen),
        )?;
        self.form
            .text(EXCLUSIONS, &format!("Review exclusions    ({excluded})"))?;
        self.form.enable(EXCLUSIONS, excluded > 0 && !active)?;
        self.form.enable(REVIEW, count > 0)?;
        self.form.enable(
            REMEMBER,
            active
                && self.auto_target.is_none()
                && !self.status.frozen
                && self.status.game.is_some(),
        )?;
        self.form
            .enable(RESUME, !active && self.draft.can_watch())?;
        self.form.text(
            RESUME,
            if armed {
                "Pause automatic detection"
            } else {
                "Resume automatic detection"
            },
        )?;
        self.form.enable(AUTO, !active || mode != Manual)?;
        self.form.text(
            WATCH_STATUS,
            match mode {
                _ if self.rules_unsaved => "Rules unsaved. Save before restarting.",
                Manual => "Choose a window to start each recording.",
                _ if active => "One selection active. No automatic switching.",
                _ if self.waiting_for_audio() => "Waiting for saved audio devices.",
                _ if matches!(self.watch, Some(GameWatch::Exit)) => {
                    "Waiting for the game to close."
                }
                _ if self.waiting_for_game() => "Return to the same game to resume.",
                Approved if count == 0 => "Waiting for your first approval.",
                _ if !armed => "Detection paused. Resume when ready.",
                Detected => "Watching for a foreground game.",
                Approved => "Watching for one approved game.",
            },
        )
    }

    pub(super) fn arm(&mut self) -> Result<(), Error> {
        self.arm_for(None)
    }

    pub(super) fn wait_for_saved_audio(&mut self) -> Result<(), Error> {
        self.form.settle_timer(true)?;
        self.watch = Some(GameWatch::Audio {
            output: self.draft.system.clone(),
            mic: self.draft.remembered.mic_id.clone(),
        });
        self.games_status()?;
        self.form.text(
            NOTICE,
            "Saved audio unavailable. Detection will resume when the original devices return.",
        )
    }

    pub(super) fn wait_for_exit(
        &mut self,
        target: Arc<approvals::ReturnTarget>,
    ) -> Result<(), Error> {
        self.auto_target = Some(target);
        self.watch = Some(GameWatch::Exit);
        self.games_status()?;
        self.form.text(
            NOTICE,
            "Capture ended. History cleared. Waiting for the game to close.",
        )?;
        // It may already have finished while we joined the recorder.
        self.discover()
    }

    pub(super) fn wait_for_game(
        &mut self,
        target: Arc<approvals::ReturnTarget>,
        lost_focus: bool,
    ) -> Result<(), Error> {
        self.arm_for(Some(target))?;
        self.form.text(
            NOTICE,
            if lost_focus {
                "Focus changed before recording started. Return to the same game to start replay."
            } else {
                "Game minimized. History cleared. Return to the game to start a new replay."
            },
        )
    }

    fn arm_for(&mut self, target: Option<Arc<approvals::ReturnTarget>>) -> Result<(), Error> {
        if self.watch.is_none() && self.worker.is_none() && !self.quitting && self.draft.can_watch()
        {
            if let Err(error) = self.check_voice_ready() {
                if target.is_none() && voice::unavailable(&error) {
                    return self.wait_for_saved_audio();
                }
                // The switch may already be saved. Show that detection
                // remains paused and leave Resume available after repair.
                self.games_status()?;
                return Err(error);
            }
            // The initial inspection also covers a restore during shutdown.
            let hook = if self.draft.mode == Detected || target.is_some() {
                Watch::detected(self.form.hwnd, window::INSPECT)
            } else {
                Watch::new(self.form.hwnd, window::INSPECT)
            };
            match hook {
                Ok(watch) => {
                    self.watch = Some(GameWatch::Windows(watch));
                    self.auto_target = target;
                }
                Err(error) => {
                    self.games_status()?;
                    return Err(error);
                }
            }
        }
        self.games_status()
    }

    pub(super) fn disarm(&mut self) {
        self.watch = None;
        self.auto_target = None;
        self.settling = None;
        let _ = self.form.settle_timer(false);
    }

    pub(super) fn suspend(&mut self) -> Result<(), Error> {
        let watching = self.watch.is_some();
        self.disarm();
        if let Some(worker) = &self.worker {
            worker.stop();
        }
        if watching {
            self.form.cancel_capture_commands();
            self.form.text(NOTICE, "Automatic detection paused.")?;
        }
        self.games_status()
    }

    pub(super) fn discover(&mut self) -> Result<(), Error> {
        if self.waiting_for_audio() {
            return Ok(());
        }
        if self.worker.is_none()
            && let Some(target) = &self.auto_target
        {
            match target.exit_code() {
                Ok(None) if matches!(self.watch, Some(GameWatch::Exit)) => return Ok(()),
                Ok(None) => {}
                Ok(Some(0)) if self.draft.mode == Detected && approvals::unlocked() => {
                    // The new watch will settle and revalidate the foreground,
                    // including a game already in front when the old one quit.
                    self.disarm();
                    self.arm()?;
                    return self
                        .form
                        .text(NOTICE, "Game closed. Watching for the next game.");
                }
                Ok(Some(0)) => return self.suspend(),
                Ok(Some(_)) | Err(_) => {
                    self.suspend()?;
                    return self.form.text(
                        NOTICE,
                        "Could not confirm a clean game exit. Resume automatic detection when ready.",
                    );
                }
            }
        }
        if self.watch.is_some() && (self.draft.mode == Detected || self.waiting_for_game()) {
            // Keep the hook's hint pending while the foreground settles.
            // There is no polling when the desktop is idle.
            self.settling = Some(approvals::foreground());
            if let Err(e) = self.form.settle_timer(true) {
                self.suspend()?;
                return Err(e);
            }
            return Ok(());
        }
        self.inspect_game()
    }

    pub(super) fn retry_saved_audio(
        &mut self,
        outputs: impl FnOnce() -> Result<Vec<voice::Endpoint>, Error>,
        microphones: impl FnOnce() -> Result<Vec<voice::Endpoint>, Error>,
    ) -> Result<(), Error> {
        let Some(GameWatch::Audio { output, mic }) = &self.watch else {
            return Ok(());
        };
        if !self.draft.can_watch()
            || self.draft.system != *output
            || self.draft.remembered.mic_id != *mic
            || self.draft.enabled[1] != mic.is_some()
            || self
                .mic
                .as_ref()
                .is_some_and(|(id, _)| Some(id) != mic.as_ref())
            || !approvals::unlocked()
        {
            return self.suspend();
        }
        // Require both exact matches on this check. The output might have
        // disconnected again while we were waiting for the microphone.
        let ready = self.resolve_output(outputs).and_then(|()| {
            self.mic = None;
            self.resolve_microphone(microphones)
        });
        match ready {
            Err(error) if voice::unavailable(&error) => Ok(()),
            Err(error) => {
                self.suspend()?;
                Err(error)
            }
            Ok(()) => {
                self.disarm();
                self.preferences()?;
                self.arm()?;
                self.form
                    .text(NOTICE, "Audio ready. Automatic detection is on.")
            }
        }
    }

    pub(super) fn settled(&mut self) -> Result<(), Error> {
        if self.waiting_for_audio() {
            return self.retry_saved_audio(system::outputs, voice::microphones);
        }
        self.form.settle_timer(false)?;
        let Some(id) = self.settling.take() else {
            return Ok(());
        };
        if self.watch.is_none() || (self.draft.mode != Detected && !self.waiting_for_game()) {
            return Ok(());
        }
        if id != approvals::foreground() {
            return self.discover();
        }
        self.inspect_game()
    }

    fn inspect_game(&mut self) -> Result<(), Error> {
        let Some(GameWatch::Windows(watch)) = &mut self.watch else {
            return Ok(());
        };
        watch.acknowledge((self.draft.mode == Detected).then(approvals::foreground));
        if self.worker.is_some() || self.quitting || !self.draft.can_watch() {
            return Ok(());
        }
        let selection = if let Some(target) = &self.auto_target {
            target.restored(&self.draft)
        } else {
            approvals::automatic(&self.draft)
        };
        match selection {
            Ok(None) => Ok(()),
            Ok(Some(candidate)) => {
                #[cfg(test)]
                if Some(candidate.fixture()) != self.fixture {
                    return Err(Error::Identity);
                }
                self.start_or_stop(Some(candidate))
            }
            Err(_) => {
                self.suspend()?;
                Err(Error::Settings(
                    "No unique verified match. Choose one window manually or resume detection.",
                ))
            }
        }
    }

    // Start from saved permissions. Approving a game must never promote
    // this launch's microphone or Discord selection to a remembered one.
    fn save_rules(
        &mut self,
        mode: CaptureMode,
        games: Vec<Game>,
        exclusions: Vec<Exclusion>,
    ) -> Result<(), Error> {
        let mut next = self.saved.clone();
        next.mode = mode;
        next.games = games;
        next.exclusions = exclusions;
        // On failure retain only restrictions, so no later Save can
        // restore a revoked approval or drop a requested exclusion.
        self.rules_unsaved = next.save(&self.file).is_err();
        if !self.rules_unsaved {
            self.audio_unsaved = false;
        }
        if self.rules_unsaved {
            self.disarm();
            next.mode = Manual;
            next.games.retain(|game| self.saved.games.contains(game));
            if next.exclusions.len() < self.saved.exclusions.len() {
                next.exclusions.clone_from(&self.saved.exclusions);
            }
        }
        self.draft.mode = next.mode;
        self.draft.games.clone_from(&next.games);
        self.draft.exclusions.clone_from(&next.exclusions);
        self.saved = next;
        if self.worker.is_none() {
            self.estimate()?;
        }
        if self.rules_unsaved {
            self.games_status()?;
            return Err(Error::Settings(UNSAVED));
        }
        Ok(())
    }

    pub(super) fn permissions(&mut self, mode: CaptureMode, games: Vec<Game>) -> Result<(), Error> {
        self.save_rules(mode, games, self.draft.exclusions.clone())
    }

    pub(super) fn set_mode(
        &mut self,
        mode: CaptureMode,
        confirm: impl FnOnce(&Self, &str, &str) -> bool,
    ) -> Result<(), Error> {
        if mode == self.draft.mode {
            return Ok(());
        }
        if mode != Manual {
            if self.worker.is_some() {
                return self.form.text(
                    NOTICE,
                    "Stop recording before enabling another automatic mode.",
                );
            }
            let (title, scope) = match mode {
                Detected => (
                    "Record all detected games?",
                    "Kerwham will start buffering a recognized foreground game without asking you to choose a window, even on first launch. Detection uses the window class and executable location. It can miss games or mistake a game-like app for a game. Exclude private apps before enabling this mode.",
                ),
                _ => (
                    "Record approved games automatically?",
                    "Only one visible window that matches a saved approval can start recording.",
                ),
            };
            if !confirm(
                self,
                title,
                &format!(
                    "{scope}\n\nThis applies while Kerwham runs, including after Windows sign-in. Exclusions override automatic starts. Enabled audio can include voices, calls and notifications.\n\n{}\n\nChoose Manual to disable automatic starts.",
                    self.approval_audio()
                ),
            ) {
                return Ok(());
            }
        }
        if self.auto_target.is_some() {
            self.suspend()?;
        } else {
            self.disarm();
        }
        self.permissions(mode, self.draft.games.clone())?;
        self.arm()?;
        if self.waiting_for_audio() {
            return Ok(());
        }
        self.form.text(
            NOTICE,
            match mode {
                Detected => {
                    "Watching for recognized games. Exclude a game to block automatic starts."
                }
                Approved => "Automatic recording enabled for approved games only.",
                Manual => "Automatic recording disabled.",
            },
        )
    }

    pub(super) fn exclude(&mut self, rule: Exclusion) -> Result<(), Error> {
        let watching = self.watch.is_some() && !self.waiting_for_game();
        // Stop before writing. Even a failed write leaves this session off.
        self.suspend()?;
        let mut list = self.draft.exclusions.clone();
        if !list.contains(&rule) {
            list.push(rule);
        }
        if list.len() > crate::settings::MAX_EXCLUSIONS {
            return Err(Error::Settings(
                "Detection paused. Remove an exclusion before adding more than 32.",
            ));
        }
        self.save_rules(self.draft.mode, self.draft.games.clone(), list)?;
        if watching {
            self.arm()?;
        } else {
            self.games_status()?;
        }
        self.form.text(
            NOTICE,
            "Game excluded from both automatic modes. Manual selection is still available.",
        )
    }

    pub(super) fn allow_again(&mut self, index: usize) -> Result<(), Error> {
        if self.worker.is_some() || index >= self.draft.exclusions.len() {
            return Err(Error::Identity);
        }
        let mut rules = self.draft.exclusions.clone();
        rules.remove(index);
        self.save_rules(self.draft.mode, self.draft.games.clone(), rules)?;
        self.games_status()?;
        self.form.text(
            NOTICE,
            "Exclusion removed. The selected recording mode now applies.",
        )
    }

    pub(super) fn revoke(&mut self, index: usize) -> Result<(), Error> {
        // Stop before any filesystem call, even if persistence then fails.
        self.suspend()?;
        let mut games = self.draft.games.clone();
        if index >= games.len() {
            return Err(Error::Identity);
        }
        games.remove(index);
        self.permissions(self.draft.mode, games)?;
        self.games_status()?;
        self.form.text(
            NOTICE,
            "Approval revoked. Recording and automatic detection stopped.",
        )
    }

    pub(super) fn game_control(&mut self, id: u16) -> Result<(), Error> {
        match id {
            SIGN_IN => {
                let enabled = approvals::sign_in()?;
                if !enabled && !self.confirm(
                    "Start Kerwham at Windows sign-in?",
                    "Windows will launch this copy in the tray for your account. Automatic recording is a separate choice.",
                ) {
                    return Ok(());
                }
                approvals::set_sign_in(!enabled)?;
                self.games_status()?;
                self.form
                    .text(NOTICE, "Windows sign-in preference updated.")
            }
            AUTO => {
                let labels = MODES.map(|(_, label)| label.to_owned());
                let current = MODES.iter().position(|&(mode, _)| mode == self.draft.mode);
                if let Some(i) = self.pick(AUTO, &labels, current)? {
                    self.set_mode(MODES[i].0, Self::confirm)?;
                }
                Ok(())
            }
            EXCLUDE => {
                if self.draft.exclusions.len() >= crate::settings::MAX_EXCLUSIONS {
                    return self.form.text(
                        NOTICE,
                        "32 exclusions in use. Pause and clear, then remove one in Review exclusions.",
                    );
                }
                let rule = if let Some(w) = &self.worker {
                    let status = w.status();
                    let game = status.game.ok_or(Error::Identity)?;
                    Exclusion::selected(std::path::Path::new(game.label()))?
                } else if let Some(rule) = folders::game_executable(self.form.hwnd)? {
                    rule
                } else {
                    return Ok(());
                };
                let stop = if self.worker.is_some() {
                    "Stop recording and clear replay history. A sealed save can finish.\n\n"
                } else {
                    ""
                };
                let message = format!(
                    "{stop}Block automatic recording for this executable path, including after updates? Manual selection stays available.\n\n{}",
                    rule.encode()
                );
                if self.confirm("Exclude this game?", &message) {
                    self.exclude(rule)?;
                }
                Ok(())
            }
            EXCLUSIONS => {
                let labels = self
                    .draft
                    .exclusions
                    .iter()
                    .map(|r| r.encode().to_owned())
                    .collect::<Vec<_>>();
                let Some(i) = self.pick(EXCLUSIONS, &labels, None)? else {
                    return Ok(());
                };
                let message = format!(
                    "Allow automatic recording again if the current mode matches this game?\n\n{}",
                    labels[i]
                );
                if self.confirm("Remove this exclusion?", &message) {
                    self.allow_again(i)?;
                }
                Ok(())
            }
            RESUME if self.watch.is_some() => self.suspend(),
            RESUME => {
                self.arm()?;
                self.form.text(NOTICE, self.detection())
            }
            REMEMBER => {
                let status = self.worker.as_ref().ok_or(Error::Identity)?.status();
                if self.auto_target.is_some() || status.frozen || status.fps == 0 {
                    return Err(Error::Identity);
                }
                let game = status.game.ok_or(Error::Identity)?;
                if self.draft.games.contains(&game) {
                    return self.form.text(NOTICE, "This game is already approved.");
                }
                if self.draft.games.len() >= 8 {
                    return self.form.text(
                        NOTICE,
                        "Remove an approval before adding more than eight games.",
                    );
                }
                if !self.confirm(
                    "Remember this game?",
                    &format!(
                        "Allow future matching windows of this executable and window class in Approved games mode?\n\n{}\n\n{}\n\nOnly approve a dedicated game. A browser or shared launcher can display private content.",
                        game.label(),
                        self.approval_audio()
                    ),
                ) {
                    return Ok(());
                }
                let current = self.worker.as_ref().ok_or(Error::Identity)?.status();
                if current.frozen || current.game.as_deref() != Some(&game) {
                    return Err(Error::Identity);
                }
                let mut games = self.draft.games.clone();
                games.push((*game).clone());
                self.permissions(self.draft.mode, games)?;
                self.games_status()?;
                self.form.text(
                    NOTICE,
                    "Game remembered for future sessions. Review it on Games.",
                )
            }
            REVIEW => {
                let audio = self.approval_audio();
                let labels = self
                    .draft
                    .games
                    .iter()
                    .map(|game| format!("{} · {audio}", game.description()))
                    .collect::<Vec<_>>();
                let Some(i) = self.pick(REVIEW, &labels, None)? else {
                    return Ok(());
                };
                if self.confirm(
                    "Revoke game approval?",
                    &format!(
                        "Stop recording, clear history and revoke this approval?\n\n{}\n\n{audio}\n\nAll detected games works independently. Use Exclude a game to block both automatic modes.",
                        self.draft.games[i].description()
                    ),
                ) {
                    self.revoke(i)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
