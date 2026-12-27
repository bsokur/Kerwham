//! Process-tree and explicit microphone WASAPI capture. Initialize the MTA on
//! the owner thread first. Drop all inputs there before uninitializing COM.

use std::{
    ffi::c_void,
    fmt,
    io::Write,
    ptr::{self, NonNull},
};
use windows::core::{Error as Native, HRESULT};

#[cfg(test)]
thread_local! {
    // A one-shot failure on the capture MTA. Never changes the device.
    pub(crate) static INVALIDATE_NEXT_POLL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[cfg(test)]
pub(crate) const DEVICE_INVALIDATED: i32 = 0x8889_0004u32 as i32; // AUDCLNT_E_DEVICE_INVALIDATED

#[derive(Debug)]
pub(crate) enum Error {
    Native(&'static str, Native),
    Invalid(&'static str),
    Discontinuity,
    Clock,
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Native(_, cause) = self {
            Some(cause)
        } else {
            None
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Native(stage, err) => write!(f, "WASAPI {stage} failed ({:#010X})", err.code().0),
            Self::Invalid(reason) => write!(f, "WASAPI rejected {reason}"),
            Self::Discontinuity => f.write_str("WASAPI input lost continuity"),
            Self::Clock => f.write_str("WASAPI packet timestamp unavailable"),
        }
    }
}

fn check(stage: &'static str, status: i32) -> Result<(), Error> {
    HRESULT(status)
        .ok()
        .map_err(|err| Error::Native(stage, err))
}

#[derive(Clone)]
#[repr(C)]
struct Endpoint {
    id: [u16; 1024],
    name: [u16; 512],
}

unsafe extern "C" {
    fn kw_mics(results: *mut Endpoint, capacity: u32, count: *mut u32, only_default: bool) -> i32;
    fn kw_audio_open(pid: u32, id: *const u16, out: *mut *mut c_void) -> i32;
    fn kw_audio_start(input: *mut c_void) -> i32;
    fn kw_audio_poll(
        input: *mut c_void,
        pcm: *mut i16,
        capacity: u32,
        time: *mut u64,
        frames: *mut u32,
        flags: *mut u32,
    ) -> i32;
    fn kw_audio_close(input: *mut c_void) -> i32;
}

fn text(data: &[u16]) -> Result<String, Error> {
    let end = data
        .iter()
        .position(|&v| v == 0)
        .filter(|&n| n > 0)
        .ok_or(Error::Invalid("missing endpoint metadata"))?;
    String::from_utf16(&data[..end]).map_err(|_| Error::Invalid("invalid endpoint text"))
}

fn devices(only_default: bool) -> Result<Vec<(String, String)>, Error> {
    let capacity = if only_default { 1 } else { 64 };
    let mut list = vec![
        Endpoint {
            id: [0; 1024],
            name: [0; 512]
        };
        capacity
    ];
    let mut count = 0;
    // SAFETY: Endpoint matches the C++ pair of inline UTF-16 arrays. The MTA
    // call borrows initialized, disjoint output buffers only until return.
    let status = unsafe { kw_mics(list.as_mut_ptr(), capacity as u32, &mut count, only_default) };
    check("microphone enumeration", status)?;
    list.get(..count as usize)
        .ok_or(Error::Invalid("endpoint count"))?
        .iter()
        .map(|ep| {
            let label = text(&ep.name)?.replace(char::is_control, " ");
            Ok((text(&ep.id)?, label))
        })
        .collect()
}

/// Return private IDs with display names. Enumeration does not start recording.
pub(crate) fn microphones() -> Result<Vec<(String, String)>, Error> {
    devices(false)
}

#[cfg(test)]
pub(crate) fn default_microphone() -> Result<String, Error> {
    devices(true)?
        .pop()
        .map(|(id, _)| id)
        .ok_or(Error::Invalid("unavailable default microphone"))
}

/// A unique thread-bound WASAPI owner. NonNull prevents Send and Sync.
pub(crate) struct Input {
    handle: NonNull<c_void>,
    first: bool,
}

impl Input {
    /// The coordinator must check the selected process identity before and
    /// after activation. Only its tree is included, never device loopback.
    pub(crate) fn process(pid: u32) -> Result<Self, Error> {
        if pid == 0 || pid == std::process::id() {
            return Err(Error::Invalid("process identity"));
        }
        Self::open(pid, None)
    }

    /// Open exactly the explicitly selected endpoint, with no fallback.
    pub(crate) fn microphone(id: &str) -> Result<Self, Error> {
        if id.is_empty() || id.contains('\0') || id.encode_utf16().count() >= 1024 {
            return Err(Error::Invalid("microphone ID"));
        }
        let wide: Vec<_> = id.encode_utf16().chain([0]).collect();
        Self::open(0, Some(&wide))
    }

    fn open(pid: u32, id: Option<&[u16]>) -> Result<Self, Error> {
        let mut raw = ptr::null_mut();
        let endpoint = id.map_or(ptr::null(), |v| v.as_ptr());
        // SAFETY: Only microphone supplies a terminated ID, borrowed for
        // synchronous activation. Process activation keeps its own COM state.
        // Success transfers one owner, failure drops all native resources.
        let status = unsafe { kw_audio_open(pid, endpoint, &mut raw) };
        check(
            if pid == 0 {
                "microphone activation"
            } else {
                "process activation"
            },
            status,
        )?;
        Ok(Self {
            handle: NonNull::new(raw).ok_or(Error::Invalid("missing audio client"))?,
            first: true,
        })
    }

    pub(crate) fn start(&mut self) -> Result<(), Error> {
        // SAFETY: Unique live client on its MTA. No packet is borrowed.
        check("start", unsafe { kw_audio_start(self.handle.as_ptr()) })
    }

    /// Read one available packet without waiting for new data. The initialized
    /// prefix contains two PCM16 values per frame, 48 kHz. Time is the first
    /// frame's QPC position already in 100 ns units. Stop this input on error.
    pub(crate) fn poll(&mut self, pcm: &mut [i16]) -> Result<Option<(i64, usize)>, Error> {
        let capacity = (pcm.len() / 2).min(12_000) as u32;
        if capacity == 0 {
            return Err(Error::Invalid("empty PCM destination"));
        }
        let (mut time, mut frames, mut flags) = (0, 0, 0);
        // SAFETY: The unique MTA owner remains live. The call copies at most
        // capacity stereo frames into the exclusively borrowed slice, releases
        // the WASAPI packet on this thread and retains no output pointers.
        let status = unsafe {
            kw_audio_poll(
                self.handle.as_ptr(),
                pcm.as_mut_ptr(),
                capacity,
                &mut time,
                &mut frames,
                &mut flags,
            )
        };
        #[cfg(test)]
        let status = if INVALIDATE_NEXT_POLL.replace(false) && status >= 0 {
            DEVICE_INVALIDATED
        } else {
            status
        };
        check("capture", status)?;
        if status == 1 {
            return Ok(None);
        }
        if frames == 0 || frames > capacity {
            return Err(Error::Invalid("packet size"));
        }
        let timestamp = validate_time(time, flags, self.first)?;
        self.first = false;
        Ok(Some((timestamp, frames as usize)))
    }
}

fn validate_time(time: u64, flags: u32, first: bool) -> Result<i64, Error> {
    // WASAPI may mark the initial packet discontinuous because Start has no
    // predecessor. A later discontinuity breaks the current replay generation.
    const DISCONTINUITY: u32 = 1;
    const SILENT: u32 = 2;
    if flags & !(DISCONTINUITY | SILENT) != 0 || time == 0 {
        return Err(Error::Clock);
    }
    if !first && flags & DISCONTINUITY != 0 {
        return Err(Error::Discontinuity);
    }
    i64::try_from(time).map_err(|_| Error::Clock)
}

impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: The non-Clone owner is on its creating thread. No packet
        // remains borrowed. Close always destroys this handle even if Stop fails.
        let status = unsafe { kw_audio_close(self.handle.as_ptr()) };
        if let Err(error) = check("stop", status) {
            let _ = writeln!(std::io::stderr(), "Kerwham cleanup failed. {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Windows may dither otherwise silent process packets by one PCM16 LSB.
    // Require the known test frequency in both channels above this floor.
    fn tone(stereo: &[i16]) -> bool {
        let mut sums = [(0.0, 0.0); 2];
        for (i, frame) in stereo.as_chunks::<2>().0.iter().enumerate() {
            let (s, c) = (std::f64::consts::TAU * 997.0 * i as f64 / 48_000.0).sin_cos();
            for (v, (x, y)) in frame.iter().zip(&mut sums) {
                *x += f64::from(*v) * s;
                *y += f64::from(*v) * c;
            }
        }
        sums.into_iter()
            .all(|(x, y)| x.hypot(y) > stereo.len() as f64)
    }

    #[test]
    fn identity_and_clock_rejections_require_no_device() -> Result<(), Error> {
        for id in ["", "a\0b", &"x".repeat(1024)] {
            assert!(Input::microphone(id).is_err());
        }
        assert!(Input::process(0).is_err());
        assert!(Input::process(std::process::id()).is_err());
        assert!(text(&[0]).is_err());
        assert!(text(&[0xD800, 0]).is_err());
        assert!(text(&[65]).is_err());
        assert_eq!(text(&[65, 0])?, "A");
        assert_eq!(validate_time(24, 3, true)?, 24);
        assert_eq!(validate_time(25, 2, false)?, 25);
        assert!(matches!(
            validate_time(26, 1, false),
            Err(Error::Discontinuity)
        ));
        assert!(matches!(validate_time(27, 4, true), Err(Error::Clock)));
        assert!(validate_time(0, 0, false).is_err());
        assert!(validate_time(u64::MAX, 0, false).is_err());
        assert!(!tone(&[1; 960]));
        Ok(())
    }

    #[test]
    #[ignore = "starts one low-volume synthetic FFplay process and captures only its audio tree"]
    fn process_loopback_reads_generated_pcm() -> Result<(), Box<dyn std::error::Error>> {
        use std::{
            os::windows::process::CommandExt,
            path::PathBuf,
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: All inputs are dropped before this test's MTA guard.
                unsafe { CoUninitialize() }
            }
        }
        // SAFETY: The thread-local guard balances both successful HRESULTs.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        let _apartment = Apartment;
        let exe = PathBuf::from(std::env::var("KERWHAM_FFMPEG")?)
            .join("bin")
            .join("ffplay.exe");
        let mut child = Command::new(exe)
            .creation_flags(0x08000000)
            .args([
                "-nostats",
                "-nodisp",
                "-autoexit",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=997:sample_rate=48000:duration=8,volume=0.01",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let trial = (|| -> Result<(), Box<dyn std::error::Error>> {
            let mut input = Input::process(child.id())?;
            input.start()?;
            let mut pcm = vec![0i16; 24_000];
            let start = Instant::now();
            let mut first = None;
            let mut last = 0;
            let mut samples = 0;
            let mut active = 0;
            let mut empty = 0;
            while start.elapsed() < Duration::from_secs(3) && child.try_wait()?.is_none() {
                if let Some((time, n)) = input.poll(&mut pcm)? {
                    if time <= last {
                        return Err("loopback timestamps regressed".into());
                    }
                    first.get_or_insert(time);
                    last = time;
                    samples += n;
                    if tone(&pcm[..2 * n]) {
                        active += n;
                    }
                } else {
                    empty += 1;
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            eprintln!(
                "WASAPI frames={samples}, 997 Hz frames={active}, empty polls={empty}, elapsed ticks={}",
                last - first.unwrap_or(last)
            );
            if active < 48_000 || last - first.unwrap_or(last) < 9_000_000 {
                return Err("insufficient synthetic process signal".into());
            }
            Ok(())
        })();
        let _ = child.kill();
        child.wait()?;
        trial
    }
}
