//! Folder budgets for local, completed media. The writer reserves one folder
//! only during an explicit save. There is no persistent lock or media index.
use super::{Error, output};
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows::{
    Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_DELETE_ON_CLOSE,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetDiskFreeSpaceExW,
    },
    core::PCWSTR,
};

pub(crate) const GIB: u64 = 1 << 30;
const LOCK: &str = ".kerwham-write.lock";

/// Open from the fixed drive root down. No component may be a junction or
/// renamed beneath the writer while its directory handles deny delete sharing.
pub(crate) struct Folder {
    path: PathBuf,
    _ancestors: Vec<File>,
}

impl Folder {
    pub(crate) fn pin(path: &Path) -> Result<Self, Error> {
        output::drive(path)?;
        let mut ancestors = Vec::new();
        for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let handle = OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES.0)
                .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(dir)?;
            let meta = handle.metadata()?;
            if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err(Error::Destination);
            }
            ancestors.push(handle);
        }
        Ok(Self {
            path: path.into(),
            _ancestors: ancestors,
        })
    }

    fn used(&self) -> Result<u64, Error> {
        // Windows directory entries supply metadata without following links.
        // Count logical sizes by completed name, including external exports.
        let mut bytes = 0_u64;
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(ext) = Path::new(&name).extension() else {
                continue;
            };
            if !["mp4", "m4a", "wav", "mp3"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
            {
                continue;
            }
            let meta = entry.metadata()?;
            if meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
                bytes = bytes.checked_add(meta.len()).ok_or(Error::Storage)?;
            }
        }
        Ok(bytes)
    }

    fn available(&self) -> Result<u64, Error> {
        let name = output::wide(&self.path)?;
        let mut available = 0;
        // SAFETY: Local, NUL-terminated directory string and exclusive u64
        // output remain valid through this synchronous call. No handle escapes.
        unsafe { GetDiskFreeSpaceExW(PCWSTR(name.as_ptr()), Some(&mut available), None, None)? };
        Ok(available)
    }
}

/// On-demand settings scan. A failed scan must never be displayed as zero.
pub(crate) fn usage(dir: &Path) -> Result<u64, Error> {
    Folder::pin(dir)?.used()
}

/// A process-independent, nonwaiting writer slot. CREATE_NEW never opens or
/// removes someone else's file. Windows removes our marker on handle close,
/// including on worker failure or process termination.
pub(crate) struct Reservation {
    _lock: File,
    folder: Folder,
    limit: Option<u64>,
}

impl Reservation {
    pub(crate) fn acquire(dir: &Path, limit: Option<u64>, payload: u64) -> Result<Self, Error> {
        let folder = Folder::pin(dir)?;
        let lock = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(dir.join(LOCK))
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => Error::Storage,
                _ => error.into(),
            })?;
        let slot = Self {
            _lock: lock,
            folder,
            limit,
        };
        // The packet bytes are a lower bound. Reserve the whole writer slot
        // instead of guessing MP4 overhead and refusing an exact fit.
        slot.check(payload, payload, limit)?;
        Ok(slot)
    }

    fn check(&self, charge: u64, free_needed: u64, limit: Option<u64>) -> Result<(), Error> {
        if let Some(max) = limit
            && self
                .folder
                .used()?
                .checked_add(charge)
                .is_none_or(|sum| sum > max)
        {
            return Err(Error::Storage);
        }
        if self.folder.available()? < free_needed {
            return Err(Error::Storage);
        }
        Ok(())
    }

    /// The closed, verified sibling already occupies its bytes. Recheck the
    /// actual muxed size and external changes, refusing a full volume without
    /// charging for a second copy on the same-volume rename.
    pub(crate) fn check_final(&self, bytes: u64) -> Result<(), Error> {
        self.check_current(bytes, self.limit)
    }

    /// A second process can lower the budget during an editor export.
    pub(crate) fn check_current(&self, bytes: u64, limit: Option<u64>) -> Result<(), Error> {
        self.check(bytes, 1, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_counts_completed_media_and_distinguishes_errors_from_empty() -> Result<(), Error> {
        let dir = std::env::temp_dir().join(format!("kerwham-usage-{}", std::process::id()));
        assert!(usage(&dir).is_err());
        fs::create_dir(&dir)?;
        assert_eq!(usage(&dir)?, 0);
        let nested = dir.join("directory.mp4");
        fs::create_dir(&nested)?;
        let names = [
            "α.MP4",
            "audio.m4a",
            "song.WaV",
            "export.Mp3",
            "other.mp4.part",
            "text.txt",
        ];
        for name in names {
            fs::write(dir.join(name), [42; 3])?;
        }
        assert_eq!(usage(&dir)?, 12);
        for name in names {
            fs::remove_file(dir.join(name))?;
        }
        fs::remove_dir(nested)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn rescan_detects_external_changes_and_preserves_existing_files() -> Result<(), Error> {
        let dir = std::env::temp_dir().join(format!("kerwham-rescan-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let original = dir.join("original.mp4");
        fs::write(&original, [1; 8])?;
        assert!(Reservation::acquire(&dir, Some(7), 1).is_err());
        assert!(Reservation::acquire(&dir, Some(u64::MAX), u64::MAX).is_err());
        assert!(Reservation::acquire(&dir, None, u64::MAX).is_err());
        let slot = Reservation::acquire(&dir, Some(10), 2)?;
        slot.check_final(2)?;
        assert!(matches!(
            slot.check_current(2, Some(9)),
            Err(Error::Storage)
        ));
        let external = dir.join("external.mp3");
        fs::write(&external, [7])?;
        assert!(matches!(slot.check_final(2), Err(Error::Storage)));
        drop(slot);
        assert!(!dir.join(LOCK).try_exists()?);
        // An unrelated existing hard link under the marker name must survive.
        fs::hard_link(&original, dir.join(LOCK))?;
        assert!(Reservation::acquire(&dir, None, 1).is_err());
        assert_eq!(fs::read(dir.join(LOCK))?, [1; 8]);
        fs::remove_file(dir.join(LOCK))?;
        assert_eq!(fs::read(original.clone())?, [1; 8]);
        fs::remove_file(original)?;
        fs::remove_file(external)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn competing_process_cannot_reserve_the_same_folder() -> Result<(), Error> {
        const CHILD: &str = "KERWHAM_RESERVATION_CHILD";
        if std::env::var_os(CHILD).is_some() {
            assert!(Reservation::acquire(&std::env::current_dir()?, None, 1).is_err());
            return Ok(());
        }
        let dir = std::env::temp_dir().join(format!("kerwham-reserve-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let slot = Reservation::acquire(&dir, Some(GIB), 1)?;
        let child = std::process::Command::new(std::env::current_exe()?)
            .current_dir(&dir)
            .env(CHILD, "1")
            .arg("storage::tests::competing_process_cannot_reserve_the_same_folder")
            .status()?;
        assert!(child.success());
        drop(slot);
        drop(Reservation::acquire(&dir, None, 1)?);
        fs::remove_dir(dir)?;
        Ok(())
    }
}
