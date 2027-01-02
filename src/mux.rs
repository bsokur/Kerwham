//! Single-owner MP4/M4A writer and post-capture decoder for the pinned FFmpeg SDK.
//! Only compressed bytes cross this boundary. AVIO borrows the local Windows
//! file handle for synchronous calls and never interprets filenames as URLs.
use crate::settings::ClipVerification;
use std::{
    ffi::c_void,
    fmt,
    fs::File,
    io,
    os::windows::io::{AsRawHandle, IntoRawHandle, RawHandle},
    ptr::{self, NonNull},
    time::{Duration, Instant},
};

// Must agree with mux.c. The two derived tracks never share a file.
pub(crate) const PLAYBACK_MIX: u32 = kerwham::Source::ALL.len() as u32;
pub(crate) const SOUND_MIX: u32 = PLAYBACK_MIX + 1;
pub(crate) const AUDIO_LIMIT: usize = kerwham::Source::ALL.len() + 1;

/// MP4 uses an optional playback mix followed by originals in source order.
/// M4A carries one original or a single dedicated sound mix.
/// The verifier expects these exact raw AAC units and offsets at 48 kHz.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Audio {
    pub(crate) source: u32,
    pub(crate) start_sample: u32,
    pub(crate) units: u32,
    asc: [u8; 2],
    // "Auto 1 - " plus up to 80 UTF-8 bytes and a terminator.
    label: [u8; 90],
}

const _: () = assert!(size_of::<Audio>() == 104 && PLAYBACK_MIX == 5);

impl Audio {
    pub(crate) fn new(
        source: u32,
        label: &str,
        start_sample: u32,
        units: u32,
        asc: [u8; 2],
    ) -> Result<Self, Error> {
        let id = match label {
            "Playback Mix" => PLAYBACK_MIX,
            "Sound Mix" => SOUND_MIX,
            _ => kerwham::Source::from_label(label).ok_or(Error::InvalidLabel)? as u32,
        };
        let mut handler = [0; 90];
        if id != source || label.len() >= handler.len() || label.contains('\0') {
            return Err(Error::InvalidLabel);
        }
        handler[..label.len()].copy_from_slice(label.as_bytes());
        Ok(Self {
            source,
            start_sample,
            units,
            asc,
            label: handler,
        })
    }
}

fn track_count(tracks: &[Audio]) -> Result<u32, Error> {
    if tracks.len() > AUDIO_LIMIT {
        return Err(Error::InvalidSize);
    }
    u32::try_from(tracks.len()).map_err(|_| Error::InvalidSize)
}

unsafe extern "C" {
    fn kw_open(
        file: RawHandle,
        avcc: *const u8,
        size: i32,
        audio: *const Audio,
        tracks: u32,
        replay: i32,
        width: i32,
        height: i32,
        out: *mut *mut c_void,
    ) -> i32;
    fn kw_write(
        mux: *mut c_void,
        stream: u32,
        bytes: *const u8,
        size: i32,
        pts: i64,
        duration: i64,
        idr: i32,
    ) -> i32;
    #[cfg(test)]
    fn kw_test_packet_reuse() -> i32;
    fn kw_finish(mux: *mut c_void) -> i32;
    fn kw_free(mux: *mut c_void);
    fn kw_verify(
        file: RawHandle,
        count: u32,
        audio: *const Audio,
        tracks: u32,
        stage: *mut u32,
        expected_ticks: i64,
        width: i32,
        height: i32,
        job: *const c_void,
        cancelled: Option<unsafe extern "C" fn(*const c_void) -> i32>,
        fast: i32,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CloseHandle(handle: RawHandle) -> i32;
}

#[derive(Debug)]
pub(crate) enum Error {
    Native(&'static str, i32),
    InvalidSize,
    InvalidLabel,
    File(&'static str, io::Error),
}

// Paired with the AVERROR assertions in mux.c.
const NO_SPACE: i32 = -28;
const ACCESS_DENIED: i32 = -13;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Native(stage, NO_SPACE) => write!(
                f,
                "{stage} failed. Disk full. Free space or choose another folder"
            ),
            Self::Native(stage, ACCESS_DENIED) => {
                write!(f, "{stage} failed. Choose a folder with write access")
            }
            Self::Native(stage, code) => write!(f, "{stage} failed (FFmpeg {code})"),
            Self::InvalidSize => f.write_str("invalid media size or track count"),
            Self::InvalidLabel => f.write_str("invalid or mismatched audio track label"),
            Self::File(stage, cause) => write!(f, "{stage} failed ({cause})"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::File(_, source) => Some(source),
            Self::Native(..) | Self::InvalidSize | Self::InvalidLabel => None,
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
    #[cfg(test)]
    pub(crate) fn simulate_full_disk(&mut self) {
        unsafe extern "C" {
            fn kw_test_disk_full(mux: *mut c_void);
        }
        // SAFETY: this unique test context owns its live AVIO callback table.
        // The replacement reports a write error and retains no Rust pointers.
        unsafe { kw_test_disk_full(self.context.0.as_ptr()) };
    }

    /// Begin one synchronous file. An empty AVC configuration selects a
    /// single-track M4A. Otherwise add the AAC tracks after the AVC stream.
    pub(crate) fn new(file: File, avcc: &[u8], audio: &[Audio]) -> Result<Self, Error> {
        Self::open(file, avcc, audio, None)
    }

    /// Replay uses a movie timescale exact for both 100 ns ticks and 48 kHz audio.
    pub(crate) fn replay(
        file: File,
        avcc: &[u8],
        audio: &[Audio],
        dimensions: [u16; 2],
    ) -> Result<Self, Error> {
        Self::open(file, avcc, audio, Some(dimensions))
    }

    fn open(
        file: File,
        avcc: &[u8],
        audio: &[Audio],
        replay: Option<[u16; 2]>,
    ) -> Result<Self, Error> {
        let [width, height] = replay.unwrap_or([1920, 1080]);
        let size = i32::try_from(avcc.len()).map_err(|_| Error::InvalidSize)?;
        let n = track_count(audio)?;
        let mut raw = ptr::null_mut();
        // SAFETY: Both slices cover the given lengths. C copies configuration
        // before returning, never dereferencing empty slices. raw is
        // writable and unique. Only the borrowed handle remains in the context.
        let code = unsafe {
            kw_open(
                file.as_raw_handle(),
                avcc.as_ptr(),
                size,
                audio.as_ptr(),
                n,
                replay.is_some().into(),
                width.into(),
                height.into(),
                &mut raw,
            )
        };
        check("container header", code)?;
        let context =
            Context(NonNull::new(raw).ok_or(Error::Native("container allocation", code))?);
        Ok(Self { context, file })
    }

    /// Append an AVCC sample or raw AAC unit in DTS order. PTS equals DTS.
    /// Both times use 100 ns ticks relative to the common output origin.
    pub(crate) fn write(
        &mut self,
        stream: u32,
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
                stream,
                packet.as_ptr(),
                size,
                pts,
                duration,
                idr.into(),
            )
        };
        check("media packet", code)
    }

    /// Finalize and flush, retire FFmpeg, sync and check the handle close.
    /// Report the time spent waiting for the OS to flush this file.
    pub(crate) fn finish(self) -> Result<Duration, Error> {
        // SAFETY: self is consumed. The live context and file are exclusive,
        // and this is the sole trailer attempt before context destruction.
        let code = unsafe { kw_finish(self.context.0.as_ptr()) };
        drop(self.context);
        check("container trailer or flush", code)?;
        let start = Instant::now();
        self.file.sync_all().map_err(|e| Error::File("sync", e))?;
        let sync = start.elapsed();
        close(self.file)?;
        Ok(sync)
    }
}

/// Verify exact AAC track order, sample offsets, count and decode. A nonzero
/// video count also requires AVC duration, IDRs, decode and seeks at 15 and 29 s.
/// This runs after capture. CPU decoding checks the encoded file only.
pub(crate) fn verify(file: File, expected_packets: u32, audio: &[Audio]) -> Result<(), Error> {
    check_output(file, expected_packets, audio, None)
}

/// Both policies inspect every video packet, decode AAC and test seeking.
/// Fast limits sequential video decoding to independently decodable frames.
pub(crate) fn verify_replay(
    file: File,
    expected_packets: u32,
    audio: &[Audio],
    job: &kerwham::Job,
    verification: ClipVerification,
) -> Result<(), Error> {
    check_output(file, expected_packets, audio, Some((job, verification)))
}

unsafe extern "C" fn cancelled(job: *const c_void) -> i32 {
    // SAFETY: only installed alongside the matching shared Job reference
    // for the duration of kw_verify. Both checks are non-panicking atomic loads.
    let job = unsafe { &*job.cast::<kerwham::Job>() };
    (crate::stop::cancelled() || job.cancelled()).into()
}

fn check_output(
    file: File,
    expected_packets: u32,
    audio: &[Audio],
    replay: Option<(&kerwham::Job, ClipVerification)>,
) -> Result<(), Error> {
    let n = track_count(audio)?;
    let mut stage = 0;
    let fast = matches!(replay, Some((_, ClipVerification::Fast)));
    let job = replay.map(|(job, _)| job);
    let [width, height] = job.map_or([1920, 1080], |j| j.format().size());
    // SAFETY: this thread owns the file and stage output. The audio
    // slice and optional job reference stay valid throughout this call.
    // C invokes the poll synchronously, retains no pointer and
    // releases all decoder, demuxer and AVIO state before returning.
    let code = unsafe {
        kw_verify(
            file.as_raw_handle(),
            expected_packets,
            audio.as_ptr(),
            n,
            &mut stage,
            job.map_or(0, |j| j.range().ticks()),
            width.into(),
            height.into(),
            job.map_or(ptr::null(), |j| ptr::from_ref(j).cast()),
            job.map(|_| cancelled as unsafe extern "C" fn(*const c_void) -> i32),
            fast.into(),
        )
    };
    let action = match stage {
        1 if fast => "H.264 packet timing or keyframe decode",
        1 => "full H.264 decode or timing",
        2 => "middle seek and decode",
        3 => "end seek and decode",
        4 => "AAC metadata, timing or decode",
        _ => "container metadata",
    };
    check(action, code)?;
    close(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs::OpenOptions, os::windows::fs::OpenOptionsExt, process};

    #[test]
    fn malformed_header_and_empty_output_are_rejected_and_closed() -> Result<(), crate::Error> {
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
            Mux::new(create()?, &[1, 2], &[]),
            Err(Error::Native("container header", _))
        ));
        let mix = audio(PLAYBACK_MIX, "Playback Mix")?;
        let sound = audio(SOUND_MIX, "Sound Mix")?;
        // 300 seconds at 48 kHz holds 14,062 complete 1,024-sample packets.
        // Audio-only files never get the video keyframe allowance.
        let excessive = Audio {
            units: 14_063,
            ..sound
        };
        assert!(matches!(
            Mux::replay(create()?, &[], &[excessive], [1920, 1080]),
            Err(Error::Native("container header", _))
        ));
        let game = audio(0, "Game")?;
        let mic = audio(1, "Microphone")?;
        let app = audio(4, "App 2 - Talks.exe")?;
        for invalid in [&[mix][..], &[sound, game], &[sound, sound]] {
            assert!(matches!(
                Mux::new(create()?, &[], invalid),
                Err(Error::Native("container header", _))
            ));
        }
        let avcc = [
            1, 100, 0, 42, 255, 225, 0, 5, 103, 100, 0, 42, 128, 1, 0, 2, 104, 192,
        ];
        // Exercise the C boundary directly, independently of Rust admission.
        for size in [[1366, 768], [2560, 1440], [3440, 1440], [3840, 2160]] {
            drop(Mux::replay(create()?, &avcc, &[], size)?);
        }
        for size in [[0, 2], [1281, 720], [1280, 719], [3842, 720], [1280, 2162]] {
            assert!(matches!(
                Mux::replay(create()?, &avcc, &[], size),
                Err(Error::Native("container header", _))
            ));
        }
        for invalid in [
            &[mix][..],
            &[sound],
            &[sound, game],
            &[mix, game, sound],
            &[game, mix, mic],
            &[mix, mix, game],
            &[mix, mic, game],
            &[mix, game, mic, mic],
            &[app, app],
            &[app, mic],
            &[Audio {
                label: [b'x'; 90],
                ..app
            }],
        ] {
            assert!(matches!(
                Mux::replay(create()?, &avcc, invalid, [1920, 1080]),
                Err(Error::Native("container header", _))
            ));
        }
        assert!(matches!(
            verify(create()?, 1, &[]),
            Err(Error::Native("container metadata", _))
        ));
        assert!(!path.try_exists()?);
        Ok(())
    }

    fn audio(source: u32, label: &str) -> Result<Audio, Error> {
        Audio::new(source, label, 0, 2, [0x11, 0x90])
    }

    #[test]
    fn application_handlers_are_bounded_and_match_the_source() -> Result<(), Error> {
        let auto = audio(2, &format!("Auto 1 - {}.exe", "é".repeat(38)))?;
        assert_eq!(auto.label[89], 0);
        audio(3, "Auto 2 - chrome.exe")?;
        audio(4, "Auto 3 - Editor.exe")?;
        let app = audio(3, &format!("App 1 - {}.exe", "é".repeat(38)))?;
        assert_eq!(app.label[88], 0);
        assert!(track_count(&[app; AUDIO_LIMIT + 1]).is_err());
        for invalid in [
            "Discord",
            "Playback Mix",
            "Sound Mix",
            "App 1 - a\0b.exe",
            "App 1 - ../other.exe",
            "App 2 - other.exe",
            "Auto 1 - other.exe",
            "Auto 2 - other\u{202e}.exe",
            "Auto 4 - other.exe",
            &format!("App 1 - {}.exe", "é".repeat(39)),
        ] {
            assert!(matches!(audio(3, invalid), Err(Error::InvalidLabel)));
        }
        Ok(())
    }
    // One stereo AAC-LC silence unit from the pinned SDK's anullsrc fixture.
    const SILENCE: &[u8] = &[0x21, 0x10, 0, 0, 0, 0x1c];

    #[test]
    fn read_only_windows_handle_rejects_container_writes() -> Result<(), crate::Error> {
        let dir = env::temp_dir().join(format!("kerwham-denied-{}", process::id()));
        std::fs::create_dir(&dir)?;
        let (temp, file) = crate::output::Temp::create(&dir)?;
        drop(file);
        // Use the verifier's read-only handle to make the actual WriteFile
        // call fail. AVIO may buffer writes until the packet or trailer.
        let file = temp.reopen()?;
        let result =
            Mux::replay(file, &[], &[audio(1, "Microphone")?], [1280, 720]).and_then(|mut mux| {
                mux.write(0, SILENCE, 0, 213333, true)?;
                mux.write(0, SILENCE, 213333, 213334, true)?;
                mux.finish()
            });
        assert!(
            matches!(result, Err(Error::Native(_, ACCESS_DENIED))),
            "{result:?}"
        );
        assert_eq!(temp.reopen()?.metadata()?.len(), 0);
        drop(temp);
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn packet_reuse_restores_padding_and_respects_shared_references() {
        // SAFETY: uses only private synthetic packets allocated and freed
        // within the synchronous call, with no callback or borrowed inputs.
        assert_eq!(unsafe { kw_test_packet_reuse() }, 1);
    }

    #[test]
    fn m4a_checks_label_count_and_trailer_before_publication() -> Result<(), crate::Error> {
        use crate::output::Temp;
        let dir = env::temp_dir().join(format!("kerwham-audio-{}", process::id()));
        std::fs::create_dir(&dir)?;
        let mic = audio(1, "Microphone")?;
        for fail in [true, false] {
            let (temp, file) = Temp::create(&dir)?;
            let mut mux = Mux::new(file, &[], &[mic])?;
            mux.write(0, SILENCE, 0, 213333, true)?;
            mux.write(0, SILENCE, 213333, 213334, true)?;
            if fail {
                mux.simulate_full_disk();
                assert!(matches!(
                    mux.finish(),
                    Err(Error::Native("container trailer or flush", NO_SPACE))
                ));
            } else {
                mux.finish()?;
                verify(temp.reopen()?, 0, &[mic])?;
                for wrong in [audio(0, "Game")?, Audio { units: 1, ..mic }] {
                    assert!(verify(temp.reopen()?, 0, &[wrong]).is_err());
                }
            }
            drop(temp);
            assert_eq!(std::fs::read_dir(&dir)?.count(), 0);
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
