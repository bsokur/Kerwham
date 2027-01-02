//! The desktop owns voice consent. A saved microphone is one endpoint,
//! while Discord's process identity is verified again by each recorder.
use super::{App, NOTE, NOTICE};
use crate::{
    Error,
    settings::{Remembered, Settings},
};

pub(super) type Endpoint = (String, String);

pub(super) enum Input {
    Microphone,
    Discord,
}

const MISSING: Error = Error::MissingEndpoint(
    "Saved microphone unavailable. Reconnect it and retry, or click Microphone to forget it.",
);

pub(super) fn unavailable(error: &Error) -> bool {
    matches!(error, Error::MissingEndpoint(_))
        || matches!(error, Error::Input(cause) if cause.recoverable())
}

pub(super) fn microphones() -> Result<Vec<Endpoint>, Error> {
    // Enumerate metadata on a joined MTA. No capture handle leaves that thread.
    std::thread::Builder::new()
        .spawn(|| {
            let _mta = crate::initialize()?;
            Ok::<_, Error>(crate::wasapi::microphones()?)
        })?
        .join()
        .map_err(|_| Error::Device)?
}

fn exact_endpoint(id: &str, devices: Vec<Endpoint>) -> Result<Endpoint, Error> {
    let mut matching = devices.into_iter().filter(|(candidate, _)| candidate == id);
    match (matching.next(), matching.next()) {
        (Some(endpoint), None) => Ok(endpoint),
        (None, _) => Err(MISSING),
        _ => Err(Error::Settings(
            "Several microphones have the same device ID. Check audio settings.",
        )),
    }
}

pub(super) fn disclosure(settings: &Settings, input: &str) -> String {
    let games = settings
        .games
        .iter()
        .map(|game| game.label().rsplit('\\').next().unwrap_or(game.label()))
        .collect::<Vec<_>>();
    let approvals = if games.is_empty() {
        String::new()
    } else {
        format!("\n\nApproved games · {}", games.join(", "))
    };
    format!(
        "{input}\n\nUse this input for future recordings? This includes manual selections and automatic starts for approved games or all detected games, even after Windows sign-in.{approvals}\n\nYes remembers it on this PC until you turn it off. No keeps it on for this launch only."
    )
}

// Session-only selections cannot reach disk through a game approval or a
// playback preference. Replacing a device requires its own affirmative answer.
fn grants(
    settings: &Settings,
    microphone: Option<&Endpoint>,
    mut confirm: impl FnMut(&str, &str) -> bool,
) -> Result<Remembered, Error> {
    let mut next = Remembered::default();
    if settings.enabled[1] {
        match microphone {
            Some((id, name)) => {
                if settings.remembered.mic_id.as_ref() == Some(id)
                    || confirm(
                        "Remember this microphone?",
                        &disclosure(
                            settings,
                            &format!(
                                "Microphone · {name}\nNearby voices may be recorded. Kerwham will save this device ID locally."
                            ),
                        ),
                    )
                {
                    next.mic_id = Some(id.clone());
                }
            }
            // Saving unrelated changes while disconnected retains the old
            // permission. It cannot enable a different device.
            None => next.mic_id = Some(settings.remembered.mic_id.clone().ok_or(MISSING)?),
        }
    }
    next.discord = settings.enabled[2]
        && (settings.remembered.discord
            || (settings.individual()
                && confirm(
                    "Remember Discord recording?",
                    &disclosure(
                        settings,
                        "Desktop Discord calls, voices and alerts may be recorded. The playback mix preference is separate.",
                    ),
                )));
    Ok(next)
}

impl App {
    pub(super) fn voice_hint(&self) -> String {
        if self.draft.automatic {
            return format!(
                "Apps on all outputs, including calls.\r\n{}",
                self.voice_scope()
            );
        }
        if self.draft.system.is_some() {
            return format!(
                "All apps, including calls and alerts.\r\n{}",
                self.voice_scope()
            );
        }
        format!(
            "Game audio can include in-game voices.\r\n{}",
            self.voice_scope()
        )
    }

    pub(super) fn voice_scope(&self) -> &'static str {
        let saved = &self.draft.remembered;
        if self.draft.automatic {
            return match (self.saved.automatic, saved.mic_id.is_some()) {
                (true, true) => "Remembered · Automatic tracks and mic",
                (true, false) => "Remembered · Automatic tracks",
                (false, true) => "Apps this launch · Mic remembered",
                (false, false) => "Automatic tracks for this launch only",
            };
        }
        if self.draft.system.is_some() {
            return match (self.saved.system.is_some(), saved.mic_id.is_some()) {
                (true, true) => "Remembered · System audio and microphone",
                (true, false) => "Remembered · System audio",
                (false, true) => "System audio this launch · Mic remembered",
                (false, false) => "System audio for this launch only",
            };
        }
        match (saved.mic_id.is_some(), saved.discord) {
            (true, true) => "Remembered · Microphone and Discord",
            (true, false) => "Remembered · Microphone only",
            (false, true) => "Remembered · Discord only",
            (false, false) => "No voice inputs remembered.",
        }
    }

    pub(super) fn resolve_microphone(
        &mut self,
        devices: impl FnOnce() -> Result<Vec<Endpoint>, Error>,
    ) -> Result<(), Error> {
        if self.draft.enabled[1] && self.mic.is_none() {
            let id = self
                .draft
                .remembered
                .mic_id
                .as_deref()
                .ok_or(Error::NoAudio)?;
            self.mic = Some(exact_endpoint(id, devices()?)?);
        }
        Ok(())
    }

    pub(super) fn check_voice_ready(&mut self) -> Result<(), Error> {
        if self.draft.system.is_some() && self.output_name.is_none() {
            self.resolve_output(super::system::outputs)?;
            self.preferences()?;
        }
        if self.draft.enabled[1] && self.mic.is_none() {
            self.resolve_microphone(microphones)?;
            self.preferences()?;
        }
        Ok(())
    }

    pub(super) fn save_preferences(
        &mut self,
        mut confirm: impl FnMut(&Self, &str, &str) -> bool,
    ) -> Result<(), Error> {
        self.read_numbers()?;
        // Enter in a numeric field also dispatches Save, independently of
        // the button's enabled state. Read the latest edit before deciding.
        if !self.has_unsaved_settings() {
            return self.form.enable(super::APPLY, false);
        }
        self.form.clear_saved()?;
        self.draft.validate()?;
        let mut next = self.draft.clone();
        next.remembered = grants(&self.draft, self.mic.as_ref(), |title, body| {
            confirm(self, title, body)
        })?;
        self.remember_apps(&mut next, &mut confirm);
        self.remember_audio_mode(&mut next, confirm)?;
        // Match what loading the saved profile will restore. Declining a
        // grant leaves that selection available for this launch in draft.
        next.enabled[1] = next.remembered.mic_id.is_some();
        next.enabled[2] = next.remembered.discord;
        // Update both views only after successful atomic publication.
        next.save(&self.file)?;
        self.draft.remembered.clone_from(&next.remembered);
        for (draft, saved) in self.draft.audio.slots.iter_mut().zip(&next.audio.slots) {
            if let (Some(d), Some(s)) = (draft, saved)
                && s.enabled()
                && d.target == s.target
            {
                d.permission = s.permission;
            }
        }
        self.settings_saved(next)?;
        if self.has_unsaved_settings() {
            // A declined permission can leave a session-only selection in the draft.
            self.form.enable(super::APPLY, true)?;
        } else {
            self.form.show_saved(false)?;
        }
        self.mixer_controls()?;
        self.form.text(NOTE, &self.voice_hint())?;
        if !self.draft.individual() {
            return self
                .form
                .text(NOTICE, &format!("Settings saved. {}", self.voice_scope()));
        }
        if self.page == super::MIXER {
            return self.form.text(
                NOTICE,
                "Settings saved. Mix levels apply to new clips. Record controls choose the inputs.",
            );
        }
        self.form
            .text(NOTICE, &format!("Settings saved. {}", self.voice_scope()))
    }

    pub(super) fn forget_voice(&mut self, input: Input) -> Result<(), Error> {
        // A revoke wins over a later write of unrelated preferences. Even if
        // disk access fails, keep the input off and forget it in both copies.
        let (slot, persisted) = match input {
            Input::Microphone => {
                self.mic = None;
                (1, self.saved.remembered.mic_id.take().is_some())
            }
            Input::Discord => (2, std::mem::take(&mut self.saved.remembered.discord)),
        };
        self.draft.enabled[slot] = false;
        self.saved.enabled[slot] = false;
        self.draft.remembered.clone_from(&self.saved.remembered);
        if persisted && self.save_audio_revocation().is_err() {
            self.disarm();
            self.preferences()?;
            self.games_status()?;
            return Err(Error::Settings(
                "Input off. Could not forget it on disk. Retry Save settings before restarting or it may return.",
            ));
        }
        self.preferences()?;
        self.form.text(
            NOTICE,
            if persisted {
                "Input turned off and forgotten on this PC."
            } else {
                "Input turned off."
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approvals::Game;

    #[test]
    fn grants_require_independent_confirmations_and_identify_approved_games() -> Result<(), Error> {
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings
            .games
            .push(Game::decode(r"12|64|72|Game|X:\Games\Fixture.exe")?);
        settings.enabled = [true; 3];
        let mic = ("private-id".to_owned(), "Fixture mic".to_owned());
        for answers in [[false, false], [true, false], [false, true], [true, true]] {
            let mut prompts = Vec::new();
            let received = grants(&settings, Some(&mic), |title, message| {
                assert!(message.contains("Windows sign-in") && message.contains("Fixture.exe"));
                assert!(!message.contains("private-id"));
                prompts.push(title.to_owned());
                answers[prompts.len() - 1]
            })?;
            assert_eq!(
                prompts,
                ["Remember this microphone?", "Remember Discord recording?"]
            );
            assert_eq!(received.mic_id.as_ref(), answers[0].then_some(&mic.0));
            assert_eq!(received.discord, answers[1]);
        }
        Ok(())
    }

    #[test]
    fn changed_endpoint_requires_consent_even_with_identical_label() -> Result<(), Error> {
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings.enabled = [true; 3];
        settings.remembered = Remembered {
            mic_id: Some("A".into()),
            discord: true,
        };
        let original = ("A".to_owned(), "Headset".to_owned());
        let other = ("B".to_owned(), original.1.clone());
        assert!(exact_endpoint("A", vec![other.clone()]).is_err());
        assert!(exact_endpoint("A", vec![original.clone(), original.clone()]).is_err());
        assert_eq!(
            exact_endpoint("A", vec![other.clone(), original.clone()])?,
            original
        );
        let mut prompts = 0;
        for endpoint in [Some(&original), None, Some(&other)] {
            let saved = grants(&settings, endpoint, |title, _| {
                assert_eq!(title, "Remember this microphone?");
                prompts += 1;
                false
            })?;
            assert!(saved.discord);
            assert_eq!(
                saved.mic_id.as_deref(),
                (endpoint != Some(&other)).then_some("A")
            );
        }
        assert_eq!(prompts, 1);
        Ok(())
    }
}
