//! Versioned local preferences. Only explicit grants can restore voice capture.
mod apps;
use crate::approvals::{Exclusion, Game};
use crate::quality::{Bitrate, Quality, Resolution};
use crate::{Error, live::PAYLOAD, output};
pub(crate) use apps::{AppTrack, AudioSettings, MAX_VOLUME, Permission};
use kerwham::{Limits, Policy, SECOND, Source};
use std::{
    io::Read,
    path::{Component, Path, PathBuf},
};

const MAX_BYTES: usize = 16 * 1024;
pub(crate) const MAX_EXCLUSIONS: usize = 32;
const INVALID: Error = Error::Settings("Invalid or unsupported settings file.");
const SOUND_NAMES: [&str; Source::ALL.len()] = ["game", "mic", "discord", "app1", "app2"];
const AUTO_NAMES: [&str; 3] = ["game", "mic", "apps"];
const AUTO_DEFAULT: [bool; 3] = [true, false, true];

// Keep the existing numeric height,fps,mbps form for manual recordings.
// Explicit words for Native and Auto keep zeroes in damaged files invalid.
fn encode_quality(quality: Quality) -> String {
    match quality {
        Quality::Standard => "standard".into(),
        Quality::Economy => "economy".into(),
        Quality::Custom {
            resolution,
            fps,
            bitrate,
        } => {
            let size = match resolution {
                Resolution::Native => "native",
                Resolution::P720 => "720",
                Resolution::P1080 => "1080",
                Resolution::P1440 => "1440",
                Resolution::P2160 => "2160",
            };
            let rate = match bitrate {
                Bitrate::Auto => "auto".into(),
                Bitrate::Manual(n) => n.to_string(),
            };
            format!("{size},{fps},{rate}")
        }
    }
}

fn decode_quality(text: &str) -> Result<Quality, Error> {
    match text {
        "standard" => return Ok(Quality::Standard),
        "economy" => return Ok(Quality::Economy),
        _ => {}
    }
    let mut values = text.split(',');
    let resolution = match values.next().ok_or(INVALID)? {
        "native" => Resolution::Native,
        "720" => Resolution::P720,
        "1080" => Resolution::P1080,
        "1440" => Resolution::P1440,
        "2160" => Resolution::P2160,
        _ => return Err(INVALID),
    };
    let fps = values.next().ok_or(INVALID)?.parse().map_err(|_| INVALID)?;
    let bitrate = match values.next().ok_or(INVALID)? {
        "auto" => Bitrate::Auto,
        value => Bitrate::Manual(value.parse().map_err(|_| INVALID)?),
    };
    let quality = Quality::Custom {
        resolution,
        fps,
        bitrate,
    };
    if values.next().is_some() || !quality.valid() {
        return Err(INVALID);
    }
    Ok(quality)
}

// Keep the original single-source spelling. The enclosing mix(...) makes an
// incomplete list invalid and prevents older versions from choosing one input.
fn encode_choice<const N: usize>(keys: [&str; N], chosen: [bool; N]) -> String {
    let names: Vec<_> = keys
        .into_iter()
        .zip(chosen)
        .filter_map(|(name, selected)| selected.then_some(name))
        .collect();
    match names.as_slice() {
        [one] => (*one).to_owned(),
        _ => format!("mix({})", names.join(",")),
    }
}

fn decode_choice<const N: usize>(keys: [&str; N], text: &str) -> Result<[bool; N], Error> {
    let names = text
        .strip_prefix("mix(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(text);
    let mut chosen = [false; N];
    for name in names.split(',') {
        let slot = keys.iter().position(|&n| n == name).ok_or(INVALID)?;
        chosen[slot] = true;
    }
    // Require canonical order and reject duplicates or a missing wrapper.
    if encode_choice(keys, chosen) != text {
        return Err(INVALID);
    }
    Ok(chosen)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CaptureMode {
    #[default]
    Manual,
    Approved,
    Detected,
}

/// Confirmed choices for future launches. The device name and Discord process
/// identity are temporary and must be resolved afresh by the desktop.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Remembered {
    pub(crate) mic_id: Option<String>,
    pub(crate) discord: bool,
}

impl std::fmt::Debug for Remembered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remembered")
            .field("microphone", &self.mic_id.is_some())
            .field("discord", &self.discord)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) history: u16,
    pub(crate) grace: u8,
    pub(crate) video_key: u8,
    pub(crate) audio_key: u8,
    pub(crate) enabled: [bool; 3],
    pub(crate) remembered: Remembered,
    pub(crate) audio: AudioSettings,
    pub(crate) chosen: [bool; 5],
    /// A pinned render endpoint is the only way to select All system audio.
    /// Individual input settings remain intact while this mode is active.
    pub(crate) system: Option<String>,
    pub(crate) system_chosen: [bool; 2],
    /// Explicit authorization for automatic audio discovery, independent of
    /// automatic game detection. No discovered process identity is persisted.
    pub(crate) automatic: bool,
    pub(crate) automatic_chosen: [bool; 3],
    pub(crate) folder: PathBuf,
    pub(crate) limit_gib: u16,
    pub(crate) chime: bool,
    pub(crate) quality: Quality,
    pub(crate) adaptive: bool,
    pub(crate) mode: CaptureMode,
    pub(crate) games: Vec<Game>,
    pub(crate) exclusions: Vec<Exclusion>,
}

// Endpoint IDs are private, including in assertion failures.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("mode", &self.mode)
            .field("system", &self.system.is_some())
            .field("automatic", &self.automatic)
            .field("enabled", &self.enabled)
            .field("remembered", &self.remembered)
            .field("chosen", &self.chosen)
            .field("system_chosen", &self.system_chosen)
            .finish_non_exhaustive()
    }
}

impl Settings {
    pub(crate) fn defaults(folder: PathBuf) -> Self {
        Self {
            history: 120,
            grace: 30,
            video_key: 8,
            audio_key: 9,
            enabled: [true, false, false],
            remembered: Remembered::default(),
            audio: AudioSettings::default(),
            chosen: [true, false, false, false, false],
            system: None,
            system_chosen: [true, false],
            automatic: false,
            automatic_chosen: AUTO_DEFAULT,
            folder,
            limit_gib: 0,
            chime: false,
            quality: Quality::default(),
            adaptive: false,
            mode: CaptureMode::Manual,
            games: Vec::new(),
            exclusions: Vec::new(),
        }
    }

    pub(crate) fn can_watch(&self) -> bool {
        match self.mode {
            CaptureMode::Manual => false,
            CaptureMode::Approved => !self.games.is_empty(),
            CaptureMode::Detected => true,
        }
    }

    pub(crate) fn individual(&self) -> bool {
        self.system.is_none() && !self.automatic
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        self.audio.validate()?;
        if self.automatic && self.system.is_some() {
            return Err(INVALID);
        }
        if !self.chosen.contains(&true)
            || !self.system_chosen.contains(&true)
            || !self.automatic_chosen.contains(&true)
        {
            return Err(Error::Settings(
                "Choose at least one source for audio saves.",
            ));
        }
        // Match the WASAPI endpoint buffer, including its terminating NUL.
        // Reject line breaks on write as well as untrusted IDs on read.
        for id in self.remembered.mic_id.iter().chain(&self.system) {
            if id.is_empty()
                || id.encode_utf16().count() >= 1024
                || id.chars().any(char::is_control)
            {
                return Err(INVALID);
            }
        }
        if self.games.len() > 8
            || self
                .games
                .iter()
                .enumerate()
                .any(|(i, game)| self.games[..i].contains(game))
        {
            return Err(Error::Settings("Keep up to eight distinct game approvals."));
        }
        if self.exclusions.len() > MAX_EXCLUSIONS
            || self
                .exclusions
                .iter()
                .enumerate()
                .any(|(i, entry)| self.exclusions[..i].contains(entry))
        {
            return Err(Error::Settings("Keep up to 32 distinct game exclusions."));
        }
        if !self.quality.valid() {
            return Err(Error::Settings(
                "Choose 30 or 60 fps and Auto or 1–60 Mb/s.",
            ));
        }
        if self.limit_gib > 999 {
            return Err(Error::Settings(
                "Choose a limit of 1–999 GiB or 0 for unlimited.",
            ));
        }
        Policy::new(self.history, self.grace).map_err(|_| {
            Error::Settings("Choose 15–300 seconds of history and 0–60 seconds of recovery.")
        })?;
        if !(1..=11).contains(&self.video_key) || !(1..=11).contains(&self.audio_key) {
            return Err(Error::Settings("Choose shortcuts from F1 through F11."));
        }
        if self.video_key == self.audio_key {
            return Err(Error::Settings(
                "Choose different shortcuts for video and audio.",
            ));
        }
        self.folder_text()?;
        output::local(&self.folder)
            .map_err(|_| Error::Settings("Choose an existing folder on a fixed local drive."))
    }

    fn folder_text(&self) -> Result<&str, Error> {
        self.folder
            .to_str()
            .filter(|s| {
                s.len() <= MAX_BYTES - 256
                    && !s.chars().any(char::is_control)
                    && !self.folder.components().any(|c| c == Component::ParentDir)
            })
            .ok_or(Error::Settings("Invalid clips folder name."))
    }

    /// Resolve the session plan without modifying the independent app profile.
    /// Strip manual app identities and Discord grants from the other modes.
    /// Automatic tracks are assigned separately by the live recorder.
    pub(crate) fn recording_inputs(&self) -> ([bool; 3], AudioSettings) {
        if self.individual() {
            return (self.enabled, self.audio.clone());
        }
        (
            [true, self.enabled[1], false],
            AudioSettings {
                game: if self.automatic {
                    self.audio.game
                } else {
                    self.audio.system
                },
                system: self.audio.system,
                microphone: self.audio.microphone,
                ..AudioSettings::default()
            },
        )
    }

    pub(crate) fn recording_sources(&self) -> [bool; 5] {
        if self.system.is_some() {
            [true, self.enabled[1], false, false, false]
        } else if self.automatic {
            [true, self.enabled[1], true, true, true]
        } else {
            self.audio.enabled(self.enabled)
        }
    }

    /// Saved F9 preferences never enable capture or substitute a different input.
    pub(crate) fn sound_sources(&self) -> [bool; 5] {
        let enabled = self.recording_sources();
        let chosen = if self.system.is_some() {
            let [system, mic] = self.system_chosen;
            [system, mic, false, false, false]
        } else if self.automatic {
            let [game, mic, apps] = self.automatic_chosen;
            [game, mic, apps, apps, apps]
        } else {
            self.chosen
        };
        std::array::from_fn(|i| chosen[i] && enabled[i])
    }

    pub(crate) fn estimate_seconds(&self) -> Result<u16, Error> {
        self.estimate_at(self.quality.mbps(), self.quality.fps())
    }

    pub(crate) fn estimate_at(&self, mbps: u32, fps: u32) -> Result<u16, Error> {
        let sources = self
            .recording_sources()
            .into_iter()
            .map(u8::from)
            .sum::<u8>();
        // Budget all three reserved app tracks, even before discovery.
        let mixed = if self.automatic {
            true
        } else if self.system.is_some() {
            let (enabled, audio) = self.recording_inputs();
            crate::live_audio::mix_sources(enabled, &audio).is_some()
        } else {
            crate::live_audio::mix_sources(self.enabled, &self.audio).is_some()
        };
        let estimate = if self.sound_sources().into_iter().filter(|&on| on).count() >= 2 {
            Policy::estimate_with_sound_mix
        } else {
            Policy::estimate_replay
        };
        let ticks = estimate(
            Policy::new(self.history, self.grace)?,
            u8::try_from(mbps).map_err(|_| INVALID)?,
            sources,
            mixed,
            fps,
            Limits::new(PAYLOAD, 65_536)?,
        )?;
        u16::try_from(ticks / SECOND).map_err(|_| INVALID)
    }

    pub(crate) fn limit_bytes(&self) -> Option<u64> {
        (self.limit_gib != 0).then(|| u64::from(self.limit_gib) * crate::storage::GIB)
    }

    pub(crate) fn save(&self, path: &Path) -> Result<(), Error> {
        self.validate()?;
        let choice = encode_choice(SOUND_NAMES, self.chosen);
        // Older readers must reject a newer audio mode, even if every
        // stored individual input would otherwise be valid.
        let version = if self.automatic || self.automatic_chosen != AUTO_DEFAULT {
            4
        } else if self.system.is_some()
            || self.system_chosen != [true, false]
            || self.audio.system != AudioSettings::default().system
        {
            3
        } else if self.mode == CaptureMode::Detected || !self.exclusions.is_empty() {
            2
        } else {
            1
        };
        let extended = version >= 2;
        let mut text = format!(
            "Kerwham/{version}\nhistory={}\ngrace={}\nvideo={}\naudio={}\ngame={}\nchoice={choice}\nfolder={}\nlimit={}\nchime={}\n",
            self.history,
            self.grace,
            self.video_key,
            self.audio_key,
            self.enabled[0],
            self.folder_text()?,
            self.limit_gib,
            self.chime
        );
        let profile = encode_quality(self.quality);
        text.push_str(&format!("quality={profile}\nadaptive={}\n", self.adaptive));
        if version >= 3 {
            match &self.system {
                Some(id) => text.push_str(&format!("system=endpoint:{id}\n")),
                None => text.push_str("system=off\n"),
            }
            let selected = match self.system_chosen {
                [true, false] => "system",
                [false, true] => "mic",
                [true, true] => "mix(system,mic)",
                [false, false] => return Err(INVALID),
            };
            text.push_str(&format!(
                "system_choice={selected}\nsystem_mix={}|{}\n",
                self.audio.system.mix, self.audio.system.volume
            ));
        }
        if version == 4 {
            let choice = encode_choice(AUTO_NAMES, self.automatic_chosen);
            text.push_str(&format!(
                "automatic_tracks={}\nautomatic_choice={choice}\n",
                self.automatic
            ));
        }
        if extended {
            let mode = match self.mode {
                CaptureMode::Manual => "manual",
                CaptureMode::Approved => "approved",
                CaptureMode::Detected => "detected",
            };
            text.push_str(&format!(
                "mode={mode}\nexclusions={}\n",
                self.exclusions.len()
            ));
            for entry in &self.exclusions {
                text.push_str(&format!("exclude={}\n", entry.encode()));
            }
        } else {
            text.push_str(&format!(
                "automatic={}\n",
                self.mode == CaptureMode::Approved
            ));
        }
        text.push_str(&format!("games={}\n", self.games.len()));
        for game in &self.games {
            text.push_str(&format!("game={}\n", game.encode()));
        }
        text.push_str(&format!("mix_discord={}\n", self.audio.discord.mix));
        let audio_details = self.audio != AudioSettings::default();
        if self.remembered.mic_id.is_some() || self.remembered.discord || audio_details {
            match &self.remembered.mic_id {
                Some(id) => text.push_str(&format!("remember_mic=endpoint:{id}\n")),
                None => text.push_str("remember_mic=off\n"),
            }
            text.push_str(&format!("remember_discord={}\n", self.remembered.discord));
        }
        if audio_details {
            self.audio.append(&mut text);
        }
        if extended {
            text.push_str("end\n");
        }
        if text.len() > MAX_BYTES {
            return Err(INVALID);
        }
        output::replace_settings(path, text.as_bytes())
    }

    pub(crate) fn load(path: &Path, default_folder: PathBuf) -> Result<Self, Error> {
        let Some(file) = output::open_settings(path)? else {
            return Ok(Self::defaults(default_folder));
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(INVALID);
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| INVALID)?;
        // V1 allowed a file to end at several historical boundaries. A
        // truncated extended file must never become an unrestricted policy.
        let (header, body) = text.split_once('\n').ok_or(INVALID)?;
        let extended = header != "Kerwham/1";
        let body = match header {
            "Kerwham/1" => body,
            "Kerwham/2" | "Kerwham/3" | "Kerwham/4" => body.strip_suffix("end\n").ok_or(INVALID)?,
            _ => return Err(INVALID),
        };
        let mut lines = body.strip_suffix('\n').ok_or(INVALID)?.split('\n');
        let mut field = |prefix: &str| {
            lines
                .next()
                .and_then(|s| s.strip_prefix(prefix))
                .ok_or(INVALID)
        };
        let mut settings = Self {
            history: field("history=")?.parse().map_err(|_| INVALID)?,
            grace: field("grace=")?.parse().map_err(|_| INVALID)?,
            video_key: field("video=")?.parse().map_err(|_| INVALID)?,
            audio_key: field("audio=")?.parse().map_err(|_| INVALID)?,
            enabled: [field("game=")?.parse().map_err(|_| INVALID)?, false, false],
            remembered: Remembered::default(),
            audio: AudioSettings::default(),
            chosen: decode_choice(SOUND_NAMES, field("choice=")?)?,
            system: None,
            system_chosen: [true, false],
            automatic: false,
            automatic_chosen: AUTO_DEFAULT,
            folder: field("folder=")?.into(),
            limit_gib: 0,
            chime: false,
            quality: Quality::default(),
            adaptive: false,
            mode: CaptureMode::Manual,
            games: Vec::new(),
            exclusions: Vec::new(),
        };
        // Original v1 files ended at the folder. Never accept a partial group.
        if let Some(limit) = lines.next() {
            settings.limit_gib = limit
                .strip_prefix("limit=")
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?;
            settings.chime = lines
                .next()
                .and_then(|s| s.strip_prefix("chime="))
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?;
        }
        if let Some(profile) = lines.next() {
            settings.quality = decode_quality(profile.strip_prefix("quality=").ok_or(INVALID)?)?;
            settings.adaptive = lines
                .next()
                .and_then(|s| s.strip_prefix("adaptive="))
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?;
        }
        if matches!(header, "Kerwham/3" | "Kerwham/4") {
            settings.system = match lines
                .next()
                .and_then(|v| v.strip_prefix("system="))
                .ok_or(INVALID)?
            {
                "off" => None,
                value => Some(value.strip_prefix("endpoint:").ok_or(INVALID)?.to_owned()),
            };
            settings.system_chosen = match lines.next() {
                Some("system_choice=system") => [true, false],
                Some("system_choice=mic") => [false, true],
                Some("system_choice=mix(system,mic)") => [true, true],
                _ => return Err(INVALID),
            };
            settings.audio.system =
                apps::Playback::parse(lines.next().ok_or(INVALID)?, "system_mix=")?;
        }
        if header == "Kerwham/4" {
            settings.automatic = match lines.next() {
                Some("automatic_tracks=true") => true,
                Some("automatic_tracks=false") => false,
                _ => return Err(INVALID),
            };
            let choice = lines
                .next()
                .and_then(|s| s.strip_prefix("automatic_choice="))
                .ok_or(INVALID)?;
            settings.automatic_chosen = decode_choice(AUTO_NAMES, choice)?;
        }
        if let Some(auto) = lines.next() {
            settings.mode = match (extended, auto) {
                (false, "automatic=false") | (true, "mode=manual") => CaptureMode::Manual,
                (false, "automatic=true") | (true, "mode=approved") => CaptureMode::Approved,
                (true, "mode=detected") => CaptureMode::Detected,
                _ => return Err(INVALID),
            };
            if extended {
                let count: usize = lines
                    .next()
                    .and_then(|s| s.strip_prefix("exclusions="))
                    .ok_or(INVALID)?
                    .parse()
                    .map_err(|_| INVALID)?;
                if count > MAX_EXCLUSIONS {
                    return Err(INVALID);
                }
                for _ in 0..count {
                    let encoded = lines
                        .next()
                        .and_then(|s| s.strip_prefix("exclude="))
                        .ok_or(INVALID)?;
                    settings.exclusions.push(Exclusion::decode(encoded)?);
                }
            }
            let count: usize = lines
                .next()
                .and_then(|s| s.strip_prefix("games="))
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?;
            if count > 8 {
                return Err(INVALID);
            }
            for _ in 0..count {
                let encoded = lines
                    .next()
                    .and_then(|s| s.strip_prefix("game="))
                    .ok_or(INVALID)?;
                settings.games.push(Game::decode(encoded)?);
            }
        }
        if let Some(mix) = lines.next() {
            settings.audio.discord.mix = mix
                .strip_prefix("mix_discord=")
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?;
        } else if extended {
            return Err(INVALID);
        }
        // Files ending at the mix preference or earlier have no voice grants.
        // Never infer one from the F9 source, automatic mode or playback mix.
        if let Some(mic) = lines.next() {
            settings.remembered.mic_id = match mic.strip_prefix("remember_mic=").ok_or(INVALID)? {
                "off" => None,
                value => Some(value.strip_prefix("endpoint:").ok_or(INVALID)?.to_owned()),
            };
            settings.remembered.discord = lines
                .next()
                .and_then(|s| s.strip_prefix("remember_discord="))
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?;
            settings.enabled[1] = settings.remembered.mic_id.is_some();
            settings.enabled[2] = settings.remembered.discord;
        }
        if let Some(volume) = lines.next() {
            settings.audio.read_details(volume, &mut lines)?;
        }
        if lines.next().is_some() {
            return Err(INVALID);
        }
        settings.validate()?;
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs};

    #[test]
    fn quality_round_trips_presets_native_caps_and_manual_targets() -> Result<(), Error> {
        for (text, quality) in [
            ("standard", Quality::Standard),
            ("economy", Quality::Economy),
            (
                "native,60,auto",
                Quality::Custom {
                    resolution: Resolution::Native,
                    fps: 60,
                    bitrate: Bitrate::Auto,
                },
            ),
            (
                "1080,30,11",
                Quality::Custom {
                    resolution: Resolution::P1080,
                    fps: 30,
                    bitrate: Bitrate::Manual(11),
                },
            ),
        ] {
            assert_eq!(decode_quality(text)?, quality);
            assert_eq!(encode_quality(quality), text);
        }
        for resolution in Resolution::ALL {
            for fps in [30, 60] {
                for bitrate in [Bitrate::Auto, Bitrate::Manual(1), Bitrate::Manual(60)] {
                    let request = Quality::Custom {
                        resolution,
                        fps,
                        bitrate,
                    };
                    assert_eq!(decode_quality(&encode_quality(request))?, request);
                }
            }
        }
        for bad in [
            "0,60,auto",
            "1440,60,0",
            "2160,60,61",
            "native,90,auto",
            "900,60,10",
            "native,60",
            "720,30,auto,1",
            "1080,60,",
        ] {
            assert!(decode_quality(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn auto_estimate_uses_the_cap_until_the_window_is_known() -> Result<(), Error> {
        let mut s = Settings::defaults(env::temp_dir());
        s.history = 300;
        s.quality = decode_quality("native,60,auto")?;
        assert_eq!(s.estimate_seconds()?, s.estimate_at(s.quality.mbps(), 60)?);
        assert!(s.estimate_at(10, 60)? > s.estimate_seconds()?);
        assert!(s.estimate_at(4, 30)? > s.estimate_at(10, 60)?);
        Ok(())
    }

    #[test]
    fn automatic_tracks_keep_manual_grants_separate_and_budget_all_slots() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-auto-audio-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.history = 300;
        s.enabled = [false, true, true];
        s.remembered.mic_id = Some("fixture-mic".into());
        s.remembered.discord = true;
        s.audio.game.volume = 73;
        s.audio.microphone.volume = 144;
        let mut app = AppTrack::selected(crate::identity::Application::fixture("Talk.exe")?);
        app.permission = Permission::Remembered;
        s.audio.slots[0] = Some(app);
        s.chosen = [false, false, true, true, false];
        s.save(&path)?;
        let manual = Settings::load(&path, dir.clone())?;
        assert!(manual.individual());
        assert_eq!(manual.automatic_chosen, [true, false, true]);

        s.automatic = true;
        let (enabled, audio) = s.recording_inputs();
        assert_eq!(enabled, [true, true, false]);
        assert!(audio.slots.iter().all(Option::is_none));
        assert_eq!(audio.game.volume, 73);
        assert_eq!(audio.microphone.volume, 144);
        assert_eq!(s.recording_sources(), [true; 5]);
        assert_eq!(s.sound_sources(), [true, false, true, true, true]);
        let budget = Policy::estimate_with_sound_mix(
            Policy::new(s.history, s.grace)?,
            10,
            5,
            true,
            60,
            Limits::new(PAYLOAD, 65_536)?,
        )?;
        assert_eq!(i64::from(s.estimate_seconds()?), budget / SECOND);
        for bits in 1..8 {
            let selected = std::array::from_fn(|i| (bits & (1 << i)) != 0);
            s.automatic_chosen = selected;
            s.save(&path)?;
            let mut loaded = Settings::load(&path, dir.clone())?;
            assert_eq!(loaded, s);
            let [game, mic, apps] = selected;
            assert_eq!(loaded.sound_sources(), [game, mic, apps, apps, apps]);
            loaded.automatic = false;
            assert_eq!(loaded.sound_sources(), manual.chosen);
            assert_eq!(loaded.recording_inputs(), manual.recording_inputs());
            loaded.save(&path)?;
            assert!(Settings::load(&path, dir.clone())?.individual());
        }
        s.remembered.mic_id = None;
        s.automatic_chosen = [false, true, false];
        s.save(&path)?;
        let loaded = Settings::load(&path, dir.clone())?;
        assert_eq!(loaded.sound_sources(), [false; 5]);
        assert_eq!(loaded.recording_sources(), [true, false, true, true, true]);
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn automatic_tracks_require_complete_explicit_grant_and_no_endpoint() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-auto-policy-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        for (mode, output) in [
            (CaptureMode::Approved, None),
            (CaptureMode::Detected, None),
            (CaptureMode::Detected, Some("device".to_owned())),
        ] {
            s.mode = mode;
            s.system = output;
            s.save(&path)?;
            assert!(!Settings::load(&path, dir.clone())?.automatic);
        }
        s.automatic = true;
        assert!(s.save(&path).is_err());
        s.system = None;
        s.save(&path)?;
        let profile = fs::read_to_string(&path)?;
        assert!(profile.starts_with("Kerwham/4\n"));
        for (i, _) in profile.match_indices('\n') {
            if i + 1 < profile.len() {
                fs::write(&path, &profile[..=i])?;
                assert!(Settings::load(&path, dir.clone()).is_err());
            }
        }
        for invalid in [
            profile.replace("Kerwham/4", "Kerwham/3"),
            profile.replace("automatic_tracks=true\n", ""),
            profile.replace("automatic_tracks=true", "automatic_tracks=1"),
            profile.replace("system=off", "system=endpoint:any"),
            profile.replace("automatic_choice=mix(game,apps)\n", ""),
            profile.replace("mix(game,apps)", "mix(apps,game)"),
            profile.replace("mix(game,apps)", "mix(game,discord)"),
            profile.replace("mix(game,apps)", "mix(apps,apps)"),
        ] {
            fs::write(&path, invalid)?;
            assert!(Settings::load(&path, dir.clone()).is_err());
        }
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn system_mode_masks_processes_and_restores_individual_preferences() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-render-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        assert_eq!(s.system, None);
        assert_eq!(s.system_chosen, [true, false]);
        assert_eq!(s.audio.system, s.audio.game);
        s.enabled = [false, true, true];
        s.remembered.mic_id = Some("fixture-input".into());
        s.remembered.discord = true;
        s.audio.game.volume = 60;
        s.audio.microphone.volume = 155;
        s.audio.discord.mix = true;
        let mut app = AppTrack::selected(crate::identity::Application::fixture("Talk.exe")?);
        app.mix = true;
        app.permission = Permission::Remembered;
        s.audio.slots[1] = Some(app);
        s.chosen = [false, false, true, false, true];
        s.history = 300;
        for mode in [
            CaptureMode::Manual,
            CaptureMode::Approved,
            CaptureMode::Detected,
        ] {
            s.mode = mode;
            s.save(&file)?;
            let individual = Settings::load(&file, dir.clone())?;
            assert_eq!(individual, s);
            assert_eq!(individual.system, None);
            assert_eq!(individual.sound_sources(), s.chosen);

            let mut active = individual.clone();
            let endpoint = "fixture-output:🎧|A";
            active.system = Some(endpoint.into());
            active.audio.system.volume = 85;
            active.system_chosen = [true, true];
            assert!(!format!("{active:?}").contains(endpoint));
            active.save(&file)?;
            let mut loaded = Settings::load(&file, dir.clone())?;
            assert_eq!(loaded, active);
            assert_eq!(
                loaded.recording_sources(),
                [true, true, false, false, false]
            );
            assert_eq!(loaded.sound_sources(), loaded.recording_sources());
            let (base, audio) = loaded.recording_inputs();
            assert_eq!(base, [true, true, false]);
            assert!(audio.slots.iter().all(Option::is_none));
            assert_eq!(audio.game, active.audio.system);
            assert_eq!(audio.microphone, s.audio.microphone);
            assert_eq!(
                crate::live_audio::mix_sources(base, &audio),
                Some([Some(85), Some(155), None, None, None])
            );
            let mut equivalent = Settings::defaults(dir.clone());
            equivalent.enabled = base;
            equivalent.audio = audio;
            equivalent.chosen = loaded.sound_sources();
            equivalent.history = s.history;
            assert_eq!(loaded.estimate_seconds()?, equivalent.estimate_seconds()?);

            loaded.system = None;
            loaded.save(&file)?;
            assert!(!fs::read_to_string(&file)?.contains(endpoint));
            let restored = Settings::load(&file, dir.clone())?;
            assert_eq!(restored, loaded);
            assert_eq!(restored.recording_sources(), individual.recording_sources());
            assert_eq!(restored.sound_sources(), individual.sound_sources());
            assert_eq!(restored.audio.slots, s.audio.slots);
            assert_eq!(restored.remembered, s.remembered);
            assert_eq!(restored.audio.game.volume, 60);
            assert_eq!(restored.audio.system.volume, 85);
        }
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn system_f9_choices_never_grant_an_endpoint_or_a_microphone() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-render-f9-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.enabled = [false, true, true]; // Launch-only voice inputs.
        s.chosen = [false, false, true, false, false];
        s.audio.system.mix = false;
        for selection in [[true, false], [false, true], [true, true]] {
            s.system_chosen = selection;
            s.save(&file)?;
            let individual = Settings::load(&file, dir.clone())?;
            assert_eq!(individual.system, None);
            assert_eq!(individual.recording_sources(), [false; 5]);
            assert_eq!(individual.sound_sources(), [false; 5]);

            let mut system = s.clone();
            system.system = Some("fixture-headphones".into());
            let [render, mic] = selection;
            assert_eq!(system.sound_sources(), [render, mic, false, false, false]);
            system.save(&file)?;
            let reopened = Settings::load(&file, dir.clone())?;
            assert_eq!(reopened.system_chosen, selection);
            assert_eq!(
                reopened.recording_sources(),
                [true, false, false, false, false]
            );
            assert_eq!(
                reopened.sound_sources(),
                [render, false, false, false, false]
            );
            assert!(!reopened.recording_inputs().1.game.mix);
            assert_eq!(reopened.remembered, Remembered::default());
        }
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn system_profile_rejects_invalid_ids_truncation_and_ambiguous_modes() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-render-invalid-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.system = Some(format!("{}x", "🎧".repeat(511)));
        s.save(&file)?;
        assert_eq!(Settings::load(&file, dir.clone())?, s);
        s.system = Some("fixture".to_owned());
        s.save(&file)?;
        let valid = fs::read_to_string(&file)?;
        assert!(valid.starts_with("Kerwham/3\n"));
        for bad in [
            "",
            "a\0b",
            "a\nremember_discord=true",
            "x\r",
            &"🎧".repeat(512),
        ] {
            s.system = Some(bad.to_owned());
            assert!(s.save(&file).is_err());
        }
        s.system = Some("fixture".to_owned());
        s.system_chosen = [false; 2];
        assert!(s.save(&file).is_err());
        assert_eq!(fs::read_to_string(&file)?, valid);
        for (i, _) in valid.match_indices('\n') {
            if i + 1 < valid.len() {
                fs::write(&file, &valid[..=i])?;
                assert!(Settings::load(&file, dir.clone()).is_err());
            }
        }
        for malformed in [
            valid.replace("Kerwham/3", "Kerwham/2"),
            valid.replace("system=endpoint:fixture\n", ""),
            valid.replace("endpoint:fixture", "default"),
            valid.replace("endpoint:fixture", "endpoint:"),
            valid.replace("endpoint:fixture", "endpoint:a\0b"),
            valid.replace(
                "endpoint:fixture",
                &format!("endpoint:{}", "x".repeat(1024)),
            ),
            valid.replace("system_choice=system", "system_choice=game"),
            valid.replace("system_choice=system\n", ""),
            valid.replace("system_mix=true|100", "system_mix=true|201"),
            valid.replace("system_mix=true|100\n", ""),
            valid.replace(
                "system=endpoint:fixture",
                "system=off\nsystem=endpoint:fixture",
            ),
        ] {
            fs::write(&file, malformed)?;
            assert!(Settings::load(&file, dir.clone()).is_err());
        }
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn broader_detection_requires_an_explicit_mode_even_with_old_approvals() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-modes-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        assert_eq!(s.mode, CaptureMode::Manual);
        assert!(!s.can_watch());
        for mode in [
            CaptureMode::Manual,
            CaptureMode::Approved,
            CaptureMode::Detected,
        ] {
            s.mode = mode;
            s.save(&file)?;
            let empty = Settings::load(&file, dir.clone())?;
            assert_eq!(empty, s);
            assert_eq!(empty.can_watch(), mode == CaptureMode::Detected);
            let text = fs::read_to_string(&file)?;
            match mode {
                CaptureMode::Manual => assert!(text.contains("\nautomatic=false\ngames=0\n")),
                CaptureMode::Approved => assert!(text.contains("\nautomatic=true\ngames=0\n")),
                CaptureMode::Detected => assert!(text.contains("\nmode=detected\nexclusions=0\n")),
            }
            s.games
                .push(Game::decode(r"12|64|72|Play|X:\Games\Fixture.exe")?);
            s.save(&file)?;
            let approved = Settings::load(&file, dir.clone())?;
            assert_eq!(approved, s);
            assert_eq!(approved.can_watch(), mode != CaptureMode::Manual);
            s.games.clear();
        }
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn exclusions_survive_mode_changes_without_modifying_audio_grants() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-exclusions-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.exclusions = (0..MAX_EXCLUSIONS)
            .map(|i| Exclusion::decode(&format!(r"X:\Games\試合 {i}\Game.exe")))
            .collect::<Result<_, _>>()?;
        s.games
            .push(Game::decode(r"12|64|72|Play|X:\Games\Fixture.exe")?);
        s.remembered.mic_id = Some("fixture-headset".into());
        s.enabled = [true, true, false];
        s.audio.microphone.volume = 73;
        s.audio.discord.mix = true;
        let mut app = AppTrack::selected(crate::identity::Application::fixture("Chat.exe")?);
        app.permission = Permission::Remembered;
        s.audio.slots[0] = Some(app);
        for mode in [
            CaptureMode::Detected,
            CaptureMode::Manual,
            CaptureMode::Approved,
        ] {
            s.mode = mode;
            s.save(&file)?;
            assert_eq!(Settings::load(&file, dir.clone())?, s);
        }
        let valid = fs::read_to_string(&file)?;
        s.exclusions.push(Exclusion::decode(r"X:\Games\Extra.exe")?);
        assert!(s.save(&file).is_err());
        s.exclusions.pop();
        s.exclusions[1] = Exclusion::decode(r"x:\games\試合 0\GAME.EXE")?;
        assert!(s.save(&file).is_err());
        assert_eq!(fs::read_to_string(&file)?, valid);
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn incomplete_or_invalid_exclusions_cannot_enable_detection() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-mode-invalid-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.mode = CaptureMode::Detected;
        s.exclusions.push(Exclusion::decode(r"X:\Games\One.exe")?);
        s.exclusions.push(Exclusion::decode(r"X:\Games\Two.exe")?);
        s.save(&file)?;
        let valid = fs::read_to_string(&file)?;
        for (i, _) in valid.match_indices('\n') {
            if i + 1 < valid.len() {
                fs::write(&file, &valid[..=i])?;
                assert!(Settings::load(&file, dir.clone()).is_err());
            }
        }
        for malformed in [
            valid.replace("mode=detected", "mode=maybe"),
            valid.replace("mode=detected", "automatic=true"),
            valid
                .replace("Kerwham/2", "Kerwham/1")
                .replace("\nend\n", "\n"),
            valid.replace("exclusions=2\n", ""),
            valid.replace("exclusions=2", "exclusions=1"),
            valid.replace("exclusions=2", "exclusions=33"),
            valid.replace("exclusions=2", "exclusions=two"),
            valid.replace(s.exclusions[1].encode(), r"X:\Games\ONE.EXE"),
            valid.replace(s.exclusions[1].encode(), r"X:\Games\*.exe"),
            valid.replace("exclude=", "include="),
            valid.replace("mix_discord=false\n", ""),
            format!("{valid}end\n"),
        ] {
            fs::write(&file, malformed)?;
            assert!(Settings::load(&file, dir.clone()).is_err());
        }
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn mixer_restores_levels_without_grants_and_rejects_partial_updates() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-mixer-profile-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.audio.game.mix = false;
        s.audio.game.volume = 0;
        s.audio.microphone.volume = 200;
        s.audio.discord.mix = true;
        s.audio.discord.volume = 125;
        s.save(&file)?;
        let valid = fs::read_to_string(&file)?;
        let loaded = Settings::load(&file, dir.clone())?;
        assert_eq!(loaded, s);
        assert_eq!(loaded.enabled, [true, false, false]);
        s.audio.game.volume = 201;
        assert!(s.save(&file).is_err());
        assert_eq!(fs::read_to_string(&file)?, valid);
        for bad in [
            valid.replace("mic_mix=true|200", "mic_mix=true|201"),
            valid.replace("game_mix=false|0", "game_mix=no|0"),
            valid.replace("mic_mix=true|200\n", ""),
            valid.replace("game_mix=false|0\n", ""),
            format!("{valid}game_mix=false|0\n"),
        ] {
            fs::write(&file, bad)?;
            assert!(Settings::load(&file, dir.clone()).is_err());
        }
        // A pre-mixer application profile has no final game/mic group.
        let legacy = valid.split_once("game_mix=").ok_or(INVALID)?.0;
        fs::write(
            &file,
            legacy.replace("discord_volume=125", "discord_volume=50"),
        )?;
        let old = Settings::load(&file, dir.clone())?;
        let defaults = AudioSettings::default();
        assert_eq!(old.audio.game, defaults.game);
        assert_eq!(old.audio.microphone, defaults.microphone);
        assert!(old.audio.discord.mix && !old.enabled[2]);
        assert_eq!(old.audio.discord.volume, 50);
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn application_profile_rejects_partial_or_duplicate_approvals_and_keeps_gains()
    -> Result<(), Error> {
        use crate::identity::Application;
        let dir = env::temp_dir().join(format!("kerwham-app-profile-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.audio.discord.mix = true;
        s.audio.discord.volume = 25;
        s.chosen = Source::ALL.map(|source| source == Source::App2);
        let mut one = AppTrack::selected(Application::fixture("Chat.exe")?);
        one.volume = 45;
        one.mix = true;
        s.audio.slots[0] = Some(one.clone());
        s.save(&file)?;
        assert!(!fs::read_to_string(&file)?.contains("Chat.exe"));
        let loaded = Settings::load(&file, dir.clone())?;
        assert_eq!(loaded.audio.discord.volume, 25);
        assert!(loaded.audio.discord.mix && !loaded.enabled[2]);
        assert!(loaded.audio.slots.iter().all(Option::is_none));
        one.permission = Permission::Off;
        let mut two = AppTrack::selected(Application::fixture("Chat二.exe")?);
        two.permission = Permission::Remembered;
        two.volume = 0;
        s.audio.slots = [Some(one.clone()), Some(two)];
        s.save(&file)?;
        assert_eq!(Settings::load(&file, dir.clone())?, s);
        let valid = fs::read_to_string(&file)?;
        s.audio.slots[1] = Some(one);
        assert!(s.save(&file).is_err());
        assert_eq!(fs::read_to_string(&file)?, valid);
        for bad in [
            valid.replace("discord_volume=25", "discord_volume=201"),
            valid.replace("false|45|true", "false|255|true"),
            valid.replace("app2=", "app1="),
            valid.replace("Chat二.exe", "chat.EXE"),
            valid.replace("Chat二.exe", "Discord.exe"),
            valid.replace("app2=true", "app2=1"),
            valid.replace("app2=true|0|false", "app2=true|0|maybe"),
            valid
                .lines()
                .take_while(|line| !line.starts_with("app2="))
                .map(|line| format!("{line}\n"))
                .collect(),
            format!("{valid}app2=empty\n"),
        ] {
            fs::write(&file, bad)?;
            assert!(Settings::load(&file, dir.clone()).is_err());
        }
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn bounds_shortcuts_and_local_folder() -> Result<(), Error> {
        let mut s = Settings::defaults(env::temp_dir());
        s.validate()?;
        assert_eq!(s.estimate_seconds()?, 120);
        s.history = 300;
        let game_only = s.estimate_seconds()?;
        s.enabled = [true; 3];
        assert!(s.estimate_seconds()? < game_only && game_only < 300);
        s.quality = Quality::Economy;
        assert_eq!(s.estimate_seconds()?, (PAYLOAD * 8 / 4_544_000) as u16);
        s.quality = Quality::Custom {
            resolution: Resolution::P720,
            fps: 60,
            bitrate: Bitrate::Manual(20),
        };
        assert_eq!(s.estimate_seconds()?, (PAYLOAD * 8 / 20_544_000) as u16);
        for (history, grace, video_key, audio_key) in [
            (14, 0, 1, 2),
            (301, 0, 1, 2),
            (15, 61, 1, 2),
            (15, 0, 0, 2),
            (15, 0, 1, 12),
            (15, 0, 2, 2),
        ] {
            assert!(
                Settings {
                    history,
                    grace,
                    video_key,
                    audio_key,
                    ..s.clone()
                }
                .validate()
                .is_err()
            );
        }
        for name in [
            r"relative",
            r"C:relative",
            r"\\server\clips",
            r"\\?\C:\clips",
        ] {
            s.folder = name.into();
            assert!(s.validate().is_err());
        }
        Ok(())
    }

    #[test]
    fn estimate_charges_only_derived_playback_tracks() -> Result<(), Error> {
        let mut s = Settings::defaults(env::temp_dir());
        s.history = 300;
        s.audio.game.volume = 200;
        assert_eq!(s.estimate_seconds()?, (PAYLOAD * 8 / 10_288_000) as u16);
        s.audio.game.volume = 100;
        s.enabled = [true, false, true];
        assert_eq!(s.estimate_seconds()?, (PAYLOAD * 8 / 10_256_000) as u16);
        s.audio.discord.mix = true;
        assert_eq!(s.estimate_seconds()?, (PAYLOAD * 8 / 10_416_000) as u16);
        s.audio.discord.mix = false;
        s.enabled = [true, true, false];
        assert_eq!(s.estimate_seconds()?, (PAYLOAD * 8 / 10_416_000) as u16);
        s.enabled = [true; 3];
        for (fps, seconds) in [(30, 300), (60, 264)] {
            s.quality = Quality::Custom {
                resolution: Resolution::P720,
                fps,
                bitrate: Bitrate::Manual(1),
            };
            assert_eq!(s.estimate_seconds()?, seconds);
        }
        Ok(())
    }

    #[test]
    fn f9_choices_preserve_legacy_names_and_round_trip_every_subset() -> Result<(), Error> {
        for (source, name) in Source::ALL
            .into_iter()
            .zip(["game", "mic", "discord", "app1", "app2"])
        {
            let single = Source::ALL.map(|s| s == source);
            assert_eq!(decode_choice(SOUND_NAMES, name)?, single);
            assert_eq!(encode_choice(SOUND_NAMES, single), name);
        }
        for mask in 1..32 {
            let choice = std::array::from_fn(|i| mask & (1 << i) != 0);
            assert_eq!(
                decode_choice(SOUND_NAMES, &encode_choice(SOUND_NAMES, choice))?,
                choice
            );
        }
        Ok(())
    }

    #[test]
    fn f9_preferences_do_not_grant_or_substitute_recording_sources() -> Result<(), Error> {
        use crate::identity::Application;
        let dir = env::temp_dir().join(format!("kerwham-f9-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        assert_eq!(s.sound_sources(), [true, false, false, false, false]);
        s.chosen = [false, true, true, true, true];
        s.enabled = [true; 3];
        s.audio.slots[0] = Some(AppTrack::selected(Application::fixture("Chat.exe")?));
        assert_eq!(s.sound_sources(), [false, true, true, true, false]);
        for mode in [CaptureMode::Manual, CaptureMode::Detected] {
            s.mode = mode;
            s.save(&file)?;
            let mut loaded = Settings::load(&file, dir.clone())?;
            assert_eq!(loaded.chosen, s.chosen);
            assert_eq!(loaded.enabled, [true, false, false]);
            assert_eq!(loaded.remembered, Remembered::default());
            assert_eq!(loaded.sound_sources(), [false; 5]);
            loaded.enabled[2] = true;
            assert_eq!(loaded.sound_sources(), [false, false, true, false, false]);
        }
        let valid = fs::read_to_string(&file)?;
        assert!(valid.contains("choice=mix(mic,discord,app1,app2)\n"));
        s.chosen = [false; 5];
        assert!(s.save(&file).is_err());
        assert_eq!(fs::read_to_string(&file)?, valid);
        for bad in [
            "",
            "mix()",
            "mix(game)",
            "game,mic",
            "mix(game,mic",
            "mix(game,)",
            "mix(game,,mic)",
            "mix(game,game)",
            "mix(mic,game)",
            "mix(game,other)",
            "mix(game,mic)\nchoice=discord",
        ] {
            let invalid = valid.replace("mix(mic,discord,app1,app2)", bad);
            fs::write(&file, &invalid)?;
            assert!(matches!(
                Settings::load(&file, dir.clone()),
                Err(Error::Settings(_))
            ));
            assert_eq!(fs::read_to_string(&file)?, invalid);
        }
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn f9_estimate_charges_only_multiple_enabled_choices() -> Result<(), Error> {
        let mut s = Settings::defaults(env::temp_dir());
        s.history = 300;
        // Make packet count the limiting factor so the 15 seconds of extra
        // F9 packets affect the estimate even after rounding to whole seconds.
        s.quality = Quality::Custom {
            resolution: Resolution::P720,
            fps: 60,
            bitrate: Bitrate::Manual(1),
        };
        s.enabled = [true; 3];
        s.chosen = [true, false, false, true, false];
        assert_eq!(s.estimate_seconds()?, 264);
        s.chosen[Source::Microphone as usize] = true;
        assert_eq!(s.estimate_seconds()?, 261);
        s.audio.microphone.mix = false;
        assert_eq!(s.estimate_seconds()?, 300);
        Ok(())
    }

    #[test]
    fn preferences_round_trip_without_voice_consent() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("Kerwham-記録-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let mut s = Settings::load(&path, dir.clone())?;
        assert_eq!(s, Settings::defaults(dir.clone()));
        s.save(&path)?;
        assert_eq!(s.limit_bytes(), None);
        let saved = fs::read_to_string(&path)?;
        let legacy = saved.split_once("limit=").ok_or(INVALID)?.0;
        fs::write(&path, legacy)?;
        assert_eq!(Settings::load(&path, dir.clone())?, s);
        let before_mix = saved.split_once("mix_discord=").ok_or(INVALID)?.0;
        fs::write(&path, before_mix)?;
        assert!(!Settings::load(&path, dir.clone())?.audio.discord.mix);
        s.audio.discord.mix = true;
        s.chime = true;
        s.quality = Quality::Custom {
            resolution: Resolution::P1080,
            fps: 30,
            bitrate: Bitrate::Manual(11),
        };
        s.adaptive = true;
        s.mode = CaptureMode::Approved;
        s.games
            .push(Game::decode(r"12|64|72|Play|X:\Games\KerwhamFixture.exe")?);
        s.limit_gib = 42;
        assert_eq!(s.limit_bytes(), Some(42 * crate::storage::GIB));
        s.history = 15;
        s.grace = 60;
        s.video_key = 1;
        s.audio_key = 11;
        s.enabled = [false, true, true];
        for source in Source::ALL {
            s.chosen = Source::ALL.map(|candidate| candidate == source);
            s.save(&path)?;
            let loaded = Settings::load(&path, env::temp_dir())?;
            assert_eq!(
                loaded,
                Settings {
                    enabled: [false; 3],
                    ..s.clone()
                }
            );
        }
        let other = dir.join("other.txt");
        fs::hard_link(&path, &other)?;
        let original = fs::read(&other)?;
        assert!(s.save(&path).is_err());
        assert!(s.save(&other).is_err());
        assert!(Settings::load(&path, dir.clone()).is_err());
        assert_eq!(fs::read(&other)?, original);
        fs::remove_file(other)?;
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn only_confirmed_voice_inputs_survive_relaunch_and_revoke_independently() -> Result<(), Error>
    {
        let dir = env::temp_dir().join(format!("Kerwham-voice-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.audio.discord.mix = true;
        s.chosen = Source::ALL.map(|source| source == Source::Discord);
        s.mode = CaptureMode::Approved;
        // Session toggles alone must never persist a grant.
        s.enabled = [true; 3];
        let id = "fixture:🎤=A";
        for (mic, discord) in [
            (false, false),
            (true, false),
            (true, true),
            (false, true),
            (false, false),
        ] {
            s.remembered.mic_id = mic.then(|| id.to_owned());
            s.remembered.discord = discord;
            assert!(!format!("{s:?}").contains(id));
            s.save(&path)?;
            let loaded = Settings::load(&path, dir.clone())?;
            assert_eq!(loaded.remembered, s.remembered);
            assert_eq!(loaded.enabled, [true, mic, discord]);
            let text = fs::read_to_string(&path)?;
            assert_eq!(text.contains(id), mic);
            assert_eq!(text.contains("remember_discord=true"), discord);
        }

        let original = fs::read(&path)?;
        for bad in [
            "",
            "device\0A",
            "x\nremember_discord=true",
            "x\r",
            &"🎤".repeat(512),
        ] {
            s.remembered.mic_id = Some(bad.to_owned());
            assert!(s.save(&path).is_err());
            assert_eq!(fs::read(&path)?, original);
        }
        s.remembered.mic_id = Some(format!("{}x", "🎤".repeat(511)));
        s.save(&path)?;
        assert_eq!(Settings::load(&path, dir.clone())?.remembered, s.remembered);
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn corrupt_preferences_are_reported_and_preserved() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("Kerwham-invalid-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        Settings::defaults(dir.clone()).save(&path)?;
        let valid = fs::read_to_string(&path)?;
        for bytes in [
            valid.replace("Kerwham/1", "Kerwham/2").into_bytes(),
            valid.replace("history=120", "history=301").into_bytes(),
            valid.replace("games=0", "games=1").into_bytes(),
            valid
                .replace("automatic=false", "automatic=yes")
                .into_bytes(),
            valid.replace("limit=0", "limit=1000").into_bytes(),
            valid.replace("chime=false\n", "").into_bytes(),
            valid
                .replace("quality=standard", "quality=1080,60,0")
                .into_bytes(),
            valid
                .replace("quality=standard", "quality=720,30,1,1")
                .into_bytes(),
            valid.replace("adaptive=false", "adaptive=1").into_bytes(),
            valid
                .replace("mix_discord=false", "mix_discord=1")
                .into_bytes(),
            format!("{valid}mix_discord=true\n").into_bytes(),
            format!("{valid}remember_mic=endpoint:fixture\n").into_bytes(),
            format!("{valid}remember_discord=true\n").into_bytes(),
            format!("{valid}remember_mic=default\nremember_discord=true\n").into_bytes(),
            format!("{valid}remember_mic=endpoint:\nremember_discord=true\n").into_bytes(),
            format!("{valid}remember_mic=endpoint:x\0y\nremember_discord=true\n").into_bytes(),
            format!(
                "{valid}remember_mic=endpoint:{}\nremember_discord=true\n",
                "x".repeat(1024)
            )
            .into_bytes(),
            format!("{valid}remember_mic=off\nremember_discord=1\n").into_bytes(),
            format!("{valid}remember_mic=off\nremember_discord=false\nremember_discord=true\n")
                .into_bytes(),
            format!("{valid}mic=true\n").into_bytes(),
            valid.trim_end().as_bytes().to_vec(),
            vec![0xff],
            vec![b'x'; MAX_BYTES + 1],
        ] {
            fs::write(&path, &bytes)?;
            assert!(matches!(
                Settings::load(&path, dir.clone()),
                Err(Error::Settings(_))
            ));
            assert_eq!(fs::read(&path)?, bytes);
        }
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
