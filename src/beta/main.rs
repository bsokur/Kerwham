//! Explicit one-time beta setup. No recorder dependency, elevation, background
//! downloads, search-path edits, or execution of the downloaded files.
#[path = "../media_tools.rs"]
mod media_tools;
#[path = "../output/rename.rs"]
mod rename;

use media_tools::{FILES, digest};
use std::{
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Error, ErrorKind, Result, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf, Prefix},
    process::{Command, ExitCode, Stdio},
};
use windows::Win32::{Storage::FileSystem::*, System::SystemInformation::GetSystemDirectoryW};

const ARCHIVE: &str = "ffmpeg-9.1-full_build-shared.7z";
const URL: &str = "https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z";
const SHA256: &str = "6BC6F09CD4379ED914489728044C1E0115861A9D47F7A1C07D71B8BEC02708D7";
const SIZE: u64 = 62_725_208;

fn system_dir() -> Result<PathBuf> {
    let mut buf = [0u16; 1024];
    // SAFETY: bounded writable buffer, length checked before slicing.
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(Error::other("Cannot locate Windows system tools."));
    }
    Ok(OsString::from_wide(&buf[..n]).into())
}

// Reject redirection and keep all directory names stable until publication.
fn pin(dir: &Path) -> Result<Vec<File>> {
    let invalid = || Error::other("Extract to a local fixed drive outside linked folders.");
    let Some(Component::Prefix(prefix)) = dir.components().next() else {
        return Err(invalid());
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return Err(invalid());
    };
    let root = [u16::from(drive), 58, 92, 0];
    // SAFETY: the stack-allocated drive root is terminated and live for the call.
    if unsafe { GetDriveTypeW(windows::core::PCWSTR(root.as_ptr())) } != 3 {
        return Err(invalid());
    }
    let mut pins = Vec::new();
    for path in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let handle = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)?;
        let meta = handle.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(invalid());
        }
        pins.push(handle);
    }
    Ok(pins)
}

fn verify(path: &Path, expected: &str, staged: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    if staged {
        options
            .access_mode(FILE_GENERIC_READ.0 | DELETE.0)
            .share_mode(0);
    } else {
        options.read(true).share_mode(FILE_SHARE_READ.0);
    }
    let file = options
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || meta.len() > 256 * 1024 * 1024
        || (expected == SHA256 && meta.len() != SIZE)
        || digest(&file)? != expected
    {
        return Err(Error::other(
            "Media checksum mismatch. Extract a fresh beta and retry.",
        ));
    }
    Ok(file)
}

fn download(system: &Path, path: &Path) -> Result<()> {
    println!("Download FFmpeg 9.1 (60 MiB) from www.gyan.dev into this folder? [y/N]");
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        return Err(Error::other("Download cancelled."));
    }
    let out = File::create_new(path)?;
    let status = Command::new(system.join("curl.exe"))
        .current_dir(system)
        .args([
            "-q",
            "--fail",
            "--proto",
            "=https",
            "--location",
            "--max-redirs",
            "3",
            "--connect-timeout",
            "30",
            "--max-time",
            "1200",
            "--max-filesize",
        ])
        .arg(SIZE.to_string())
        .args(["--progress-bar", "--output", "-", URL])
        .stdin(Stdio::null())
        .stdout(out)
        .status()?;
    if !status.success() {
        return Err(Error::other(
            "Download failed. See START-HERE.txt for offline setup.",
        ));
    }
    Ok(())
}

struct Staging(PathBuf);
impl Drop for Staging {
    fn drop(&mut self) {
        for &(name, _) in FILES {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_file(self.0.join(ARCHIVE));
        let _ = fs::remove_dir(&self.0);
    }
}

fn install(bin: &Path, offline: bool) -> Result<()> {
    let _guard = pin(bin)?;
    let mut missing = Vec::new();
    let mut installed = Vec::new();
    for &(name, hash) in FILES {
        match verify(&bin.join(name), hash, false) {
            Ok(file) => installed.push(file),
            Err(e) if e.kind() == ErrorKind::NotFound => missing.push((name, hash)),
            Err(e) => return Err(e),
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let system = system_dir()?;
    let scratch = bin.join(format!(".kerwham-setup-{}", std::process::id()));
    fs::create_dir(&scratch)?;
    let stage = Staging(scratch);
    let _guard = pin(&stage.0)?;
    // Windows tar can lose non-ASCII characters in argv. Pass only ASCII
    // relative names and set the working directory through CreateProcessW.
    let archive = if !offline && !bin.join(ARCHIVE).try_exists()? {
        download(&system, &stage.0.join(ARCHIVE))?;
        PathBuf::from(ARCHIVE)
    } else {
        Path::new("..").join(ARCHIVE)
    };
    // Deny writers and renames until tar has finished with the verified archive.
    let _archive = verify(&stage.0.join(&archive), SHA256, false)?;
    println!("Verified archive. Extracting media tools...");
    let status = Command::new(system.join("tar.exe"))
        .current_dir(&stage.0)
        .arg("-xkf")
        .arg(archive)
        .arg("--strip-components=2")
        .args(
            missing
                .iter()
                .map(|(name, _)| format!("ffmpeg-9.1-full_build-shared/bin/{name}")),
        )
        .stdin(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(Error::other(
            "Extraction failed. Check Windows tar and free space.",
        ));
    }
    // Keep each exclusive handle locked from hashing through publication.
    // If interrupted, a retry verifies every existing file and fills gaps.
    for (name, hash) in missing {
        let from = stage.0.join(name);
        let to = bin.join(name);
        let file = verify(&from, hash, true)?;
        rename::no_replace(&file, &to)?;
        installed.push(file);
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let offline = match args.as_slice() {
        [] => false,
        [flag] if flag == "--offline" => true,
        _ => return ExitCode::FAILURE,
    };
    println!("Kerwham | Portable beta setup");
    let result = env::current_exe().and_then(|exe| {
        install(
            exe.parent()
                .ok_or_else(|| Error::other("Missing app folder."))?,
            offline,
        )
    });
    let code = match result {
        Ok(()) => {
            println!("Ready. Open kerwham.exe to start.");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Setup stopped. {e}\nSee START-HERE.txt for help.");
            ExitCode::FAILURE
        }
    };
    if !offline {
        print!("Press Enter to close.");
        let _ = io::stdout().flush();
        let _ = io::stdin().read_line(&mut String::new());
    }
    code
}
