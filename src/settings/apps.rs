//! Separate the saved executable identity from authorization to record it.
use super::{Error, INVALID};
use crate::identity::Application;
use kerwham::Source;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Permission {
    Off,
    Session,
    Remembered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppTrack {
    pub(crate) target: Application,
    pub(crate) permission: Permission,
    pub(crate) volume: u8,
    pub(crate) mix: bool,
}

impl AppTrack {
    pub(crate) fn selected(target: Application) -> Self {
        Self {
            target,
            permission: Permission::Session,
            volume: 100,
            mix: false,
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.permission != Permission::Off
    }

    fn encode(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.permission == Permission::Remembered,
            self.volume,
            self.mix,
            self.target.encode()
        )
    }

    fn decode(text: &str) -> Result<Self, Error> {
        let mut fields = text.splitn(4, '|');
        let mut next = || fields.next().ok_or(INVALID);
        let track = Self {
            permission: match next()? {
                "true" => Permission::Remembered,
                "false" => Permission::Off,
                _ => return Err(INVALID),
            },
            volume: next()?.parse().map_err(|_| INVALID)?,
            mix: next()?.parse().map_err(|_| INVALID)?,
            target: Application::decode(next()?)?,
        };
        if track.encode() != text {
            return Err(INVALID);
        }
        Ok(track)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Applications {
    pub(crate) slots: [Option<AppTrack>; 2],
    pub(crate) discord_volume: u8,
}

impl Default for Applications {
    fn default() -> Self {
        Self {
            slots: [None, None],
            discord_volume: 100,
        }
    }
}

impl Applications {
    pub(crate) fn active(&self, source: Source) -> Option<&AppTrack> {
        let slot = Source::APPS.iter().position(|&s| s == source)?;
        self.slots[slot].as_ref().filter(|app| app.enabled())
    }

    pub(crate) fn enabled(&self, [game, mic, discord]: [bool; 3]) -> [bool; 5] {
        let [a, b] = Source::APPS.map(|s| self.active(s).is_some());
        [game, mic, discord, a, b]
    }

    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.discord_volume > 100 || self.slots.iter().flatten().any(|app| app.volume > 100) {
            return Err(INVALID);
        }
        if let [Some(a), Some(b)] = &self.slots
            && a.target.name().to_uppercase() == b.target.name().to_uppercase()
        {
            return Err(Error::Settings("Choose two different audio apps."));
        }
        Ok(())
    }

    // Do not serialize launch-only identities, even through an unrelated game save.
    pub(super) fn append(&self, text: &mut String) {
        text.push_str(&format!("discord_volume={}\n", self.discord_volume));
        for (i, app) in self.slots.iter().enumerate() {
            let entry = app
                .as_ref()
                .filter(|a| a.permission != Permission::Session)
                .map_or_else(|| "empty".to_owned(), AppTrack::encode);
            text.push_str(&format!("app{}={entry}\n", i + 1));
        }
    }

    pub(super) fn parse(
        volume: &str,
        lines: &mut std::str::Split<'_, char>,
    ) -> Result<Self, Error> {
        let mut audio = Self {
            discord_volume: volume
                .strip_prefix("discord_volume=")
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?,
            ..Self::default()
        };
        for (i, slot) in audio.slots.iter_mut().enumerate() {
            let key = format!("app{}=", i + 1);
            let entry = lines
                .next()
                .and_then(|s| s.strip_prefix(&key))
                .ok_or(INVALID)?;
            if entry != "empty" {
                *slot = Some(AppTrack::decode(entry)?);
            }
        }
        audio.validate()?;
        Ok(audio)
    }
}
