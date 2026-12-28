//! On-demand local editing. Nothing in the recorder links the player or
//! starts an editor worker. One UI thread owns the window and all controls.
#![windows_subsystem = "windows"]
mod audio;
#[cfg(test)]
mod boundaries;
mod gallery;
mod inspect;
mod job;
#[path = "../media_tools.rs"]
mod media_tools;
#[path = "../desktop/palette.rs"]
mod palette;
mod render;
mod runtime_check;
mod sdk;
mod ui;
mod video;
mod work;

use job::{Job, Tool};
use std::{path::PathBuf, process::ExitCode};
use windows::{
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
    core::{HSTRING, w},
};

type Result<T, E = Error> = std::result::Result<T, E>;
#[derive(Debug)]
enum Error {
    Io(std::io::Error),
    Windows(windows::core::Error),
    Settings(&'static str),
    Invalid(&'static str),
    Edit(kerwham::edit::EditError),
    Destination,
    Storage,
    Cancelled,
    Worker,
    Tool(Tool, Option<i32>, Vec<u8>),
}
impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<windows::core::Error> for Error {
    fn from(value: windows::core::Error) -> Self {
        Self::Windows(value)
    }
}
impl From<kerwham::edit::EditError> for Error {
    fn from(value: kerwham::edit::EditError) -> Self {
        Self::Edit(value)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(
                f,
                "File unavailable ({:?}). Check access and refresh the gallery.",
                e.kind()
            ),
            Self::Windows(e) => write!(
                f,
                "Windows refused the operation ({:?}). Check access and refresh.",
                e.code()
            ),
            Self::Invalid(msg) | Self::Settings(msg) => f.write_str(msg),
            Self::Edit(e) => e.fmt(f),
            Self::Destination => {
                f.write_str("File missing, changed or unsafe. Choose a local folder and refresh.")
            }
            Self::Storage => {
                f.write_str("Folder busy or full. Review clips or adjust the limit in Settings.")
            }
            Self::Cancelled => f.write_str("Canceled."),
            Self::Worker => f.write_str("Media worker stopped. Try reopening the clip."),
            Self::Tool(tool, code, detail) => {
                let reason = match tool {
                    Tool::Probe => "Cannot inspect this media. Check the codec and file.",
                    Tool::Ffmpeg => "Conversion failed. Check free space or try a Precise cut.",
                };
                // Raw diagnostics can contain file names. Keep them local.
                write!(
                    f,
                    "{reason} ({:?}, {} diagnostic bytes)",
                    code,
                    detail.len()
                )
            }
        }
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Windows(e) => Some(e),
            Self::Edit(e) => Some(e),
            _ => None,
        }
    }
}

fn scale(value: i32, dpi: i32) -> i32 {
    (value * dpi + 48) / 96
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (folder, clip) = match args.as_slice() {
        [flag, dir] if flag == "--gallery" => (PathBuf::from(dir), None),
        [path] => {
            let entry = gallery::Entry::load(&PathBuf::from(path))?;
            (
                entry.path.parent().ok_or(Error::Destination)?.to_owned(),
                Some(entry),
            )
        }
        _ => {
            return Err(Error::Invalid(
                "Open the gallery from Kerwham or pass a local clip path.",
            ));
        }
    };
    ui::run(folder, clip)
}

fn main() -> ExitCode {
    if std::env::args_os().skip(1).eq(["--check-runtime"]) {
        return match runtime_check::check() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if let Err(e) = run() {
        // SAFETY: no native callbacks. The title and text outlive the modal call.
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(e.to_string()),
                w!("Kerwham Editor"),
                MB_OK | MB_ICONERROR,
            );
        }
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
