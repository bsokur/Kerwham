//! The settings thread owns the choices. The recorder opens processes only
//! after binding the game. Playback controls never grant access to a source.
use super::*;
use crate::{
    identity::Application,
    settings::{AppTrack, MAX_VOLUME, Permission},
};

pub(super) fn name(settings: &Settings, source: Source) -> &str {
    if settings.system.is_some() && source == Source::Game {
        return Source::SYSTEM_LABEL;
    }
    if settings.automatic && source == Source::Discord {
        return "Apps";
    }
    Source::APPS
        .iter()
        .position(|&s| source == s)
        .and_then(|i| settings.audio.slots[i].as_ref())
        .map_or(TRACKS[source as usize], |app| app.target.name())
}

impl App {
    pub(super) fn load_primary_level(&self) -> Result<(), Error> {
        let audio = &self.draft.audio;
        let volume = if self.draft.system.is_some() {
            audio.system.volume
        } else {
            audio.game.volume
        };
        self.form.text(LEVEL_GAME, &volume.to_string())
    }

    // Populate the native fields once. Refreshing buttons or switching tabs
    // must leave in-progress edits alone, even an empty field.
    pub(super) fn load_levels(&self) -> Result<(), Error> {
        self.load_primary_level()?;
        let audio = &self.draft.audio;
        for (id, volume) in [
            (LEVEL_MIC, audio.microphone.volume),
            (LEVEL_PRESET, audio.discord.volume),
        ] {
            self.form.text(id, &volume.to_string())?;
        }
        for (i, slot) in audio.slots.iter().enumerate() {
            if let Some(app) = slot {
                self.form
                    .text(LEVEL_ONE + i as u16, &app.volume.to_string())?;
            }
        }
        Ok(())
    }

    pub(super) fn read_levels(&mut self) -> Result<(), Error> {
        let level = |id| {
            let value = self.form.number(id)?;
            u8::try_from(value)
                .ok()
                .filter(|&v| v <= MAX_VOLUME)
                .ok_or(Error::Settings(
                    "In Audio mixer, enter a volume from 0 to 200%.",
                ))
        };
        let audio = &mut self.draft.audio;
        audio.microphone.volume = level(LEVEL_MIC)?;
        if self.draft.system.is_some() {
            audio.system.volume = level(LEVEL_GAME)?;
            return Ok(());
        }
        audio.game.volume = level(LEVEL_GAME)?;
        if self.draft.automatic {
            return Ok(());
        }
        audio.discord.volume = level(LEVEL_PRESET)?;
        for (i, slot) in audio.slots.iter_mut().enumerate() {
            if let Some(app) = slot {
                app.volume = level(LEVEL_ONE + i as u16)?;
            }
        }
        Ok(())
    }

    pub(super) fn record_controls(&self, live: bool) -> Result<(), Error> {
        let idle = self.worker.is_none();
        let manual = self.draft.individual();
        self.form.enable(AUDIO_MODE, idle)?;
        self.form.enable(APP_MIC, idle || live)?;
        self.form.enable(
            APP_GAME,
            (idle && !self.draft.automatic) || (live && manual),
        )?;
        self.form.enable(APP_DISCORD, manual && (idle || live))?;
        self.form.enable(GAME, manual && (idle || live))?;
        self.form.enable(DISCORD, !manual || idle || live)?;
        self.form
            .enable(MIX_DISCORD, idle && !self.draft.automatic)?;
        for (i, slot) in self.draft.audio.slots.iter().enumerate() {
            self.form.enable(
                APP_ONE + i as u16,
                manual && (idle || (live && slot.as_ref().is_some_and(AppTrack::enabled))),
            )?;
        }
        Ok(())
    }

    pub(super) fn automatic_summary(&self, status: &Status) -> Result<(), Error> {
        let count = status.automatic_apps.len();
        let text = if status.automatic_full {
            "3 slots full · Other apps skipped".to_owned()
        } else if self.worker.is_none() {
            "Up to 3 separate app tracks".to_owned()
        } else {
            format!("{count} of 3 app tracks assigned")
        };
        self.form.text(MIX_DISCORD, &text)?;
        let mut summary = text;
        if count == 0 {
            summary.push_str(
                "\r\n\r\nApps appear here during recording.\r\nBrowser tabs share one track.",
            );
        } else {
            // Keep one line per app even for long executable names.
            for name in &status.automatic_apps {
                summary.push_str("\r\n");
                if name.chars().count() > 20 {
                    summary.extend(name.chars().take(19));
                    summary.push('…');
                } else {
                    summary.push_str(name);
                }
            }
        }
        self.form.text(SYSTEM_SCOPE, &summary)
    }

    pub(super) fn mixer_controls(&self) -> Result<(), Error> {
        let idle = self.worker.is_none();
        let s = &self.draft;
        let system = s.system.is_some();
        self.form
            .enable(TRACK, idle && enabled_sources(s).next().is_some())?;
        self.record_controls(self.status.fps != 0 && !self.status.frozen)?;
        // A selected microphone is an immediate off/revoke action. Only
        // the off state opens the device menu.
        let mic = if s.enabled[1] {
            let action = if s.remembered.mic_id.is_some() {
                "Forget mic"
            } else {
                "Turn off mic"
            };
            let device = self
                .mic
                .as_ref()
                .map_or("Unavailable", |(_, name)| name.as_str());
            format!("{action}   {device}")
        } else {
            String::from("Microphone   Off")
        };
        if s.automatic {
            self.form
                .text(AUDIO_MODE, "Audio mode   Automatic tracks")?;
            self.form
                .text(212, "All playback devices · Calls and alerts included")?;
            self.form.text(GAME, "Automatic tracks")?;
            self.form.text(APP_GAME, "Game audio   Always recorded")?;
            self.form.text(DISCORD, "Audio mixer…")?;
            self.automatic_summary(&self.status)?;
            self.form.text(SYSTEM_MIX, "Apps join the mix at 100%. Edit each track in the clip editor.\r\n\r\nSlots stay assigned until recording stops, even after apps close.")?;
        } else if system {
            let output = format!(
                "Output   {}",
                self.output_name.as_deref().unwrap_or("Unavailable")
            );
            self.form
                .text(AUDIO_MODE, "Audio mode   All system audio")?;
            self.form
                .text(212, "Everything playing through one output.")?;
            self.form.text(SYSTEM_SCOPE, "Games, browser tabs, calls and notifications share one track. Audio sent to another device stays out.\r\n\r\nYour microphone keeps its own track.")?;
            self.form.text(SYSTEM_MIX, &format!(
                "These levels apply to F{} playback. You can still edit the original tracks separately.\r\n\r\nChoose F{} audio sources on Recording.",
                s.video_key, s.audio_key
            ))?;
            self.form.text(GAME, "System audio")?;
            self.form.text(DISCORD, "Audio mixer…")?;
            for id in [APP_GAME, MIX_DISCORD] {
                self.form.text(id, &output)?;
            }
        } else {
            self.form.text(AUDIO_MODE, "Audio mode   Individual apps")?;
            self.form
                .text(212, "Each source keeps its own unmodified track.")?;
            for id in [GAME, APP_GAME] {
                self.form
                    .text(id, &format!("Game audio   {}", on(s.enabled[0])))?;
            }
            self.form
                .text(DISCORD, &format!("Discord   {}", on(s.enabled[2])))?;
            self.form.text(
                MIX_DISCORD,
                &format!(
                    "Include Discord in default mix   {}",
                    on(s.audio.discord.mix)
                ),
            )?;
        }
        for id in [MIC, APP_MIC] {
            self.form.text(id, &mic)?;
        }
        self.form.text(
            APP_DISCORD,
            &format!("Discord preset   {}", on(s.enabled[2])),
        )?;
        for (mix, level, included) in [
            (
                MIX_GAME,
                LEVEL_GAME,
                if system {
                    s.audio.system.mix
                } else {
                    s.audio.game.mix
                },
            ),
            (MIX_MIC, LEVEL_MIC, s.audio.microphone.mix),
            (MIX_PRESET, LEVEL_PRESET, s.audio.discord.mix),
        ] {
            self.form
                .text(mix, &format!("In mix    {}", on(included)))?;
            let editable = idle && (s.individual() || mix != MIX_PRESET);
            self.form.enable(mix, editable)?;
            self.form.enable(level, editable)?;
        }
        for (i, app) in s.audio.slots.iter().enumerate() {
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
            self.form.text(
                MIX_ONE + n,
                &app.as_ref().map_or_else(
                    || "In mix    —".to_owned(),
                    |a| format!("In mix    {}", on(a.mix)),
                ),
            )?;
            for id in [MIX_ONE + n, LEVEL_ONE + n] {
                self.form
                    .enable(id, s.individual() && idle && app.is_some())?;
            }
        }
        Ok(())
    }

    pub(super) fn remember_apps(
        &self,
        next: &mut Settings,
        mut confirm: impl FnMut(&Self, &str, &str) -> bool,
    ) {
        for (i, slot) in next.audio.slots.iter_mut().enumerate() {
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
            if self.draft.individual() && confirm(self, "Remember application audio?", &prompt) {
                app.permission = Permission::Remembered;
            } else {
                // A declined selection stays in the draft only. Preserve any
                // previously saved, disabled preset for the same slot.
                *slot = self.saved.audio.slots[i].clone().filter(|a| !a.enabled());
            }
        }
    }

    fn authorize_app(&self, app: &Application) -> Result<bool, Error> {
        let prompt = format!(
            "{}\n\nCapture all sound from this app and its child processes, including calls, alerts and other windows? This includes automatic starts for approved games or all detected games during this launch. Only choose a dedicated app with permission. Clips show its executable name.\n\nUse Save settings to remember it.",
            app.path()
        );
        if !self.confirm("Record this application?", &prompt) {
            return Ok(false);
        }
        app.resolve()?;
        Ok(true)
    }

    pub(super) fn disable_app(&mut self, i: usize, remove: bool) -> Result<(), Error> {
        let saved = &mut self.saved.audio.slots[i];
        let persisted = saved.is_some();
        if remove || !persisted {
            *saved = None;
            self.draft.audio.slots[i] = None;
        } else {
            for entry in [saved, &mut self.draft.audio.slots[i]]
                .into_iter()
                .flatten()
            {
                entry.permission = Permission::Off;
            }
        }
        // Never write unsaved changes to other apps during revocation.
        let failed = persisted && self.saved.save(&self.file).is_err();
        if failed {
            self.disarm();
        }
        if remove || !persisted {
            self.form.text(LEVEL_ONE + i as u16, "")?;
        }
        self.preferences()?;
        if failed {
            self.games_status()?;
            return Err(Error::Settings(
                "App off. Could not update disk. Retry Save settings before restarting or it may return.",
            ));
        }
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
        if let Some(app) = &self.draft.audio.slots[i] {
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
                    if let Some(entry) = &mut self.draft.audio.slots[i] {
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
                    .audio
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
            let app = AppTrack::selected(app);
            self.form
                .text(LEVEL_ONE + i as u16, &app.volume.to_string())?;
            self.draft.audio.slots[i] = Some(app);
        }
        self.preferences()?;
        self.form.text(
            NOTICE,
            "Application audio is on for this launch. Choose Save settings to remember it.",
        )
    }

    pub(super) fn app_change(&mut self, id: u16) -> Result<(), Error> {
        let audio = &mut self.draft.audio;
        match id {
            APP_ONE | APP_TWO => return self.choose_app(id),
            MIX_GAME if self.draft.system.is_some() => audio.system.mix = !audio.system.mix,
            MIX_GAME => audio.game.mix = !audio.game.mix,
            MIX_MIC => audio.microphone.mix = !audio.microphone.mix,
            MIX_ONE | MIX_TWO => {
                let app = audio.slots[usize::from(id - MIX_ONE)]
                    .as_mut()
                    .ok_or(Error::NoAudio)?;
                app.mix = !app.mix;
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
