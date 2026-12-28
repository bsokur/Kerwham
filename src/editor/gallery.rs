//! On-demand metadata only. A row holds a fingerprint, never an open file.
//! Pin the full path again for a read or a confirmed, by-handle deletion.
mod budget;
#[path = "../output/local.rs"]
mod output;
mod publish;
#[path = "../storage.rs"]
mod storage;
#[cfg(test)]
mod tests;

pub(super) use budget::limit;
pub(super) use output::identity;
pub(super) use publish::Output;
pub(super) use storage::{Folder, usage};

use crate::{Error, Job, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{FILETIME, HANDLE, SYSTEMTIME},
    Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
    },
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx},
};

const CHANGED: Error =
    Error::Invalid("Clip changed or is no longer available. Refresh the gallery.");
const TOO_LARGE: Error = Error::Invalid("Too many files in this folder. Choose a smaller folder.");
const FORMATS: [&str; 4] = ["mp4", "m4a", "wav", "mp3"];
const MAX_ROWS: usize = 16_384;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Sort {
    Name,
    Date,
    Size,
    Type,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Filter {
    #[default]
    All,
    Video,
    Audio,
}

/// Positions in the sorted scan. Rebuild after sorting or replacing rows.
/// The unfiltered gallery uses the scan directly, including on first open.
#[derive(Default)]
pub(super) struct Matches {
    indexed_len: Option<usize>,
    indices: Vec<u16>,
}

impl Matches {
    pub(super) fn rebuild(&mut self, rows: &[Entry], filter: Filter, query: &str) {
        self.indices.clear();
        let query = query.trim();
        if filter == Filter::All && query.is_empty() {
            self.indexed_len = None;
            return;
        }
        self.indexed_len = Some(rows.len());
        let query = query.to_lowercase();
        // scan caps a complete gallery at MAX_ROWS. Reuse at most 32 KiB
        // of index storage without cloning any paths, names or file stamps.
        const _: () = assert!(MAX_ROWS <= u16::MAX as usize);
        self.indices.reserve_exact(rows.len());
        for (i, row) in rows.iter().enumerate() {
            let include = match filter {
                Filter::All => true,
                Filter::Video => row.kind == "mp4",
                Filter::Audio => row.kind != "mp4",
            };
            if include && (query.is_empty() || row.name.contains(&query)) {
                self.indices.push(i as u16);
            }
        }
    }

    pub(super) fn len(&self, rows: &[Entry]) -> usize {
        match self.indexed_len {
            None => rows.len(),
            Some(n) if n == rows.len() => self.indices.len(),
            Some(_) => 0,
        }
    }

    pub(super) fn get<'a>(&self, rows: &'a [Entry], position: usize) -> Option<&'a Entry> {
        if position >= self.len(rows) {
            return None;
        }
        let index = if self.indexed_len.is_some() {
            usize::from(*self.indices.get(position)?)
        } else {
            position
        };
        rows.get(index)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    id: output::FileId,
    created: u64,
    modified: u64,
    size: u64,
}

impl Stamp {
    fn read(file: &File) -> Result<Self> {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(Error::Destination);
        }
        Ok(Self {
            id: output::identity(file)?,
            created: meta.creation_time(),
            modified: meta.last_write_time(),
            size: meta.len(),
        })
    }
}

fn saved_date(ticks: u64) -> Result<String> {
    let timestamp = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: Separate stack-owned input/output slots live through each call.
    // A null zone means the system time zone. No pointer is retained.
    unsafe {
        FileTimeToSystemTime(&timestamp, &mut utc)?;
        SystemTimeToTzSpecificLocalTimeEx(None, &utc, &mut local)?;
    }
    Ok(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    ))
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) path: PathBuf,
    pub(super) size: u64,
    pub(super) date: String,
    stamp: Stamp,
    name: String,
    kind: &'static str,
}

/// Held across the complete helper lifetime. Neither the leaf nor any path
/// component can be renamed while FFmpeg reopens this file by name.
pub(super) struct Opened {
    _file: File,
    _folder: storage::Folder,
}

fn parent(path: &Path) -> Result<&Path> {
    path.parent().ok_or(Error::Destination)
}

/// Keep the local directory and its ancestors pinned through shell dispatch.
pub(super) fn open_folder(path: &Path) -> Result<storage::Folder> {
    storage::Folder::pin(path)
}

fn kind(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?;
    FORMATS
        .into_iter()
        .find(|kind| ext.eq_ignore_ascii_case(kind))
}

fn candidate(path: &Path) -> Option<&str> {
    // No alternate streams or visually ambiguous confirmation prompts.
    let name = path.file_name()?.to_str()?;
    if name.starts_with(".kerwham-")
        || name.chars().any(|c| {
            c.is_control() || matches!(c, ':' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let stem = name.split('.').next()?.trim_end().to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX")
        || ["LPT", "COM"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|number| {
                matches!(
                    number,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
    {
        return None;
    }
    Some(name)
}

pub(super) fn read_only(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?)
}

fn exclusive(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?)
}

/// Delete exactly the file that was checked. No second name lookup is made.
fn remove(file: File) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: This exclusive DELETE handle remains open through the call.
    // Windows borrows a correctly sized, initialized struct. Dropping the
    // handle completes the disposition, including on error paths.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )?
    };
    Ok(())
}

impl Entry {
    pub(super) fn stamp(&self) -> Stamp {
        self.stamp
    }

    pub(super) fn kind(&self) -> &'static str {
        self.kind
    }

    pub(super) fn load(path: &Path) -> Result<Self> {
        let _folder = storage::Folder::pin(parent(path)?)?;
        Self::metadata(path)
    }

    fn metadata(path: &Path) -> Result<Self> {
        let name = candidate(path).ok_or(Error::Destination)?;
        let kind = kind(path).ok_or(Error::Invalid("Choose an MP4, M4A, WAV or MP3 clip."))?;
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)?;
        let stamp = Stamp::read(&file)?;
        Ok(Self {
            path: path.into(),
            name: name.to_lowercase(),
            size: stamp.size,
            date: saved_date(stamp.modified)?,
            stamp,
            kind,
        })
    }

    fn verify(&self, file: &File) -> Result<()> {
        if Stamp::read(file)? != self.stamp {
            return Err(CHANGED);
        }
        Ok(())
    }

    pub(super) fn open(&self) -> Result<Opened> {
        let folder = storage::Folder::pin(parent(&self.path)?)?;
        let file = read_only(&self.path)?;
        self.verify(&file)?;
        Ok(Opened {
            _file: file,
            _folder: folder,
        })
    }

    /// The caller confirms this row's exact displayed name before calling.
    pub(super) fn delete(&self) -> Result<()> {
        let _folder = storage::Folder::pin(parent(&self.path)?)?;
        let file = exclusive(&self.path)?;
        self.verify(&file)?;
        remove(file)
    }
}

pub(super) fn sort(rows: &mut [Entry], by: Sort, descending: bool) {
    rows.sort_unstable_by(|a, b| {
        let primary = match by {
            Sort::Name => a.name.cmp(&b.name),
            Sort::Date => a.stamp.modified.cmp(&b.stamp.modified),
            Sort::Size => a.size.cmp(&b.size),
            Sort::Type => a.kind.cmp(b.kind),
        };
        (if descending {
            primary.reverse()
        } else {
            primary
        })
        .then_with(|| a.name.cmp(&b.name))
        .then_with(|| a.path.cmp(&b.path))
    });
}

pub(super) fn scan(folder: &Path, job: &Job) -> Result<Vec<Entry>> {
    job.check()?;
    let _folder = storage::Folder::pin(folder)?;
    let mut rows = Vec::new();
    let mut names = 0;
    for (i, item) in fs::read_dir(folder)?.enumerate() {
        job.check()?;
        if i >= 131_072 {
            return Err(TOO_LARGE);
        }
        if i % 32 == 31 {
            std::thread::yield_now();
        }
        let item = item?;
        let path = item.path();
        if kind(&path).is_none() || candidate(&path).is_none() {
            continue;
        }
        let meta = item.metadata()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            continue;
        }
        match Entry::metadata(&path) {
            Ok(entry) => {
                names += entry.path.as_os_str().len() + entry.name.len();
                if rows.len() >= MAX_ROWS || names > 8 * 1024 * 1024 {
                    return Err(TOO_LARGE);
                }
                rows.push(entry);
            }
            // An ambiguous link or an item removed mid-scan is not a result.
            Err(Error::Destination) => continue,
            Err(Error::Io(e)) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    sort(&mut rows, Sort::Date, true);
    job.check()?;
    Ok(rows)
}
