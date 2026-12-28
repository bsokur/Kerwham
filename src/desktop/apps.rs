//! The settings thread owns the choices. The recorder opens processes only
//! after binding the game. Playback controls never grant access to a source.
use super::*;
use crate::{
    identity::Application,
    settings::{AppTrack, Permission},
};

pub(super) fn name(settings: &Settings, source: Source) -> &str {
    Source::APPS
        .iter()
        .position(|&s| source == s)
        .and_then(|i| settings.apps.slots[i].as_ref())
        .map_or(TRACKS[source as usize], |app| app.target.name())
}

impl App {
    pub(super) fn app_controls(&self) -> Result<(), Error> {
        let idle = self.worker.is_none();
        let s = &self.draft;
        self.form.text(
            APP_DISCORD,
            &format!("Discord preset    {}", on(s.enabled[2])),
        )?;
        self.form
            .text(MIX_PRESET, &format!("In mix    {}", on(s.mix_discord)))?;
        self.form.text(
            LEVEL_PRESET,
            &format!("Volume    {}%", s.apps.discord_volume),
        )?;
        self.form.enable(MIX_PRESET, idle)?;
        self.form.enable(LEVEL_PRESET, idle)?;
        for (i, app) in s.apps.slots.iter().enumerate() {
            let n = i as u16;
            let title = match app {
                Some(app) => {
                    let status = match app.permission {
                        Permission::Off => "Off",
                        Permission::Session => "This launch",
                        Permission::Remembered => "Saved",
                    };
                    format!("{status}   ·   {}", app.target.name())
                }
                None => format!("+ Add application   {}", i + 1),
            };
            self.form.text(APP_ONE + n, &title)?;
            self.form.enable(
                APP_ONE + n,
                idle || app.as_ref().is_some_and(AppTrack::enabled),
            )?;
            self.form.text(
                MIX_ONE + n,
                &app.as_ref().map_or_else(
                    || "In mix    —".to_owned(),
                    |a| format!("In mix    {}", on(a.mix)),
                ),
            )?;
            self.form.text(
                LEVEL_ONE + n,
                &app.as_ref().map_or_else(
                    || "Volume    —".to_owned(),
                    |a| format!("Volume    {}%", a.volume),
                ),
            )?;
            for id in [MIX_ONE + n, LEVEL_ONE + n] {
                self.form.enable(id, idle && app.is_some())?;
            }
        }
        Ok(())
    }

    pub(super) fn remember_apps(
        &self,
        next: &mut Settings,
        mut confirm: impl FnMut(&Self, &str, &str) -> bool,
    ) {
        for (i, slot) in next.apps.slots.iter_mut().enumerate() {
            let Some(app) = slot else {
                continue;
            };
            if app.permission != Permission::Session {
                continue;
            }
            let prompt = voice::disclosure(
                &self.draft,
                &format!(
                    "Save this app's path and file identity on this PC?\n{}\n\nAll audio from this process tree, including calls and alerts, can be recorded.",
                    app.target.path()
                ),
            );
            if confirm(self, "Remember application audio?", &prompt) {
                app.permission = Permission::Remembered;
            } else {
                // A declined selection stays in the draft only. Preserve any
                // previously saved, disabled preset for the same slot.
                *slot = self.saved.apps.slots[i].clone().filter(|a| !a.enabled());
            }
        }
    }

    fn authorize_app(&self, app: &Application) -> Result<bool, Error> {
        let prompt = format!(
            "{}\n\nCapture all sound from this app and its child processes, including calls, alerts and other windows? This includes approved games during this launch. Only choose a dedicated app with permission. Clips show its executable name.\n\nUse Save settings to remember it.",
            app.path()
        );
        if !self.confirm("Record this application?", &prompt) {
            return Ok(false);
        }
        app.resolve()?;
        Ok(true)
    }

    pub(super) fn disable_app(&mut self, i: usize, remove: bool) -> Result<(), Error> {
        let saved = &mut self.saved.apps.slots[i];
        let persisted = saved.is_some();
        if remove || !persisted {
            *saved = None;
            self.draft.apps.slots[i] = None;
        } else {
            for entry in [saved, &mut self.draft.apps.slots[i]].into_iter().flatten() {
                entry.permission = Permission::Off;
            }
        }
        // Never write unsaved changes to other apps during revocation.
        if persisted && self.saved.save(&self.file).is_err() {
            self.watch = None;
            self.preferences()?;
            self.games_status()?;
            return Err(Error::Settings(
                "App off. Could not update disk. Retry Save settings before restarting or it may return.",
            ));
        }
        self.preferences()?;
        self.form.text(
            NOTICE,
            if remove || !persisted {
                "Application removed."
            } else {
                "App recording off. Its mix settings are still available."
            },
        )
    }

    fn choose_app(&mut self, id: u16) -> Result<(), Error> {
        let i = usize::from(id - APP_ONE);
        if let Some(app) = &self.draft.apps.slots[i] {
            let action = if app.enabled() {
                "Turn recording off"
            } else {
                "Enable recording…"
            };
            match self.pick(
                id,
                &[
                    action.into(),
                    "Review application…".into(),
                    "Remove application".into(),
                ],
            )? {
                Some(0) if app.enabled() => return self.disable_app(i, false),
                Some(0) => {
                    if !self.authorize_app(&app.target)? {
                        return Ok(());
                    }
                    if let Some(entry) = &mut self.draft.apps.slots[i] {
                        entry.permission = Permission::Session;
                    }
                }
                Some(1) => return self.form.text(NOTICE, app.target.path()),
                Some(2) => return self.disable_app(i, true),
                _ => return Ok(()),
            }
        } else {
            let mut choices = Application::running()?;
            choices.retain(|candidate| {
                !self
                    .draft
                    .apps
                    .slots
                    .iter()
                    .flatten()
                    .any(|app| app.target == *candidate)
            });
            if choices.is_empty() {
                return self.form.text(
                    NOTICE,
                    "Open one visible, dedicated audio app and try again. Discord has its own preset.",
                );
            }
            let labels = choices
                .iter()
                .map(|a| a.name().to_owned())
                .collect::<Vec<_>>();
            let Some(index) = self.pick(id, &labels)? else {
                return Ok(());
            };
            let app = choices.into_iter().nth(index).ok_or(Error::Identity)?;
            if !self.authorize_app(&app)? {
                return Ok(());
            }
            self.draft.apps.slots[i] = Some(AppTrack::selected(app));
        }
        self.preferences()?;
        self.form.text(
            NOTICE,
            "Application audio is on for this launch. Choose Save settings to remember it.",
        )
    }

    pub(super) fn app_change(&mut self, id: u16) -> Result<(), Error> {
        match id {
            APP_ONE | APP_TWO => return self.choose_app(id),
            MIX_ONE | MIX_TWO => {
                let app = self.draft.apps.slots[usize::from(id - MIX_ONE)]
                    .as_mut()
                    .ok_or(Error::NoAudio)?;
                app.mix = !app.mix;
            }
            LEVEL_PRESET..=LEVEL_TWO => {
                let levels = (0..=100u8).step_by(5).rev().collect::<Vec<_>>();
                let labels = levels
                    .iter()
                    .map(|level| format!("{level}%"))
                    .collect::<Vec<_>>();
                let Some(index) = self.pick(id, &labels)? else {
                    return Ok(());
                };
                let level = levels[index];
                if id == LEVEL_PRESET {
                    self.draft.apps.discord_volume = level;
                } else {
                    self.draft.apps.slots[usize::from(id - LEVEL_ONE)]
                        .as_mut()
                        .ok_or(Error::NoAudio)?
                        .volume = level;
                }
            }
            _ => return Ok(()),
        }
        self.preferences()?;
        self.form.text(
            NOTICE,
            "Volume applies only when In mix is on. Save settings to keep your changes.",
        )
    }
}
