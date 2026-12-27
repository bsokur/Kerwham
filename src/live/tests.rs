use super::*;
use crate::fixture_window::Window;
use std::{env, fs};

fn options(args: &str) -> Result<Options, Error> {
    Options::parse(args.split_whitespace().map(OsString::from))
}

#[test]
fn no_implicit_opt_in_or_source_substitution() -> Result<(), Error> {
    let o = options("")?;
    assert_eq!(o.enabled, [true, false, false]);
    assert_eq!(
        (o.video_key, o.audio_key(), o.chosen),
        (8, Some(9), Source::Game)
    );
    assert_eq!(options("--no-game --discord")?.audio_key(), None);
    assert_eq!(options("--mic --audio discord")?.audio_key(), None);
    let chosen =
        options("--no-game --audio mic --mic --audio-key F6 --discord --grace 0 --history 300")?;
    assert_eq!(chosen.enabled, [false, true, true]);
    assert_eq!(chosen.audio_key(), Some(6));
    assert_eq!(chosen.policy.grace_seconds(), 0);
    assert!(options("--audio system").is_err());
    assert!(options("--audio-key F8").is_err());
    assert!(options("--video-key F0").is_err());
    assert!(options("--history 301").is_err());
    Ok(())
}

fn exercise(still: bool) -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let mut child = Window::start(still)?;
    let source = child.source()?;
    thread::sleep(Duration::from_millis(750));
    let opts = options("--history 15")?;
    let dir = env::temp_dir().join(format!("kerwham-m2-test-{}-{still}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut session = Session::new(&opts, dir.clone())?;
    let mut first = None;
    let mut stage = 0;
    let duration = if still { 6 } else { 18 };
    let result = session.record(&source, None, |s| {
        let elapsed = first.get_or_insert_with(Instant::now).elapsed();
        if elapsed > Duration::from_secs(duration + 15) {
            return Err(Error::Clock);
        }
        match stage {
            0 if elapsed >= Duration::from_millis(470) => {
                s.controls.press(true)?;
                stage = 1;
            }
            1 if s.saved.len() == 1 && elapsed >= Duration::from_secs(duration) => {
                s.controls.press(false)?;
                s.controls.press(true)?; // Busy during F8
                stage = 2;
            }
            2 if s.saved.len() == 2 => {
                s.controls.press(true)?;
                stage = 3;
            }
            3 if s.saved.len() == 3 => {
                stage = 4;
                child.stop()?;
            }
            _ => {}
        }
        Ok(())
    });
    session.close()?;
    result?;
    assert_eq!(session.replay.usage().bytes(), 0);
    assert_eq!(session.replay.usage().records(), 0);
    assert_eq!(stage, 4);
    assert_eq!(session.busy, 1);
    assert_eq!(session.saved.len(), 3);
    assert_eq!(fs::read_dir(&dir)?.count(), 3);
    for (file, ext) in session.saved.iter().zip([".m4a", ".mp4", ".m4a"]) {
        assert!(file.ends_with(ext));
        assert!(dir.join(file).metadata()?.len() > 0);
    }
    if env::var_os("KERWHAM_KEEP_SYNTHETIC").is_some() {
        println!("Synthetic test directory {}", dir.display());
    } else {
        for file in session.saved {
            fs::remove_file(dir.join(file))?;
        }
        fs::remove_dir(dir)?;
    }
    Ok(())
}

#[test]
#[ignore = "interactive WGC, GPU and generated FFplay tone, briefly registers F8/F9"]
fn moving_replay_and_source_loss() -> Result<(), Error> {
    exercise(false)
}

#[test]
#[ignore = "interactive WGC, GPU and silent FFplay window, briefly registers F8/F9"]
fn static_replay_and_source_loss() -> Result<(), Error> {
    exercise(true)
}

#[test]
#[ignore = "three-minute static WGC and silent process. Registers F8/F9 and saves 100 local synthetic clips"]
fn randomized_live_shortcuts() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let mut child = Window::start(true)?;
    let source = child.source()?;
    let opts = options("--history 15")?;
    let dir = env::temp_dir().join(format!("kerwham-random-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut session = Session::new(&opts, dir.clone())?;
    let mut rng = 0x27b1_8f1bu32;
    let mut issued = 0;
    let mut videos = 0;
    let mut first = None;
    let mut next = Duration::from_secs(2);
    let result = session.record(&source, None, |s| {
        let elapsed = first.get_or_insert_with(Instant::now).elapsed();
        if elapsed > Duration::from_secs(220) {
            return Err(Error::Clock);
        }
        if s.saved.len() == 100 && elapsed >= Duration::from_secs(180) {
            child.stop()?;
        } else if issued < 100 && s.saved.len() == issued && elapsed >= next {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let audio = rng >> 31 == 1;
            videos += usize::from(!audio);
            s.posted.set(Some(Instant::now()));
            s.controls.press(audio)?;
            issued += 1;
            next += Duration::from_millis(1550 + u64::from((rng >> 8) % 450));
        }
        Ok(())
    });
    session.close()?;
    result?;
    assert_eq!(session.replay.usage().bytes(), 0);
    assert_eq!(session.replay.usage().records(), 0);
    assert_eq!(session.acknowledged.len(), 100);
    assert_eq!(session.saved.len(), 100);
    assert_eq!(fs::read_dir(&dir)?.count(), 100);
    assert_eq!(
        session
            .saved
            .iter()
            .filter(|file| file.ends_with(".mp4"))
            .count(),
        videos
    );
    session.acknowledged.sort_unstable();
    println!(
        "100 live saves. MP4 {videos}, M4A {}, posted acknowledgement p95 {:?}, max {:?}",
        100 - videos,
        session.acknowledged[94],
        session.acknowledged[99]
    );
    for file in session.saved {
        fs::remove_file(dir.join(file))?;
    }
    fs::remove_dir(dir)?;
    assert!(session.acknowledged[94] <= Duration::from_millis(100));
    Ok(())
}
