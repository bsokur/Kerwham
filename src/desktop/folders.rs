//! Shell interfaces stay on the desktop STA and never reach a capture worker.
use crate::{Error, output};
use std::{
    ffi::OsString,
    fs,
    io::ErrorKind,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::{
            Shell::{
                FOLDERID_LocalAppData, FOLDERID_Videos, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM,
                FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
                FileOpenDialog, IFileOpenDialog, IShellItem, KF_FLAG_DONT_VERIFY,
                SHCreateItemFromParsingName, SHGetKnownFolderPath, SIGDN_FILESYSPATH,
                ShellExecuteW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{GUID, HRESULT, PCWSTR, PWSTR, w},
};

/// # Safety
/// Transfer a unique, NUL-terminated shell string allocated by the COM task allocator.
unsafe fn take_path(value: PWSTR) -> Result<PathBuf, Error> {
    if value.is_null() {
        return Err(Error::Destination);
    }
    // SAFETY: copy the complete UTF-16 string before freeing its sole allocation.
    let path = unsafe { OsString::from_wide(value.as_wide()) };
    // SAFETY: no borrow survives the copy. The caller transferred ownership.
    unsafe { CoTaskMemFree(Some(value.0.cast())) };
    Ok(path.into())
}

fn known(id: &GUID) -> Result<PathBuf, Error> {
    // SAFETY: borrow a known-folder ID on the STA for the current account.
    // Success transfers one task-allocated string. Do not ask the shell to
    // probe a redirected share or create a missing Windows folder.
    let path = unsafe { take_path(SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None)?)? };
    output::local(&path)?;
    Ok(path)
}

fn child(path: PathBuf) -> Result<PathBuf, Error> {
    match fs::create_dir(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    output::local(&path)?;
    Ok(path)
}

pub(super) fn paths() -> Result<(PathBuf, PathBuf), Error> {
    let app_data = known(&FOLDERID_LocalAppData)?;
    let videos = known(&FOLDERID_Videos)?;
    let config = child(app_data.join("Kerwham"))?;
    let clips = child(videos.join("Clips"))?;
    Ok((config.join("settings.v1"), clips))
}

fn directory(path: &Path) -> Result<Vec<u16>, Error> {
    output::local(path)?;
    let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return Err(Error::Destination);
    }
    name.push(0);
    Ok(name)
}

pub(super) fn browse(owner: HWND, initial: &Path) -> Result<Option<PathBuf>, Error> {
    // Let the user recover if the previous clips directory was removed.
    let start = match directory(initial) {
        Ok(path) => path,
        Err(_) => directory(&known(&FOLDERID_Videos)?)?,
    };
    // SAFETY: all interfaces are created, used and released on the GUI STA.
    // The initial path stays terminated through parsing. Show borrows the
    // owner for its modal loop. The selected shell string is transferred once.
    let selected = unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_DONTADDTORECENT
                | FOS_NODEREFERENCELINKS
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetTitle(w!("Choose a clips folder"))?;
        let folder: IShellItem = SHCreateItemFromParsingName(PCWSTR(start.as_ptr()), None)?;
        dialog.SetFolder(&folder)?;
        match dialog.Show(Some(owner)) {
            Ok(()) => {}
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        take_path(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)?
    };
    output::local(&selected)?;
    Ok(Some(selected))
}

/// An exclusion is a path rule only. The selected file is never launched.
pub(super) fn game_executable(owner: HWND) -> Result<Option<crate::approvals::Exclusion>, Error> {
    use windows::Win32::UI::Shell::{Common::COMDLG_FILTERSPEC, FOS_FILEMUSTEXIST};
    // SAFETY: dialog, borrowed owner and static filter strings stay on
    // the STA. The returned task-allocated string transfers to take_path.
    let path = unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_FILEMUSTEXIST
                | FOS_DONTADDTORECENT
                | FOS_NODEREFERENCELINKS
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetTitle(w!("Choose the game executable to exclude"))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Game executable (*.exe)"),
            pszSpec: w!("*.exe"),
        }])?;
        match dialog.Show(Some(owner)) {
            Ok(()) => {}
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        take_path(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)?
    };
    crate::approvals::Exclusion::selected(&path).map(Some)
}

/// Pass a single local directory argument. The editor is an independent
/// desktop app. Dropping Child closes our process handle without waiting.
pub(super) fn launch_editor(bin: &Path, clips: &Path) -> Result<Child, Error> {
    output::local(clips)?;
    output::local(bin)?;
    let exe = bin.join("kerwham-editor.exe");
    let meta = fs::symlink_metadata(&exe)?;
    if !meta.is_file() || meta.is_symlink() {
        return Err(Error::Destination);
    }
    Ok(Command::new(exe)
        .current_dir(bin)
        .arg("--gallery")
        .arg(clips)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?)
}

pub(super) fn gallery(owner: HWND, clips: &Path) -> Result<(), Error> {
    let exe = std::env::current_exe()?;
    let bin = exe.parent().ok_or(Error::Destination)?;
    match launch_editor(bin, clips) {
        Ok(_app) => Ok(()),
        Err(_) => open(owner, clips),
    }
}

pub(super) fn open(owner: HWND, path: &Path) -> Result<(), Error> {
    let name = directory(path)?;
    // SAFETY: the GUI owner and terminated folder path are live through the
    // call. No arguments or command line. The result is a status, not a handle.
    let status = unsafe {
        ShellExecuteW(
            Some(owner),
            w!("open"),
            PCWSTR(name.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if status.0 as isize <= 32 {
        return Err(Error::Settings("Windows could not open the clips folder."));
    }
    Ok(())
}
