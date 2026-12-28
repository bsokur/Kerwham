//! Playback choices are independent of capture permissions and app identities.
use super::{Error, INVALID};
use crate::identity::Application;
use kerwham::Source;

pub(crate) const MAX_VOLUME: u8 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Playback {
    pub(crate) mix: bool,
    pub(crate) volume: u8,
}

impl Playback {
    const INCLUDED: Self = Self {
        mix: true,
        volume: 100,
    };

    pub(super) fn parse(line: &str, prefix: &str) -> Result<Self, Error> {
        let (mix, volume) = line
            .strip_prefix(prefix)
            .and_then(|v| v.split_once('|'))
            .ok_or(INVALID)?;
        Ok(Self {
            mix: mix.parse().map_err(|_| INVALID)?,
            volume: volume.parse().map_err(|_| INVALID)?,
        })
    }
}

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
pub(crate) struct AudioSettings {
    pub(crate) game: Playback,
    pub(crate) system: Playback,
    pub(crate) microphone: Playback,
    pub(crate) discord: Playback,
    pub(crate) slots: [Option<AppTrack>; 2],
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            game: Playback::INCLUDED,
            system: Playback::INCLUDED,
            microphone: Playback::INCLUDED,
            discord: Playback {
                mix: false,
                volume: 100,
            },
            slots: [None, None],
        }
    }
}

impl AudioSettings {
    pub(crate) fn active(&self, source: Source) -> Option<&AppTrack> {
        let slot = Source::APPS.iter().position(|&s| s == source)?;
        self.slots[slot].as_ref().filter(|app| app.enabled())
    }

    pub(crate) fn enabled(&self, [game, mic, discord]: [bool; 3]) -> [bool; 5] {
        let [a, b] = Source::APPS.map(|s| self.active(s).is_some());
        [game, mic, discord, a, b]
    }

    pub(super) fn validate(&self) -> Result<(), Error> {
        if [self.game, self.system, self.microphone, self.discord]
            .iter()
            .any(|p| p.volume > MAX_VOLUME)
            || self
                .slots
                .iter()
                .flatten()
                .any(|app| app.volume > MAX_VOLUME)
        {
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
        text.push_str(&format!("discord_volume={}\n", self.discord.volume));
        for (i, app) in self.slots.iter().enumerate() {
            let entry = app
                .as_ref()
                .filter(|a| a.permission != Permission::Session)
                .map_or_else(|| "empty".to_owned(), AppTrack::encode);
            text.push_str(&format!("app{}={entry}\n", i + 1));
        }
        if self.game != Playback::INCLUDED || self.microphone != Playback::INCLUDED {
            text.push_str(&format!(
                "game_mix={}|{}\nmic_mix={}|{}\n",
                self.game.mix, self.game.volume, self.microphone.mix, self.microphone.volume
            ));
        }
    }

    // Older profiles already supplied mix_discord and can end after app2.
    pub(super) fn read_details(
        &mut self,
        volume: &str,
        lines: &mut std::str::Split<'_, char>,
    ) -> Result<(), Error> {
        self.discord.volume = volume
            .strip_prefix("discord_volume=")
            .ok_or(INVALID)?
            .parse()
            .map_err(|_| INVALID)?;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let key = format!("app{}=", i + 1);
            let entry = lines
                .next()
                .and_then(|s| s.strip_prefix(&key))
                .ok_or(INVALID)?;
            if entry != "empty" {
                *slot = Some(AppTrack::decode(entry)?);
            }
        }
        if let Some(game) = lines.next() {
            self.game = Playback::parse(game, "game_mix=")?;
            self.microphone = Playback::parse(lines.next().ok_or(INVALID)?, "mic_mix=")?;
        }
        Ok(())
    }
}
