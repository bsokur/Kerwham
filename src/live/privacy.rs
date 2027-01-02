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

// Exercise the desktop bridge without registering shortcuts. Drive each
// generation once at the retry boundary and once when both saves are ready.
fn silent_desktop(
    mut drive: impl FnMut(&Session<'_>, &desktop::Bridge, bool) -> Result<(), Error>,
) -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let child = Window::silent_motion()?;
    let source = child.source()?;
    let options = Options::parse(std::iter::empty())?;
    let bridge = desktop::Bridge::default();
    let mut session = Session::with_controls(
        &options,
        std::env::temp_dir(),
        Controls::notifications_only()?,
    )?;
    session.desktop = Some(&bridge);
    let mut key = KEY;
    let mut ready = false;
    let run = stop::scoped(std::sync::Arc::clone(&bridge.stop), || {
        session.record(&source, None, |s| {
            if s.start.elapsed() > Duration::from_secs(20) {
                return Err(Error::Clock);
            }
            let status = bridge.status().clone();
            if s.key != key {
                let next = key.generation() + 1;
                assert!(ready);
                assert_eq!(s.key, Key::new(next, next));
                assert!(status.recovering_audio && !status.video && !status.audio);
                assert_eq!(s.replay.state(), State::Buffering);
                assert_eq!(s.replay.usage(), kerwham::Usage::default());
                assert!(s.pending.is_none() && s.worker.is_none());
                for audio in [false, true] {
                    assert!(!bridge.save(audio, false, status.fps));
                }
                assert!(bridge.take().is_none());
                key = s.key;
                ready = false;
            } else if !ready && status.video && status.audio {
                assert!(!status.recovering_audio && !status.frozen);
                assert_eq!(status.fps, s.quality.fps());
                ready = true;
            } else {
                return Ok(());
            }
            drive(s, &bridge, status.recovering_audio)
        })
    });
    let state = session.replay.state();
    session.close()?;
    run?;
    assert_eq!(state, State::Paused);
    assert!(session.acknowledged.is_empty() && session.saved.is_empty());
    assert_eq!(session.replay.usage(), kerwham::Usage::default());
    let status = bridge.status();
    assert!(!status.recovering_audio && !status.video && !status.audio);
    Ok(())
}

#[test]
#[ignore = "silent generated WGC window and process loopback, no microphone or hotkeys"]
fn desktop_audio_failures_rebuild_both_histories_before_saving() -> Result<(), Error> {
    let mut cutoff = 0;
    let mut resumed = false;
    silent_desktop(|s, bridge, recovering| {
        if recovering {
            cutoff = qpc()?;
            return Ok(());
        }
        for kind in [Save::Video, Save::Audio(Source::Game)] {
            assert!(s.replay.coverage(kind)?.start().0 >= cutoff);
        }
        if s.key == KEY {
            wasapi::INVALIDATE_NEXT_POLL
                .with_borrow(|flag| flag.store(true, std::sync::atomic::Ordering::Release));
            return Ok(());
        }
        if s.key == Key::new(2, 2) {
            assert!(
                !wasapi::INVALIDATE_NEXT_POLL
                    .with_borrow(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
            );
            // Lose continuity after UI admission but before service dequeues F8.
            assert!(bridge.save(false, false, s.quality.fps()));
            return Err(Error::Input(wasapi::Error::Discontinuity));
        }
        if s.key == Key::new(3, 3) {
            return Err(Error::MixSkew);
        }
        assert_eq!(s.key, Key::new(4, 4));
        resumed = true;
        Err(Error::Cancelled)
    })?;
    assert!(resumed);
    Ok(())
}

#[test]
#[ignore = "silent generated window, simulated stop or lock only during desktop audio retry"]
fn stop_or_lock_during_audio_retry_prevents_reopening_capture() -> Result<(), Error> {
    for lock in [false, true] {
        let mut stopped = false;
        silent_desktop(|s, bridge, recovering| {
            assert!(!stopped);
            if !recovering {
                assert_eq!(s.key, KEY);
                // F9 must also be discarded before the retry starts.
                assert!(bridge.save(true, false, s.quality.fps()));
                return Err(Error::Input(wasapi::Error::Discontinuity));
            }
            assert_eq!(s.key, Key::new(2, 2));
            stopped = true;
            if lock {
                s.controls.post_privacy_stop(false)?;
            } else {
                bridge
                    .stop
                    .store(true, std::sync::atomic::Ordering::Release);
            }
            Ok(())
        })?;
        assert!(stopped);
    }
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
