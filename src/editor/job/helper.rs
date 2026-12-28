//! Launch trusted editor helpers in a private Windows job at process creation.
//! The editor alone owns the job. If Windows tears down the editor without
//! running Rust destructors, closing that handle also stops the helper.
use super::Tool;
use crate::{Error, Result};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, PipeReader},
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{
            HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        System::{JobObjects::*, Threading::*},
    },
    core::{HSTRING, Owned, PWSTR},
};

pub(super) struct Helper {
    process: Owned<HANDLE>,
    job: Option<Owned<HANDLE>>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        // Closing the only job handle terminates any remaining work. Wait
        // before the caller joins readers and removes a partial output.
        drop(self.job.take());
        // SAFETY: this worker retains the process handle through the wait.
        unsafe {
            let _ = WaitForSingleObject(*self.process, INFINITE);
        }
    }
}

impl Helper {
    /// Keep polling cancellation at 20 ms intervals. A signaled process can
    /// legitimately have exit code STILL_ACTIVE, so check the wait result.
    pub(super) fn poll(&self) -> Result<Option<u32>> {
        // SAFETY: we exclusively own the open process handle. Windows only
        // writes the local exit code on a successful synchronous query.
        unsafe {
            match WaitForSingleObject(*self.process, 20) {
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    GetExitCodeProcess(*self.process, &mut code)?;
                    Ok(Some(code))
                }
                WAIT_TIMEOUT => Ok(None),
                _ => Err(windows::core::Error::from_thread().into()),
            }
        }
    }

    pub(super) fn spawn(
        bin: &Path,
        tool: Tool,
        args: &[OsString],
    ) -> Result<(Self, PipeReader, PipeReader)> {
        let app = bin.join(tool.name());
        let mut line = command(&app, args)?;
        let env = environment(bin);
        let stdin = File::open(r"\\.\NUL")?;
        let (stdout, out) = io::pipe()?;
        let (stderr, err) = io::pipe()?;
        let streams = [
            HANDLE(stdin.as_raw_handle()),
            HANDLE(out.as_raw_handle()),
            HANDLE(err.as_raw_handle()),
        ];

        let job = kill_on_close()?;
        // The editor never passes this job handle to the child. Every
        // launch has its own handle list, including during parallel decode.
        let jobs = [*job];
        let mut bytes = 0;
        // SAFETY: a null list queries the required byte count. We use two
        // attributes, the job list and the stdio handle list.
        unsafe {
            let _ = InitializeProcThreadAttributeList(None, 2, None, &mut bytes);
        }
        if bytes == 0 || bytes > 65_536 {
            return Err(Error::Worker);
        }
        let mut buffer = vec![0u128; bytes.div_ceil(size_of::<u128>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
        // SAFETY: aligned storage covers the queried size. The list guard
        // is installed only after success and drops before storage, jobs
        // and streams. The private pipe ends and NUL are open and uniquely
        // owned until CreateProcessW duplicates them into the new process.
        let process = unsafe {
            InitializeProcThreadAttributeList(Some(list), 2, None, &mut bytes)?;
            let _list = Attributes(list);
            for &handle in &streams {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)?;
            }
            for (attribute, values) in [
                (PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_slice()),
                (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, streams.as_slice()),
            ] {
                UpdateProcThreadAttribute(
                    list,
                    0,
                    attribute as usize,
                    Some(values.as_ptr().cast()),
                    size_of_val(values),
                    None,
                    None,
                )?;
            }
            let info = STARTUPINFOEXW {
                StartupInfo: STARTUPINFOW {
                    cb: size_of::<STARTUPINFOEXW>() as u32,
                    dwFlags: STARTF_USESTDHANDLES,
                    hStdInput: streams[0],
                    hStdOutput: streams[1],
                    hStdError: streams[2],
                    ..Default::default()
                },
                lpAttributeList: list,
            };
            let mut result = PROCESS_INFORMATION::default();
            // The SDK pins the absolute program and its directory. All
            // buffers are terminated and the command is mutable. The EX
            // prefix is repr(C) and the flag requests its full size.
            CreateProcessW(
                &HSTRING::from(app.as_path()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                Some(env.as_ptr().cast()),
                &HSTRING::from(bin),
                (&raw const info).cast(),
                &mut result,
            )?;
            // Each returned handle belongs to this worker for one close.
            drop(Owned::new(result.hThread));
            Owned::new(result.hProcess)
        };
        Ok((
            Self {
                process,
                job: Some(job),
            },
            stdout,
            stderr,
        ))
    }
}

struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: spawn creates this guard once for an initialized list and
        // holds all attribute values and backing storage through this call.
        unsafe { DeleteProcThreadAttributeList(self.0) }
    }
}

fn kill_on_close() -> Result<Owned<HANDLE>> {
    let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: unnamed and noninheritable. The unique returned handle goes
    // straight into a guard. Windows copies the complete limit block here.
    unsafe {
        let job = Owned::new(CreateJobObjectW(None, None)?);
        SetInformationJobObject(
            *job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
        Ok(job)
    }
}

// The fixed FFmpeg options and Windows paths contain no double quotes.
// No shell or interpolated command. Quote every argument independently,
// doubling trailing backslashes before the closing quote for the CRT.
fn command(app: &Path, args: &[OsString]) -> Result<Vec<u16>> {
    let mut line = Vec::new();
    for arg in std::iter::once(app.as_os_str()).chain(args.iter().map(OsString::as_os_str)) {
        if !line.is_empty() {
            line.push(b' ' as u16);
        }
        line.push(b'"' as u16);
        let mut slashes = 0;
        for unit in arg.encode_wide() {
            if unit == 0 || unit == b'"' as u16 {
                return Err(Error::Destination);
            }
            slashes = if unit == b'\\' as u16 { slashes + 1 } else { 0 };
            line.push(unit);
        }
        line.extend(std::iter::repeat_n(b'\\' as u16, slashes));
        line.push(b'"' as u16);
        if line.len() >= 32_767 {
            return Err(Error::Invalid(
                "Media command too long. Try a shorter folder path.",
            ));
        }
    }
    line.push(0);
    Ok(line)
}

fn environment(bin: &Path) -> Vec<u16> {
    // A sorted Unicode environment with a second terminator. Never inherit
    // FFREPORT or an unreviewed PATH from the launching shell.
    let mut block = Vec::new();
    for key in [
        "LOCALAPPDATA",
        "PATH",
        "SystemRoot",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "WINDIR",
    ] {
        let value = if key == "PATH" {
            bin.as_os_str().to_owned()
        } else if let Some(value) = std::env::var_os(key) {
            value
        } else {
            continue;
        };
        block.extend(key.encode_utf16());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdk;
    use windows::core::BOOL;

    #[test]
    fn quotes_paths_and_rejects_embedded_delimiters() -> Result<()> {
        let app = Path::new(r"C:\demo tools\ffmpeg.exe");
        let line = command(app, &["".into(), r"α x\".into(), "a&b".into()])?;
        assert_eq!(
            String::from_utf16_lossy(&line),
            "\"C:\\demo tools\\ffmpeg.exe\" \"\" \"α x\\\\\" \"a&b\"\0",
        );
        for value in ["a\0b", "a\"b"] {
            assert!(command(app, &[value.into()]).is_err());
        }
        assert!(command(app, &["x".repeat(32_767).into()]).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "starts a pinned helper and exercises process-creation failure"]
    fn started_helper_belongs_to_our_job_and_missing_helper_fails_closed() -> Result<()> {
        let bin = sdk::verified_bin()?;
        let args = [
            "-v",
            "error",
            "-nostdin",
            "-re",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:d=5",
            "-f",
            "null",
            "-",
        ]
        .map(OsString::from);
        let (child, _out, _err) = Helper::spawn(bin, Tool::Ffmpeg, &args)?;
        let job = child.job.as_deref().ok_or(Error::Worker)?;
        let mut member = BOOL::default();
        // SAFETY: our worker owns both handles across this synchronous query.
        unsafe { IsProcessInJob(*child.process, Some(*job), &mut member)? };
        assert!(member.as_bool());
        assert_eq!(child.poll()?, None);
        drop(child);
        // The pinned executable is a file, so it cannot be the directory
        // of another helper. No real installation or permissions change.
        let missing = bin.join(Tool::Ffmpeg.name());
        assert!(Helper::spawn(&missing, Tool::Probe, &[]).is_err());
        Ok(())
    }
}
