//! Read just the directory and quota from the recorder's bounded settings file.
//! Never create settings or copy consent or device choices into the editor.
use super::{output, storage};
use crate::{Error, Result};
use std::{
    ffi::OsString,
    fs::OpenOptions,
    io::{ErrorKind, Read},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows::Win32::{
    Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
};

const SETTINGS: Error = Error::Invalid("Cannot read the folder limit. Check Kerwham settings.");
const MAX: u64 = 16 * 1024;

fn settings_dir() -> Result<PathBuf> {
    // SAFETY: Borrow the known-folder ID. Do not probe a redirected share.
    // Success returns an owned NUL-terminated path for the current user.
    let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, None)? };
    if raw.is_null() {
        return Err(SETTINGS);
    }
    // SAFETY: Copy the live string before releasing its only allocation.
    let path = unsafe { OsString::from_wide(raw.as_wide()) };
    // SAFETY: Shell ownership transferred once. No borrow survives the copy.
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    Ok(PathBuf::from(path).join("Kerwham"))
}

fn folder_id(path: &Path) -> Result<output::FileId> {
    let _pins = storage::Folder::pin(path)?;
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    output::identity(&file)
}

fn read_limit(folder: &Path, input: impl Read) -> Result<Option<u64>> {
    let mut text = String::new();
    input.take(MAX + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX || !text.ends_with('\n') {
        return Err(SETTINGS);
    }
    let (header, body) = text.split_once('\n').ok_or(SETTINGS)?;
    let body = match header {
        "Kerwham/1" => body,
        "Kerwham/2" | "Kerwham/3" | "Kerwham/4" | "Kerwham/5" => {
            body.strip_suffix("end\n").ok_or(SETTINGS)?
        }
        _ => return Err(SETTINGS),
    };
    let mut lines = body.strip_suffix('\n').ok_or(SETTINGS)?.split('\n');
    for key in ["history=", "grace=", "video=", "audio=", "game="] {
        if !lines.next().is_some_and(|line| line.starts_with(key)) {
            return Err(SETTINGS);
        }
    }
    // Shared playback removed the old F9 field immediately before folder.
    if header != "Kerwham/5" && !lines.next().is_some_and(|s| s.starts_with("choice=")) {
        return Err(SETTINGS);
    }
    let path = lines
        .next()
        .and_then(|s| s.strip_prefix("folder="))
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or(SETTINGS)?;
    let Some(value) = lines.next() else {
        // The earliest v1 format had no storage limit.
        return if header == "Kerwham/1" {
            Ok(None)
        } else {
            Err(SETTINGS)
        };
    };
    let gib = value
        .strip_prefix("limit=")
        .and_then(|n| n.parse::<u16>().ok())
        .filter(|&n| n <= 999)
        .ok_or(SETTINGS)?;
    if !matches!(lines.next(), Some("chime=true" | "chime=false"))
        || lines
            .any(|line| line == "end" || line.starts_with("folder=") || line.starts_with("limit="))
    {
        return Err(SETTINGS);
    }
    if gib == 0 || folder_id(folder)? != folder_id(Path::new(path))? {
        return Ok(None);
    }
    Ok(Some(u64::from(gib) * storage::GIB))
}

pub(crate) fn limit(folder: &Path) -> Result<Option<u64>> {
    // Gallery fixtures must never read personal microphone or app permissions.
    let dir = if cfg!(test) {
        folder.join("test-settings")
    } else {
        settings_dir()?
    };
    let _pins = match storage::Folder::pin(&dir) {
        Ok(folder) => folder,
        Err(Error::Io(e)) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let Some(file) = output::open_settings(&dir.join("settings.v1"))? else {
        return Ok(None);
    };
    read_limit(folder, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_survives_upgrade_to_shared_audio() -> Result<()> {
        let folder = std::env::temp_dir();
        for version in 1..=5 {
            let mut profile =
                format!("Kerwham/{version}\nhistory=120\ngrace=30\nvideo=8\naudio=9\ngame=true\n");
            if version < 5 {
                profile.push_str("choice=mix(game,mic)\n");
            }
            profile.push_str(&format!(
                "folder={}\nlimit=17\nchime=false\nquality=standard\nadaptive=false\n",
                folder.display()
            ));
            if version >= 3 {
                profile.push_str("system=off\n");
                if version < 5 {
                    profile.push_str("system_choice=system\n");
                }
                profile.push_str("system_mix=true|100\n");
            }
            if version >= 4 {
                profile.push_str("automatic_tracks=true\n");
                if version == 4 {
                    profile.push_str("automatic_choice=mix(game,apps)\n");
                }
            }
            if version >= 2 {
                profile.push_str("mode=detected\nexclusions=0\ngames=0\nmix_discord=false\nend\n");
                for broken in [
                    profile.replace("\nend\n", "\n"),
                    profile.replace("limit=17\n", ""),
                    profile.replace("\nend\n", "\nlimit=0\nend\n"),
                    profile.replace("\nend\n", "\nfolder=other\nend\n"),
                ] {
                    assert!(read_limit(&folder, broken.as_bytes()).is_err());
                }
            }
            assert_eq!(
                read_limit(&folder, profile.as_bytes())?,
                Some(17 * storage::GIB)
            );
            let mismatched = if version < 5 {
                profile.replace("choice=mix(game,mic)\n", "")
            } else {
                profile.replace("folder=", "choice=game\nfolder=")
            };
            assert!(read_limit(&folder, mismatched.as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn quota_is_in_gib_and_applies_by_directory_identity() -> Result<()> {
        let folder = std::env::temp_dir();
        let raw = format!(
            "Kerwham/1\nhistory=120\ngrace=30\nvideo=8\naudio=9\ngame=true\nchoice=game\nfolder={}\n",
            folder.display()
        );
        assert_eq!(read_limit(&folder, raw.as_bytes())?, None);
        let current = format!("{raw}limit=3\nchime=true\nquality=standard\n");
        assert!(
            read_limit(
                &folder,
                current.replace("Kerwham/1", "Kerwham/10").as_bytes()
            )
            .is_err()
        );
        assert!(read_limit(&folder, format!("{current}limit=0\n").as_bytes()).is_err());
        assert_eq!(
            read_limit(&folder, current.as_bytes())?,
            Some(3 * storage::GIB)
        );
        assert_eq!(
            read_limit(&std::env::current_dir()?, current.as_bytes())?,
            None
        );
        for value in ["-1", "1000", "3.5", ""] {
            let broken = format!("{raw}limit={value}\nchime=false\n");
            assert!(read_limit(&folder, broken.as_bytes()).is_err());
        }
        Ok(())
    }
}
