//! Stage in a unique, pinned directory. Only the verified handle is renamed.
//! Preview gets its own scratch folder and never consumes the writer slot.
use super::{FORMATS, Stamp, exclusive, limit, output, parent, read_only, remove, storage};
use crate::{Error, Job, Result};
use std::{
    fs::{self, File, OpenOptions},
    mem::offset_of,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    time::SystemTime,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileRenameInfo,
        SetFileInformationByHandle,
    },
    System::Com::CoCreateGuid,
};

struct Destination {
    slot: storage::Reservation,
    initial: Option<u64>,
    path: PathBuf,
}

pub(crate) struct Output {
    path: PathBuf,
    directory: Option<File>,
    _parent: storage::Folder,
    destination: Option<Destination>,
    stamp: Option<Stamp>,
    pin: Option<File>,
    published: bool,
}

impl Output {
    pub(crate) fn new(source: &Path, extension: &str, estimate: u64) -> Result<Self> {
        let folder = parent(source)?;
        Self::reserve(folder, extension, estimate, limit(folder)?)
    }

    fn reserve(
        folder: &Path,
        extension: &str,
        estimate: u64,
        initial: Option<u64>,
    ) -> Result<Self> {
        let slot = storage::Reservation::acquire(folder, initial, estimate)?;
        let tick = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| Error::Destination)?
            .as_millis();
        let destination = Destination {
            slot,
            initial,
            path: folder.join(format!("Kerwham-edit-{tick}.{extension}")),
        };
        Self::create(folder, extension, Some(destination))
    }

    pub(crate) fn preview(source: &Path, extension: &str) -> Result<Self> {
        // Reject an invalid source before staging playback away from the library.
        output::drive(parent(source)?)?;
        Self::create(&std::env::temp_dir(), extension, None)
    }

    fn create(folder: &Path, extension: &str, destination: Option<Destination>) -> Result<Self> {
        if !FORMATS.contains(&extension) {
            return Err(Error::Destination);
        }
        let pins = storage::Folder::pin(folder)?;
        // SAFETY: Windows initializes the returned GUID. No pointer escapes.
        let id = unsafe { CoCreateGuid()? };
        let scratch = folder.join(format!(".kerwham-{id:?}"));
        fs::create_dir(&scratch)?;
        // Never clean recursively. The directory handle denies rename and
        // supports disposition on that exact directory after child cleanup.
        let directory = OpenOptions::new()
            .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&scratch)?;
        output::identity(&directory)?;
        if !directory.metadata()?.is_dir() {
            return Err(Error::Destination);
        }
        Ok(Self {
            path: scratch.join(format!("render.{extension}")),
            directory: Some(directory),
            _parent: pins,
            destination,
            stamp: None,
            pin: None,
            published: false,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// After the encoder exits, deny all writes/deletes through the entire
    /// validation pass (and through playback, for a preview).
    pub(crate) fn seal(&mut self) -> Result<()> {
        let pin = read_only(&self.path)?;
        let stamp = Stamp::read(&pin)?;
        if stamp.size == 0 {
            return Err(Error::Invalid("The renderer produced an empty file."));
        }
        self.stamp = Some(stamp);
        self.pin = Some(pin);
        Ok(())
    }

    fn release(&mut self) -> Result<File> {
        drop(self.pin.take());
        let file = exclusive(&self.path)?;
        let actual = Stamp::read(&file)?;
        if self.stamp.is_some_and(|expected| expected != actual) {
            return Err(Error::Destination);
        }
        Ok(file)
    }

    pub(crate) fn publish(self, job: &Job) -> Result<PathBuf> {
        job.check()?;
        let dest = self.destination.as_ref().ok_or(Error::Destination)?;
        let current = limit(parent(&dest.path)?)?;
        self.complete(job, current)
    }

    fn complete(mut self, job: &Job, current: Option<u64>) -> Result<PathBuf> {
        job.check()?;
        let dest = self.destination.take().ok_or(Error::Destination)?;
        let bytes = self.stamp.ok_or(Error::Destination)?.size;
        dest.slot.check_final(bytes)?;
        if current != dest.initial {
            dest.slot.check_current(bytes, current)?;
        }
        let file = self.release()?;
        rename(&file, &dest.path, job)?;
        self.published = true;
        Ok(dest.path)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // The runner has already killed and waited for any failed child.
        if !self.published
            && let Ok(file) = self.release()
        {
            let _ = remove(file);
        }
        if let Some(directory) = self.directory.take() {
            let _ = remove(directory);
        }
    }
}

fn rename(file: &File, target: &Path, job: &Job) -> Result<()> {
    let name = output::wide(target)?;
    let payload = size_of_val(&name[..]);
    let length = u32::try_from(payload - size_of::<u16>()).map_err(|_| Error::Destination)?;
    let bytes = size_of::<FILE_RENAME_INFO>() + payload;
    let size = u32::try_from(bytes).map_err(|_| Error::Destination)?;
    let mut aligned = vec![0_usize; bytes.div_ceil(size_of::<usize>())];
    let header = aligned.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    job.check()?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gallery::{tests::scratch, usage};

    #[test]
    fn preview_and_failed_renders_release_all_temporary_files() -> Result<()> {
        let dir = scratch("preview")?;
        let source = dir.join("original.mp4");
        fs::write(&source, b"source")?;
        let preview = Output::preview(&source, "mp4")?;
        let preview_dir = parent(preview.path())?.to_owned();
        fs::write(preview.path(), b"partial")?;
        let slot = Output::reserve(&dir, "wav", 1, None)?;
        drop(preview);
        assert!(!preview_dir.try_exists()?);
        fs::write(slot.path(), b"partial")?;
        drop(slot);
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_file(source)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn deny_writes_during_validation_and_publish_only_at_exact_fit() -> Result<()> {
        let dir = scratch("quota")?;
        let job = Job::default();
        let input = dir.join("original.m4a");
        fs::write(&input, b"source")?;
        let mut out = Output::reserve(&dir, "mp3", 3, Some(9))?;
        assert!(storage::Reservation::acquire(&dir, None, 1).is_err());
        fs::write(out.path(), b"mix")?;
        out.seal()?;
        assert!(fs::write(out.path(), b"bad").is_err());
        assert_eq!(fs::read(out.path())?, b"mix");
        assert_eq!(usage(&dir)?, 6);
        assert!(matches!(out.complete(&job, Some(8)), Err(Error::Storage)));
        let mut exact = Output::reserve(&dir, "mp3", 3, Some(9))?;
        fs::write(exact.path(), b"mix")?;
        exact.seal()?;
        let target = exact.complete(&job, Some(9))?;
        assert_eq!(usage(&dir)?, 9);
        assert_eq!(fs::read(&target)?, b"mix");
        assert_eq!(fs::read(&input)?, b"source");
        fs::remove_file(input)?;
        fs::remove_file(target)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn cancellation_external_growth_and_collision_never_replace_or_publish() -> Result<()> {
        let dir = scratch("collision")?;
        let job = Job::default();
        let mut out = Output::reserve(&dir, "m4a", 1, Some(1))?;
        fs::write(out.path(), [1])?;
        out.seal()?;
        let external = dir.join("external.mp4");
        fs::write(&external, [0])?;
        assert!(matches!(out.complete(&job, Some(1)), Err(Error::Storage)));
        let mut collision = Output::reserve(&dir, "mp4", 1, None)?;
        fs::write(collision.path(), [1])?;
        collision.seal()?;
        collision
            .destination
            .as_mut()
            .ok_or(Error::Destination)?
            .path = external.clone();
        assert!(collision.complete(&job, None).is_err());
        let mut cancel = Output::reserve(&dir, "wav", 1, None)?;
        fs::write(cancel.path(), [1])?;
        cancel.seal()?;
        job.cancel();
        assert!(matches!(cancel.complete(&job, None), Err(Error::Cancelled)));
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        assert_eq!(fs::read(&external)?, [0]);
        fs::remove_file(external)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
