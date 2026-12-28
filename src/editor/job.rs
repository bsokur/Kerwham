//! One child per job, no shell or inherited stdin. Drain both pipes while
//! polling cancellation. Join readers and reap before the output guard drops.
use super::{Error, Result, sdk};
mod helper;
use helper::Helper;
use std::{
    ffi::OsString,
    io::{self, PipeReader, Read},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Tool {
    Probe,
    Ffmpeg,
}
impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Probe => "ffprobe.exe",
            Self::Ffmpeg => "ffmpeg.exe",
        }
    }
}
#[derive(Default)]
pub(crate) struct Job {
    stop: AtomicBool,
    percent: Arc<AtomicU8>,
}

impl Job {
    pub(crate) fn cancel(&self) {
        self.stop.store(true, Ordering::Release);
    }
    pub(crate) fn check(&self) -> Result<()> {
        if self.stop.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
    pub(crate) fn percent(&self) -> u8 {
        self.percent.load(Ordering::Relaxed)
    }
    pub(crate) fn run(&self, tool: Tool, args: &[OsString], max_stdout: usize) -> Result<Vec<u8>> {
        self.execute(tool, args, move |stdout| {
            let (data, overflow) = read_pipe(stdout, max_stdout, None, &AtomicU8::new(0))?;
            if overflow {
                return Err(Error::Invalid("The clip exceeds the inspection limit."));
            }
            Ok(data)
        })
    }
    /// Consume raw media incrementally, never retaining the entire decode.
    /// Readers blocked on a bounded queue must be released by their owner
    /// before it waits for cancellation. The child and readers are joined here.
    pub(crate) fn stream<T: Send + 'static>(
        &self,
        args: &[OsString],
        read: impl FnOnce(PipeReader) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.execute(Tool::Ffmpeg, args, read)
    }
    pub(crate) fn progress(&self, args: &[OsString], duration_us: i64) -> Result<()> {
        let mut cmd = vec!["-progress".into(), "pipe:1".into(), "-nostats".into()];
        cmd.extend_from_slice(args);
        let percent = Arc::clone(&self.percent);
        self.stream(&cmd, move |stdout| {
            read_pipe(stdout, 0, Some(duration_us), &percent)?;
            Ok(())
        })?;
        self.percent.store(100, Ordering::Relaxed);
        Ok(())
    }
    fn execute<T: Send + 'static>(
        &self,
        tool: Tool,
        args: &[OsString],
        read: impl FnOnce(PipeReader) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.check()?;
        let bin = sdk::verified_bin()?;
        self.check()?;
        let start = Instant::now();
        let (child, stdout, stderr) = Helper::spawn(bin, tool, args)?;
        let out = thread::Builder::new().spawn(move || read(stdout))?;
        let err = match thread::Builder::new()
            .spawn(move || read_pipe(stderr, 65536, None, &AtomicU8::new(0)))
        {
            Ok(t) => t,
            Err(e) => {
                drop(child);
                let _ = out.join();
                return Err(e.into());
            }
        };
        let status = loop {
            if let Err(e) = self.check() {
                break Err(e);
            }
            if start.elapsed()
                >= Duration::from_secs(match tool {
                    Tool::Probe => 120,
                    _ => 3600,
                })
            {
                break Err(Error::Invalid("The media operation timed out."));
            }
            match child.poll() {
                Ok(Some(s)) => break Ok(s),
                Err(e) => break Err(e),
                Ok(None) => {}
            }
        };
        drop(child);
        let bytes = out.join();
        let diagnostics = err.join();
        let status = status?;
        let (detail, _) = diagnostics.map_err(|_| Error::Worker)??;
        self.check()?;
        if status != 0 {
            return Err(Error::Tool(tool, Some(status as i32), detail));
        }
        bytes.map_err(|_| Error::Worker)?
    }
}

fn read_pipe(
    mut stream: impl Read,
    cap: usize,
    duration: Option<i64>,
    percent: &AtomicU8,
) -> io::Result<(Vec<u8>, bool)> {
    let mut buf = [0u8; 8192];
    let mut bytes = Vec::new();
    let mut overflow = false;
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if let Some(total) = duration {
            for &byte in &buf[..n] {
                if byte == b'\n' {
                    if let Some(time) = bytes
                        .strip_prefix(b"out_time_us=")
                        .and_then(|v| std::str::from_utf8(v).ok())
                        .and_then(|v| v.trim().parse::<i64>().ok())
                    {
                        percent.store(
                            (time.saturating_mul(100) / total.max(1)).clamp(0, 99) as u8,
                            Ordering::Relaxed,
                        );
                    }
                    bytes.clear();
                } else if bytes.len() < 128 {
                    bytes.push(byte);
                }
            }
        } else {
            let keep = cap.saturating_sub(bytes.len()).min(n);
            bytes.extend_from_slice(&buf[..keep]);
            overflow |= keep < n;
        }
    }
    Ok((bytes, overflow))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retain_bounded_diagnostics_and_parse_progress() -> io::Result<()> {
        let pct = AtomicU8::new(0);
        assert_eq!(
            read_pipe(&[7u8; 65537][..], 65536, None, &pct)?,
            (vec![7; 65536], true)
        );
        read_pipe(&b"fps=1\nout_time_us=425000\r\n"[..], 0, Some(500000), &pct)?;
        assert_eq!(pct.load(Ordering::Relaxed), 85);
        Ok(())
    }
}
