//! Exercise variable frame timing and detect even a single unwanted picture.
//! No user-supplied media, playback hardware or recording process is needed.
use crate::{Job, Result, Tool, inspect, render};
use kerwham::edit::{Format, Mode, Request, resolve};
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        for name in ["input.mp4", "fast.mp4", "precise.mp4"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn create_source(path: &Path, job: &Job) -> Result<()> {
    // IDs 0..35 are separated by six luma codes. Every third frame lasts
    // 150 ms rather than 100 ms, with a refresh every six frames.
    let source = concat!(
        "nullsrc=s=160x90:r=10:d=3.6,geq=lum=16+6*N:cb=128:cr=128,",
        "settb=1/1000,setpts='N*100+floor(N/3)*50'"
    );
    let mut command = Vec::from(
        [
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-f",
            "lavfi",
            "-i",
            source,
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo:d=4.15",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-bf",
            "0",
            "-g",
            "6",
            "-sc_threshold",
            "0",
            "-fps_mode",
            "passthrough",
            "-enc_time_base:v",
            "filter",
            "-c:a",
            "aac",
            "-movie_timescale",
            "48000",
            "-video_track_timescale",
            "1000",
        ]
        .map(OsString::from),
    );
    command.push(path.into());
    job.run(Tool::Ffmpeg, &command, 0)?;
    Ok(())
}

fn check_markers(path: &Path, job: &Job, ids: &[u8]) -> Result<()> {
    // Preserve source cadence. Sampling four luma values avoids a range
    // conversion or any assumptions about RGB coefficients.
    let mut command = Vec::from(
        [
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-xerror",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
            "-i",
        ]
        .map(OsString::from),
    );
    command.push(path.into());
    command.extend(
        [
            "-map",
            "0:v:0",
            "-vf",
            "crop=2:2:0:0,extractplanes=y",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "pipe:1",
        ]
        .map(OsString::from),
    );
    let pixels = job.run(Tool::Ffmpeg, &command, 36 * 4)?;
    assert_eq!(pixels.len(), ids.len() * 4);
    let (groups, _) = pixels.as_chunks::<4>();
    for (group, &id) in groups.iter().zip(ids) {
        let expected = 16 + 6 * id;
        assert!(
            group.iter().all(|&value| value.abs_diff(expected) <= 2),
            "expected picture {id}, decoded luma {group:?}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires the pinned FFmpeg SDK and a writable temporary folder"]
fn muted_vfr_cuts_preserve_every_retained_picture_and_timestamp() -> Result<()> {
    let path = std::env::temp_dir().join(format!("Kerwham VFR {}", std::process::id()));
    fs::create_dir(&path)?;
    let files = Files(path);
    let job = Job::default();
    let input = files.0.join("input.mp4");
    create_source(&input, &job)?;
    let original = fs::read(&input)?;
    let media = inspect::inspect(&input, &job)?;
    assert_eq!((media.video.len(), media.audio.len()), (36, 1));
    check_markers(&input, &job, &(0..36).collect::<Vec<_>>())?;

    for (mode, name, ids, times) in [
        (
            Mode::Fast,
            "fast.mp4",
            (6..12).chain(18..22).chain(30..33),
            [
                (700_000, 1_400_000),
                (2_100_000, 2_550_000),
                (3_500_000, 3_850_000),
            ],
        ),
        (
            Mode::Precise,
            "precise.mp4",
            (2..12).chain(17..22).chain(25..33),
            [
                (200_000, 1_400_000),
                (1_950_000, 2_550_000),
                (2_900_000, 3_850_000),
            ],
        ),
    ] {
        let plan = resolve(
            &media,
            &Request {
                format: Format::Mp4,
                mode,
                start_us: 125_000,
                end_us: 3_890_000,
                cuts: vec![(1_490_000, 1_890_000), (2_600_000, 2_860_000)],
                gains: vec![0],
            },
        )?;
        let actual: Vec<_> = plan
            .intervals
            .iter()
            .map(|i| (i.start_us, i.end_us))
            .collect();
        assert_eq!(actual, times);
        let duration = times.iter().map(|(a, b)| b - a).sum::<i64>();
        let output = files.0.join(name);
        render::render(&input, &media, &plan, true, &output, &job)?;
        render::verify(&output, &plan, &job)?;
        let copy = inspect::inspect(&output, &job)?;
        assert!(copy.audio.is_empty());
        assert_eq!(copy.duration_us, duration);

        // These IDs follow directly from the generator, independent of the
        // resolver and its interpretation of the packet table.
        let ids: Vec<u8> = ids.collect();
        check_markers(&output, &job, &ids)?;
        assert_eq!(copy.video.len(), ids.len());
        let mut pts = 0;
        for (frame, id) in copy.video.iter().zip(ids) {
            assert_eq!(frame.start_us, pts);
            pts += if id % 3 == 2 { 150_000 } else { 100_000 };
            assert_eq!(frame.end_us, pts);
        }
        assert_eq!(pts, duration);
        assert!(fs::read(&input)? == original);
    }
    Ok(())
}
