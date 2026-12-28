//! Publish by the same verified handle. Callers pin the destination directory.
use std::{
    fs::File,
    io,
    mem::offset_of,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::Path,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle},
};

pub(crate) fn no_replace(file: &File, target: &Path) -> io::Result<()> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let mut name: Vec<_> = target.as_os_str().encode_wide().collect();
    if !target.is_absolute() || name.contains(&0) {
        return Err(invalid());
    }
    name.push(0);
    let payload = size_of_val(&name[..]);
    let length = u32::try_from(payload - size_of::<u16>()).map_err(|_| invalid())?;
    let bytes = size_of::<FILE_RENAME_INFO>() + payload;
    let size = u32::try_from(bytes).map_err(|_| invalid())?;
    let mut aligned = vec![0_usize; bytes.div_ceil(size_of::<usize>())];
    let header = aligned.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: The x64 struct is pointer-aligned. The zeroed allocation fits
    // the complete header plus UTF-16 tail, including the terminator. Source
    // and destination are disjoint. A zero root means the absolute name and
    // zero flags forbid replacement. The exclusive DELETE handle and buffer
    // remain live through the synchronous call. No borrow escapes.
    unsafe {
        (*header).FileNameLength = length;
        let tail = header
            .byte_add(offset_of!(FILE_RENAME_INFO, FileName))
            .cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), tail, name.len());
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            header.cast(),
            size,
        )?;
    }
    Ok(())
}
