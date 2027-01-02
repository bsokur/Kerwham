//! The settings thread controls audio scope, never loopback clients or samples.
use super::*;
use voice::Endpoint;

const MISSING: Error = Error::MissingEndpoint(
    "Selected output unavailable. Reconnect it or choose another output in Audio mixer.",
);
const AUTOMATIC_SCOPE: &str = concat!(
    "Record the game and up to three other active apps on separate tracks across all playback devices. ",
    "This can include browser tabs, calls and alerts. Tabs in the same browser share a track. ",
    "Clips show executable names.\n\nEach slot stays assigned until recording stops, even if an app closes. ",
    "Additional apps are skipped. Microphone recording stays separate."
);

enum Mode {
    Individual,
    System(Endpoint),
    Automatic,
}

pub(super) fn outputs() -> Result<Vec<Endpoint>, Error> {
    std::thread::Builder::new()
        .spawn(|| {
            let _mta = crate::initialize()?;
            Ok::<_, Error>(crate::wasapi::outputs()?)
        })?
        .join()
        .map_err(|_| Error::Device)?
}

impl App {
    pub(super) fn resolve_output(
        &mut self,
        devices: impl FnOnce() -> Result<Vec<Endpoint>, Error>,
    ) -> Result<(), Error> {
        self.output_name = None;
        if let Some(id) = &self.draft.system {
            let mut matching = devices()?.into_iter().filter(|d| &d.0 == id);
            let Some((_, name)) = matching.next() else {
                return Err(MISSING);
            };
            if matching.next().is_some() {
                return Err(Error::Settings(
                    "Several outputs have the same device ID. Check audio settings.",
                ));
            }
            self.output_name = Some(name);
        }
        Ok(())
    }

    pub(super) fn choose_audio_mode(&mut self) -> Result<(), Error> {
        let current = if self.draft.automatic {
            2
        } else if self.draft.system.is_some() {
            1
        } else {
            0
        };
        match self.pick(
            AUDIO_MODE,
            &[
                "Individual apps".into(),
                "All system audio…".into(),
                "Automatic tracks…".into(),
            ],
            Some(current),
        )? {
            Some(0) if !self.draft.individual() => self.set_output(None, Self::confirm),
            Some(1) => self.choose_output(AUDIO_MODE),
            Some(2) => self.set_automatic(Self::confirm),
            _ => Ok(()),
        }
    }

    pub(super) fn choose_output(&mut self, anchor: u16) -> Result<(), Error> {
        let devices = outputs()?;
        if devices.is_empty() {
            return Err(MISSING);
        }
        let labels = devices
            .iter()
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>();
        let current = devices
            .iter()
            .position(|(id, _)| Some(id) == self.draft.system.as_ref());
        let Some(n) = self.pick(anchor, &labels, current)? else {
            return Ok(());
        };
        let selected = devices.into_iter().nth(n).ok_or(MISSING)?;
        self.set_output(Some(selected), Self::confirm)
    }

    pub(super) fn set_output(
        &mut self,
        output: Option<Endpoint>,
        confirm: impl FnOnce(&Self, &str, &str) -> bool,
    ) -> Result<(), Error> {
        if self.worker.is_some() {
            return Ok(());
        }
        if let Some((id, name)) = output {
            if Some(&id) == self.draft.system.as_ref() {
                self.output_name = Some(name);
                return self.preferences();
            }
            self.read_levels()?;
            let prompt = format!(
                "Record all sound playing through {name} for this launch, including automatic recordings?\n\nThis combines games, browser tabs, calls and notifications into one track. Only record with permission. Microphone recording stays separate.\n\nSave settings to remember this output."
            );
            if !confirm(self, "Record all system audio?", &prompt) {
                return Ok(());
            }
            return self.replace_mode(Mode::System((id, name)));
        }
        // An incomplete volume edit must never prevent revocation.
        let _ = self.read_levels();
        self.replace_mode(Mode::Individual)
    }

    pub(super) fn set_automatic(
        &mut self,
        confirm: impl FnOnce(&Self, &str, &str) -> bool,
    ) -> Result<(), Error> {
        if self.worker.is_some() || self.draft.automatic {
            return Ok(());
        }
        self.read_levels()?;
        let prompt = format!(
            "{AUTOMATIC_SCOPE}\n\nAllow automatic tracks until Kerwham exits, including automatic game recordings? Only record with permission. Use Save settings to remember this mode."
        );
        if !confirm(self, "Record apps automatically?", &prompt) {
            return Ok(());
        }
        self.replace_mode(Mode::Automatic)
    }

    fn replace_mode(&mut self, mode: Mode) -> Result<(), Error> {
        // Replace the previous grant immediately, even if the new selection
        // is session-only. Never promote other unsaved changes in this write.
        let revoke = !self.saved.individual();
        self.saved.system = None;
        self.saved.automatic = false;
        let failed = revoke && self.save_audio_revocation().is_err();
        if failed {
            self.disarm();
        }
        self.draft.automatic = matches!(mode, Mode::Automatic);
        (self.draft.system, self.output_name) = match mode {
            Mode::System((id, name)) => (Some(id), Some(name)),
            _ => (None, None),
        };
        self.load_primary_level()?;
        if self.page == MIXER {
            self.form.page(MIXER, !self.draft.individual())?;
        }
        self.preferences()?;
        if failed {
            self.games_status()?;
            return Err(Error::Settings(
                "Could not forget the previous audio mode on disk. Detection paused. Retry Save settings before restarting.",
            ));
        }
        self.form.text(
            NOTICE,
            if self.draft.automatic {
                "Automatic tracks are on for this launch. Save settings to remember this mode."
            } else if self.draft.system.is_some() {
                "All system audio is on for this launch. Save settings to remember the output."
            } else {
                "Your individual app choices are active again."
            },
        )
    }

    pub(super) fn remember_audio_mode(
        &self,
        next: &mut Settings,
        confirm: impl FnOnce(&Self, &str, &str) -> bool,
    ) -> Result<(), Error> {
        if next.automatic && !self.saved.automatic {
            let prompt = voice::disclosure(&self.draft, AUTOMATIC_SCOPE);
            next.automatic = confirm(self, "Remember automatic tracks?", &prompt);
        } else if next.system.is_some() && next.system != self.saved.system {
            let name = self.output_name.as_deref().ok_or(MISSING)?;
            let prompt = voice::disclosure(
                &self.draft,
                &format!(
                    "All system audio · {name}\nThis includes browser tabs, calls and notifications on this output. Kerwham saves its device ID locally."
                ),
            );
            if !confirm(self, "Remember all system audio?", &prompt) {
                next.system = None;
            }
        }
        Ok(())
    }
}
