use super::*;
use kerwham::edit::{Request, resolve};
use std::{fs, path::PathBuf};

fn request(format: Format) -> Request {
    Request {
        format,
        mode: Mode::Fast,
        start_us: 1,
        end_us: 4_000_001,
        cuts: vec![(2_000_000, 2_500_000)],
        gains: vec![100, 50, 0],
    }
}

#[test]
fn rejects_extra_streams_wrong_duration_wrong_channels_and_priming() {
    let plan = Plan {
        intervals: vec![Interval {
            start_us: 0,
            end_us: 500_000,
            first: 0,
            last: 5,
            start_sample: 0,
            end_sample: 24_000,
        }],
        mode: Mode::Fast,
        format: Format::Mp4,
        gains: vec![100],
        copy_audio: false,
    };
    let list = "stream|codec_name=h264|start_pts=0|duration=0.500000|nb_frames=5\n\
                stream|codec_name=aac|channels=2|sample_rate=48000|time_base=1/48000|duration_ts=24000|start_pts=0\n";
    assert!(check_streams(list.as_bytes(), &plan).is_ok());
    for changed in [
        format!("{list}stream|codec_name=aac\n"),
        list.replace("duration=0.500000", "duration=0.501000"),
        list.replace("channels=2", "channels=1"),
        list.replace("start_pts=0", "start_pts=-1024"),
        list.replace("24000", "23999"),
        list.replace("frames=5", "frames=4"),
    ] {
        assert!(check_streams(changed.as_bytes(), &plan).is_err());
    }
}

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Fixture {
    fn create(job: &Job, name: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("Kerwham {name} & 音 {}", std::process::id()));
        fs::create_dir(&dir)?;
        let fixture = Self(dir);
        // Five one-second picture markers. Game steps by 100 Hz per marker,
        // mic starts half a second late and Discord must not enter the mix.
        let mut command = args(&["-hide_banner", "-loglevel", "error", "-nostdin", "-n"]);
        for color in ["red", "green", "blue", "yellow", "magenta"] {
            command.extend(args(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s=64x48:r=10:d=1"),
            ]));
        }
        for source in [
            "aevalsrc=0.25*sin(2*PI*(400+100*floor(t))*t):s=48000:d=5",
            "sine=frequency=1100:sample_rate=48000:duration=4.5",
            "sine=frequency=1600:sample_rate=48000:duration=5",
        ] {
            command.extend(args(&["-f", "lavfi", "-i", source]));
        }
        command.extend(args(&[
            "-filter_complex",
            "[0:v][1:v][2:v][3:v][4:v]concat=n=5:v=1:a=0[v];\
                [5:a]aformat=channel_layouts=stereo[g];\
                [6:a]aformat=channel_layouts=stereo,asetpts=PTS+24000[m];\
                [7:a]aformat=channel_layouts=stereo[d]",
            "-map",
            "[v]",
            "-map",
            "[g]",
            "-map",
            "[m]",
            "-map",
            "[d]",
            "-metadata:s:a:0",
            "handler_name=Game",
            "-metadata:s:a:1",
            "handler_name=Microphone",
            "-metadata:s:a:2",
            "handler_name=Discord",
            "-metadata",
            "title=EXCLUDED-TITLE",
            "-c:v",
            "libx264",
            "-g",
            "10",
            "-sc_threshold",
            "0",
            "-bf",
            "0",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movie_timescale",
            "48000",
        ]));
        command.push(fixture.input().into());
        job.run(Tool::Ffmpeg, &command, 0)?;
        Ok(fixture)
    }

    fn input(&self) -> PathBuf {
        self.0.join("original & 音.mp4")
    }

    fn export(&self, media: &Media, request: &Request, file: &str, job: &Job) -> Result<PathBuf> {
        let plan = resolve(media, request)?;
        let path = self.0.join(file);
        render(&self.input(), media, &plan, true, &path, job)?;
        verify(&path, &plan, job)?;
        assert!(
            !fs::read(&path)?
                .windows(b"EXCLUDED-TITLE".len())
                .any(|title| title == b"EXCLUDED-TITLE")
        );
        Ok(path)
    }
}

fn decode(job: &Job, path: &Path, options: &[&str]) -> Result<Vec<u8>> {
    let mut command = args(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-n",
        "-xerror",
        "-protocol_whitelist",
        "file",
        "-i",
    ]);
    command.push(path.into());
    command.extend(args(options));
    command.push("pipe:1".into());
    job.run(Tool::Ffmpeg, &command, 512 * 1024)
}

fn check_colors(job: &Job, path: &Path, per_side: usize) -> Result<()> {
    let pixels = decode(
        job,
        path,
        &[
            "-map",
            "0:v:0",
            "-vf",
            "scale=1:1",
            "-pix_fmt",
            "rgb24",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
        ],
    )?;
    assert_eq!(pixels.len(), per_side * 2 * 3);
    for (i, rgb) in pixels.as_chunks::<3>().0.iter().enumerate() {
        // All frames must be green, then yellow, with no red, blue or magenta.
        assert!(
            if i < per_side {
                rgb[0] < 20 && rgb[1] > 100 && rgb[1] < 150 && rgb[2] < 20
            } else {
                rgb[0] > 220 && rgb[1] > 220 && rgb[2] < 20
            },
            "frame {i} = {rgb:?}"
        );
    }
    Ok(())
}

fn pcm(job: &Job, path: &Path) -> Result<Vec<f32>> {
    let bytes = decode(
        job,
        path,
        &["-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "f32le"],
    )?;
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| f32::from_le_bytes(*w))
        .collect())
}

// Measure a 100 ms tone away from codec edges. All marker frequencies
// complete an integer number of periods in this window.
fn tone(samples: &[f32], offset: usize, hz: u32) -> f64 {
    let mut sin = 0.0;
    let mut cos = 0.0;
    for (i, &sample) in samples[offset..offset + 4800].iter().enumerate() {
        let phase = std::f64::consts::TAU * f64::from(hz) * i as f64 / 48000.0;
        sin += f64::from(sample) * phase.sin();
        cos += f64::from(sample) * phase.cos();
    }
    sin.hypot(cos) / 2400.0
}

fn check_mix(samples: &[f32]) {
    assert_eq!(samples.len(), 96_000);
    for (offset, expected) in [(480, 500), (42_720, 500), (48_480, 700), (90_720, 700)] {
        for hz in [400, 500, 600, 700, 800, 1100, 1600] {
            let level = tone(samples, offset, hz);
            let allowed = if hz == expected {
                0.22..0.28
            } else if hz == 1100 {
                0.052..0.07
            } else {
                0.0..0.005
            };
            assert!(
                allowed.contains(&level),
                "offset {offset}, {hz} Hz, level {level}"
            );
        }
    }
}

#[test]
#[ignore = "requires the pinned local FFmpeg SDK, synthetic inputs only"]
fn playback_mix_is_excluded_from_edits_and_packet_copies() -> Result<()> {
    let job = Job::default();
    let dir = std::env::temp_dir().join(format!("Kerwham playback mix {}", std::process::id()));
    fs::create_dir(&dir)?;
    let fixture = Fixture(dir);
    let source = fixture.input();
    let mut command = args(&[
        "-v",
        "error",
        "-nostdin",
        "-n",
        "-f",
        "lavfi",
        "-i",
        "color=c=green:s=64x48:r=10:d=2[out0];\
         sine=f=500:r=48000:d=2,asplit[g][out2];\
         sine=f=1100:r=48000:d=2,asplit[m][out3];\
         sine=f=1600:r=48000:d=2[out4];[g][m]amix=inputs=2[out1]",
        "-map",
        "0",
        "-c:v",
        "libx264",
        "-bf",
        "0",
        "-g",
        "10",
        "-c:a",
        "aac",
        "-ac",
        "2",
        "-disposition:a:0",
        "default",
        "-metadata:s:a:0",
        "handler_name=Playback Mix",
        "-metadata:s:a:1",
        "handler_name=Game",
        "-metadata:s:a:2",
        "handler_name=Microphone",
        "-metadata:s:a:3",
        "handler_name=Discord",
    ]);
    command.push(source.clone().into());
    job.run(Tool::Ffmpeg, &command, 0)?;
    let media = inspect::inspect(&source, &job)?;
    let tracks = media
        .audio
        .iter()
        .map(|a| (a.label.as_str(), a.audio_index))
        .collect::<Vec<_>>();
    assert_eq!(tracks, [("Game", 1), ("Microphone", 2), ("Discord", 3)]);
    let mut edit = Request {
        format: Format::Mp4,
        mode: Mode::Fast,
        start_us: 0,
        end_us: 1_000_000,
        cuts: vec![],
        gains: vec![100, 0, 100],
    };
    let copy = fixture.export(&media, &edit, "without-mic.mp4", &job)?;
    let samples = pcm(&job, &copy)?;
    assert!(tone(&samples, 4800, 500) > 0.1);
    assert!(tone(&samples, 4800, 1100) < 0.005);
    assert!(tone(&samples, 4800, 1600) > 0.1);

    edit.format = Format::M4a;
    edit.gains = vec![100, 0, 0];
    edit.start_us = 512_000;
    edit.end_us = 1_024_000;
    assert!(resolve(&media, &edit)?.copy_audio);
    let game = fixture.export(&media, &edit, "game.m4a", &job)?;
    assert_eq!(
        decode(
            &job,
            &source,
            &[
                "-map",
                "0:a:1",
                "-ss",
                "0.512",
                "-t",
                "0.512",
                "-c:a",
                "copy",
                "-f",
                "streamhash"
            ]
        )?,
        decode(
            &job,
            &game,
            &["-map", "0:a:0", "-c:a", "copy", "-f", "streamhash"]
        )?,
    );
    Ok(())
}

#[test]
#[ignore = "requires the pinned local FFmpeg SDK, synthetic inputs only"]
fn five_originals_mix_and_copy_the_selected_application() -> Result<()> {
    check_app_tracks(
        "five sources",
        ["Discord", "App 1 - Talk & 音.exe", "App 2 - Call$.exe"],
    )
}

#[test]
#[ignore = "requires the pinned local FFmpeg SDK, synthetic inputs only"]
fn automatic_tracks_can_mute_chat_mix_and_copy_chrome_alone() -> Result<()> {
    check_app_tracks(
        "automatic",
        [
            "Auto 1 - Discord.exe",
            "Auto 2 - Music.exe",
            "Auto 3 - chrome.exe",
        ],
    )
}

fn check_app_tracks(name: &str, apps: [&str; 3]) -> Result<()> {
    let job = Job::default();
    let dir = std::env::temp_dir().join(format!("Kerwham {name} {}", std::process::id()));
    fs::create_dir(&dir)?;
    let fixture = Fixture(dir);
    let source = fixture.input();
    // The first audio track carries its own marker to detect any playback
    // mix leaking into the editor. Each following original has a unique tone.
    let mut command = args(&[
        "-v",
        "error",
        "-nostdin",
        "-n",
        "-f",
        "lavfi",
        "-i",
        "color=c=green:s=64x48:r=10:d=2[out0];\
         sine=f=3200:r=48000:d=2[out1];sine=f=500:r=48000:d=2[out2];\
         sine=f=1100:r=48000:d=2[out3];sine=f=1600:r=48000:d=2[out4];\
         sine=f=2000:r=48000:d=2[out5];sine=f=2600:r=48000:d=2[out6]",
        "-map",
        "0",
        "-c:v",
        "libx264",
        "-bf",
        "0",
        "-g",
        "10",
        "-c:a",
        "aac",
        "-ac",
        "2",
        "-disposition:a:0",
        "default",
    ]);
    let labels = [
        "Playback Mix",
        "Game",
        "Microphone",
        apps[0],
        apps[1],
        apps[2],
    ];
    for (i, label) in labels.iter().enumerate() {
        command.push(format!("-metadata:s:a:{i}").into());
        command.push(format!("handler_name={label}").into());
    }
    command.push(source.clone().into());
    job.run(Tool::Ffmpeg, &command, 0)?;
    let media = inspect::inspect(&source, &job)?;
    assert_eq!(media.audio.len(), 5);
    for (i, track) in media.audio.iter().enumerate() {
        assert_eq!(track.audio_index, i + 1);
        assert_eq!(track.label, labels[i + 1]);
    }
    let mut edit = Request {
        format: Format::Mp4,
        mode: Mode::Fast,
        start_us: 0,
        end_us: 1_000_000,
        cuts: vec![],
        gains: vec![0, 0, 0, 50, 100],
    };
    let copy = fixture.export(&media, &edit, "apps.mp4", &job)?;
    let samples = pcm(&job, &copy)?;
    for hz in [500, 1100, 1600, 3200] {
        assert!(tone(&samples, 4800, hz) < 0.005, "{hz} Hz leaked");
    }
    assert!((0.05..0.075).contains(&tone(&samples, 4800, 2000)));
    assert!((0.10..0.15).contains(&tone(&samples, 4800, 2600)));

    edit.format = Format::M4a;
    edit.gains[3] = 0;
    edit.start_us = 512_000;
    edit.end_us = 1_024_000;
    assert!(resolve(&media, &edit)?.copy_audio);
    let single = fixture.export(&media, &edit, "call.m4a", &job)?;
    assert_eq!(
        decode(
            &job,
            &source,
            &[
                "-map",
                "0:a:5",
                "-ss",
                "0.512",
                "-t",
                "0.512",
                "-c:a",
                "copy",
                "-f",
                "streamhash"
            ]
        )?,
        decode(
            &job,
            &single,
            &["-map", "0:a:0", "-c:a", "copy", "-f", "streamhash"]
        )?,
    );
    Ok(())
}

#[test]
#[ignore = "requires the pinned local FFmpeg SDK, synthetic inputs only"]
fn generated_cuts_mix_copies_padding_and_original_integrity() -> Result<()> {
    let job = Job::default();
    let fixture = Fixture::create(&job, "render")?;
    let source = fixture.input();
    let before = fs::read(&source)?;
    let media = inspect::inspect(&source, &job)?;
    assert_eq!((media.video.len(), media.audio.len()), (50, 3));

    let mut edit = request(Format::Mp4);
    let preview = fixture.export(&media, &edit, "preview.mp4", &job)?;
    let fast = fixture.export(&media, &edit, "fast.mp4", &job)?;
    check_colors(&job, &fast, 10)?;
    check_mix(&pcm(&job, &fast)?);
    let hashes = ["-map", "0", "-f", "streamhash"];
    assert_eq!(
        decode(&job, &preview, &hashes)?,
        decode(&job, &fast, &hashes)?
    );

    edit.mode = Mode::Precise;
    edit.start_us = 1_150_000;
    edit.end_us = 3_850_000;
    edit.cuts = vec![(1_850_000, 3_150_000)];
    let exact = fixture.export(&media, &edit, "precise.mp4", &job)?;
    check_colors(&job, &exact, 6)?;
    assert_eq!(pcm(&job, &exact)?.len(), 57_600);
    // A continuous re-encode can cross the 600 ms join without an IDR.
    // That same stream must fail verification as a Fast copy.
    let mut fake_copy = resolve(&media, &edit)?;
    fake_copy.mode = Mode::Fast;
    assert!(matches!(
        check_pictures(&exact, &fake_copy, &job),
        Err(Error::Invalid(BAD_OUTPUT))
    ));
    edit.gains.fill(0);
    let silent = fixture.export(&media, &edit, "silent.mp4", &job)?;
    let video = inspect::inspect(&silent, &job)?;
    assert!(video.audio.is_empty());
    edit.format = Format::Wav;
    edit.gains.clear();
    assert!(matches!(
        resolve(&video, &edit),
        Err(kerwham::edit::EditError::NoAudio)
    ));

    for (format, name) in [
        (Format::Wav, "mix.wav"),
        (Format::Mp3, "mix.mp3"),
        (Format::M4a, "mix.m4a"),
    ] {
        let mut sound = request(format);
        sound.start_us = 1_000_000;
        sound.end_us = 4_000_000;
        sound.cuts = vec![(2_000_000, 3_000_000)];
        let path = fixture.export(&media, &sound, name, &job)?;
        check_mix(&pcm(&job, &path)?);
        let opened = inspect::inspect(&path, &job)?;
        assert!(opened.video.is_empty() && opened.audio.len() == 1);
    }
    let mut only = Request {
        format: Format::Wav,
        start_us: 0,
        end_us: 1_000_000,
        cuts: vec![],
        gains: vec![0, 100, 0],
        ..request(Format::Wav)
    };
    let delayed = fixture.export(&media, &only, "delay.wav", &job)?;
    let samples = pcm(&job, &delayed)?;
    assert!(tone(&samples, 17500, 1100) < 0.0001);
    assert!(tone(&samples, 24500, 1100) > 0.11);

    only.format = Format::M4a;
    only.gains = vec![100, 0, 0];
    only.start_us = 1_024_000;
    only.end_us = 1_536_000;
    assert!(resolve(&media, &only)?.copy_audio);
    let copied = fixture.export(&media, &only, "copy.m4a", &job)?;
    let original = decode(
        &job,
        &source,
        &[
            "-map",
            "0:a:0",
            "-ss",
            "1.024",
            "-t",
            "0.512",
            "-c:a",
            "copy",
            "-f",
            "streamhash",
        ],
    )?;
    assert_eq!(
        original,
        decode(
            &job,
            &copied,
            &["-map", "0:a:0", "-c:a", "copy", "-f", "streamhash"]
        )?
    );
    assert!(
        render(
            &source,
            &media,
            &resolve(&media, &only)?,
            true,
            &source,
            &job
        )
        .is_err()
    );
    assert_eq!(before, fs::read(source)?);
    Ok(())
}

#[test]
#[ignore = "requires the pinned local FFmpeg SDK, synthetic inputs only"]
fn three_kept_regions_mix_in_source_order_in_every_format() -> Result<()> {
    let job = Job::default();
    let fixture = Fixture::create(&job, "joins")?;
    let source = fixture.input();
    let before = fs::read(&source)?;
    let media = inspect::inspect(&source, &job)?;
    for (format, mode, name) in [
        (Format::Mp4, Mode::Fast, "copy.mp4"),
        (Format::Mp4, Mode::Precise, "exact.mp4"),
        (Format::Wav, Mode::Precise, "mix.wav"),
        (Format::Mp3, Mode::Precise, "mix.mp3"),
        (Format::M4a, Mode::Precise, "mix.m4a"),
    ] {
        let edit = Request {
            format,
            mode,
            start_us: 0,
            end_us: 4_500_000,
            cuts: vec![(500_000, 2_000_000), (2_500_000, 4_000_000)],
            gains: vec![100, 50, 0],
        };
        let path = fixture.export(&media, &edit, name, &job)?;
        let samples = pcm(&job, &path)?;
        assert_eq!(samples.len(), 72_000);
        // Three half seconds of game markers. The microphone starts late,
        // and neither discarded tone nor the muted track may leak across joins.
        for (offset, expected) in [(9_600, 400), (33_600, 600), (57_600, 800)] {
            for hz in [400, 500, 600, 700, 800, 1100, 1600] {
                let level = tone(&samples, offset, hz);
                let allowed = if hz == expected {
                    0.22..0.28
                } else if hz == 1100 && offset > 24_000 {
                    0.052..0.07
                } else {
                    0.0..0.005
                };
                assert!(
                    allowed.contains(&level),
                    "{name} at {offset}, {hz} Hz, level {level}"
                );
            }
        }
    }
    assert_eq!(fs::read(&source)?, before);
    Ok(())
}

#[test]
#[ignore = "requires the pinned local FFmpeg SDK, synthetic inputs only"]
fn maximum_cuts_keep_all_joins_at_a_fractional_frame_duration() -> Result<()> {
    let job = Job::default();
    let dir = std::env::temp_dir().join(format!("Kerwham many cuts {}", std::process::id()));
    fs::create_dir(&dir)?;
    let fixture = Fixture(dir);
    let source = fixture.input();
    let mut command = args(&[
        "-v",
        "error",
        "-nostdin",
        "-n",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=64x48:r=60:d=3.3",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:r=48000:d=3.3",
        "-c:v",
        "libx264",
        "-g",
        "1",
        "-bf",
        "0",
        "-c:a",
        "aac",
        "-ac",
        "2",
    ]);
    command.push(source.clone().into());
    job.run(Tool::Ffmpeg, &command, 0)?;
    let media = inspect::inspect(&source, &job)?;
    // Keep the first two frames of each six. Copying 33 × 1/30 s differs by
    // 11 µs from adding the independently rounded source boundaries.
    for (mode, file) in [(Mode::Fast, "fast.mp4"), (Mode::Precise, "precise.mp4")] {
        let edit = Request {
            mode,
            format: Format::Mp4,
            start_us: 0,
            end_us: 3_233_333,
            cuts: (0..MAX_CUTS as i64)
                .map(|n| (n * 100_000 + 33_333, n * 100_000 + 100_000))
                .collect(),
            gains: vec![100],
        };
        let copy = fixture.export(&media, &edit, file, &job)?;
        assert_eq!(inspect::inspect(&copy, &job)?.video.len(), 66);
        assert_eq!(pcm(&job, &copy)?.len(), 52_800);
    }
    Ok(())
}

#[test]
#[ignore = "requires the pinned local FFmpeg SDK, synthetic inputs only"]
fn audio_only_impulses_keep_exact_samples_and_limiter_latency() -> Result<()> {
    let job = Job::default();
    let dir = std::env::temp_dir().join(format!("Kerwham impulses {}", std::process::id()));
    fs::create_dir(&dir)?;
    let fixture = Fixture(dir);
    let source = fixture.0.join("impulses.wav");
    let output = fixture.0.join("cut.wav");
    // Deliberately overload both edges of each retained interval. Place more
    // impulses just outside the boundaries and in the middle of the cut.
    let mut command = args(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-n",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc='if(eq(n,4799)+eq(n,4800)+eq(n,9599)+eq(n,9600)+eq(n,17000)+\
         eq(n,23999)+eq(n,24000)+eq(n,28799)+eq(n,28800)+eq(n,33599)+\
         eq(n,33600)+eq(n,38399)+eq(n,38400),0.9,0)':s=48000:d=1",
        "-af",
        "pan=stereo|FL=c0|FR=c0",
        "-c:a",
        "pcm_s16le",
    ]);
    command.push(source.clone().into());
    job.run(Tool::Ffmpeg, &command, 0)?;
    let before = fs::read(&source)?;
    let media = inspect::inspect(&source, &job)?;
    let plan = resolve(
        &media,
        &Request {
            format: Format::Wav,
            mode: Mode::Fast,
            start_us: 100_000,
            end_us: 800_000,
            cuts: vec![(200_000, 500_000), (600_000, 700_000)],
            gains: vec![200],
        },
    )?;
    render(&source, &media, &plan, true, &output, &job)?;
    verify(&output, &plan, &job)?;
    let samples = decode(
        &job,
        &output,
        &["-map", "0:a:0", "-af", "pan=mono|c0=c0", "-f", "f32le"],
    )?;
    assert_eq!(samples.len(), 14_400 * 4);
    for (index, word) in samples.as_chunks::<4>().0.iter().enumerate() {
        let level = f32::from_le_bytes(*word);
        if matches!(index, 0 | 4799 | 4800 | 9599 | 9600 | 14399) {
            assert!((level - 0.95).abs() < 1.0 / 32768.0);
        } else {
            assert_eq!(level, 0.0, "unexpected impulse at {index}");
        }
    }
    let raw = fixture.0.join("unprotected.wav");
    render(&source, &media, &plan, false, &raw, &job)?;
    verify(&raw, &plan, &job)?;
    let samples = decode(
        &job,
        &raw,
        &["-map", "0:a:0", "-af", "pan=mono|c0=c0", "-f", "s16le"],
    )?;
    let peaks = samples
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|word| i16::from_le_bytes(**word) == i16::MAX)
        .count();
    assert_eq!(peaks, 6);
    assert_eq!(before, fs::read(source)?);
    Ok(())
}
