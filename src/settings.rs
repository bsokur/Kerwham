//! Versioned local preferences. Only explicit grants can restore voice capture.
mod apps;
use crate::approvals::{Exclusion, Game};
use crate::quality::{Bitrate, Quality, Resolution};
use crate::{Error, live::PAYLOAD, output};
pub(crate) use apps::{AppTrack, AudioSettings, MAX_VOLUME, Permission};
use kerwham::{Limits, Policy, SECOND};
use std::{
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
};

const MAX_BYTES: usize = 16 * 1024;
pub(crate) const MAX_EXCLUSIONS: usize = 32;
const INVALID: Error = Error::Settings("Invalid or unsupported settings file.");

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

// V1–4 stored separate F9 sources. Validate their exact spelling and order
// before trusting the rest of the file, then discard them without ever
// deriving a recording grant or playback level from a legacy choice.
fn legacy_choice(text: &str, keys: &[&str]) -> Result<(), Error> {
    if keys.contains(&text) {
        return Ok(());
    }
    let names = text
        .strip_prefix("mix(")
        .and_then(|s| s.strip_suffix(')'))
        .filter(|s| s.contains(','))
        .ok_or(INVALID)?;
    let mut remaining = keys.iter();
    for name in names.split(',') {
        if !remaining.any(|&key| key == name) {
            return Err(INVALID);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CaptureMode {
    #[default]
    Manual,
    Approved,
    Detected,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ClipVerification {
    #[default]
    Fast,
    Full,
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
    /// A pinned render endpoint is the only way to select All system audio.
    /// Individual input settings remain intact while this mode is active.
    pub(crate) system: Option<String>,
    /// Explicit authorization for automatic audio discovery, independent of
    /// automatic game detection. No discovered process identity is persisted.
    pub(crate) automatic: bool,
    pub(crate) folder: PathBuf,
    pub(crate) limit_gib: u16,
    pub(crate) chime: bool,
    pub(crate) quality: Quality,
    pub(crate) adaptive: bool,
    pub(crate) display_gpu: bool,
    pub(crate) verification: ClipVerification,
    pub(crate) mode: CaptureMode,
    pub(crate) games: Vec<Game>,
    pub(crate) exclusions: Vec<Exclusion>,
}

// Endpoint IDs are private, including in assertion failures.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("mode", &self.mode)
            .field("verification", &self.verification)
            .field("system", &self.system.is_some())
            .field("automatic", &self.automatic)
            .field("enabled", &self.enabled)
            .field("remembered", &self.remembered)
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
            system: None,
            automatic: false,
            folder,
            limit_gib: 0,
            chime: false,
            quality: Quality::default(),
            adaptive: false,
            display_gpu: false,
            verification: ClipVerification::default(),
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
        self.validate_fields()?;
        self.validate_destination()
    }

    fn validate_destination(&self) -> Result<(), Error> {
        output::local(&self.folder)
            .map_err(|_| Error::Settings("Choose an existing folder on a fixed local drive."))
    }

    fn validate_fields(&self) -> Result<(), Error> {
        self.audio.validate()?;
        if self.automatic && self.system.is_some() {
            return Err(INVALID);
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
        Ok(())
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
        // F9 reuses the default playback stream already retained for F8.
        let ticks = Policy::new(self.history, self.grace)?.estimate_replay(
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
        // Older readers must reject the shared F8/F9 policy. Opening an
        // older profile alone never modifies it or creates a backup.
        let mut text = format!(
            "Kerwham/5\nhistory={}\ngrace={}\nvideo={}\naudio={}\ngame={}\nfolder={}\nlimit={}\nchime={}\n",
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
        if self.display_gpu {
            text.push_str("display_gpu=true\n");
        }
        // Keep the original v5 layout for the default verification mode.
        if self.verification == ClipVerification::Full {
            text.push_str("verification=full\n");
        }
        match &self.system {
            Some(id) => text.push_str(&format!("system=endpoint:{id}\n")),
            None => text.push_str("system=off\n"),
        }
        text.push_str(&format!(
            "system_mix={}|{}\nautomatic_tracks={}\n",
            self.audio.system.mix, self.audio.system.volume, self.automatic
        ));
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
        text.push_str("end\n");
        if text.len() > MAX_BYTES {
            return Err(INVALID);
        }
        output::replace_settings(path, text.as_bytes(), Self::before_replace)
    }

    pub(crate) fn load(path: &Path, default_folder: PathBuf) -> Result<Self, Error> {
        let Some(file) = output::open_settings(path)? else {
            return Ok(Self::defaults(default_folder));
        };
        let (_, settings) = Self::decode(&Self::read_profile(&file)?)?;
        settings.validate_destination()?;
        Ok(settings)
    }

    /// A read error can leave the UI on defaults. Never serialize those
    /// defaults over an unknown schema or a malformed profile. Verify the
    /// stored fields without requiring a deleted clips folder to still exist.
    fn before_replace(file: &File) -> Result<Option<Vec<u8>>, Error> {
        let bytes = Self::read_profile(file)?;
        let (version, previous) = Self::decode(&bytes)?;
        if version == 5 {
            return Ok(None);
        }
        output::drive(&previous.folder)?;
        Ok(Some(bytes))
    }

    fn read_profile(file: &File) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(INVALID);
        }
        Ok(bytes)
    }

    fn decode(bytes: &[u8]) -> Result<(u8, Self), Error> {
        let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        // V1 allowed a file to end at several historical boundaries. A
        // truncated extended file must never become an unrestricted policy.
        let (header, body) = text.split_once('\n').ok_or(INVALID)?;
        let version = match header {
            "Kerwham/1" => 1,
            "Kerwham/2" => 2,
            "Kerwham/3" => 3,
            "Kerwham/4" => 4,
            "Kerwham/5" => 5,
            _ => return Err(INVALID),
        };
        let extended = version >= 2;
        let body = if extended {
            body.strip_suffix("end\n").ok_or(INVALID)?
        } else {
            body
        };
        let mut lines = body.strip_suffix('\n').ok_or(INVALID)?.split('\n');
        let mut field = |prefix: &str| {
            lines
                .next()
                .and_then(|s| s.strip_prefix(prefix))
                .ok_or(INVALID)
        };
        let history = field("history=")?.parse().map_err(|_| INVALID)?;
        let grace = field("grace=")?.parse().map_err(|_| INVALID)?;
        let video_key = field("video=")?.parse().map_err(|_| INVALID)?;
        let audio_key = field("audio=")?.parse().map_err(|_| INVALID)?;
        let game = field("game=")?.parse().map_err(|_| INVALID)?;
        if version < 5 {
            legacy_choice(
                field("choice=")?,
                &["game", "mic", "discord", "app1", "app2"],
            )?;
        }
        let mut settings = Self {
            history,
            grace,
            video_key,
            audio_key,
            enabled: [game, false, false],
            ..Self::defaults(field("folder=")?.into())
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
        if version >= 3 {
            let mut system = lines.next().ok_or(INVALID)?;
            if version == 5 && system == "display_gpu=true" {
                settings.display_gpu = true;
                system = lines.next().ok_or(INVALID)?;
            }
            if version == 5 && system == "verification=full" {
                settings.verification = ClipVerification::Full;
                system = lines.next().ok_or(INVALID)?;
            }
            settings.system = match system.strip_prefix("system=").ok_or(INVALID)? {
                "off" => None,
                value => Some(value.strip_prefix("endpoint:").ok_or(INVALID)?.to_owned()),
            };
            if version < 5 {
                let choice = lines
                    .next()
                    .and_then(|s| s.strip_prefix("system_choice="))
                    .ok_or(INVALID)?;
                legacy_choice(choice, &["system", "mic"])?;
            }
            settings.audio.system =
                apps::Playback::parse(lines.next().ok_or(INVALID)?, "system_mix=")?;
        }
        if version >= 4 {
            settings.automatic = match lines.next() {
                Some("automatic_tracks=true") => true,
                Some("automatic_tracks=false") => false,
                _ => return Err(INVALID),
            };
        }
        if version == 4 {
            let choice = lines
                .next()
                .and_then(|s| s.strip_prefix("automatic_choice="))
                .ok_or(INVALID)?;
            legacy_choice(choice, &["game", "mic", "apps"])?;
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
        settings.validate_fields()?;
        Ok((version, settings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs};

    fn original_profile(dir: &Path) -> String {
        format!(
            "Kerwham/1\nhistory=120\ngrace=30\nvideo=8\naudio=9\ngame=true\nchoice=game\nfolder={}\n",
            dir.display()
        )
    }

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
    fn display_gpu_requires_an_explicit_v5_opt_in() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-display-gpu-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        assert!(!s.display_gpu);
        s.save(&path)?;
        let default = fs::read_to_string(&path)?;
        assert!(!default.contains("display_gpu="));
        assert_eq!(Settings::load(&path, dir.clone())?, s);

        s.display_gpu = true;
        s.save(&path)?;
        let opted_in = fs::read_to_string(&path)?;
        assert!(opted_in.contains("adaptive=false\ndisplay_gpu=true\nsystem=off\n"));
        assert_eq!(Settings::load(&path, dir.clone())?, s);
        for bad in [
            opted_in.replace("display_gpu=true", "display_gpu=1"),
            opted_in.replace("display_gpu=true", "display_gpu=true\ndisplay_gpu=true"),
            default.replace("mode=manual", "display_gpu=true\nmode=manual"),
            original_profile(&dir)
                + "limit=0\nchime=false\nquality=standard\nadaptive=false\ndisplay_gpu=true\n",
        ] {
            fs::write(&path, &bad)?;
            assert!(Settings::load(&path, dir.clone()).is_err());
            assert!(s.save(&path).is_err());
            assert_eq!(fs::read_to_string(&path)?, bad);
        }
        fs::write(&path, opted_in)?;
        s.display_gpu = false;
        s.save(&path)?;
        assert_eq!(fs::read_to_string(&path)?, default);
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn clip_verification_defaults_to_fast_and_round_trips_full() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-verification-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let mut s = Settings::load(&path, dir.clone())?;
        assert_eq!(s.verification, ClipVerification::Fast);
        for display_gpu in [false, true] {
            s.display_gpu = display_gpu;
            s.save(&path)?;
            let original = fs::read_to_string(&path)?;
            assert!(!original.contains("verification="));
            assert_eq!(Settings::load(&path, dir.clone())?, s);

            s.verification = ClipVerification::Full;
            s.save(&path)?;
            assert_eq!(
                fs::read_to_string(&path)?,
                original.replace("system=off", "verification=full\nsystem=off")
            );
            assert_eq!(Settings::load(&path, dir.clone())?, s);
            s.verification = ClipVerification::Fast;
            s.save(&path)?;
            assert_eq!(fs::read_to_string(&path)?, original);
        }
        assert!(!dir.join(output::SETTINGS_BACKUP).try_exists()?);
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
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
        s.save(&path)?;
        let manual = Settings::load(&path, dir.clone())?;
        assert!(manual.individual());

        s.automatic = true;
        let (enabled, audio) = s.recording_inputs();
        assert_eq!(enabled, [true, true, false]);
        assert!(audio.slots.iter().all(Option::is_none));
        assert_eq!(audio.game.volume, 73);
        assert_eq!(audio.microphone.volume, 144);
        assert_eq!(s.recording_sources(), [true; 5]);
        let budget = Policy::new(s.history, s.grace)?.estimate_replay(
            10,
            5,
            true,
            60,
            Limits::new(PAYLOAD, 65_536)?,
        )?;
        assert_eq!(i64::from(s.estimate_seconds()?), budget / SECOND);
        s.save(&path)?;
        let mut loaded = Settings::load(&path, dir.clone())?;
        assert_eq!(loaded, s);
        loaded.automatic = false;
        assert_eq!(loaded, manual);
        loaded.save(&path)?;
        assert!(Settings::load(&path, dir.clone())?.individual());
        s.remembered.mic_id = None;
        s.save(&path)?;
        let loaded = Settings::load(&path, dir.clone())?;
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
        assert!(profile.starts_with("Kerwham/5\n"));
        for (i, _) in profile.match_indices('\n') {
            if i + 1 < profile.len() {
                fs::write(&path, &profile[..=i])?;
                assert!(Settings::load(&path, dir.clone()).is_err());
            }
        }
        for invalid in [
            profile.replace("Kerwham/5", "Kerwham/4"),
            profile.replace("automatic_tracks=true\n", ""),
            profile.replace("automatic_tracks=true", "automatic_tracks=1"),
            profile.replace("system=off", "system=endpoint:any"),
            profile.replace("mode=", "automatic_choice=mix(game,apps)\nmode="),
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

            let mut active = individual.clone();
            let endpoint = "fixture-output:🎧|A";
            active.system = Some(endpoint.into());
            active.audio.system.volume = 85;
            assert!(!format!("{active:?}").contains(endpoint));
            active.save(&file)?;
            let mut loaded = Settings::load(&file, dir.clone())?;
            assert_eq!(loaded, active);
            assert_eq!(
                loaded.recording_sources(),
                [true, true, false, false, false]
            );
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
            equivalent.history = s.history;
            assert_eq!(loaded.estimate_seconds()?, equivalent.estimate_seconds()?);

            loaded.system = None;
            loaded.save(&file)?;
            assert!(!fs::read_to_string(&file)?.contains(endpoint));
            let restored = Settings::load(&file, dir.clone())?;
            assert_eq!(restored, loaded);
            assert_eq!(restored.recording_sources(), individual.recording_sources());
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
    fn system_playback_never_grants_an_endpoint_or_a_microphone() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-render-f9-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let mut s = Settings::defaults(dir.clone());
        s.enabled = [false, true, true]; // Launch-only voice inputs.
        s.audio.system.mix = false;
        s.save(&file)?;
        let individual = Settings::load(&file, dir.clone())?;
        assert_eq!(individual.system, None);
        assert_eq!(individual.recording_sources(), [false; 5]);

        s.system = Some("fixture-headphones".into());
        s.save(&file)?;
        let reopened = Settings::load(&file, dir.clone())?;
        assert_eq!(
            reopened.recording_sources(),
            [true, false, false, false, false]
        );
        assert!(!reopened.recording_inputs().1.game.mix);
        assert_eq!(reopened.remembered, Remembered::default());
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
        assert!(valid.starts_with("Kerwham/5\n"));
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
        assert_eq!(fs::read_to_string(&file)?, valid);
        for (i, _) in valid.match_indices('\n') {
            if i + 1 < valid.len() {
                fs::write(&file, &valid[..=i])?;
                assert!(Settings::load(&file, dir.clone()).is_err());
            }
        }
        for malformed in [
            valid.replace("Kerwham/5", "Kerwham/3"),
            valid.replace("system=endpoint:fixture\n", ""),
            valid.replace("endpoint:fixture", "default"),
            valid.replace("endpoint:fixture", "endpoint:"),
            valid.replace("endpoint:fixture", "endpoint:a\0b"),
            valid.replace(
                "endpoint:fixture",
                &format!("endpoint:{}", "x".repeat(1024)),
            ),
            valid.replace("system_mix=", "system_choice=system\nsystem_mix="),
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
                CaptureMode::Manual => assert!(text.contains("\nmode=manual\nexclusions=0\n")),
                CaptureMode::Approved => assert!(text.contains("\nmode=approved\nexclusions=0\n")),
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
                .replace("Kerwham/5", "Kerwham/1")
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
            valid.replace("\nend\n", "\ngame_mix=false|0\nend\n"),
        ] {
            fs::write(&file, bad)?;
            assert!(Settings::load(&file, dir.clone()).is_err());
        }
        // A pre-mixer application profile has no final game/mic group.
        let legacy = original_profile(&dir)
            + "limit=0\nchime=false\nquality=standard\nadaptive=false\nautomatic=false\ngames=0\n"
            + "mix_discord=true\nremember_mic=off\nremember_discord=false\n"
            + "discord_volume=50\napp1=empty\napp2=empty\n";
        fs::write(&file, legacy)?;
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
            valid.replace("\nend\n", "\napp2=empty\nend\n"),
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
    fn f9_legacy_selections_are_strictly_validated_and_never_grant_access() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-f9-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        let valid = original_profile(&dir);
        for mask in 1..32 {
            let names: Vec<_> = ["game", "mic", "discord", "app1", "app2"]
                .into_iter()
                .enumerate()
                .filter_map(|(i, key)| (mask & (1 << i) != 0).then_some(key))
                .collect();
            let choice = match names.as_slice() {
                [key] => (*key).to_owned(),
                _ => format!("mix({})", names.join(",")),
            };
            fs::write(
                &file,
                valid.replace("choice=game", &format!("choice={choice}")),
            )?;
            assert_eq!(
                Settings::load(&file, dir.clone())?,
                Settings::defaults(dir.clone())
            );
        }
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
            let invalid = valid.replace("choice=game", &format!("choice={bad}"));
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
    fn f9_upgrade_keeps_playback_permissions_and_history_without_extra_tracks() -> Result<(), Error>
    {
        let dir = env::temp_dir().join(format!("kerwham-shared-audio-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("settings.v1");
        for version in 2..=4 {
            let mut old = format!(
                "Kerwham/{version}\nhistory=300\ngrace=15\nvideo=5\naudio=7\ngame=true\n\
                 choice=mix(game,discord)\nfolder={}\nlimit=27\nchime=true\nquality=720,60,1\nadaptive=false\n",
                dir.display()
            );
            if version >= 3 {
                let output = if version == 3 {
                    "endpoint:speakers"
                } else {
                    "off"
                };
                old.push_str(&format!(
                    "system={output}\nsystem_choice=mic\nsystem_mix=true|67\n"
                ));
            }
            if version == 4 {
                old.push_str("automatic_tracks=true\nautomatic_choice=mix(game,apps)\n");
            }
            old.push_str("mode=detected\nexclusions=0\ngames=0\nmix_discord=false\n\
                          remember_mic=endpoint:test-mic\nremember_discord=true\ndiscord_volume=80\n\
                          app1=empty\napp2=empty\ngame_mix=true|75\nmic_mix=true|140\nend\n");
            fs::write(&file, &old)?;
            let loaded = Settings::load(&file, dir.clone())?;
            assert_eq!(fs::read_to_string(&file)?, old);
            assert_eq!(loaded.history, 300);
            assert_eq!(loaded.verification, ClipVerification::Fast);
            assert_eq!((loaded.video_key, loaded.audio_key), (5, 7));
            assert_eq!(loaded.mode, CaptureMode::Detected);
            assert_eq!(loaded.enabled, [true; 3]);
            assert_eq!(loaded.remembered.mic_id.as_deref(), Some("test-mic"));
            assert_eq!(
                loaded.system.as_deref(),
                (version == 3).then_some("speakers")
            );
            assert_eq!(loaded.automatic, version == 4);
            let (_, audio) = loaded.recording_inputs();
            assert_eq!(audio.microphone.volume, 140);
            assert_eq!(audio.game.volume, if version == 3 { 67 } else { 75 });
            assert!(!loaded.audio.discord.mix);
            if version == 2 {
                // One full-duration mix and three originals at 60 fps.
                assert_eq!(loaded.estimate_seconds()?, 264);
            }
            loaded.save(&file)?;
            let backup = dir.join(output::SETTINGS_BACKUP);
            assert_eq!(fs::read_to_string(&backup)?, old);
            let current = fs::read_to_string(&file)?;
            assert!(current.starts_with("Kerwham/5\n") && !current.contains("choice="));
            assert_eq!(Settings::load(&file, dir.clone())?, loaded);
            fs::remove_file(backup)?;
            for bad in [
                old.replace("choice=mix(game,discord)\n", ""),
                old.replace("adaptive=false\n", "adaptive=false\nverification=full\n"),
                old.replace("system_choice=mic", "system_choice=game"),
                old.replace("system_choice=mic\n", ""),
                old.replace("automatic_choice=mix(game,apps)\n", ""),
                old.replace("mix(game,apps)", "mix(apps,game)"),
                old.replace("mix(game,apps)", "mix(game,discord)"),
                old.replace("mix(game,apps)", "mix(apps,apps)"),
            ] {
                if bad != old {
                    fs::write(&file, bad)?;
                    assert!(Settings::load(&file, dir.clone()).is_err());
                }
            }
        }
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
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
        assert_eq!(Settings::load(&path, dir.clone())?, s);
        let legacy = original_profile(&dir);
        fs::write(&path, &legacy)?;
        assert_eq!(Settings::load(&path, dir.clone())?, s);
        let before_mix = legacy
            + "limit=0\nchime=false\nquality=standard\nadaptive=false\nautomatic=false\ngames=0\n";
        fs::write(&path, &before_mix)?;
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
        s.save(&path)?;
        let loaded = Settings::load(&path, env::temp_dir())?;
        assert_eq!(
            loaded,
            Settings {
                enabled: [false; 3],
                ..s.clone()
            }
        );
        let other = dir.join("other.txt");
        fs::hard_link(&path, &other)?;
        let original = fs::read(&other)?;
        assert!(s.save(&path).is_err());
        assert!(s.save(&other).is_err());
        assert!(Settings::load(&path, dir.clone()).is_err());
        assert_eq!(fs::read(&other)?, original);
        fs::remove_file(other)?;
        let backup = dir.join(output::SETTINGS_BACKUP);
        assert_eq!(fs::read_to_string(&backup)?, before_mix);
        fs::remove_file(backup)?;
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
    fn interrupted_migration_reuses_only_the_exact_backup_and_never_restores_grants()
    -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-upgrade-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let backup = dir.join(output::SETTINGS_BACKUP);
        let old = original_profile(&dir)
            + "limit=0\nchime=false\nquality=economy\nadaptive=false\nautomatic=false\ngames=0\n"
            + "mix_discord=true\nremember_mic=off\nremember_discord=true\n";
        fs::write(&path, &old)?;
        let mut next = Settings::load(&path, dir.clone())?;
        assert!(next.remembered.discord);
        assert_eq!(next.verification, ClipVerification::Fast);
        next.verification = ClipVerification::Full;
        assert!(!backup.try_exists()?);
        next.remembered.discord = false;
        next.enabled[2] = false;

        // Block replacement after the backup is safely published.
        let lock = output::open_settings(&path)?.ok_or(Error::Destination)?;
        assert!(next.save(&path).is_err());
        assert_eq!(fs::read_to_string(&path)?, old);
        assert_eq!(fs::read_to_string(&backup)?, old);
        assert_eq!(fs::read_dir(&dir)?.count(), 2);
        drop(lock);

        next.save(&path)?;
        assert_eq!(Settings::load(&path, dir.clone())?, next);
        next.history = 65;
        next.save(&path)?;
        assert_eq!(fs::read_to_string(&backup)?, old);
        fs::remove_file(&path)?;
        assert_eq!(
            Settings::load(&path, dir.clone())?,
            Settings::defaults(dir.clone())
        );
        fs::remove_file(backup)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn migration_refuses_conflicting_or_linked_backups() -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-backup-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let backup = dir.join(output::SETTINGS_BACKUP);
        let old = original_profile(&dir);
        fs::write(&path, &old)?;
        let next = Settings::load(&path, dir.clone())?;
        let conflict = format!("{old}extra");
        fs::write(&backup, &conflict)?;
        assert!(next.save(&path).is_err());
        assert_eq!(fs::read_to_string(&backup)?, conflict);
        assert_eq!(fs::read_to_string(&path)?, old);
        fs::remove_file(&backup)?;
        let unrelated = dir.join("other");
        fs::write(&unrelated, &old)?;
        fs::hard_link(&unrelated, &backup)?;
        assert!(next.save(&path).is_err());
        assert_eq!(fs::read_to_string(&unrelated)?, old);
        assert_eq!(fs::read_to_string(&path)?, old);
        fs::remove_file(backup)?;
        fs::remove_file(unrelated)?;
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn a_deleted_clips_folder_can_be_replaced_without_upgrading_a_current_profile()
    -> Result<(), Error> {
        let dir = env::temp_dir().join(format!("kerwham-new-folder-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("settings.v1");
        let previous = dir.join("old");
        fs::create_dir(&previous)?;
        Settings::defaults(previous.clone()).save(&path)?;
        fs::remove_dir(previous)?;
        assert!(Settings::load(&path, dir.clone()).is_err());
        let next = Settings::defaults(dir.clone());
        next.save(&path)?;
        assert_eq!(Settings::load(&path, dir.clone())?, next);
        assert!(!dir.join(output::SETTINGS_BACKUP).try_exists()?);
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
        let extra = |fields: &str| {
            valid
                .replace("\nend\n", &format!("\n{fields}\nend\n"))
                .into_bytes()
        };
        for bytes in [
            valid.replace("Kerwham/5", "Kerwham/6").into_bytes(),
            valid
                .replace("folder=", "choice=game\nfolder=")
                .into_bytes(),
            valid.replace("history=120", "history=301").into_bytes(),
            valid.replace("games=0", "games=1").into_bytes(),
            valid
                .replace("automatic_tracks=false", "automatic_tracks=yes")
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
                .replace("system=off", "verification=unknown\nsystem=off")
                .into_bytes(),
            valid
                .replace(
                    "system=off",
                    "verification=full\nverification=full\nsystem=off",
                )
                .into_bytes(),
            extra("verification=full"),
            valid
                .replace("mix_discord=false", "mix_discord=1")
                .into_bytes(),
            extra("mix_discord=true"),
            extra("remember_mic=endpoint:fixture"),
            extra("remember_discord=true"),
            extra("remember_mic=default\nremember_discord=true"),
            extra("remember_mic=endpoint:\nremember_discord=true"),
            extra("remember_mic=endpoint:x\0y\nremember_discord=true"),
            extra(&format!(
                "remember_mic=endpoint:{}\nremember_discord=true",
                "x".repeat(1024)
            )),
            extra("remember_mic=off\nremember_discord=1"),
            extra("remember_mic=off\nremember_discord=false\nremember_discord=true"),
            extra("mic=true"),
            valid.trim_end().as_bytes().to_vec(),
            vec![0xff],
            vec![b'x'; MAX_BYTES + 1],
        ] {
            fs::write(&path, &bytes)?;
            assert!(matches!(
                Settings::load(&path, dir.clone()),
                Err(Error::Settings(_))
            ));
            // The desktop can open safe defaults after a failed load. Any
            // save path, including rule changes, must still protect the file.
            assert!(Settings::defaults(dir.clone()).save(&path).is_err());
            assert_eq!(fs::read(&path)?, bytes);
        }
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
