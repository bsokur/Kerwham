//! Opt-in simultaneous real sources. No keyboard registration, files,
//! endpoint names, titles or samples in the results.
use super::*;
use crate::fixture_window::Window;

#[test]
#[ignore = "requires explicit consent for 30 minutes of microphone and desktop Discord in memory"]
fn simultaneous_inputs_in_memory() -> Result<(), Error> {
    if std::env::var_os("KERWHAM_M2_LIVE_INPUTS").as_deref()
        != Some(std::ffi::OsStr::new("consent-1800"))
    {
        println!("Skipped private input test.");
        return Ok(());
    }
    let _console = stop::Console::install()?;
    let _awake = super::endurance::Awake::request()?;
    let _mta = crate::initialize()?;
    let id = wasapi::default_microphone()?;
    let child = Window::marker_window()?;
    let source = child.source()?;
    thread::sleep(Duration::from_millis(800));
    let options = Options::parse(
        ["--mic", "--discord", "--history", "15"]
            .into_iter()
            .map(Into::into),
    )?;
    let mut session = Session::with_controls(
        &options,
        std::env::temp_dir(),
        Controls::notifications_only()?,
    )?;
    let mut first = None;
    let mut next = 1_u64;
    let mut spans = Vec::with_capacity(1800);
    let mut last = [0i64; 3];
    let mut ready = 0;
    let mut expired = false;
    println!(
        "Game, selected default microphone and desktop Discord in memory only. Close the generated window to stop."
    );
    let result = session.record(&source, Some(&id), |s| {
        let elapsed = first.get_or_insert_with(Instant::now).elapsed();
        if elapsed >= Duration::from_secs(1800) {
            expired = true;
            return Err(Error::Cancelled);
        }
        if elapsed.as_secs() >= next {
            // This measures progression of finalized AAC timestamps. Source
            // latency or signal isolation cannot be inferred from these edges.
            let mut ends = [0i64; 3];
            for input in Source::BASE {
                let idx = input as usize;
                ends[idx] = s.replay.coverage(Save::Audio(input))?.end().0;
                if ends[idx] <= last[idx] {
                    return Err(Error::Clock);
                }
            }
            if s.replay.coverage(Save::Video).is_ok() {
                ready += 1;
            }
            if let (Some(low), Some(high)) = (ends.iter().min(), ends.iter().max()) {
                spans.push(high - low);
            }
            last = ends;
            if next.is_multiple_of(60) {
                println!("Input clocks advancing at {next} s, complete video checks {ready}");
            }
            next += 1;
        }
        Ok(())
    });
    session.close()?;
    result?;
    assert!(expired);
    assert_eq!(spans.len(), 1799);
    assert!(session.saved.is_empty());
    assert_eq!(session.replay.usage().bytes(), 0);
    assert_eq!(session.replay.usage().records(), 0);
    spans.sort_unstable();
    println!(
        "Three advancing AAC clocks. Video checks {ready}. Finalized end spread in ticks p50 {} p95 {} max {}",
        spans[899], spans[1709], spans[1798]
    );
    Ok(())
}
