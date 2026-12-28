//! Exercise the real helper and writer reservation across a process boundary.
use super::*;
use crate::{
    Tool,
    gallery::{scan, tests::scratch, usage},
};
use std::{
    env,
    ffi::OsString,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

const CHILD: &str = "KERWHAM_TEST_INTERRUPTED_EXPORT";
const ORIGINAL: &str = "test source α.wav";

struct Fixture(Child);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run_export() -> Result<()> {
    let dir = env::current_dir()?;
    let source = dir.join(ORIGINAL);
    let size = source.metadata()?.len();
    let out = Output::reserve(&dir, "wav", size, Some(2 * size))?;
    // Pace the file read so the other process can interrupt an active write.
    let mut args = Vec::from(["-v", "error", "-nostdin", "-n", "-re", "-i"].map(OsString::from));
    args.push(source.into());
    args.extend(["-c:a", "pcm_s16le"].map(OsString::from));
    args.push(out.path().into());
    Job::default().progress(&args, 8_000_000)?;
    Err(Error::Invalid("The fixture was not interrupted."))
}

fn pending(dir: &Path, editor: &mut Fixture) -> Result<PathBuf> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) && editor.0.try_wait()?.is_none() {
        for item in fs::read_dir(dir)? {
            let item = item?;
            if item.file_type()?.is_dir()
                && item.file_name().to_string_lossy().starts_with(".kerwham-")
            {
                let path = item.path().join("render.wav");
                if path.try_exists()? && exclusive(&path).is_err() {
                    return Ok(path);
                }
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(Error::Worker)
}

#[test]
#[ignore = "terminates only a disposable editor test process during a generated WAV export"]
fn interrupted_export_releases_helper_and_writer_slot() -> Result<()> {
    if env::var_os(CHILD).is_some() {
        return run_export();
    }
    let dir = scratch("interruption")?;
    let source = dir.join(ORIGINAL);
    let mut args = Vec::from(
        [
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo:d=8",
        ]
        .map(OsString::from),
    );
    args.push(source.clone().into());
    let job = Job::default();
    job.run(Tool::Ffmpeg, &args, 0)?;
    let before = fs::read(&source)?;
    let size = before.len() as u64;
    let mut editor = Fixture(
        Command::new(env::current_exe()?)
            .current_dir(&dir)
            .env(CHILD, "1")
            .args(["--exact", "gallery::publish::interruption::interrupted_export_releases_helper_and_writer_slot", "--ignored"])
            .spawn()?,
    );
    let partial = pending(&dir, &mut editor)?;
    let busy = storage::Reservation::acquire(&dir, Some(2 * size), size).is_err();
    editor.0.kill()?;
    editor.0.wait()?;

    // The parent process is gone, so only a surviving helper could continue
    // to hold the WAV open. Bound the failure path by the finite test input.
    let start = Instant::now();
    while exclusive(&partial).is_err() {
        if start.elapsed() > Duration::from_secs(12) {
            return Err(Error::Worker);
        }
        thread::sleep(Duration::from_millis(20));
    }
    let elapsed = start.elapsed();
    eprintln!("Interrupted export released output in {elapsed:?}");
    assert_eq!(fs::read(&source)?, before);
    assert_eq!(scan(&dir, &job)?.len(), 1);
    assert_eq!(usage(&dir)?, size);
    assert!(storage::Reservation::acquire(&dir, Some(2 * size), size + 1).is_err());
    drop(storage::Reservation::acquire(&dir, Some(2 * size), size)?);
    // Only this test knows which private scratch file it created.
    remove(exclusive(&partial)?)?;
    fs::remove_dir(parent(&partial)?)?;
    fs::remove_file(source)?;
    fs::remove_dir(dir)?;
    assert!(busy, "recorder reservation competed with the active export");
    assert!(
        elapsed < Duration::from_secs(2),
        "helper outlived the editor"
    );
    Ok(())
}
