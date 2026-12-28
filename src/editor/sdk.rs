//! Pin the reviewed CLI and shared libraries on first use. Keep read leases
//! until editor exit so a later tool launch cannot silently use an update.
use super::{Error, Result, gallery};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use windows::Win32::Security::Cryptography::*;

const FILES: &[(&str, &str)] = &[
    (
        "avcodec-63.dll",
        "681867C13355A458BFED0CD0308811947DBF7C0966980DA8BF6FC1D8E3BB3C12",
    ),
    (
        "avdevice-63.dll",
        "37B6E1E1D24644C161CFB3F4FA960EE83F04D826403EDFD3905A5DC8B76DAA16",
    ),
    (
        "avfilter-12.dll",
        "D7A6EFC95A3299DAD4B1C1F46F45CF0A411864DF1C77F9E5845601B5835EDA10",
    ),
    (
        "avformat-63.dll",
        "CB0B375E21AC951F459AB6A537E9650C8F564C6CA2800604B954A8D33A3092A8",
    ),
    (
        "avutil-61.dll",
        "9F1310551040599FF02FFAC0BFB8DFD64C39A418BF88FB4A023605169DA9A36A",
    ),
    (
        "ffmpeg.exe",
        "D412D9E0370B8555F4A706442108761C11D9C874AB2881F35B27E653FD1C607E",
    ),
    (
        "ffprobe.exe",
        "C7732950F4A99F15E42E076A5490D5E0A2874C0648EE4AB95336CD378C03F86F",
    ),
    (
        "swresample-7.dll",
        "CB84FAA87156CB6BED9EAF808057F26BFA075728488AF498876ECC1D6A861847",
    ),
    (
        "swscale-10.dll",
        "65FDC78731A5F1CC3EEAAC2AA16623CA4BC922731C0ADD73B95AEE23A57D2B5C",
    ),
];
const SDK_ERROR: Error = Error::Invalid(
    "Cannot verify the media tools. Restore the complete Kerwham folder on a local drive.",
);

struct Hash(BCRYPT_HASH_HANDLE);
impl Drop for Hash {
    fn drop(&mut self) {
        // SAFETY: unique CNG object, released exactly once after hashing.
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}

fn digest(mut file: &File) -> Result<String> {
    let mut handle = BCRYPT_HASH_HANDLE::default();
    // SAFETY: the SHA-256 pseudo-handle is immutable. CNG owns the internal
    // buffer until DestroyHash and borrows each slice for its call only.
    unsafe {
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &raw mut handle, None, None, 0).ok()?;
    }
    let hash = Hash(handle);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        // SAFETY: bounded borrowed chunk, the hash is live and thread-local.
        unsafe {
            BCryptHashData(hash.0, &buf[..read], 0).ok()?;
        }
    }
    let mut result = [0u8; 32];
    // SAFETY: unique 32-byte SHA-256 output and a live unfinalized hash.
    unsafe {
        BCryptFinishHash(hash.0, &mut result, 0).ok()?;
    }
    Ok(result.iter().map(|b| format!("{b:02X}")).collect())
}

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
