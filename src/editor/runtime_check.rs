//! Noninteractive verification of a relocated editor. Never open settings,
//! user clips or an input device. Use the same export and decode as the UI.
use crate::{Job, Result, Tool, gallery, render, work::Clip};
use kerwham::edit::{Format, Mode, Request, resolve};
use std::{ffi::OsString, fs, path::PathBuf};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["input.mp4", "trim.mp4", "audio.mp3"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

pub(super) fn check() -> Result<()> {
    let path = std::env::temp_dir().join(format!("Kerwham check {}", std::process::id()));
    fs::create_dir(&path)?;
    let dir = Scratch(path);
    let _folder = gallery::open_folder(&dir.0)?;
    let input = dir.0.join("input.mp4");
    let job = Job::default();
    let mut args = Vec::from(
        [
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=160x90:r=10:d=2[out0];sine=f=500:r=48000:d=2[out1]",
            "-map",
            "0",
            "-c:v",
            "libx264",
            "-bf",
            "0",
            "-g",
            "10",
            "-c:a",
            "aac",
            "-ac",
            "2",
            "-metadata:s:a:0",
            "handler_name=Game",
        ]
        .map(OsString::from),
    );
    args.push(input.clone().into());
    job.run(Tool::Ffmpeg, &args, 0)?;
    let clip = Clip::open(gallery::Entry::load(&input)?, &job)?;
    for (format, name) in [(Format::Mp4, "trim.mp4"), (Format::Mp3, "audio.mp3")] {
        let plan = resolve(
            &clip.media,
            &Request {
                format,
                mode: Mode::Precise,
                start_us: 200_000,
                end_us: 1_200_000,
                cuts: vec![],
                gains: vec![100],
            },
        )?;
        let output = dir.0.join(name);
        render::render(&input, &clip.media, &plan, true, &output, &job)?;
        render::verify(&output, &plan, &job)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the staged FFmpeg runtime, synthetic inputs only"]
fn precise_video_and_mp3() -> Result<()> {
    check()
}
