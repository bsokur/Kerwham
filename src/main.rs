//! Windows x64 capture, multitrack diagnostics and live replay.

#[cfg(not(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")))]
compile_error!("Kerwham M0 requires x86_64-pc-windows-msvc");

mod aac;
#[cfg(feature = "allocation-trace")]
mod allocations;
mod approvals;
mod avc;
mod capture;
mod controls;
mod desktop;
mod encoder;
#[cfg(test)]
mod fixture_window;
mod gpu;
mod hardware;
mod identity;
mod live;
mod live_audio;
mod live_video;
mod m0b;
mod mux;
mod output;
mod picker;
mod quality;
mod replay_writer;
mod settings;
mod stop;
mod storage;
mod timing;
mod wasapi;
mod writer;

use std::{fmt, process::ExitCode};
use windows::{
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::Error as Native,
};

#[derive(Debug)]
enum Error {
    Usage,
    Settings(&'static str),
    MissingEndpoint(&'static str),
    Shortcut(u8, Native),
    Identity,
    Replay(kerwham::Error),
    Input(wasapi::Error),
    Aac(aac::Error),
    NoAudio,
    AudioBacklog,
    MixSkew,
    Cancelled,
    GameFocusChanged,
    Source(picker::Error),
    PickerWorker,
    CaptureShutdown,
    Clock,
    ReplayTiming(timing::Fault),
    Size,
    Device,
    Destination,
    Storage,
    Move(Native),
    Avc,
    Mux(mux::Error),
    Writer,
    Backlog,
    Encoder(encoder::Error),
    Windows(Native),
    Io(std::io::Error),
}
impl From<kerwham::Error> for Error {
    fn from(e: kerwham::Error) -> Self {
        Self::Replay(e)
    }
}
impl From<wasapi::Error> for Error {
    fn from(e: wasapi::Error) -> Self {
        Self::Input(e)
    }
}
impl From<aac::Error> for Error {
    fn from(e: aac::Error) -> Self {
        match e {
            aac::Error::Cancelled => Self::Cancelled,
            other => Self::Aac(other),
        }
    }
}
impl From<encoder::Error> for Error {
    fn from(e: encoder::Error) -> Self {
        Self::Encoder(e)
    }
}
impl From<mux::Error> for Error {
    fn from(e: mux::Error) -> Self {
        Self::Mux(e)
    }
}
impl From<Native> for Error {
    fn from(e: Native) -> Self {
        Self::Windows(e)
    }
}
impl From<picker::Error> for Error {
    fn from(e: picker::Error) -> Self {
        Self::Source(e)
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Windows(e) | Self::Move(e) | Self::Shortcut(_, e) => Some(e),
            Self::Replay(e) => Some(e),
            Self::Input(e) => Some(e),
            Self::Mux(e) => Some(e),
            Self::Aac(e) => Some(e),
            Self::Encoder(e) => Some(e),
            Self::Source(e) => Some(e),
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Replay(e) => e.fmt(f),
            Self::Input(e) => e.fmt(f),
            Self::Shortcut(key, _) => write!(f, "F{key} unavailable. Choose another shortcut with --video-key or --audio-key"),
            Self::Identity => f.write_str("Could not verify separate audio sources. Check the game, Discord and selected apps, then retry"),
            Self::Settings(message) | Self::MissingEndpoint(message) => f.write_str(message),
            Self::Usage => f.write_str(
                "Use no arguments or --m3 for the desktop, --m0 for the video probe, --m0b, --m0b-audio or --m2 [--mic] [--discord] [--mix-discord] [--no-game] [--history 15..300] [--grace 0..60] [--video-key F1..F11] [--audio-key F1..F11]",
            ),
            Self::Aac(e) => e.fmt(f),
            Self::NoAudio => f.write_str("Missing, disabled or incomplete AAC source"),
            Self::AudioBacklog => f.write_str("Audio queue full. Capture stopped. Reduce the recording load and retry."),
            Self::MixSkew => f.write_str("Audio inputs fell too far out of sync to mix. Capture stopped. Check the inputs and retry."),
            Self::Destination => f.write_str("Use a regular folder on a fixed local drive"),
            Self::Storage => f.write_str("Save blocked. Review folder usage, free space or another write in progress."),
            Self::Move(e) => write!(
                f,
                "Cannot publish ({:?}). Choose an empty local directory and retry",
                e.code()
            ),
            Self::Avc => {
                f.write_str("Invalid or changing H.264 configuration. Retry on supported hardware")
            }
            Self::Mux(e) => e.fmt(f),
            Self::Writer => f.write_str("Writer stopped. Check local storage and retry"),
            Self::Backlog => f.write_str("Writer overloaded. Retry on faster local storage"),
            Self::Cancelled => f.write_str("Canceled"),
            Self::GameFocusChanged => f.write_str("The game lost focus before recording started."),
            Self::Source(e) => e.fmt(f),
            Self::CaptureShutdown => f.write_str("Windows could not close capture promptly. Recovery disabled"),
            Self::PickerWorker => f.write_str("Picker thread failed. Retry"),
            Self::ReplayTiming(fault) => write!(f, "{fault}. Capture stopped. Select the window again to retry"),
            Self::Clock => {
                f.write_str("Missing or invalid frame times. Retry with continuous motion")
            }
            Self::Size => {
                f.write_str("Unsupported size or resize. Keep the SDR window fixed and try a smaller size or resolution cap")
            }
            Self::Encoder(e) => e.fmt(f),
            Self::Device => {
                f.write_str("D3D11 video unavailable. Check the selected display and driver")
            }
            Self::Windows(e) => write!(
                f,
                "Windows capture failed ({:?}). Check device access and retry",
                e.code()
            ),
            Self::Io(e) => write!(
                f,
                "Local operation failed ({:?}). Check access and retry",
                e.kind()
            ),
        }
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: one successful initialization on this thread, all local COM owners retired.
        unsafe { RoUninitialize() };
    }
}

fn qpc() -> Result<i64, Error> {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    static FREQUENCY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let frequency = match FREQUENCY.get() {
        Some(&value) => value,
        None => {
            let mut raw = 0;
            // SAFETY: synchronous initialization of a stack integer.
            unsafe {
                QueryPerformanceFrequency(&mut raw)?;
            }
            let frequency = u64::try_from(raw).map_err(|_| Error::Clock)?;
            *FREQUENCY.get_or_init(|| frequency)
        }
    };
    let mut count = 0;
    // SAFETY: QueryPerformanceCounter only writes to the live output slot.
    unsafe {
        QueryPerformanceCounter(&mut count)?;
    }
    Ok(kerwham::Time::from_counter(count, frequency)?.0)
}

fn initialize() -> Result<Apartment, Error> {
    // SAFETY: initialize the dedicated owner before any WinRT calls. Guard stays on main.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    Ok(Apartment)
}
fn choose() -> Result<picker::Source, Error> {
    std::thread::Builder::new()
        .spawn(|| picker::pick(stop::cancelled))?
        .join()
        .map_err(|_| Error::PickerWorker)??
        .ok_or(Error::Cancelled)
}
fn run() -> Result<(), Error> {
    let _mta = initialize()?;
    println!("Kerwham M0. Capture is off. Choose one non-sensitive moving SDR window or cancel.");
    let source = choose()?;
    writer::run(std::env::current_dir()?, |input| {
        capture::record(&source, input)
    })
}
fn dispatch() -> Result<&'static str, Error> {
    let _console = stop::Console::install()?;
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (Some(mode), None) if mode == "--m0" => {
            run()?;
            Ok("Kerwham! Saved Kerwham-M0.mp4. Verified 30 seconds of video only.")
        }
        (Some(mode), None) if mode == "--m0b" || mode == "--m0b-audio" => {
            m0b::run(mode == "--m0b")?;
            Ok("Kerwham M0b fixtures verified. Check playback and markers separately.")
        }
        (Some(mode), first) if mode == "--m2" => {
            live::start(first.into_iter().chain(args))?;
            Ok("Kerwham replay stopped. History cleared.")
        }
        _ => Err(Error::Usage),
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => return desktop::launch(false),
        (Some(arg), None) if arg == "--m3" || arg == "--sign-in" => {
            return desktop::launch(arg == "--sign-in");
        }
        _ => {}
    }
    let outcome = dispatch();
    #[cfg(feature = "allocation-trace")]
    allocations::mark("shutdown");
    match outcome {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Kerwham stopped. {e}. No file saved for the failed job.");
            ExitCode::FAILURE
        }
    }
}
