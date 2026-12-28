//! Pin the reviewed CLI and shared libraries on first use. Keep read leases
//! until editor exit so a later tool launch cannot silently use an update.
use super::{Error, Result, gallery};
use crate::media_tools::{FILES, digest};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::OnceLock,
};

const SDK_ERROR: Error = Error::Invalid(
    "Cannot verify the media tools. Restore the complete Kerwham folder on a local drive.",
);

struct Runtime {
    bin: PathBuf,
    _files: Vec<File>,
    _folder: gallery::Folder,
}

impl Runtime {
    fn pin(bin: &Path) -> Result<Self> {
        // Deny renames of the directory chain while Windows reopens the
        // verified helpers by name. Reject junctions and linked files.
        let folder = gallery::open_folder(bin).map_err(|_| SDK_ERROR)?;
        let mut files = Vec::with_capacity(FILES.len());
        for &(name, expected) in FILES {
            let file = gallery::read_only(&bin.join(name)).map_err(|_| SDK_ERROR)?;
            gallery::identity(&file).map_err(|_| SDK_ERROR)?;
            if !file.metadata()?.is_file() || digest(&file)? != expected {
                return Err(SDK_ERROR);
            }
            files.push(file);
        }
        Ok(Self {
            bin: bin.to_owned(),
            _files: files,
            _folder: folder,
        })
    }
}

pub(super) fn verified_bin() -> Result<&'static Path> {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    if let Some(runtime) = RUNTIME.get() {
        return Ok(&runtime.bin);
    }
    // Cargo puts tests below the profile directory. Only tests receive the
    // staged directory at compile time. The editor uses its own location.
    #[cfg(test)]
    let bin = Path::new(env!("KERWHAM_TOOLS"));
    #[cfg(not(test))]
    let exe = std::env::current_exe()?;
    #[cfg(not(test))]
    let bin = exe.parent().ok_or(SDK_ERROR)?;
    let runtime = Runtime::pin(bin)?;
    Ok(&RUNTIME.get_or_init(|| runtime).bin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn missing_or_corrupt_siblings_do_not_fall_back_to_the_sdk() -> Result<()> {
        assert!(Runtime::pin(Path::new(".")).is_err());
        let dir = std::env::temp_dir().join(format!("Kerwham portable {}", std::process::id()));
        fs::create_dir(&dir)?;
        assert!(Runtime::pin(&dir).is_err());
        let first = dir.join(FILES[0].0);
        fs::write(&first, b"invalid")?;
        assert!(Runtime::pin(&dir).is_err());
        fs::remove_file(first)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn staged_helpers_are_verified_and_leased() -> Result<()> {
        let bin = verified_bin()?;
        assert_eq!(bin, Path::new(env!("KERWHAM_TOOLS")));
        for &(name, _) in FILES {
            assert!(File::options().write(true).open(bin.join(name)).is_err());
        }
        Ok(())
    }
}
