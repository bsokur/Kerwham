use super::*;
use crate::{Tool, gallery::Entry};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[test]
fn late_pictures_do_not_cross_part_boundaries() -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(BACKLOG);
    let mut next = None;
    let send = |index, part_end| {
        tx.send(Timed {
            index,
            part_end,
            frame: Frame {
                pixels: vec![index as u8],
            },
        })
        .map_err(|_| Error::Worker)
    };
    send(4, 6)?;
    send(5, 6)?;
    assert!(take_due(&rx, &mut next, 3).is_none());
    // Both the held picture and the channel still belong to the old part.
    assert!(take_due(&rx, &mut next, 80).is_none());
    send(80, 83)?;
    send(81, 83)?;
    send(245, 246)?;
    assert_eq!(
        take_due(&rx, &mut next, 81).ok_or(Error::Worker)?.pixels,
        [81]
    );
    assert!(take_due(&rx, &mut next, 82).is_none());
    assert_eq!(
        take_due(&rx, &mut next, 245).ok_or(Error::Worker)?.pixels,
        [245]
    );
    Ok(())
}

#[test]
fn sample_lookups_respect_variable_half_open_intervals() {
    let table = [
        Picture {
            start_us: 0,
            end_us: 100_000,
            independent: true,
        },
        Picture {
            start_us: 100_000,
            end_us: 250_000,
            independent: false,
        },
        Picture {
            start_us: 250_000,
            end_us: 350_000,
            independent: false,
        },
    ];
    assert_eq!(picture(&[], 0), None);
    assert_eq!(picture(&table, 0), Some(0));
    assert_eq!(picture(&table, 99_999), Some(0));
    assert_eq!(picture(&table, 100_000), Some(1));
    assert_eq!(picture(&table, 249_999), Some(1));
    assert_eq!(picture(&table, 250_000), Some(2));
    assert_eq!(picture(&table, 350_000), Some(2));
}

fn wait<T>(mut poll: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        if let Some(value) = poll()? {
            return Ok(value);
        }
        thread::sleep(Duration::from_millis(1));
    }
    Err(Error::Invalid("Preview test timed out."))
}

#[test]
#[ignore = "requires the pinned SDK and KERWHAM_EDITOR_SAMPLE pointing to Sunset Sprint"]
fn stream_seek_overview_and_cancel_with_backpressure() -> Result<()> {
    let path = PathBuf::from(std::env::var_os("KERWHAM_EDITOR_SAMPLE").ok_or(Error::Destination)?);
    let clip = Arc::new(Clip::open(Entry::load(&path)?, &Job::default())?);
    let table = &clip.media.video;
    assert_eq!(table.len(), 600);
    assert_eq!(clip.media.audio.len(), 4);
    assert_eq!(clip.media.audio[0].audio_index, 1);
    let mut preview = Preview::new(Arc::clone(&clip))?;
    let start = Instant::now();
    preview.seek(0, true);
    let timeline = preview.cache();
    let first = wait(|| preview.poll(0))?;
    eprintln!("First frame after inspection: {:?}", start.elapsed());
    assert_eq!(first.pixels.len(), BYTES);
    assert!(preview.poll(table[0].end_us - 1)?.is_none());
    let mut markers = Vec::new();
    for (index, picture) in table.iter().enumerate().skip(1) {
        let frame = wait(|| preview.poll(picture.start_us))?;
        if matches!(index, 1 | 59 | 60 | 245 | 599) {
            markers.push((picture.start_us, frame));
        }
    }
    eprintln!("600 frames decoded: {:?}", start.elapsed());
    let overview = wait(|| preview.overview())?;
    assert_eq!(overview.strip.len(), 1152 * 54 * 4);
    assert_eq!(overview.waves.len(), 4);
    for wave in &overview.waves {
        assert!(wave.iter().any(|&sample| sample > 0));
    }
    assert!(overview.waves.windows(2).all(|pair| pair[0] != pair[1]));
    // A short skip after a nonzero seek and two longer gaps must all yield
    // the same pictures as continuous decoding. The five-frame selection fits
    // entirely in the queue, so the worker can finish before playback advances.
    let plan = kerwham::edit::resolve(
        &clip.media,
        &kerwham::edit::Request {
            mode: kerwham::edit::Mode::Precise,
            format: kerwham::edit::Format::Mp4,
            start_us: table[1].start_us,
            end_us: table[599].end_us,
            cuts: [(2, 59), (61, 245), (246, 599)]
                .map(|(a, b)| (table[a].start_us, table[b].start_us))
                .into(),
            gains: vec![0; clip.media.audio.len()],
        },
    )?;
    preview.play(plan.intervals.into());
    let first = wait(|| preview.poll(markers[0].0))?;
    assert!(first.pixels == markers[0].1.pixels);
    wait(|| {
        Decode::poll(&mut preview.decode)?;
        Ok(preview.decode.is_none().then_some(()))
    })?;
    for (us, expected) in &markers[1..] {
        let actual = preview.poll(*us)?.ok_or(Error::Worker)?;
        assert!(
            actual.pixels == expected.pixels,
            "wrong retained picture at {us} µs"
        );
    }
    let out = table[59].end_us;
    preview.seek(out - 1, false);
    assert!(wait(|| preview.poll(out))?.pixels == markers[1].1.pixels);
    for (us, expected) in markers {
        let started = Instant::now();
        preview.seek(0, true);
        let _ = preview.poll(0)?;
        for jump in 0..100 {
            preview.seek(jump * 2500, false);
        }
        preview.seek(us, false);
        let actual = wait(|| preview.poll(us))?;
        eprintln!("Seek to {us} µs: {:?}", started.elapsed());
        assert!(actual.pixels == expected.pixels, "wrong picture at {us} µs");
    }
    // Entering a drag must discard both queued frames and any exact request
    // that has not yet reached the decoder. Timeline reads alone must not.
    preview.seek(0, true);
    let _ = wait(|| preview.poll(0))?;
    thread::sleep(Duration::from_millis(100));
    let drag = preview.scrub();
    assert!(Arc::ptr_eq(&timeline, &drag));
    assert!(preview.poll(clip.media.duration_us)?.is_none());
    preview.seek(0, false);
    let _ = preview.scrub();
    assert!(preview.pending.is_none());
    assert!(preview.poll(clip.media.duration_us)?.is_none());
    preview.seek(0, true);
    let _ = wait(|| preview.poll(0))?;
    thread::sleep(Duration::from_millis(150));
    // Closing while no longer polling must release a full queue and reap.
    drop(preview);
    assert_eq!(Arc::strong_count(&clip), 1);
    Ok(())
}

#[test]
#[ignore = "generated long clip, pinned SDK and writable temporary folder"]
fn sampled_scrub_matches_selected_pictures_in_a_longer_clip() -> Result<()> {
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0.join("long.mp4"));
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let folder = std::env::temp_dir().join(format!("Kerwham scrub {}", std::process::id()));
    std::fs::create_dir(&folder)?;
    let scratch = Scratch(folder);
    let source = scratch.0.join("long.mp4");
    let job = Job::default();
    let mut args = Vec::from(
        [
            "-nostdin",
            "-v",
            "error",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:r=60:d=20",
            "-c:v",
            "libx264",
            "-bf",
            "0",
            "-g",
            "60",
            "-preset",
            "veryfast",
        ]
        .map(OsString::from),
    );
    args.push(source.clone().into());
    job.run(Tool::Ffmpeg, &args, 0)?;
    let clip = Arc::new(Clip::open(Entry::load(&source)?, &job)?);
    let table = &clip.media.video;
    assert_eq!(table.len(), 1200);
    let mut preview = Preview::new(Arc::clone(&clip))?;
    let cache = preview.scrub();
    wait(|| {
        preview.warmed()?;
        Ok(preview.warming.is_none().then_some(()))
    })?;
    let _ = wait(|| preview.overview())?;
    let _ = preview.warmed()?;
    assert!(!preview.warmed()?);
    let mut args = input(&clip, &[])?;
    video_output(
        &mut args,
        "select='eq(n,0)+eq(n,2)+eq(n,600)+eq(n,1196)+eq(n,1199)',scale=256:144:flags=fast_bilinear",
        "bgr24",
    );
    const SIZE: usize = 256 * 144 * 3;
    let references = job.run(Tool::Ffmpeg, &args, SIZE * 5)?;
    assert_eq!(references.len(), SIZE * 5);
    for (i, reference) in [0, 2, 600, 1196, 1199]
        .into_iter()
        .zip(references.as_chunks::<SIZE>().0)
    {
        assert!(
            cache.at(table[i].start_us) == Some(reference),
            "bad cache sample {i}"
        );
    }
    assert!(cache.at(table[1].start_us) == cache.at(0));
    assert!(cache.at(table[1199].start_us - 1) == cache.at(table[1196].start_us));
    assert!(cache.at(clip.media.duration_us) == cache.at(table[1199].start_us));
    drop(preview);
    assert_eq!(Arc::strong_count(&clip), 1);
    // Closing a freshly opened clip also joins the independent cache job.
    let fresh = Preview::new(Arc::clone(&clip))?;
    let shared = fresh.cache();
    drop(fresh);
    assert_eq!(Arc::strong_count(&shared), 1);
    assert_eq!(Arc::strong_count(&clip), 1);
    Ok(())
}
