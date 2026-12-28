//! Output selection always binds one explicit render ID. The settings thread
//! sees display names, but never a loopback client or any captured samples.
use super::*;
use voice::Endpoint;

const MISSING: Error = Error::Settings(
    "Selected output unavailable. Reconnect it or choose another output in Audio mixer.",
);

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
            let mut matching = devices()
                .map_err(|_| MISSING)?
                .into_iter()
                .filter(|d| &d.0 == id);
            let Some((_, name)) = matching.next() else {
                return Err(MISSING);
            };
            if matching.next().is_some() {
                return Err(MISSING);
            }
            self.output_name = Some(name);
        }
        Ok(())
    }

    pub(super) fn choose_audio_mode(&mut self) -> Result<(), Error> {
        match self.pick(
            AUDIO_MODE,
            &["Individual apps".into(), "All system audio…".into()],
        )? {
            Some(0) if self.draft.system.is_some() => self.set_output(None, Self::confirm),
            Some(1) => self.choose_output(AUDIO_MODE),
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
        let Some(n) = self.pick(anchor, &labels)? else {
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
        if let Some((id, name)) = &output {
            if Some(id) == self.draft.system.as_ref() {
                self.output_name = Some(name.clone());
                return self.preferences();
            }
            self.read_levels()?;
            let prompt = format!(
                "Record all sound playing through {name} for this launch, including automatic recordings?\n\nThis combines games, browser tabs, calls and notifications into one track. Only record with permission. Microphone recording stays separate.\n\nSave settings to remember this output."
            );
            if !confirm(self, "Record all system audio?", &prompt) {
                return Ok(());
            }
        } else {
            // An incomplete volume edit must never prevent revocation.
            let _ = self.read_levels();
        }

        // Replace the previous grant immediately, even if the new selection
        // is session-only. Never promote other unsaved changes in this write.
        let failed = self.saved.system.take().is_some() && self.saved.save(&self.file).is_err();
        if failed {
            self.disarm();
        }
        (self.draft.system, self.output_name) = output.unzip();
        let system = self.draft.system.is_some();
        self.load_primary_level()?;
        if self.page == MIXER {
            self.form.page(MIXER, system)?;
        }
        self.preferences()?;
        if failed {
            self.games_status()?;
            return Err(Error::Settings(
                "Could not forget the previous output on disk. Detection paused. Retry Save settings before restarting.",
            ));
        }
        self.form.text(
            NOTICE,
            if system {
                "All system audio is on for this launch. Save settings to remember the output."
            } else {
                "System audio off. Your individual app choices are active again."
            },
        )
    }

    pub(super) fn remember_output(
        &self,
        next: &mut Settings,
        confirm: impl FnOnce(&Self, &str, &str) -> bool,
    ) -> Result<(), Error> {
        if next.system.is_some() && next.system != self.saved.system {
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
