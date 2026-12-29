//! Read-only local path checks shared by the recorder and editor.
use crate::Error;
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, Prefix},
};
use windows::{
    Win32::{Foundation::HANDLE, Storage::FileSystem::*},
    core::PCWSTR,
};

pub(crate) fn wide(path: &Path) -> Result<Vec<u16>, Error> {
    let mut value: Vec<_> = path.as_os_str().encode_wide().collect();
    if value.contains(&0) {
        return Err(Error::Destination);
    }
    value.push(0);
    Ok(value)
}

pub(crate) fn drive(dir: &Path) -> Result<(), Error> {
    if !dir.is_absolute() || dir.components().any(|c| c == Component::ParentDir) {
        return Err(Error::Destination);
    }
    let Some(Component::Prefix(prefix)) = dir.components().next() else {
        return Err(Error::Destination);
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(Error::Destination);
    };
    let root = [u16::from(letter), 58, 92, 0];
    // SAFETY: local drive root is NUL terminated and borrowed only for the call.
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != 3 {
        return Err(Error::Destination);
    }
    Ok(())
}

pub(crate) fn local(dir: &Path) -> Result<(), Error> {
    drive(dir)?;
    // Reject a junction before probing a child that could be on a network share.
    for ancestor in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = fs::symlink_metadata(ancestor)?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(Error::Destination);
        }
    }
    Ok(())
}

/// Only this fixed sibling may be replaced. Never follow a settings link.
pub(crate) fn open_settings(path: &Path) -> Result<Option<File>, Error> {
    let dir = path.parent().ok_or(Error::Destination)?;
    if path.as_os_str() != dir.join("settings.v1").as_os_str() {
        return Err(Error::Destination);
    }
    local(dir)?;
    open_regular(path)
}

/// Call only for a fixed sibling under a checked local directory. Deny writes
/// and deletion until the reader drops the handle.
pub(super) fn open_regular(path: &Path) -> Result<Option<File>, Error> {
    let file = match OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    identity(&file)?;
    if !file.metadata()?.is_file() {
        return Err(Error::Destination);
    }
    Ok(Some(file))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileId(u32, u32, u32);

pub(crate) fn identity(file: &File) -> Result<FileId, Error> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: this thread owns a live file and an exclusive fixed-size out-slot.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| Error::Destination)?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || info.nNumberOfLinks != 1 {
        return Err(Error::Destination);
    }
    Ok(FileId(
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}
