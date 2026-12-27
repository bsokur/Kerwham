//! Kerwham M0 is a Windows x64 diagnostic for one explicitly selected SDR window.

#[cfg(not(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")))]
compile_error!("Kerwham M0 requires x86_64-pc-windows-msvc");

mod capture;
mod encoder;
mod gpu;
mod picker;
mod stop;
mod timing;

use std::{fmt, process::ExitCode};
use windows::{
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::Error as Native,
};

#[derive(Debug)]
enum Error {
    Cancelled,
    Source(picker::Error),
    PickerWorker,
    Clock,
    Size,
    Device,
    Encoder(encoder::Error),
    Windows(Native),
    Io(std::io::Error),
}
impl From<encoder::Error> for Error {
    fn from(e: encoder::Error) -> Self {
        Self::Encoder(e)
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
            Self::Windows(e) => Some(e),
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
            Self::Cancelled => f.write_str("Canceled"),
            Self::Source(e) => e.fmt(f),
            Self::PickerWorker => f.write_str("Picker thread failed. Retry"),
            Self::Clock => {
                f.write_str("Missing or invalid frame times. Retry with continuous motion")
            }
            Self::Size => {
                f.write_str("Unsupported size or resize. Keep a fixed SDR window up to 1920 × 1080")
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

fn run() -> Result<(), Error> {
    let _console = stop::Console::install()?;
    // SAFETY: initialize the dedicated owner before any WinRT calls. Guard stays on main.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _mta = Apartment;
    println!("Kerwham M0. Capture is off. Choose one non-sensitive moving SDR window or cancel.");
    let source = std::thread::Builder::new()
        .spawn(|| picker::pick(stop::cancelled))?
        .join()
        .map_err(|_| Error::PickerWorker)??
        .ok_or(Error::Cancelled)?;
    capture::record(&source)
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => {
            println!("Kerwham capture test complete. No file written.");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Kerwham stopped. {e}. No clip saved.");
            ExitCode::FAILURE
        }
    }
}
