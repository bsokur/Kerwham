//! Process-tree, microphone and explicit output loopback capture. Initialize
//! the MTA on the owner thread first. Drop inputs before uninitializing COM.

use std::{
    ffi::c_void,
    fmt,
    io::Write,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{self, NonNull},
};
use windows::Win32::{
    Foundation::{
        ERROR_DEVICE_NOT_CONNECTED, ERROR_NO_SUCH_DEVICE, ERROR_SERVICE_NOT_ACTIVE, HANDLE, S_OK,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Media::Audio::{
        AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_ENDPOINT_CREATE_FAILED,
        AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_SERVICE_NOT_RUNNING,
    },
    System::Threading::{CreateEventW, WaitForSingleObject},
};
use windows::core::{Error as Native, HRESULT};

#[cfg(test)]
thread_local! {
    // Only the fixture and its own audio MTA share this one-shot signal.
    // Unrelated concurrent tests must never invalidate one another.
    pub(crate) static INVALIDATE_NEXT_POLL: std::cell::RefCell<std::sync::Arc<std::sync::atomic::AtomicBool>> = Default::default();
}
#[cfg(test)]
pub(crate) const DEVICE_INVALIDATED: i32 = AUDCLNT_E_DEVICE_INVALIDATED.0;

#[derive(Debug)]
pub(crate) enum Error {
    Native(&'static str, Native),
    Invalid(&'static str),
    Discontinuity,
    Clock,
}

fn device_lost(code: HRESULT) -> bool {
    code == AUDCLNT_E_DEVICE_INVALIDATED
        || code == HRESULT::from_win32(ERROR_DEVICE_NOT_CONNECTED.0)
        || code == HRESULT::from_win32(ERROR_NO_SUCH_DEVICE.0)
}

impl Error {
    /// Only retry with a fresh stream after the caller revalidates its selection.
    pub(crate) fn recoverable(&self) -> bool {
        match self {
            Self::Discontinuity => true,
            Self::Native(_, error) => {
                let code = error.code();
                device_lost(code)
                    || code == HRESULT::from_win32(ERROR_SERVICE_NOT_ACTIVE.0)
                    || matches!(
                        code,
                        AUDCLNT_E_DEVICE_IN_USE
                            | AUDCLNT_E_ENDPOINT_CREATE_FAILED
                            | AUDCLNT_E_RESOURCES_INVALIDATED
                            | AUDCLNT_E_SERVICE_NOT_RUNNING
                    )
            }
            Self::Invalid(_) | Self::Clock => false,
        }
    }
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
    fn kw_endpoints(
        results: *mut Endpoint,
        capacity: u32,
        count: *mut u32,
        only_default: bool,
        output: bool,
    ) -> i32;
    fn kw_endpoint_active(id: *const u16, output: bool) -> i32;
    fn kw_audio_open(
        pid: u32,
        id: *const u16,
        output: bool,
        ready: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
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

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Microphone,
    Output,
}

fn endpoint_id(id: &str) -> Result<Vec<u16>, Error> {
    if id.is_empty() || id.contains('\0') || id.encode_utf16().count() >= 1024 {
        return Err(Error::Invalid("endpoint ID"));
    }
    Ok(id.encode_utf16().chain([0]).collect())
}

/// Check the exact selected endpoint on an initialized MTA. This reads only
/// device metadata. Activation repeats the checks because the device can change.
pub(crate) fn endpoint_active(id: &str, direction: Direction) -> Result<bool, Error> {
    let wide = endpoint_id(id)?;
    // SAFETY: The terminated ID is borrowed only during this synchronous lookup.
    let status =
        unsafe { kw_endpoint_active(wide.as_ptr(), matches!(direction, Direction::Output)) };
    if device_lost(HRESULT(status)) {
        return Ok(false);
    }
    check("endpoint availability", status)?;
    Ok(HRESULT(status) == S_OK)
}

fn devices(direction: Direction, only_default: bool) -> Result<Vec<(String, String)>, Error> {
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
    let status = unsafe {
        kw_endpoints(
            list.as_mut_ptr(),
            capacity as u32,
            &mut count,
            only_default,
            matches!(direction, Direction::Output),
        )
    };
    check(
        match direction {
            Direction::Microphone => "microphone enumeration",
            Direction::Output => "playback device enumeration",
        },
        status,
    )?;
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
    devices(Direction::Microphone, false)
}

/// Enumerate active rendering endpoints without opening an audio client.
pub(crate) fn outputs() -> Result<Vec<(String, String)>, Error> {
    devices(Direction::Output, false)
}

#[cfg(test)]
pub(crate) fn default_microphone() -> Result<String, Error> {
    devices(Direction::Microphone, true)?
        .pop()
        .map(|(id, _)| id)
        .ok_or(Error::Invalid("unavailable default microphone"))
}

#[cfg(test)]
pub(crate) fn default_output() -> Result<String, Error> {
    devices(Direction::Output, true)?
        .pop()
        .map(|(id, _)| id)
        .ok_or(Error::Invalid("unavailable default playback device"))
}

/// A unique thread-bound WASAPI owner. NonNull prevents Send and Sync.
pub(crate) struct Input {
    handle: NonNull<c_void>,
    // Drop releases the WASAPI services before this field closes the event.
    ready: Option<OwnedHandle>,
    output: bool,
    first: bool,
}

impl Input {
    /// The coordinator must check the selected process identity before and
    /// after activation. Only its tree is included, never device loopback.
    pub(crate) fn process(pid: u32) -> Result<Self, Error> {
        Self::process_client(pid, false)
    }

    pub(crate) fn notified_process(pid: u32) -> Result<Self, Error> {
        Self::process_client(pid, true)
    }

    fn process_client(pid: u32, notify: bool) -> Result<Self, Error> {
        if pid == 0 || pid == std::process::id() {
            return Err(Error::Invalid("process identity"));
        }
        let ready = if notify {
            // SAFETY: unnamed, initially clear auto-reset event. Transfer
            // the only owned handle to Rust, including on activation failure.
            Some(unsafe {
                OwnedHandle::from_raw_handle(
                    CreateEventW(None, false, false, None)
                        .map_err(|e| Error::Native("create packet event", e))?
                        .0,
                )
            })
        } else {
            None
        };
        Self::open(pid, None, ready)
    }

    /// Open exactly the explicitly selected endpoint, with no fallback.
    pub(crate) fn microphone(id: &str) -> Result<Self, Error> {
        Self::endpoint(id, Direction::Microphone)
    }

    /// Capture only the chosen output. This also owns a silent render client
    /// on that endpoint to keep the engine clock active during quiet periods.
    pub(crate) fn system(id: &str) -> Result<Self, Error> {
        Self::endpoint(id, Direction::Output)
    }

    fn endpoint(id: &str, direction: Direction) -> Result<Self, Error> {
        let wide = endpoint_id(id)?;
        Self::open(0, Some((&wide, direction)), None)
    }

    fn open(
        pid: u32,
        device: Option<(&[u16], Direction)>,
        ready: Option<OwnedHandle>,
    ) -> Result<Self, Error> {
        let mut raw = ptr::null_mut();
        let signal = ready
            .as_ref()
            .map_or(ptr::null_mut(), AsRawHandle::as_raw_handle);
        let (endpoint, output, stage) = match device {
            None => (ptr::null(), false, "process activation"),
            Some((id, Direction::Microphone)) => (id.as_ptr(), false, "microphone activation"),
            Some((id, Direction::Output)) => (id.as_ptr(), true, "system audio activation"),
        };
        // SAFETY: Device activation borrows a terminated ID from endpoint()
        // synchronously. Process activation keeps its own COM state.
        // Success transfers one owner, failure drops all native resources.
        // The optional event stays live through kw_audio_close on this MTA.
        let status = unsafe { kw_audio_open(pid, endpoint, output, signal, &mut raw) };
        check(stage, status)?;
        Ok(Self {
            handle: NonNull::new(raw).ok_or(Error::Invalid("missing audio client"))?,
            ready,
            output,
            first: true,
        })
    }

    /// Only dedicated audio workers wait. A timeout still services the
    /// other clocks, privacy stop and stalls when this process goes quiet.
    pub(crate) fn wait(&self) -> Result<bool, Error> {
        let Some(event) = &self.ready else {
            // Preserve endpoint polling for banks without a process clock.
            std::thread::sleep(std::time::Duration::from_millis(2));
            return Ok(false);
        };
        // SAFETY: exclusive MTA owner, no borrowed packet, live event.
        match unsafe { WaitForSingleObject(HANDLE(event.as_raw_handle()), 12) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(Error::Native("wait for packet", Native::from_thread())),
        }
    }

    pub(crate) fn is_output(&self) -> bool {
        self.output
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
        let status = if status >= 0
            && INVALIDATE_NEXT_POLL
                .with_borrow(|flag| flag.swap(false, std::sync::atomic::Ordering::AcqRel))
        {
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
    fn recovery_is_limited_to_discontinuities_and_transient_audio_failures() {
        use windows::Win32::{
            Foundation::{E_ACCESSDENIED, E_FAIL, E_INVALIDARG, ERROR_NOT_FOUND},
            Media::Audio::{AUDCLNT_E_UNSUPPORTED_FORMAT, AUDCLNT_E_WRONG_ENDPOINT_TYPE},
        };
        let recoverable = |code| Error::Native("capture", Native::from_hresult(code)).recoverable();
        assert!(Error::Discontinuity.recoverable());
        for code in [
            AUDCLNT_E_DEVICE_INVALIDATED,
            AUDCLNT_E_RESOURCES_INVALIDATED,
            AUDCLNT_E_ENDPOINT_CREATE_FAILED,
            AUDCLNT_E_DEVICE_IN_USE,
            AUDCLNT_E_SERVICE_NOT_RUNNING,
            HRESULT::from_win32(ERROR_SERVICE_NOT_ACTIVE.0),
            HRESULT::from_win32(ERROR_DEVICE_NOT_CONNECTED.0),
            HRESULT::from_win32(ERROR_NO_SUCH_DEVICE.0),
        ] {
            assert!(recoverable(code), "{code:?}");
        }
        assert!(!Error::Clock.recoverable());
        assert!(!Error::Invalid("endpoint ID").recoverable());
        for code in [
            E_ACCESSDENIED,
            E_FAIL,
            E_INVALIDARG,
            HRESULT::from_win32(ERROR_NOT_FOUND.0),
            AUDCLNT_E_UNSUPPORTED_FORMAT,
            AUDCLNT_E_WRONG_ENDPOINT_TYPE,
        ] {
            assert!(!recoverable(code), "{code:?}");
        }
    }

    #[test]
    fn identity_and_clock_rejections_require_no_device() -> Result<(), Error> {
        for id in ["", "a\0b", &"x".repeat(1024)] {
            assert!(Input::microphone(id).is_err());
            assert!(Input::system(id).is_err());
            assert!(endpoint_active(id, Direction::Microphone).is_err());
            assert!(endpoint_active(id, Direction::Output).is_err());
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
    #[ignore = "enumerates active output devices and checks wrong-direction IDs, no recording"]
    fn output_ids_are_explicit_and_distinct_from_microphones() -> Result<(), crate::Error> {
        let _mta = crate::initialize()?;
        let outputs = outputs()?;
        let default = default_output()?;
        assert!(outputs.iter().any(|(id, _)| *id == default));
        for (id, name) in &outputs {
            assert!(!id.is_empty() && !name.is_empty());
            assert!(endpoint_active(id, Direction::Output)?);
            assert!(!endpoint_active(id, Direction::Microphone)?);
            assert!(Input::microphone(id).is_err());
        }
        for (id, _) in microphones()? {
            assert!(endpoint_active(&id, Direction::Microphone)?);
            assert!(!endpoint_active(&id, Direction::Output)?);
            assert!(Input::system(&id).is_err());
        }
        let missing = "{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}";
        assert!(!endpoint_active(missing, Direction::Output)?);
        assert!(Input::system("missing-playback-device").is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires consent for a short default playback device loopback test"]
    fn system_loopback_reads_endpoint_clock() -> Result<(), crate::Error> {
        use std::time::{Duration, Instant};
        if std::env::var("KERWHAM_TEST_SYSTEM_AUDIO").as_deref() != Ok("1") {
            return Err(Error::Invalid("system audio test permission").into());
        }
        let _mta = crate::initialize()?;
        let mut input = Input::system(&default_output()?)?;
        let mut scratch = vec![0; 24_000];
        input.start()?;
        let start = Instant::now();
        let mut last = 0;
        let mut frames = 0;
        let mut earliest = i64::MAX;
        let mut latest = i64::MIN;
        while start.elapsed() < Duration::from_secs(2) {
            if let Some((time, count)) = input.poll(&mut scratch)? {
                scratch[..count * 2].fill(0);
                assert!(time > last);
                let age = crate::qpc()? - time;
                earliest = earliest.min(age);
                latest = latest.max(age);
                frames += count;
                last = time;
            } else {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        println!(
            "System loopback frames in two seconds {frames}, age {earliest} to {latest} ticks"
        );
        assert!(earliest >= -400_000 && latest <= 2_500_000);
        assert!((86_400..=105_600).contains(&frames));
        // Exercise the error on this input without changing a Windows device.
        INVALIDATE_NEXT_POLL
            .with_borrow(|flag| flag.store(true, std::sync::atomic::Ordering::Release));
        let result = input.poll(&mut scratch);
        scratch.fill(0);
        assert!(matches!(result, Err(Error::Native(_, e)) if e.code().0 == DEVICE_INVALIDATED));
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
            let mut input = Input::notified_process(child.id())?;
            input.start()?;
            let mut pcm = vec![0i16; 24_000];
            let start = Instant::now();
            let mut first = None;
            let mut last = 0;
            let mut samples = 0;
            let mut active = 0;
            let mut empty = 0;
            let mut signals = 0;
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
                    signals += u32::from(input.wait()?);
                }
            }
            eprintln!(
                "WASAPI frames={samples}, 997 Hz frames={active}, empty polls={empty}, signals={signals}, elapsed ticks={}",
                last - first.unwrap_or(last)
            );
            if signals == 0 || active < 48_000 || last - first.unwrap_or(last) < 9_000_000 {
                return Err("insufficient synthetic process signal".into());
            }
            Ok(())
        })();
        let _ = child.kill();
        child.wait()?;
        trial
    }
}
