//! Game and sign-in permissions are independent immediate actions. Only
//! explicitly confirmed identity records can enter the automatic selection.
use super::*;
use crate::approvals::{self, Game, Watch};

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
        if self.watch.is_some() {
            "Watching for an approved game"
        } else if self.draft.automatic && !self.draft.games.is_empty() {
            "Automatic detection paused"
        } else {
            "Manual window selection"
        }
    }

    fn approval_audio(&self) -> String {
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
        let automatic = self.draft.automatic;
        if !active {
            let mode = self.detection();
            self.form.text(
                INPUTS,
                &format!("{}   ·   {mode}", enabled_names(&self.draft)),
            )?;
            if self.tray.available() {
                self.tray
                    .update(&format!("Kerwham · Capture off\n{mode}"))?;
            }
        }
        let entry = approvals::sign_in().map_or("Check Windows", on);
        self.form
            .text(SIGN_IN, &format!("Start at Windows sign-in    {entry}"))?;
        self.form
            .text(AUTO, &format!("Record approved games    {}", on(automatic)))?;
        self.form
            .text(REVIEW, &format!("Review or revoke    ({count})"))?;
        self.form.enable(REVIEW, count > 0)?;
        self.form.enable(
            REMEMBER,
            active && !self.automatic_session && !self.status.frozen && self.status.game.is_some(),
        )?;
        self.form
            .enable(RESUME, !active && automatic && count > 0)?;
        self.form.text(
            RESUME,
            if armed {
                "Pause automatic detection"
            } else {
                "Resume automatic detection"
            },
        )?;
        self.form.enable(AUTO, !active || automatic)?;
        self.form.text(
            WATCH_STATUS,
            if !automatic {
                "Only manual selection can start recording."
            } else if active {
                "One selection active. No automatic switching."
            } else if count == 0 {
                "Waiting for your first approval."
            } else if armed {
                "Watching for one approved game."
            } else {
                "Detection paused. Resume when ready."
            },
        )
    }

    pub(super) fn arm(&mut self) -> Result<(), Error> {
        if self.watch.is_none()
            && self.worker.is_none()
            && !self.quitting
            && self.draft.automatic
            && !self.draft.games.is_empty()
        {
            if let Err(error) = self.check_voice_ready() {
                // The switch may already be saved. Show that detection
                // remains paused and leave Resume available after repair.
                self.games_status()?;
                return Err(error);
            }
            self.watch = Some(Watch::new(self.form.hwnd, window::INSPECT)?);
        }
        self.games_status()
    }

    pub(super) fn suspend(&mut self) -> Result<(), Error> {
        self.watch = None;
        if let Some(worker) = &self.worker {
            worker.stop();
        }
        self.games_status()
    }

    pub(super) fn discover(&mut self) -> Result<(), Error> {
        let Some(watch) = &self.watch else {
            return Ok(());
        };
        watch.acknowledge();
        if self.worker.is_some() || self.quitting || !self.draft.automatic {
            return Ok(());
        }
        match approvals::find(&self.draft.games) {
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
    pub(super) fn permissions(&mut self, automatic: bool, games: Vec<Game>) -> Result<(), Error> {
        let mut next = self.saved.clone();
        next.automatic = automatic;
        next.games.clone_from(&games);
        next.save(&self.file)?;
        self.saved = next;
        self.draft.automatic = automatic;
        self.draft.games = games;
        Ok(())
    }

    pub(super) fn revoke(&mut self, index: usize) -> Result<(), Error> {
        // Stop before any filesystem call, even if persistence then fails.
        self.suspend()?;
        let mut games = self.draft.games.clone();
        if index >= games.len() {
            return Err(Error::Identity);
        }
        games.remove(index);
        self.permissions(self.draft.automatic,games).map_err(|_|Error::Settings(
            "Detection paused. Revocation was not saved. Check access and revoke again before restarting."))?;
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
                if !enabled && !self.confirm("Start Kerwham at Windows sign-in?",
                    "Windows will launch this copy in the tray for your account. Automatic recording is a separate choice.") {return Ok(());}
                approvals::set_sign_in(!enabled)?;
                self.games_status()?;
                self.form
                    .text(NOTICE, "Windows sign-in preference updated.")
            }
            AUTO => {
                let enable = !self.draft.automatic;
                if enable
                    && (self.worker.is_some()
                        || !self.confirm(
                            "Record approved games automatically?",
                            &format!(
                                "One verified game can start recording while Kerwham is running, including after Windows sign-in. This permission lasts until switched off.\n\n{}\n\nGame audio may include voices. Review each approval on Games.",
                                self.approval_audio()
                            ),
                        ))
                {
                    return Ok(());
                }
                if !enable {
                    self.watch = None;
                    if self.automatic_session {
                        self.suspend()?;
                    }
                }
                self.permissions(enable, self.draft.games.clone())?;
                self.arm()?;
                self.form.text(
                    NOTICE,
                    if enable {
                        "Automatic recording enabled for approved games only."
                    } else {
                        "Automatic recording disabled."
                    },
                )
            }
            RESUME if self.watch.is_some() => self.suspend(),
            RESUME => self.arm(),
            REMEMBER => {
                let status = self.worker.as_ref().ok_or(Error::Identity)?.status();
                if self.automatic_session || status.frozen || status.fps == 0 {
                    return Err(Error::Identity);
                }
                let game = status.game.ok_or(Error::Identity)?;
                if self.draft.games.contains(&game) {
                    return self.form.text(NOTICE, "This game is already approved.");
                }
                if !self.confirm(
                    "Remember this game?",
                    &format!(
                        "Allow future matching windows of this executable and window class when automatic recording is on?\n\n{}\n\n{}\n\nOnly approve a dedicated game. A browser or shared launcher can display private content.",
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
                self.permissions(self.draft.automatic, games)?;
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
                let Some(i) = self.pick(REVIEW, &labels)? else {
                    return Ok(());
                };
                if self.confirm(
                    "Revoke game approval?",
                    &format!(
                        "Stop recording, clear history and revoke this approval?\n\n{}\n\n{audio}\n\nOther game approvals and saved voice settings stay unchanged.",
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
