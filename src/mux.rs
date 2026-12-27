//! Single-owner MP4 writer and post-capture decoder for the pinned FFmpeg SDK.
//! Only compressed bytes cross this boundary. AVIO borrows the local Windows
//! file handle for synchronous calls and never interprets filenames as URLs.
use std::{
    ffi::c_void,
    fmt,
    fs::File,
    io,
    os::windows::io::{AsRawHandle, IntoRawHandle, RawHandle},
    ptr::{self, NonNull},
};

unsafe extern "C" {
    fn kw_open(file: RawHandle, avcc: *const u8, size: i32, out: *mut *mut c_void) -> i32;
    fn kw_write(
        mux: *mut c_void,
        bytes: *const u8,
        size: i32,
        pts: i64,
        duration: i64,
        idr: i32,
    ) -> i32;
    fn kw_finish(mux: *mut c_void) -> i32;
    fn kw_free(mux: *mut c_void);
    fn kw_verify(file: RawHandle, count: u32, stage: *mut u32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CloseHandle(handle: RawHandle) -> i32;
}

#[derive(Debug)]
pub(crate) enum Error {
    Native(&'static str, i32),
    InvalidSize,
    File(&'static str, io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Native(stage, code) => write!(f, "{stage} failed (FFmpeg {code})"),
            Self::InvalidSize => f.write_str("invalid H.264 data size"),
            Self::File(stage, cause) => write!(f, "{stage} failed ({cause})"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::File(_, source) => Some(source),
            Self::Native(..) | Self::InvalidSize => None,
        }
    }
}

fn check(stage: &'static str, code: i32) -> Result<(), Error> {
    if code < 0 {
        Err(Error::Native(stage, code))
    } else {
        Ok(())
    }
}

fn close(file: File) -> Result<(), Error> {
    // SAFETY: File transfers the sole live kernel handle. Native I/O is over,
    // so no borrower or destructor will use it again after this one close.
    if unsafe { CloseHandle(file.into_raw_handle()) } == 0 {
        Err(Error::File("close", io::Error::last_os_error()))
    } else {
        Ok(())
    }
}

struct Context(NonNull<c_void>);

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: kw_open transferred this context once. Its file remains live
        // and all synchronous FFmpeg calls have returned on this writer thread.
        unsafe { kw_free(self.0.as_ptr()) };
    }
}

/// Opaque context is neither Send nor Sync. Field drop order retires the
/// context before the file even if the writer is abandoned without finishing.
pub(crate) struct Mux {
    context: Context,
    file: File,
}

impl Mux {
    /// Begin one stream using AVCDecoderConfigurationRecord and a new local
    /// synchronous file. On failure both the context and file are released.
    pub(crate) fn new(file: File, avcc: &[u8]) -> Result<Self, Error> {
        let size = i32::try_from(avcc.len()).map_err(|_| Error::InvalidSize)?;
        let mut raw = ptr::null_mut();
        // SAFETY: avcc covers size bytes and is copied before return. raw is
        // writable and unique. Only the borrowed handle remains in the context.
        let code = unsafe { kw_open(file.as_raw_handle(), avcc.as_ptr(), size, &mut raw) };
        check("MP4 header", code)?;
        let context = Context(NonNull::new(raw).ok_or(Error::Native("MP4 allocation", code))?);
        Ok(Self { context, file })
    }

    /// Append one length-prefixed access unit. PTS equals DTS. Both time
    /// arguments are 100 ns ticks relative to the first IDR.
    pub(crate) fn write(
        &mut self,
        packet: &[u8],
        pts: i64,
        duration: i64,
        idr: bool,
    ) -> Result<(), Error> {
        let size = i32::try_from(packet.len()).map_err(|_| Error::InvalidSize)?;
        // SAFETY: exclusive access to a live context. C copies size bytes
        // from packet before returning and retains no Rust references.
        let code = unsafe {
            kw_write(
                self.context.0.as_ptr(),
                packet.as_ptr(),
                size,
                pts,
                duration,
                idr.into(),
            )
        };
        check("MP4 packet", code)
    }

    /// Finalize and flush, retire FFmpeg, sync and check the handle close.
    pub(crate) fn finish(self) -> Result<(), Error> {
        // SAFETY: self is consumed. The live context and file are exclusive,
        // and this is the sole trailer attempt before context destruction.
        let code = unsafe { kw_finish(self.context.0.as_ptr()) };
        drop(self.context);
        check("MP4 trailer or flush", code)?;
        self.file.sync_all().map_err(|e| Error::File("sync", e))?;
        close(self.file)
    }
}

/// Reopen the finished job through its supplied read handle. Verify one video
/// track, exact sample count, duration, IDRs, decode and seeks at 15 and 29 s.
/// This runs after capture. CPU decoding checks the encoded file only.
pub(crate) fn verify(file: File, expected_packets: u32) -> Result<(), Error> {
    let mut stage = 0;
    // SAFETY: this thread owns the file and stage output. The verifier
    // releases all decoder, demuxer and AVIO state before returning.
    let code = unsafe { kw_verify(file.as_raw_handle(), expected_packets, &mut stage) };
    let action = match stage {
        1 => "full H.264 decode or timing",
        2 => "15 s seek and decode",
        3 => "29 s seek and decode",
        _ => "MP4 metadata",
    };
    check(action, code)?;
    close(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs::OpenOptions, os::windows::fs::OpenOptionsExt, process};

    #[test]
    fn malformed_header_and_empty_output_are_rejected_and_closed() -> io::Result<()> {
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let path = env::temp_dir().join(format!("kerwham-mux-{}.tmp", process::id()));
        let create = || {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
                .open(&path)
        };
        assert!(matches!(
            Mux::new(create()?, &[1, 2]),
            Err(Error::Native("MP4 header", _))
        ));
        assert!(matches!(
            verify(create()?, 1),
            Err(Error::Native("MP4 metadata", _))
        ));
        assert!(!path.try_exists()?);
        Ok(())
    }
}
