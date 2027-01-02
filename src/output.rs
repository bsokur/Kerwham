//! A fresh sibling on a fixed local drive. Only the owner may remove its temp.
//! M0 names are fixed. Replay can retry collisions with a fresh sibling name.
mod local;
use crate::Error;
use local::{FileId, identity};
pub(crate) use local::{drive, local, open_settings, wide};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS},
        Storage::FileSystem::*,
    },
    core::{HRESULT, PCWSTR},
};

pub(crate) const SETTINGS_BACKUP: &str = "settings.pre-v5.bak";

/// Keep replacement separate from every media publication path. Recheck the
/// actual file on disk, including saves from a session using safe defaults.
pub(crate) fn replace_settings(
    path: &Path,
    bytes: &[u8],
    check: fn(&File) -> Result<Option<Vec<u8>>, Error>,
) -> Result<(), Error> {
    let dir = path.parent().ok_or(Error::Destination)?;
    let mut temp = settings_temp(dir, bytes)?;
    if let Some(current) = open_settings(path)? {
        // Keep the previous file locked throughout validation and backup.
        // Keep the verified backup locked through the final replacement.
        let _backup = check(&current)?
            .map(|old| preserve_settings(dir, &old))
            .transpose()?;
        drop(temp.reopen()?);
        drop(current);
        fs::rename(&temp.path, path)?;
        temp.moved = true;
        Ok(())
    } else {
        temp.move_to("settings.v1", || false)
    }
}

fn settings_temp(dir: &Path, bytes: &[u8]) -> Result<Temp, Error> {
    let (temp, file) = Temp::create(dir)?;
    {
        // Close before cleanup, including on a short write or failed flush.
        let mut file = file;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    Ok(temp)
}

fn preserve_settings(dir: &Path, original: &[u8]) -> Result<File, Error> {
    let path = dir.join(SETTINGS_BACKUP);
    let backup = match local::open_regular(&path)? {
        Some(file) => file,
        None => {
            settings_temp(dir, original)?.move_to(SETTINGS_BACKUP, || false)?;
            local::open_regular(&path)?.ok_or(Error::Destination)?
        }
    };
    // A failed final rename can leave a complete backup. Allow a retry
    // only if it already protects exactly these bytes. Never replace it.
    let mut bytes = Vec::new();
    (&backup)
        .take(original.len() as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes != original {
        return Err(Error::Settings(
            "Different settings.pre-v5.bak found. Move it to a safe place before retrying.",
        ));
    }
    Ok(backup)
}

pub(crate) struct Temp {
    path: PathBuf,
    id: FileId,
    moved: bool,
}

impl Temp {
    /// Ask for space on a fresh file without changing EOF or writing padding.
    /// If the filesystem declines the hint, ordinary checked writes still work.
    pub(crate) fn create_replay(dir: &Path, payload: usize) -> Result<(Self, File), Error> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;

        let (temp, file) = Self::create(dir)?;
        let allocation = FILE_ALLOCATION_INFO {
            AllocationSize: i64::try_from(payload).map_err(|_| Error::Storage)?,
        };
        // SAFETY: exclusive empty sibling and a correctly sized, initialized
        // input remain alive for this synchronous allocation request.
        let _ = unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileAllocationInfo,
                (&raw const allocation).cast(),
                size_of::<FILE_ALLOCATION_INFO>() as u32,
            )
        };
        Ok((temp, file))
    }

    pub(crate) fn create(dir: &Path) -> Result<(Self, File), Error> {
        local(dir)?;
        for n in 0..32 {
            let path = dir.join(format!(".kerwham-{}-{n}.part", std::process::id()));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(&path)
            {
                Ok(file) => {
                    let id = identity(&file)?;
                    return Ok((
                        Self {
                            path,
                            id,
                            moved: false,
                        },
                        file,
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(Error::Destination)
    }

    pub(crate) fn reopen(&self) -> Result<File, Error> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&self.path)?;
        if identity(&file)? != self.id {
            return Err(Error::Destination);
        }
        Ok(file)
    }

    pub(crate) fn publish_diagnostics(mut self, stamp: u128) -> Result<(), Error> {
        self.move_to(&format!("Kerwham-diagnostics-{stamp}.txt"), || false)
    }

    pub(crate) fn publish(self, cancelled: fn() -> bool) -> Result<(), Error> {
        self.publish_as("Kerwham-M0.mp4", cancelled)
    }

    pub(crate) fn publish_as(mut self, name: &str, cancelled: fn() -> bool) -> Result<(), Error> {
        if !name.starts_with("Kerwham-M0")
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
            || !(name.ends_with(".mp4") || name.ends_with(".m4a"))
        {
            return Err(Error::Destination);
        }
        self.move_to(name, cancelled)
    }

    /// Serialize one publication decision with the writer's cancellation gate.
    /// A collision can change only the suffix, never the verified input or folder.
    pub(crate) fn publish_replay(
        mut self,
        stamp: u128,
        job: &kerwham::Job,
    ) -> Result<String, Error> {
        let ext = match job.kind() {
            kerwham::Save::Video => "mp4",
            kerwham::Save::Audio(_) | kerwham::Save::SoundMix => "m4a",
        };
        for n in 0..32 {
            let name = format!("Kerwham-{stamp}-{}-{n}.{ext}", job.id());
            let result = self.move_to(&name, || {
                n == 0 && (crate::stop::cancelled() || !job.begin_publication())
            });
            match result {
                Ok(()) => return Ok(name),
                Err(Error::Move(e))
                    if n < 31
                        && [ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS]
                            .iter()
                            .any(|kind| e.code() == HRESULT::from_win32(kind.0)) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            }
        }
        Err(Error::Destination)
    }

    fn move_to(&mut self, name: &str, cancelled: impl FnOnce() -> bool) -> Result<(), Error> {
        drop(self.reopen()?);
        let from = wide(&self.path)?;
        let to = wide(&self.path.with_file_name(name))?;
        // This SeqCst check orders cancellation against the start of the move.
        // From here its result is final, including if Ctrl+C arrives in the call.
        if cancelled() {
            return Err(Error::Cancelled);
        }
        // SAFETY: live terminated sibling names. No replacement or copy flags.
        // This owner keeps the temp on failure until its cleanup guard runs.
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVE_FILE_FLAGS(0),
            )
        }
        .map_err(Error::Move)?;
        self.moved = true;
        Ok(())
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if !self.moved {
            let cleanup = self.reopen().and_then(|file| {
                drop(file);
                Ok(fs::remove_file(&self.path)?)
            });
            if cleanup.is_err() {
                let _ = std::io::Write::write_all(
                    &mut std::io::stderr(),
                    b"Kerwham temporary cleanup incomplete. Check the output folder.\n",
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserving_replay_space_does_not_pad_the_file() -> Result<(), Error> {
        let dir = std::env::temp_dir().join(format!("kerwham-allocation-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let (temp, mut file) = Temp::create_replay(&dir, 1024 * 1024)?;
        assert_eq!(file.metadata()?.len(), 0);
        file.write_all(b"payload")?;
        drop(file);
        assert_eq!(temp.reopen()?.metadata()?.len(), 7);
        drop(temp);
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn sharing_violation_at_the_move_preserves_the_original() -> Result<(), Error> {
        use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;
        let dir = std::env::temp_dir().join(format!("kerwham-blocked-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let original = dir.join("earlier.m4a");
        fs::write(&original, b"original")?;
        let (mut temp, file) = Temp::create(&dir)?;
        drop(file);
        let path = temp.path.clone();
        // Acquire a real handle denying delete sharing between the final
        // identity check and MoveFileExW. Unlock before the cleanup guard.
        let mut lock = None;
        let name = "Kerwham-12-1-0.m4a";
        let result = temp.move_to(name, || {
            lock = OpenOptions::new().read(true).share_mode(0).open(&path).ok();
            false
        });
        assert!(lock.is_some());
        drop(lock);
        assert!(
            matches!(result, Err(Error::Move(ref e))
            if e.code() == HRESULT::from_win32(ERROR_SHARING_VIOLATION.0)),
            "{result:?}"
        );
        drop(temp);
        assert!(!dir.join(name).try_exists()?);
        assert_eq!(fs::read(&original)?, b"original");
        fs::remove_file(original)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn cancel_and_collision_preserve_earlier_output() -> Result<(), Error> {
        let dir = std::env::temp_dir().join(format!("kerwham-publish-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let final_path = dir.join("Kerwham-M0.mp4");
        let (temp, file) = Temp::create(&dir)?;
        drop(file);
        assert!(matches!(temp.publish(|| true), Err(Error::Cancelled)));
        assert!(!final_path.try_exists()?);
        let (temp, mut file) = Temp::create(&dir)?;
        std::io::Write::write_all(&mut file, b"sentinel")?;
        drop(file);
        temp.publish(|| false)?;
        let (other, file) = Temp::create(&dir)?;
        drop(file);
        assert!(matches!(other.publish(|| false), Err(Error::Move(_))));
        assert_eq!(fs::read(&final_path)?, b"sentinel");
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_file(final_path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
