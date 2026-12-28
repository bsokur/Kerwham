use super::*;
use crate::{Job, Tool, gallery::Entry};
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

fn part(start: usize, end: usize) -> Interval {
    Interval {
        start_us: micros(start),
        end_us: micros(end),
        start_sample: start as i64,
        end_sample: end as i64,
        first: 0,
        last: 0,
    }
}

#[test]
fn one_submission_spans_multiple_cuts_and_padding_tracks_the_audible_sample() -> Result<()> {
    let parts = [part(48, 50), part(96, 97), part(240_000, 240_003)];
    let mut player = Playback::new(parts.into());
    player.validate(6_000_000)?;
    // Synthetic PCM markers are indexed by absolute source sample. A read
    // across a cut includes a different marker and fails the output check.
    while let Some((first, count)) = player.wanted() {
        let frames: Vec<_> = (first..first + count)
            .flat_map(|i| [(i % 101) as f32 / 32767.; 2])
            .flat_map(f32::to_le_bytes)
            .collect();
        player.append(&frames, FRAME);
    }
    let mut output = [[-1_i16; 2]; 7];
    assert_eq!(player.render(Mix::new(&[100], false), &mut output), 6);
    let expected = [48, 49, 96, 240_000, 240_001, 240_002];
    for (i, source) in expected.into_iter().enumerate() {
        assert_eq!(output[i], [(source % 101) as i16; 2]);
        assert_eq!(player.position(6 - i), micros(source));
    }
    assert_eq!(output[6], [-1; 2]);
    assert_eq!(player.position(0), parts[2].end_us);
    assert_eq!(cache::next_window(&parts, 49), Some(49));
    assert_eq!(cache::next_window(&parts, 50), Some(96));
    assert_eq!(cache::next_window(&parts, 96_000), Some(240_000));
    assert_eq!(cache::next_window(&parts, 240_003), None);
    Ok(())
}

#[test]
fn staged_audio_stays_bounded_and_live_gains_apply_at_submission() -> Result<()> {
    let mut player = Playback::new([part(0, RATE)].into());
    player.validate(1_000_000)?;
    assert_eq!(player.wanted(), Some((0, LOOKAHEAD)));
    let data = 0.25_f32.to_le_bytes().repeat(2 * LOOKAHEAD);
    player.append(&data, FRAME);
    assert_eq!(player.wanted(), None);
    let mut buffer = [[0; 2]; QUEUE];
    assert_eq!(player.render(Mix::new(&[200], true), &mut buffer), QUEUE);
    assert_eq!(buffer, [[16384; 2]; QUEUE]);
    assert_eq!(player.wanted(), Some((LOOKAHEAD, QUEUE)));
    assert_eq!(player.render(Mix::new(&[0], true), &mut buffer), QUEUE);
    assert_eq!(buffer, [[0; 2]; QUEUE]);
    Ok(())
}

#[test]
fn changes_take_effect_on_the_next_frame_without_including_muted_tracks() {
    let frame: Vec<_> = [
        0.5_f32, -0.25, 0.125, -0.125, 0.125, 0.125, -0.125, 0.125, -0.125, -0.125,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .collect();
    let mut level = 1.;
    let mut run = |gains: &[u16]| Mix::new(gains, true).stereo(&frame, &mut level);
    assert_eq!(run(&[100]), [16384, -8192]);
    assert_eq!(run(&[50, 100]), [12288, -8192]);
    assert_eq!(run(&[0, 0, 0, 0, 200]), [-8192, -8192]);
    assert_eq!(run(&[0; SOURCES]), [0, 0]);
    assert_eq!(run(&[100; SOURCES]), [16384, -8192]);
}

#[test]
fn peaks_are_linked_across_channels_and_recover() {
    let frame: Vec<_> = [0.75_f32, -0.375]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    let mut level = 1.;
    let boosted = Mix::new(&[200], true).stereo(&frame, &mut level);
    assert_eq!(boosted, [31129, -15564]);
    assert!(level < 1.);
    for _ in 0..2400 {
        assert_eq!(Mix::new(&[0], true).stereo(&frame, &mut level), [0; 2]);
    }
    assert_eq!(level, 1.);
    assert_eq!(
        Mix::new(&[200], false).stereo(&frame, &mut level),
        [32767, -24575]
    );
}

fn fixture() -> Result<Arc<Clip>> {
    let path = std::env::var_os("KERWHAM_EDITOR_SAMPLE").ok_or(Error::Invalid(
        "Point KERWHAM_EDITOR_SAMPLE at the generated clip.",
    ))?;
    let entry = Entry::load(Path::new(&path))?;
    Ok(Arc::new(Clip::open(entry, &Job::default())?))
}

fn peaks(cache: &mut Cache, mut position: usize, end: usize) -> Result<Vec<f32>> {
    let stride = cache.stride();
    let mut peaks = vec![0_f32; stride / FRAME];
    let deadline = Instant::now() + Duration::from_secs(15);
    while position < end {
        assert!(Instant::now() < deadline);
        if let Some(data) = cache.read(position, end - position, &[])? {
            assert!(!data.is_empty());
            for frame in data.chunks_exact(stride) {
                for (src, peak) in frame.as_chunks::<FRAME>().0.iter().zip(&mut peaks) {
                    for value in src.as_chunks::<4>().0 {
                        *peak = peak.max(f32::from_le_bytes(*value).abs());
                    }
                }
            }
            position += data.len() / stride;
        } else {
            thread::sleep(Duration::from_millis(4));
        }
    }
    Ok(peaks)
}

#[test]
#[ignore = "requires the pinned FFmpeg SDK and a writable temporary directory"]
fn seeks_in_44100_hz_audio_preserve_late_and_short_sources() -> Result<()> {
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join("late.m4a"));
            let _ = fs::remove_dir(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("Kerwham PCM {}", std::process::id()));
    fs::create_dir(&dir)?;
    let fixture = Fixture(dir);
    let path = fixture.0.join("late.m4a");
    let mut args = Vec::from(
        [
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "sine=f=550:r=44100:d=4.2",
            "-itsoffset",
            "0.4",
            "-f",
            "lavfi",
            "-i",
            "sine=f=880:r=44100:d=1.2",
            "-map",
            "0:a",
            "-map",
            "1:a",
            "-c:a",
            "aac",
        ]
        .map(OsString::from),
    );
    args.push(path.as_os_str().into());
    let job = Job::default();
    job.run(Tool::Ffmpeg, &args, 0)?;
    let clip = Arc::new(Clip::open(Entry::load(&path)?, &job)?);
    let mut cache = Cache::new(clip)?;
    let early = peaks(&mut cache, 0, RATE / 4)?;
    let middle = peaks(&mut cache, RATE, RATE + RATE / 4)?;
    let tail = peaks(&mut cache, 4 * RATE, 4 * RATE + RATE / 10)?;
    assert!(early[0] > 0.05 && early[1] == 0.);
    assert!(middle[0] > 0.05 && middle[1] > 0.05);
    assert!(tail[0] > 0.05 && tail[1] == 0.);
    Ok(())
}

#[test]
#[ignore = "requires generated Sunset Sprint via KERWHAM_EDITOR_SAMPLE and the pinned SDK"]
fn preview_cache_maps_only_originals_and_replaces_obsolete_seeks() -> Result<()> {
    let clip = fixture()?;
    let info = &clip.media.audio;
    assert_eq!(
        info.iter().map(|t| t.audio_index).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    let mut cache = Cache::new(Arc::clone(&clip))?;
    let end = sample(clip.media.duration_us);
    let start = Instant::now();
    for sample in [0, 2 * RATE, 8 * RATE, RATE, end - 1] {
        let peaks = peaks(&mut cache, sample, (sample + RATE).min(end))?;
        eprintln!("source frame {sample} peaks {peaks:?}");
        if sample == 0 {
            assert!(peaks[0] > 0. && peaks[1] > 0.1 && peaks[2] == 0. && peaks[3] > 0.1);
            eprintln!("first audio cache read and scan {:?}", start.elapsed());
        } else if sample == 2 * RATE {
            assert!(peaks[1] < 0.01 && peaks[2] > 0.1);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires a Windows playback device and KERWHAM_EDITOR_SAMPLE. Sends silence only"]
fn muted_wasapi_seeks_drains_and_restarts() -> Result<()> {
    let mut player = Player::new(fixture()?)?;
    player.set_gains(&[0; SOURCES], true);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(30);
    player.play([part(0, 2 * RATE)].into());
    while player.position()?.is_none() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    for (start, end) in [(1_900_000, 2_400_000), (5_000_000, 5_300_000), (0, 120_000)] {
        // Preparing replaces an active transport and stays silent even
        // after the cache is ready. A later Play anchors playback.
        player.prepare(start);
        thread::sleep(Duration::from_millis(220));
        assert_eq!(player.position()?, None);
        let before = Instant::now();
        player.play([part(sample(start), sample(end))].into());
        let mut previous = start;
        let mut first = true;
        loop {
            if let Some(time) = player.position()? {
                if first {
                    eprintln!("first position after {:?}", before.elapsed());
                    first = false;
                }
                assert!((previous..=end).contains(&time));
                previous = time;
                if time == end {
                    break;
                }
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(before.elapsed().as_micros() + 50_000 >= (end - start) as u128);
        player.play([part(sample(start), sample(end))].into());
        player.pause();
        assert_eq!(player.position()?, None);
    }
    Ok(())
}

#[test]
#[ignore = "requires a Windows playback device and KERWHAM_EDITOR_SAMPLE. Sends silence only"]
fn one_muted_stream_crosses_distant_source_windows() -> Result<()> {
    let mut player = Player::new(fixture()?)?;
    player.set_gains(&[0; SOURCES], true);
    let parts = [(0, 1), (4, 5), (8, 9)].map(|(a, b)| part(a * RATE, b * RATE));
    let start = Instant::now();
    player.play(parts.into());
    let mut seen = [false; 3];
    let mut previous = 0;
    let mut first = None;
    let mut last_change = start;
    let mut longest = Duration::ZERO;
    loop {
        assert!(start.elapsed() < Duration::from_secs(15));
        if let Some(pos) = player.position()? {
            let time = Instant::now();
            if first.is_none() {
                first = Some(time);
                last_change = time;
            }
            assert!(pos >= previous);
            if pos != previous {
                longest = longest.max(time - last_change);
                last_change = time;
            }
            previous = pos;
            if pos == parts[2].end_us {
                break;
            }
            let i = parts
                .iter()
                .position(|p| (p.start_us..p.end_us).contains(&pos))
                .ok_or(Error::Worker)?;
            seen[i] = true;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(seen, [true; 3]);
    let elapsed = first.ok_or(Error::Worker)?.elapsed();
    eprintln!(
        "WASAPI across two 3 s cuts: {elapsed:?} for 3 s from first report, longest time between position changes {longest:?}"
    );
    assert!((Duration::from_millis(2950)..=Duration::from_millis(3100)).contains(&elapsed));
    assert!(longest < Duration::from_millis(100));
    Ok(())
}
