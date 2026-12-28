use super::*;
use crate::gallery::Entry;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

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
    preview.seek(0, true);
    let _ = wait(|| preview.poll(0))?;
    thread::sleep(Duration::from_millis(150));
    // Closing while no longer polling must release a full queue and reap.
    drop(preview);
    assert_eq!(Arc::strong_count(&clip), 1);
    Ok(())
}
