//! Pin the reviewed CLI and shared libraries on first use. Keep read leases
//! until editor exit so a later tool launch cannot silently use an update.
use super::{Error, Result};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::OnceLock,
};
use windows::Win32::{
    Security::Cryptography::*,
    Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
};

pub(super) fn bin() -> &'static Path {
    Path::new(env!("KERWHAM_TOOLS"))
}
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
        "ffplay.exe",
        "A0D1A59EA8C616E18CA496969B4CB18F596C3079561BDAF7C936420CCFCB3152",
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
const SDK_ERROR: Error =
    Error::Invalid("Check the FFmpeg 9.1 full-shared SDK used for this build.");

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

pub(super) fn check() -> Result<()> {
    static PINS: OnceLock<Vec<File>> = OnceLock::new();
    if PINS.get().is_some() {
        return Ok(());
    }
    let mut pins = Vec::new();
    for &(name, expected) in FILES {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(bin().join(name))
            .map_err(|_| SDK_ERROR)?;
        if !file.metadata()?.is_file() || digest(&file)? != expected {
            return Err(SDK_ERROR);
        }
        pins.push(file);
    }
    let _ = PINS.set(pins);
    Ok(())
}
