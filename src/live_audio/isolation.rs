//! Compare two owned renderers. Open exactly one process tree at a time.
//! No default endpoint, user process or output file is involved.
use crate::{Error, wasapi::Input};
use std::{
    env,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

struct Player(Child);
impl Player {
    fn start(hz: u32) -> Result<Self, Error> {
        let root = env::var_os("KERWHAM_FFMPEG")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(Error::Destination)?;
        // Very quiet (-60 dBFS), gated for 100 ms in each half-second.
        let graph =
            format!("aevalsrc='if(lt(mod(t,0.5),0.1),0.001*sin(2*PI*{hz}*t),0)':s=48000:d=8");
        let child = Command::new(root.join("bin").join("ffplay.exe"))
            .creation_flags(CREATE_NO_WINDOW.0)
            .args(["-nodisp", "-autoexit", "-f", "lavfi", "-i", &graph])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self(child))
    }

    fn verify(&mut self) -> Result<(), Error> {
        if self.0.try_wait()?.is_some() {
            return Err(Error::Identity);
        }
        Ok(())
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn amplitude(pcm: &[[i16; 2]], hz: u32, channel: usize) -> f64 {
    let mut x = 0.;
    let mut y = 0.;
    for (i, frame) in pcm.iter().enumerate() {
        let (s, c) = (std::f64::consts::TAU * f64::from(hz) * i as f64 / 48000.).sin_cos();
        x += s * f64::from(frame[channel]);
        y += c * f64::from(frame[channel]);
    }
    x.hypot(y) * 2. / pcm.len() as f64
}

fn measure(players: &mut [Player; 2], selected: usize) -> Result<(), Error> {
    let frequencies = [600, 3600];
    players[selected].verify()?;
    let mut input = Input::process(players[selected].0.id())?;
    players[selected].verify()?;
    input.start()?;
    let mut scratch = vec![0i16; 24_000];
    let mut window = [[0i16; 2]; 480];
    let mut used = 0;
    let mut active = [0; 2];
    let mut other = [0f64; 2];
    let mut peak = [0f64; 2];
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1250) {
        for player in &mut *players {
            player.verify()?;
        }
        let Some((_, n)) = input.poll(&mut scratch)? else {
            thread::sleep(Duration::from_millis(1));
            continue;
        };
        for frame in &scratch.as_chunks::<2>().0[..n] {
            window[used] = *frame;
            used += 1;
            if used == window.len() {
                for c in 0..2 {
                    let own = amplitude(&window, frequencies[selected], c);
                    let excluded = amplitude(&window, frequencies[1 - selected], c);
                    active[c] += usize::from(own > 8.);
                    peak[c] = peak[c].max(own);
                    other[c] = other[c].max(excluded);
                }
                used = 0;
            }
        }
    }
    drop(input);
    println!(
        "{} Hz, 10 ms active bins {active:?}, peak {peak:?}, other {other:?}",
        frequencies[selected]
    );
    for c in 0..2 {
        assert!(active[c] >= 10);
        // Include transition bins and PCM16 dither at this very low level.
        assert!(other[c] < 0.03 * peak[c]);
    }
    Ok(())
}

#[test]
#[ignore = "plays two short quiet synthetic pulse trains, tests one owned process at a time"]
fn process_tree_rejects_other_renderer() -> Result<(), Error> {
    let _mta = crate::initialize()?;
    let mut players = [Player::start(600)?, Player::start(3600)?];
    thread::sleep(Duration::from_millis(750));
    measure(&mut players, 0)?;
    measure(&mut players, 1)?;
    Ok(())
}
