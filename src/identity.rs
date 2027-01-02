//! Pin a process object through activation and teardown. Neither a bare PID,
//! an executable name nor an exit code alone proves a source or a crash.
mod apps;
pub(crate) mod automatic;
pub(crate) use apps::Application;

use crate::Error;
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{OpenOptions, symlink_metadata},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_NO_MORE_FILES, ERROR_NO_MORE_ITEMS, ERROR_TIMEOUT, FILETIME, HANDLE, HWND,
            WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Security::{
            Cryptography::{CERT_NAME_ATTR_TYPE, CertGetNameStringW, szOID_ORGANIZATION_NAME},
            WinTrust::*,
        },
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ, GetDriveTypeW},
        System::{Diagnostics::ToolHelp::*, EventLog::*, Threading::*},
    },
    core::{Error as Native, HRESULT, Owned, PCWSTR, PWSTR, w},
};

pub(crate) struct Process {
    handle: OwnedHandle,
    pid: u32,
    created: u64,
    application: Option<Application>,
}

impl Process {
    /// Acquire minimum query and wait rights. The handle remains bound to
    /// this process even after termination. Check liveness again on dequeue.
    pub(crate) fn open(pid: u32) -> Result<Self, Error> {
        if pid == 0 {
            return Err(Error::Identity);
        }
        let (mut created, mut end, mut kernel, mut user) = Default::default();
        // SAFETY: OpenProcess returns an owned kernel handle for CloseHandle.
        // All four FILETIME outputs are distinct, valid locals. No pointer escapes.
        let handle = unsafe {
            let handle = OwnedHandle::from_raw_handle(
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    false,
                    pid,
                )?
                .0,
            );
            GetProcessTimes(
                HANDLE(handle.as_raw_handle()),
                &mut created,
                &mut end,
                &mut kernel,
                &mut user,
            )?;
            handle
        };
        let FILETIME {
            dwHighDateTime: hi,
            dwLowDateTime: lo,
        } = created;
        let process = Self {
            handle,
            pid,
            created: (u64::from(hi) << 32) | u64::from(lo),
            application: None,
        };
        if process.created == 0 || process.exited()? {
            return Err(Error::Identity);
        }
        Ok(process)
    }

    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.handle.as_raw_handle())
    }

    pub(crate) fn wait_handle(&self) -> BorrowedHandle<'_> {
        self.handle.as_handle()
    }

    pub(crate) fn exited(&self) -> Result<bool, Error> {
        // SAFETY: The handle is pinned by self, waitable, and never consumed.
        match unsafe { WaitForSingleObject(self.handle(), 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            WAIT_FAILED => Err(Native::from_thread().into()),
            _ => Err(Error::Identity),
        }
    }

    pub(crate) fn created(&self) -> u64 {
        self.created
    }

    pub(crate) fn matches_instance(&self, pid: u32, created: u64) -> Result<bool, Error> {
        Ok(self.pid == pid && self.created == created && !self.exited()?)
    }

    pub(crate) fn image(&self) -> Result<PathBuf, Error> {
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        // SAFETY: The live process handle has limited query rights. The
        // writable buffer has n UTF-16 slots and remains local to this call.
        unsafe {
            QueryFullProcessImageNameW(
                self.handle(),
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut n,
            )?;
        }
        let text = buf.get(..n as usize).ok_or(Error::Identity)?;
        Ok(PathBuf::from(OsString::from_wide(text)))
    }

    /// Discover a unique, signed desktop Discord root. Reject overlapping
    /// trees in either direction, including a game launched from Discord.
    pub(crate) fn discord(game_pid: u32) -> Result<Self, Error> {
        let (parents, candidates) = snapshot(Some("Discord.exe"))?;
        let pid = discord_root(&parents, &candidates, game_pid)?;
        let process = Self::open(pid)?;
        let image = process.image()?;
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(Error::Identity)?);
        if !desktop(&local, &image) || !signed(&image)? {
            return Err(Error::Identity);
        }
        // Recheck after signature verification so an ambiguous restart cannot
        // replace the original selection while trust policy runs.
        let (parents, candidates) = snapshot(Some("Discord.exe"))?;
        if discord_root(&parents, &candidates, game_pid)? != pid || process.exited()? {
            return Err(Error::Identity);
        }
        Ok(process)
    }

    pub(crate) fn exit_code(&self) -> Result<Option<u32>, Error> {
        if !self.exited()? {
            return Ok(None);
        }
        let mut code = 0;
        // SAFETY: The signaled process handle remains live during the query.
        unsafe { GetExitCodeProcess(self.handle(), &mut code)? };
        Ok(Some(code))
    }

    /// Require a signaled process and a matching Application Error report.
    /// Unavailable, late, ambiguous and ordinary exits never authorize retention.
    pub(crate) fn crash_confirmed(&self) -> bool {
        let Ok(Some(code)) = self.exit_code() else {
            return false;
        };
        if code & 0x8000_0000 == 0 {
            return false;
        }
        corroborated(|| reported(self.pid, self.created, code))
    }
}

// The process can signal before the corresponding event becomes readable.
// Refresh only exhausted or timed-out snapshots, after capture has stopped.
// No retry is allowed to move the deadline anchored to the last live step.
fn corroborated(mut query: impl FnMut() -> windows::core::Result<bool>) -> bool {
    let start = Instant::now();
    let limit = Duration::from_millis(150);
    for delay in [0, 10, 30, 60] {
        let delay = Duration::from_millis(delay);
        if start.elapsed() + delay >= limit || crate::stop::cancelled() {
            return false;
        }
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        if start.elapsed() >= limit || crate::stop::cancelled() {
            return false;
        }
        match query() {
            Ok(found) => return found && start.elapsed() < limit,
            Err(e)
                if [ERROR_NO_MORE_ITEMS, ERROR_TIMEOUT]
                    .iter()
                    .any(|code| e.code() == HRESULT::from_win32(code.0)) => {}
            Err(_) => return false,
        }
    }
    false
}

// Match case variants conservatively when testing uniqueness. The final
// executable path and identity are always compared exactly, never folded.
fn same_image(raw: &[u16], name: &str) -> bool {
    if raw.iter().all(|&c| c < 128) && name.is_ascii() {
        return raw.len() == name.len()
            && raw
                .iter()
                .zip(name.bytes())
                .all(|(&a, b)| (a as u8).eq_ignore_ascii_case(&b));
    }
    String::from_utf16(raw).is_ok_and(|text| {
        text.chars()
            .flat_map(char::to_uppercase)
            .eq(name.chars().flat_map(char::to_uppercase))
    })
}

fn snapshot(name: Option<&str>) -> Result<(HashMap<u32, u32>, Vec<u32>), Error> {
    let mut parents = HashMap::new();
    let mut candidates = Vec::new();
    let mut item = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: Snapshot ownership transfers once to CloseHandle. The initialized
    // structure is writable through each synchronous ToolHelp call.
    let snapshot = unsafe { Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?) };
    // SAFETY: The owned snapshot and initialized structure outlive enumeration.
    unsafe {
        Process32FirstW(*snapshot, &mut item)?;
    }
    loop {
        let pid = item.th32ProcessID;
        if parents.len() >= 32768 || parents.insert(pid, item.th32ParentProcessID).is_some() {
            return Err(Error::Identity);
        }
        let end = item
            .szExeFile
            .iter()
            .position(|&v| v == 0)
            .ok_or(Error::Identity)?;
        if name.is_some_and(|name| same_image(&item.szExeFile[..end], name)) {
            if candidates.len() >= 128 {
                return Err(Error::Identity);
            }
            candidates.push(pid);
        }
        // SAFETY: Same snapshot, size and output slot as the first read.
        if let Err(err) = unsafe { Process32NextW(*snapshot, &mut item) } {
            if err.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) {
                break;
            }
            return Err(err.into());
        }
    }
    Ok((parents, candidates))
}

fn descends(parents: &HashMap<u32, u32>, mut pid: u32, ancestor: u32) -> Result<bool, Error> {
    for _ in 0..128 {
        if pid == ancestor {
            return Ok(true);
        }
        let Some(&next) = parents.get(&pid) else {
            return Ok(false);
        };
        if next == 0 {
            return Ok(false);
        }
        pid = next;
    }
    Err(Error::Identity)
}

fn discord_root(parents: &HashMap<u32, u32>, candidates: &[u32], game: u32) -> Result<u32, Error> {
    // An isolated orphan helper does not establish a desktop process tree.
    if !parents.contains_key(&game) || candidates.len() < 2 {
        return Err(Error::Identity);
    }
    let pid = unique_root(parents, candidates)?;
    if descends(parents, game, pid)? || descends(parents, pid, game)? {
        return Err(Error::Identity);
    }
    Ok(pid)
}

// Electron-style helpers are part of their parent source, never independent
// approvals. Multiple roots, cycles and missing candidates cannot authorize.
fn unique_root(parents: &HashMap<u32, u32>, candidates: &[u32]) -> Result<u32, Error> {
    let mut root = None;
    for &pid in candidates {
        let parent = *parents.get(&pid).ok_or(Error::Identity)?;
        if !candidates.contains(&parent) && root.replace(pid).is_some() {
            return Err(Error::Identity);
        }
    }
    let pid = root.ok_or(Error::Identity)?;
    for &candidate in candidates {
        if !descends(parents, candidate, pid)? {
            return Err(Error::Identity);
        }
    }
    Ok(pid)
}

fn version(name: &str) -> bool {
    let Some(raw) = name.strip_prefix("app-") else {
        return false;
    };
    let mut fields = raw.split('.');
    (0..3).all(|_| {
        fields
            .next()
            .is_some_and(|v| !v.is_empty() && v.len() <= 8 && v.bytes().all(|b| b.is_ascii_digit()))
    }) && fields.next().is_none()
}

fn desktop(local: &Path, image: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = local.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let drive = [u16::from(letter), 58, 92, 0];
    // SAFETY: The terminated drive root is local to this call. Require DRIVE_FIXED.
    if unsafe { GetDriveTypeW(PCWSTR(drive.as_ptr())) } != 3 {
        return false;
    }
    let Some(folder) = image.parent() else {
        return false;
    };
    if !local.is_absolute()
        || folder.parent() != Some(local.join("Discord").as_path())
        || !folder
            .file_name()
            .and_then(|f| f.to_str())
            .is_some_and(version)
        || !image
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("Discord.exe"))
    {
        return false;
    }
    image.ancestors().all(|part| {
        symlink_metadata(part)
            .is_ok_and(|meta| meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
    })
}

fn signed(image: &Path) -> Result<bool, Error> {
    // Keep the same file open, denying writers and replacement while verifying.
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(image)?;
    let path: Vec<_> = image.as_os_str().encode_wide().chain([0]).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: The file, UTF-16 path and initialized FILE arm outlive both
    // WinTrust calls. Provider data and its leaf certificate are borrowed only
    // while verification state is live. Always dispatch CLOSE, even on failure.
    unsafe {
        let status = WinVerifyTrustEx(HWND::default(), &mut action, &mut data);
        let leaf_org = || -> Option<bool> {
            let provider =
                std::ptr::NonNull::new(WTHelperProvDataFromStateData(data.hWVTStateData))?;
            let signer = std::ptr::NonNull::new(WTHelperGetProvSignerFromChain(
                provider.as_ptr(),
                0,
                false,
                0,
            ))?;
            let cert = WTHelperGetProvCertFromChain(signer.as_ptr(), 0).as_ref()?;
            let mut value = [0u16; 128];
            let count = CertGetNameStringW(
                cert.pCert.as_ref()?,
                CERT_NAME_ATTR_TYPE,
                0,
                Some(szOID_ORGANIZATION_NAME.as_ptr().cast()),
                Some(&mut value),
            );
            Some(
                value
                    .get(..count as usize)?
                    .iter()
                    .copied()
                    .eq("Discord Inc.\0".encode_utf16()),
            )
        };
        let verified = status == 0 && !data.hWVTStateData.is_invalid() && leaf_org() == Some(true);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let closed = WinVerifyTrustEx(HWND::default(), &mut action, &mut data);
        Ok(verified && closed == 0)
    }
}

// The Windows Application Error provider publishes the two identity fields as
// HexInt32 / HexInt64 and ExceptionCode as a hex string. Never request text,
// file names, command lines or any other fields from the application log.
#[repr(C)]
#[derive(Default)]
struct Report {
    values: [EVT_VARIANT; 3],
    text: [u16; 32],
}

impl Report {
    fn matches(&self, pid: u32, created: u64, code: u32) -> bool {
        let [process, start, exception] = &self.values;
        if process.Type != EvtVarTypeHexInt32.0 as u32
            || start.Type != EvtVarTypeHexInt64.0 as u32
            || exception.Type != EvtVarTypeString.0 as u32
        {
            return false;
        }
        // SAFETY: The exact scalar tags above select the active union fields.
        // Compare the string address against our owned buffer. Never dereference
        // the returned pointer or permit a search beyond the supplied storage.
        let pointer = unsafe {
            if process.Anonymous.UInt32Val != pid || start.Anonymous.UInt64Val != created {
                return false;
            }
            exception.Anonymous.StringVal.as_ptr()
        };
        let Some(offset) = pointer.addr().checked_sub(self.text.as_ptr().addr()) else {
            return false;
        };
        if !offset.is_multiple_of(2) {
            return false;
        }
        let Some(text) = self.text.get(offset / 2..) else {
            return false;
        };
        let Some(end) = text.iter().position(|&c| c == 0) else {
            return false;
        };
        let Ok(raw) = String::from_utf16(&text[..end]) else {
            return false;
        };
        let raw = raw.strip_prefix("0x").unwrap_or(&raw);
        raw.len() == 8 && u32::from_str_radix(raw, 16) == Ok(code)
    }
}

fn reported(pid: u32, created: u64, code: u32) -> windows::core::Result<bool> {
    let paths = [
        w!("Event/EventData/Data[@Name='ProcessId']"),
        w!("Event/EventData/Data[@Name='ProcessCreationTime']"),
        w!("Event/EventData/Data[@Name='ExceptionCode']"),
    ];
    // SAFETY: Static, terminated paths and query. These calls transfer
    // distinct event handles to local owners which close via EvtClose.
    let (query, context) = unsafe {
        let query = Owned::new(EvtQuery(
            None,
            w!("Application"),
            w!(
                "*[System[Provider[@Guid='{a0e9b465-b939-57d7-b27d-95d8e925ff57}'] and EventID=1000 and TimeCreated[timediff(@SystemTime) <= 60000]]]"
            ),
            EvtQueryChannelPath.0 | EvtQueryReverseDirection.0,
        )?);
        let context = Owned::new(EvtCreateRenderContext(
            Some(&paths),
            EvtRenderContextValues.0,
        )?);
        (query, context)
    };
    for index in 0..8 {
        let mut item = [0];
        let mut count = 0;
        // SAFETY: The query stays on its creating thread. One writable slot,
        // a bounded wait, and one owned result on a successful read.
        let event = unsafe {
            EvtNext(
                *query,
                &mut item,
                if index == 0 { 15 } else { 0 },
                0,
                &mut count,
            )?;
            Owned::new(EVT_HANDLE(item[0]))
        };
        if count != 1 || event.is_invalid() {
            return Ok(false);
        }
        let mut report = Report::default();
        let (mut bytes, mut fields) = (0, 0);
        // SAFETY: The C-layout, aligned report holds three EVT_VARIANTs
        // followed by bounded UTF-16 storage. No view survives this scope.
        unsafe {
            EvtRender(
                Some(*context),
                *event,
                EvtRenderEventValues.0,
                size_of::<Report>() as u32,
                Some((&raw mut report).cast()),
                &mut bytes,
                &mut fields,
            )?;
        }
        if fields == 3 && report.matches(pid, created, code) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_separate_discord_tree_is_eligible() -> Result<(), Error> {
        let parents = HashMap::from([(8, 0), (12, 0), (15, 12), (16, 15), (21, 0)]);
        assert_eq!(discord_root(&parents, &[15, 12], 8)?, 12);
        for (game, ids) in [
            (12, vec![12, 15]),
            (16, vec![12, 15]),
            (8, vec![12, 21]),
            (8, vec![12]),
            (8, vec![]),
        ] {
            assert!(discord_root(&parents, &ids, game).is_err());
        }
        assert!(discord_root(&HashMap::from([(8, 0), (12, 8), (15, 12)]), &[12, 15], 8).is_err());
        assert!(descends(&HashMap::from([(1, 2), (2, 1)]), 1, 3).is_err());
        assert!(version("app-1.0.9001"));
        for bad in [
            "app-",
            "app-1.0",
            "app-1.0.x",
            "app-1.0.1.extra",
            "app-1..0",
        ] {
            assert!(!version(bad));
        }
        Ok(())
    }

    #[test]
    fn crash_requires_matching_creation_time_and_exception() {
        let mut report = Report::default();
        let code = 0xc0000005;
        report.text[..8].copy_from_slice(&"c0000005".encode_utf16().collect::<Vec<_>>());
        report.values[0].Type = EvtVarTypeHexInt32.0 as u32;
        report.values[0].Anonymous.UInt32Val = 7;
        report.values[1].Type = EvtVarTypeHexInt64.0 as u32;
        report.values[1].Anonymous.UInt64Val = 123;
        report.values[2].Type = EvtVarTypeString.0 as u32;
        report.values[2].Anonymous.StringVal = PCWSTR(report.text.as_ptr());
        assert!(report.matches(7, 123, code));
        assert!(!report.matches(7, 124, code));
        assert!(!report.matches(8, 123, code));
        assert!(!report.matches(7, 123, code + 1));
        report.values[2].Anonymous.StringVal = PCWSTR::null();
        assert!(!report.matches(7, 123, code));
    }

    #[test]
    fn only_transient_crash_report_lag_can_be_retried() {
        let mut attempts = 0;
        assert!(corroborated(|| {
            attempts += 1;
            if attempts == 1 {
                Err(HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0).into())
            } else {
                Ok(true)
            }
        }));
        assert_eq!(attempts, 2);
        assert!(!corroborated(|| Ok(false)));
        let mut denied = 0;
        assert!(!corroborated(|| {
            denied += 1;
            Err(windows::Win32::Foundation::E_ACCESSDENIED.into())
        }));
        assert_eq!(denied, 1);
    }

    #[test]
    fn live_process_is_never_a_crash() -> Result<(), Error> {
        assert!(Process::open(0).is_err());
        let this = Process::open(std::process::id())?;
        assert_eq!(this.pid(), std::process::id());
        assert!(!this.exited()?);
        assert_eq!(this.exit_code()?, None);
        assert!(!this.crash_confirmed());
        Ok(())
    }

    #[test]
    #[ignore = "requires one running signed Discord desktop client, metadata only"]
    fn signed_discord_is_distinct_and_live() -> Result<(), Error> {
        let peer = Process::discord(std::process::id())?;
        assert!(!peer.exited()?);
        assert!(Process::discord(peer.pid()).is_err());
        Ok(())
    }
}
