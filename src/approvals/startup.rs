//! An independent current-user startup switch. Reading never creates a key.
use crate::{Error, output};
use std::{env, fs, os::windows::fs::MetadataExt, path::Path};
use windows::{
    Win32::{
        Foundation::ERROR_FILE_NOT_FOUND, Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
        System::Registry::*,
    },
    core::{Owned, PCWSTR, w},
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("Kerwham");
const CONFLICT: Error = Error::Settings(
    "Another Kerwham startup entry exists. Review Windows startup settings before retrying.",
);
const PATH: Error = Error::Settings("Run Kerwham from a short local path to enable sign-in.");

fn command(exe: &Path) -> Result<Vec<u8>, Error> {
    let path = exe.to_str().ok_or(PATH)?;
    if !exe.is_absolute() || path.contains('"') || path.chars().any(char::is_control) {
        return Err(PATH);
    }
    let value = format!("\"{path}\" --sign-in\0");
    if value.encode_utf16().count() > 260 {
        return Err(PATH);
    }
    Ok(value.encode_utf16().flat_map(u16::to_le_bytes).collect())
}

fn current_command() -> Result<Vec<u8>, Error> {
    let exe = env::current_exe()?;
    output::local(exe.parent().ok_or(PATH)?)?;
    let meta = fs::symlink_metadata(&exe)?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(PATH);
    }
    command(&exe)
}

fn key(write: bool) -> Result<Option<Owned<HKEY>>, Error> {
    let mut key = HKEY::default();
    // SAFETY: predefined HKCU and constant NUL-terminated subkey. On success
    // the one returned handle belongs to Owned until RegCloseKey.
    unsafe {
        let status = if write {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                RUN,
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        } else {
            RegOpenKeyExW(HKEY_CURRENT_USER, RUN, None, KEY_QUERY_VALUE, &mut key)
        };
        if status == ERROR_FILE_NOT_FOUND && !write {
            return Ok(None);
        }
        status.ok()?;
        Ok(Some(Owned::new(key)))
    }
}

fn ours(kind: REG_VALUE_TYPE, value: &[u8], expected: &[u8]) -> Result<bool, Error> {
    if kind != REG_SZ || value != expected {
        return Err(CONFLICT);
    }
    Ok(true)
}

fn registered(key: HKEY, expected: &[u8]) -> Result<bool, Error> {
    let mut value = [0u8; 520];
    let mut len = value.len() as u32;
    let mut kind = REG_VALUE_TYPE::default();
    // SAFETY: the caller owns the open key. Stack buffer and distinct output
    // slots outlive the synchronous query. Compare bytes without expansion.
    let status = unsafe {
        RegQueryValueExW(
            key,
            NAME,
            None,
            Some(&mut kind),
            Some(value.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(false);
    }
    status.ok()?;
    ours(kind, value.get(..len as usize).ok_or(CONFLICT)?, expected)
}

pub(crate) fn sign_in() -> Result<bool, Error> {
    let Some(key) = key(false)? else {
        return Ok(false);
    };
    registered(*key, &current_command()?)
}

pub(crate) fn set_sign_in(enabled: bool) -> Result<(), Error> {
    let expected = current_command()?;
    if !enabled && !sign_in()? {
        return Ok(());
    }
    let key = key(true)?.ok_or(CONFLICT)?;
    apply(*key, &expected, enabled)
}

fn apply(key: HKEY, expected: &[u8], enabled: bool) -> Result<(), Error> {
    if registered(key, expected)? != enabled {
        // SAFETY: the caller owns a writable key. The complete UTF-16
        // value includes its terminating NUL and remains live through the call.
        unsafe {
            if enabled {
                RegSetValueExW(key, NAME, None, REG_SZ, Some(expected)).ok()?;
            } else {
                RegDeleteValueW(key, NAME).ok()?;
            }
        }
    }
    if registered(key, expected)? != enabled {
        return Err(CONFLICT);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::HSTRING;

    #[test]
    fn sign_in_argument_is_exact_and_does_not_request_capture() -> Result<(), Error> {
        let bytes = command(Path::new(r"X:\A B\ゲーム\kerwham.exe"))?;
        let expected: Vec<_> = "\"X:\\A B\\ゲーム\\kerwham.exe\" --sign-in\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(bytes, expected);
        assert!(ours(REG_SZ, &bytes, &expected)?);
        assert!(ours(REG_EXPAND_SZ, &bytes, &expected).is_err());
        assert!(ours(REG_SZ, b"another path", &expected).is_err());
        assert!(command(Path::new("kerwham.exe")).is_err());
        assert!(command(Path::new("X:\\quoted\".exe")).is_err());
        assert!(command(&Path::new("X:\\").join("a".repeat(260))).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "temporary private application hive, no real startup registration"]
    fn private_hive_round_trip_preserves_foreign_registration() -> Result<(), Error> {
        use crate::settings::{CaptureMode, Settings};
        let dir = env::temp_dir().join(format!("kerwham-private-hive-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = HSTRING::from(dir.join("test.hiv").as_os_str());
        let mut handle = HKEY::default();
        // SAFETY: the path names a fresh test fixture. REG_PROCESS_APPKEY
        // creates a private application hive with no link to HKCU or startup.
        // The sole returned handle is closed before removing the fixture.
        let key = unsafe {
            RegLoadAppKeyW(
                &file,
                &mut handle,
                (KEY_QUERY_VALUE | KEY_SET_VALUE).0,
                REG_PROCESS_APPKEY,
                None,
            )
            .ok()?;
            Owned::new(handle)
        };
        let ours = command(Path::new(r"X:\test\kerwham.exe"))?;
        let foreign = command(Path::new(r"X:\other\kerwham.exe"))?;
        for enabled in [false, true, true, false, false] {
            apply(*key, &ours, enabled)?;
            assert_eq!(registered(*key, &ours)?, enabled);
            for mode in [
                CaptureMode::Manual,
                CaptureMode::Approved,
                CaptureMode::Detected,
            ] {
                let mut config = Settings::defaults(dir.clone());
                config.mode = mode;
                let settings = dir.join("settings.v1");
                config.save(&settings)?;
                let loaded = Settings::load(&settings, dir.clone())?;
                assert_eq!((registered(*key, &ours)?, loaded.mode), (enabled, mode));
                fs::remove_file(settings)?;
            }
        }
        apply(*key, &foreign, true)?;
        for enabled in [false, true] {
            assert!(apply(*key, &ours, enabled).is_err());
            assert!(registered(*key, &foreign)?);
        }
        drop(key);
        for file in fs::read_dir(&dir)? {
            let file = file?;
            if file.file_type()?.is_file()
                && file.file_name().to_string_lossy().starts_with("test.hiv")
            {
                fs::remove_file(file.path())?;
            }
        }
        fs::remove_dir(dir)?;
        Ok(())
    }
}
