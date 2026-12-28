//! Observe a full-length history request during real capture, without a save
//! or global shortcuts. Only the generated window and its silent audio run.
use super::*;
use crate::fixture_window::Window;
use kerwham::Shortage;

#[test]
#[ignore = "310 seconds of generated WGC motion with live game audio and 300 s history"]
fn live_history_under_byte_pressure() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let child = Window::silent_motion()?;
    let source = child.source()?;
    thread::sleep(Duration::from_millis(750));
    let mut options = Options::parse(["--history", "300"].into_iter().map(Into::into))?;
    // Keep the byte-eviction workload at 10 Mb/s even for the small window.
    options.quality = Quality::Custom {
        resolution: crate::quality::Resolution::Native,
        fps: 60,
        bitrate: crate::quality::Bitrate::Manual(10),
    };
    let mut session = Session::with_controls(
        &options,
        std::env::temp_dir(),
        Controls::notifications_only()?,
    )?;
    let mut started = None;
    let mut peak_bytes = 0;
    let mut peak_records = 0;
    let mut first = None;
    let mut first_pressure = None;
    let mut final_ranges = None;
    let mut next = 2;
    let result = session.record(&source, None, |s| {
        let usage = s.replay.usage();
        peak_bytes = peak_bytes.max(usage.bytes());
        peak_records = peak_records.max(usage.records());
        let elapsed = started.get_or_insert_with(Instant::now).elapsed().as_secs();
        if elapsed < next {
            return Ok(());
        }
        next = elapsed + 1;
        // Use the same selection and reason that live status shows. A missing
        // common interval after startup is a failure even if it later recovers.
        let video = s.replay.coverage(Save::Video)?;
        first.get_or_insert(video);
        if video.shortage() == Some(Shortage::Capacity) {
            first_pressure.get_or_insert(elapsed);
        }
        if elapsed >= 310 {
            let audio = s.replay.coverage(Save::Audio(Source::Game))?;
            final_ranges = Some((video, audio));
            return Err(Error::Cancelled);
        }
        Ok(())
    });
    let paused = session.replay.state();
    let released = session.replay.usage();
    session.close()?;
    result?;

    let first = first.ok_or(Error::Clock)?;
    let (video, audio) = final_ranges.ok_or(Error::Clock)?;
    println!(
        "300 s requested, first capacity sample {first_pressure:?} s, video {} ticks {:?}, game {} ticks, peak sampled {peak_bytes}/{PAYLOAD} bytes and {peak_records} packets",
        video.ticks(),
        video.shortage(),
        audio.ticks()
    );
    // The packet ceiling must stay out of play to demonstrate byte eviction.
    assert!(peak_bytes <= PAYLOAD && peak_records < 65_536);
    assert_eq!(first.shortage(), Some(Shortage::WarmingUp));
    assert!(first_pressure.is_some_and(|t| t < 300));
    assert_eq!(video.shortage(), Some(Shortage::Capacity));
    assert!(video.end().0 - first.end().0 >= 300 * SECOND);
    assert!(video.start() > first.start() && video.ticks() < 300 * SECOND);
    // Both requests are now bounded by the same retained groups. The first
    // whole AAC packet can lag the group's IDR by less than one audio block.
    assert_eq!(audio.shortage(), Some(Shortage::Capacity));
    assert!((0..213_334).contains(&(audio.start().0 - video.start().0)));
    assert_eq!(session.replay.last_fault(), None);
    assert_eq!(paused, State::Paused);
    assert_eq!(released, kerwham::Usage::default());
    assert_eq!(session.replay.state(), State::Stopping);
    assert_eq!(session.replay.usage(), kerwham::Usage::default());
    assert!(session.saved.is_empty() && session.worker.is_none());
    Ok(())
}

#[test]
#[ignore = "withholds all native NV12 slots twice on a generated moving window"]
fn busy_encoder_skips_raw_frames_and_resumes() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let child = Window::silent_motion()?;
    let source = child.source()?;
    let options = Options::parse(std::iter::empty())?;
    let mut session = Session::with_controls(
        &options,
        std::env::temp_dir(),
        Controls::notifications_only()?,
    )?;
    let mut start = None;
    let mut before = Vec::with_capacity(2);
    let mut recovered = false;
    let result = session.record(&source, None, |s| {
        let elapsed = start.get_or_insert_with(Instant::now).elapsed();
        if before.len() < 2 && elapsed.as_secs() >= [2, 7][before.len()] {
            assert!(!live_video::HOLD_SLOTS.get());
            before.push(s.replay.coverage(Save::Video)?.end());
            live_video::HOLD_SLOTS.set(true);
        }
        if elapsed >= Duration::from_secs(12) {
            assert!(!live_video::HOLD_SLOTS.get());
            let after = s.replay.coverage(Save::Video)?;
            assert!(after.start() < before[0]);
            assert!(after.end().0 - before[1].0 > 4 * SECOND);
            assert_eq!(s.replay.last_fault(), None);
            recovered = true;
            return Err(Error::Cancelled);
        }
        Ok(())
    });
    session.close()?;
    result?;
    assert!(recovered);
    let (skipped, notified) = live_video::PRESSURE_RESULT.get();
    assert!(skipped > 30 && notified, "{skipped}, {notified}");
    assert_eq!(session.replay.usage(), kerwham::Usage::default());
    Ok(())
}
