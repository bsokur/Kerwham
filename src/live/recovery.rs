//! Retry only the existing desktop selection. No capture clients or encoders
//! are held while waiting for a disconnected endpoint.
use super::*;
use wasapi::Direction;

pub(super) fn recoverable(error: &Error) -> bool {
    match error {
        Error::Input(cause) => cause.recoverable(),
        // With several contributors the bounded mixer can fill before the
        // missing input reaches the per-stream packet timeout.
        Error::MixSkew | Error::ReplayTiming(crate::timing::Fault::AudioStall) => true,
        _ => false,
    }
}

pub(super) fn next_delay(previous: Duration, running: Duration) -> Duration {
    if previous.is_zero() || running >= Duration::from_secs(10) {
        Duration::from_millis(250)
    } else {
        (previous * 2).min(Duration::from_secs(4))
    }
}

fn ready(
    output: Option<&str>,
    mic: Option<&str>,
    mut probe: impl FnMut(&str, Direction) -> Result<bool, wasapi::Error>,
) -> Result<bool, Error> {
    for (id, direction) in [(output, Direction::Output), (mic, Direction::Microphone)] {
        if let Some(id) = id {
            match probe(id, direction) {
                Ok(true) => {}
                Ok(false) => return Ok(false),
                Err(error) if error.recoverable() => return Ok(false),
                Err(error) => return Err(error.into()),
            }
        }
    }
    // Process loopback has no physical endpoint. Reopening it still requires
    // the original game and any explicitly selected peers to be alive.
    Ok(true)
}

impl Session<'_> {
    pub(super) fn wait_for_audio(
        &mut self,
        delay: Duration,
        source: &picker::Source,
        peers: &AudioPeers,
        mic: Option<&str>,
    ) -> Result<(), Error> {
        let start = Instant::now();
        let mut check_at = Duration::ZERO;
        loop {
            if self.controls.stopped() {
                return Err(Error::Cancelled);
            }
            self.controls.discard_hotkeys();
            self.notify(false)?;
            let elapsed = start.elapsed();
            if elapsed >= check_at {
                if !crate::approvals::unlocked() {
                    return Err(Error::Cancelled);
                }
                source.check()?;
                if !peers.live()? {
                    return Err(Error::Identity);
                }
                if elapsed >= delay
                    && ready(self.options.system.as_deref(), mic, wasapi::endpoint_active)?
                {
                    return Ok(());
                }
                check_at = elapsed + Duration::from_millis(500);
                if elapsed < delay {
                    check_at = check_at.min(delay);
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_original_endpoints_must_return() -> Result<(), Error> {
        for (speakers, microphone, expected) in [
            ("new", "new", false),
            ("original", "new", false),
            ("new", "original", false),
            ("original", "original", true),
        ] {
            let available = ready(Some("original-out"), Some("original-in"), |id, dir| {
                Ok(match dir {
                    Direction::Output => id == format!("{speakers}-out"),
                    Direction::Microphone => id == format!("{microphone}-in"),
                })
            })?;
            assert_eq!(available, expected);
        }
        assert!(ready(None, None, |_, _| Err(wasapi::Error::Clock))?);
        assert!(ready(None, Some("mic"), |id, dir| {
            Ok(id == "mic" && matches!(dir, Direction::Microphone))
        })?);
        assert!(!ready(Some("output"), None, |_, _| Err(
            wasapi::Error::Discontinuity
        ))?);
        assert!(matches!(
            ready(None, Some("mic"), |_, _| Err(wasapi::Error::Invalid("id"))),
            Err(Error::Input(wasapi::Error::Invalid(_)))
        ));
        Ok(())
    }

    #[test]
    fn repeated_failures_back_off_until_capture_is_stable() {
        let mut delay = Duration::ZERO;
        for ms in [250, 500, 1000, 2000, 4000, 4000] {
            delay = next_delay(delay, Duration::from_secs(1));
            assert_eq!(delay, Duration::from_millis(ms));
        }
        assert_eq!(
            next_delay(delay, Duration::from_secs(10)),
            Duration::from_millis(250)
        );
        assert!(recoverable(&Error::ReplayTiming(
            crate::timing::Fault::AudioStall
        )));
        assert!(recoverable(&Error::MixSkew));
        assert!(!recoverable(&Error::AudioBacklog));
        assert!(!recoverable(&Error::ReplayTiming(
            crate::timing::Fault::AudioSequence
        )));
        assert!(!recoverable(&Error::Cancelled));
        assert!(!recoverable(&Error::Identity));
    }
}
