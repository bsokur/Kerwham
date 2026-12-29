//! Simulate just the notification or failing operation, keeping the real
//! control window, session and release path. Never change system settings.
use super::*;
use crate::fixture_window::Window;

#[test]
#[ignore = "registers F8/F9 and posts privacy messages to this test window only"]
fn lock_and_sleep_clear_live_and_frozen_before_queued_saves() -> Result<(), Error> {
    let options = Options::parse(std::iter::empty())?;
    let dir = std::env::temp_dir().join(format!("kerwham-privacy-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    for frozen in [false, true] {
        for suspend in [false, true] {
            let mut session = Session::new(&options, dir.clone())?;
            session.begin_generation([1920, 1080])?;
            let audio = Track::Audio(Source::Game);
            // A warm-up audio request is already eligible even before video.
            admit(&mut session, audio, 0, 213_333, &[1])?;
            assert!(session.replay.coverage(Save::Audio(Source::Game)).is_ok());
            if frozen {
                session
                    .replay
                    .exit(KEY, Exit::ConfirmedCrash, Duration::ZERO)?;
                assert!(matches!(session.replay.state(), State::Frozen { .. }));
            }
            session.controls.press(true)?;
            session.controls.post_privacy_stop(suspend)?;
            assert!(!session.service(false)?);
            assert_eq!(session.replay.state(), State::Paused);
            assert_eq!(session.replay.usage(), kerwham::Usage::default());
            assert!(session.worker.is_none() && session.pending.is_none());
            assert!(matches!(
                admit(&mut session, audio, 213_333, 213_333, &[1]),
                Err(Error::Replay(kerwham::Error::Stale))
            ));
            session.controls.press(false)?;
            assert!(!session.service(false)?);
            session.close()?;
            assert!(session.acknowledged.is_empty() && session.saved.is_empty());
        }
    }
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
#[ignore = "invalidates a poll during generated game loopback and WGC, no microphone"]
fn losing_an_endpoint_stops_the_whole_session() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    // A removed selection must fail activation without choosing a default.
    assert!(matches!(
        Input::microphone("kerwham-missing-endpoint"),
        Err(wasapi::Error::Native("microphone activation", _))
    ));
    let child = Window::silent_motion()?;
    let source = child.source()?;
    let options = Options::parse(std::iter::empty())?;
    let mut session = Session::with_controls(
        &options,
        std::env::temp_dir(),
        Controls::notifications_only()?,
    )?;
    let mut triggered = false;
    let outcome = session.record(&source, None, |s| {
        if s.start.elapsed() > Duration::from_secs(10) {
            return Err(Error::Clock);
        }
        if !triggered && s.replay.state() == State::Ready {
            triggered = true;
            wasapi::INVALIDATE_NEXT_POLL
                .with_borrow(|flag| flag.store(true, std::sync::atomic::Ordering::Release));
        }
        Ok(())
    });
    session.close()?;
    assert!(
        triggered
            && !wasapi::INVALIDATE_NEXT_POLL
                .with_borrow(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
    );
    assert!(
        matches!(
            outcome,
            Err(Error::Input(wasapi::Error::Native("capture", ref e)))
                if e.code().0 == wasapi::DEVICE_INVALIDATED
        ),
        "{outcome:?}"
    );
    assert_eq!(session.replay.state(), State::Stopping);
    assert_eq!(session.replay.usage(), kerwham::Usage::default());
    assert!(session.saved.is_empty() && session.worker.is_none());
    Ok(())
}

#[test]
fn teardown_faults_override_crash_candidates_and_cancellation() -> Result<(), Error> {
    for cause in [
        Error::Source(picker::Error::Minimized),
        Error::Source(picker::Error::ItemClosed),
        Error::Source(picker::Error::Hidden),
        Error::Source(picker::Error::ProcessExited),
        Error::Cancelled,
    ] {
        let mut replay = Replay::new(Limits::default());
        replay.start(
            Format::awaiting_video(KEY, [1920, 1080], [Some([0x11, 0x90]), None, None])?,
            Policy::default(),
        )?;
        replay.push(Sample::new(
            KEY,
            Track::Audio(Source::Game),
            Time(0),
            Time(0),
            213_333,
            &[1],
        ))?;
        assert!(replay.usage().bytes() > 0);
        let outcome = crate::capture::retired(Err(cause), Err(Error::Device));
        assert!(matches!(outcome, Err(Error::Device)));
        assert!(matches!(
            clear_after_stop(&mut replay, outcome),
            Err(Error::Device)
        ));
        assert_eq!(replay.state(), State::Paused);
        assert_eq!(replay.usage(), kerwham::Usage::default());
    }
    let mut replay = Replay::new(Limits::default());
    clear_after_stop(&mut replay, Err(Error::Source(picker::Error::Minimized)))?;
    clear_after_stop(
        &mut replay,
        crate::capture::retired(Err(Error::Cancelled), Ok(())),
    )?;
    Ok(())
}
