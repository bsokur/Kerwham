//! Offline M0b. Only locally generated pixels and PCM enter this path.
//! No device audio, picker, replay index, hotkeys or automatic capture.
use crate::{
    Error, aac,
    avc::Avc,
    hardware,
    mux::{self, Audio, Mux},
    output::Temp,
    stop,
    timing::SECOND,
};
use std::path::Path;

const RATE: i64 = 48_000;
const BLOCK: i64 = 1_024;
const CUTOFF: i64 = 30 * RATE;
const DISCORD_DELAY: i64 = 5_760;
// The Windows reader ignored a 120 ms empty edit. Keep five full blocks
// of known synthetic silence in the input. Never infer live source coverage.
const DISCORD_LEAD: i64 = 5 * BLOCK;
const VIDEO_FRAMES: u32 = 1800;
const ALL: u8 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Game,
    Microphone,
    Discord,
}
const SOURCES: [Source; 3] = [Source::Game, Source::Microphone, Source::Discord];

impl Source {
    fn bit(self) -> u8 {
        1 << self as u8
    }

    /// Signed PCM frame position on a single 48 kHz fixture timeline.
    /// One Game packet crosses zero. The next starts exactly 9 ms later.
    fn start(self) -> i64 {
        match self {
            Self::Game => 432 - 47 * BLOCK,
            Self::Microphone => 0,
            Self::Discord => DISCORD_DELAY - DISCORD_LEAD,
        }
    }

    fn encode(self) -> Result<Track, Error> {
        let length = CUTOFF - self.start();
        let blocks = u32::try_from((length + BLOCK - 1) / BLOCK).map_err(|_| Error::Clock)?;
        let frequency = 600 << self as u32;
        let encoded = aac::encode(blocks, |index, pcm| {
            for (i, stereo) in pcm.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                // The supplied block has exactly 1024 stereo frames.
                let local = i64::from(index) * BLOCK + i as i64;
                let position = match self {
                    Self::Game if self.start() + local < 0 => local - RATE / 4,
                    Self::Game => self.start() + local - RATE,
                    Self::Microphone => local - RATE,
                    Self::Discord => local - DISCORD_LEAD - RATE,
                };
                let phase = position.rem_euclid(5 * RATE);
                if phase < RATE / 10 {
                    let angle =
                        std::f64::consts::TAU * f64::from(frequency) * phase as f64 / RATE as f64;
                    stereo.fill((10_000.0 * angle.sin()).round() as i16);
                }
            }
        })?;
        Ok(Track {
            source: self,
            encoded,
        })
    }
}

struct Track {
    source: Source,
    encoded: aac::Encoded,
}

struct Span<'a> {
    header: Audio,
    packets: &'a [Vec<u8>],
}

impl Track {
    /// No payload copies. Drop both partial boundary packets, retaining
    /// offsets relative to the video origin or starting an M4A at zero.
    fn select(&self, segment: Segment) -> Result<Span<'_>, Error> {
        let (first, end) = match segment {
            Segment::Video => (0, CUTOFF),
            Segment::Audio { cutoff, .. } => {
                (cutoff.checked_sub(15 * RATE).ok_or(Error::Clock)?, cutoff)
            }
        };
        let origin = self.source.start();
        let a = first.checked_sub(origin).ok_or(Error::Clock)?.max(0);
        let b = end.checked_sub(origin).ok_or(Error::Clock)?.max(0);
        let from = usize::try_from(a.div_euclid(BLOCK) + i64::from(a % BLOCK != 0))
            .map_err(|_| Error::Clock)?;
        let to = usize::try_from(b / BLOCK)
            .map_err(|_| Error::Clock)?
            .min(self.encoded.units.len());
        let packets = self
            .encoded
            .units
            .get(from..to)
            .filter(|p| !p.is_empty())
            .ok_or(Error::NoAudio)?;
        let start_sample = match segment {
            Segment::Video => {
                u32::try_from(origin + from as i64 * BLOCK).map_err(|_| Error::Clock)?
            }
            Segment::Audio { .. } => 0,
        };
        Ok(Span {
            header: Audio::new(
                self.source as u32,
                ["Game", "Microphone", "Discord"][self.source as usize],
                start_sample,
                u32::try_from(packets.len()).map_err(|_| Error::Clock)?,
                self.encoded
                    .config
                    .as_slice()
                    .try_into()
                    .map_err(|_| Error::NoAudio)?,
            )?,
            packets,
        })
    }
}

#[derive(Clone, Copy)]
enum Segment {
    Video,
    Audio { source: Source, cutoff: i64 },
}

fn select(tracks: &[Track], enabled: u8, segment: Segment) -> Result<Vec<Span<'_>>, Error> {
    if enabled & !ALL != 0 {
        return Err(Error::NoAudio);
    }
    let selected = match segment {
        Segment::Video => enabled,
        Segment::Audio { source, .. } if enabled & source.bit() != 0 => source.bit(),
        Segment::Audio { .. } => return Err(Error::NoAudio),
    };
    SOURCES
        .into_iter()
        .filter(|s| selected & s.bit() != 0)
        .map(|s| {
            let track = tracks
                .iter()
                .find(|t| t.source == s)
                .ok_or(Error::NoAudio)?;
            track.select(segment)
        })
        .collect()
}

struct Frame {
    bytes: Box<[u8]>,
    idr: bool,
}
struct Video {
    config: Vec<u8>,
    frames: Vec<Frame>,
}

fn video() -> Result<Video, Error> {
    let mut avc = Avc::default();
    let mut total = 0usize;
    let mut frames = Vec::with_capacity(VIDEO_FRAMES as usize);
    hardware::synthetic(None, |packet| {
        let mut sample = Vec::new();
        let idr = avc.convert(&packet.bytes, &mut sample)?;
        total = total.checked_add(sample.len()).ok_or(Error::Backlog)?;
        if total > 64 * 1024 * 1024 || frames.len() >= VIDEO_FRAMES as usize {
            return Err(Error::Backlog);
        }
        frames.push(Frame {
            bytes: sample.into_boxed_slice(),
            idr,
        });
        Ok(())
    })?;
    if frames.len() != VIDEO_FRAMES as usize {
        return Err(Error::Clock);
    }
    println!("AVC fixture bytes={total}");
    Ok(Video {
        config: avc.config()?,
        frames,
    })
}

// Sample positions and frame indices are bounded by the fixed 30-second
// fixture. Difference cumulative endpoints to avoid rounding drift.
struct Unit<'a> {
    stream: u32,
    bytes: &'a [u8],
    pts: i64,
    end: i64,
    key: bool,
}

impl<'a> Span<'a> {
    fn next(&self, stream: u32, index: usize) -> Option<Unit<'a>> {
        let bytes = self.packets.get(index)?;
        let start = i64::from(self.header.start_sample) + index as i64 * BLOCK;
        Some(Unit {
            stream,
            bytes,
            pts: start * SECOND / RATE,
            end: (start + BLOCK) * SECOND / RATE,
            key: true,
        })
    }
}

/// One cursor per selected stream. Borrow from the single fixture store and
/// submit the smallest DTS directly. No libavformat interleave backlog.
fn interleave(mux: &mut Mux, video: Option<&Video>, spans: &[Span<'_>]) -> Result<usize, Error> {
    let base = usize::from(video.is_some());
    let mut cursors = [0usize; 4];
    let mut peak = 0;
    loop {
        if stop::cancelled() {
            return Err(Error::Cancelled);
        }
        let mut next = video.and_then(|v| {
            let frame = v.frames.get(cursors[0])?;
            let index = cursors[0] as i64;
            Some(Unit {
                stream: 0,
                bytes: &frame.bytes,
                pts: index * SECOND / 60,
                end: (index + 1) * SECOND / 60,
                key: frame.idr,
            })
        });
        for (i, span) in spans.iter().enumerate() {
            let stream = base + i;
            let cursor = *cursors.get(stream).ok_or(Error::NoAudio)?;
            if let Some(unit) = span.next(stream as u32, cursor)
                && next.as_ref().is_none_or(|prior| unit.pts < prior.pts)
            {
                next = Some(unit);
            }
        }
        let Some(unit) = next else { break };
        mux.write(
            unit.stream,
            unit.bytes,
            unit.pts,
            unit.end - unit.pts,
            unit.key,
        )?;
        cursors[unit.stream as usize] += 1;
        peak = peak.max(unit.bytes.len());
    }
    Ok(peak)
}

/// Each file has one terminal outcome. Earlier verified files remain valid
/// if a later independent case fails or the user cancels the suite.
fn save(dir: &Path, name: &str, video: Option<&Video>, spans: &[Span<'_>]) -> Result<(), Error> {
    if stop::cancelled() {
        return Err(Error::Cancelled);
    }
    let headers: Vec<_> = spans.iter().map(|s| s.header).collect();
    let avcc = video.map_or(&[][..], |v| v.config.as_slice());
    let (temp, file) = Temp::create(dir)?;
    println!("Muxing {name}");
    let mut mux = Mux::new(file, avcc, &headers)?;
    let peak = interleave(&mut mux, video, spans)?;
    mux.finish()?;
    if stop::cancelled() {
        return Err(Error::Cancelled);
    }
    println!("Checking {name}");
    mux::verify(
        temp.reopen()?,
        if video.is_some() { VIDEO_FRAMES } else { 0 },
        &headers,
    )?;
    temp.publish_as(name, stop::cancelled)?;
    println!(
        "Verified {name} audio={} largest mux packet={peak} bytes",
        spans.len()
    );
    for span in spans {
        println!(
            "  {:?} start={} samples units={} duration={:.6} s",
            SOURCES[span.header.source as usize],
            span.header.start_sample,
            span.header.units,
            f64::from(span.header.units) * BLOCK as f64 / RATE as f64
        );
    }
    Ok(())
}

pub(crate) fn run(with_video: bool) -> Result<(), Error> {
    println!(
        "Kerwham M0b. Synthetic Game, Microphone and Discord only. No live inputs. Ctrl+C stops the trial."
    );
    let dir = std::env::current_dir()?;
    let tracks = SOURCES
        .into_iter()
        .map(Source::encode)
        .collect::<Result<Vec<_>, _>>()?;
    let bytes: usize = tracks
        .iter()
        .flat_map(|t| &t.encoded.units)
        .map(Vec::len)
        .sum();
    println!(
        "Windows AAC-LC stereo 48000 Hz, 128000 bit/s per source, ASC 1190. Encoded bytes={bytes}"
    );
    // Prove F9 has no video, IDR or GPU dependency. Each save borrows only
    // one source. The early clip ends before the first usable video frame.
    for (source, cutoff, suffix) in [
        (Source::Game, 0, "Early"),
        (Source::Discord, Source::Discord.start() + 8 * RATE, "Short"),
        (Source::Game, CUTOFF, "Game"),
        (Source::Microphone, CUTOFF, "Microphone"),
        (Source::Discord, CUTOFF, "Discord"),
    ] {
        let spans = select(&tracks, ALL, Segment::Audio { source, cutoff })?;
        save(&dir, &format!("Kerwham-M0b-{suffix}.m4a"), None, &spans)?;
    }
    if with_video {
        let video = video()?;
        #[cfg(feature = "allocation-trace")]
        crate::allocations::mark("before MP4");
        for mask in 0..=ALL {
            let spans = select(&tracks, mask, Segment::Video)?;
            save(
                &dir,
                &format!("Kerwham-M0b-{mask}.mp4"),
                Some(&video),
                &spans,
            )?;
        }
        #[cfg(feature = "allocation-trace")]
        crate::allocations::mark("after MP4");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(source: Source, count: usize) -> Track {
        Track {
            source,
            encoded: aac::Encoded {
                config: vec![0x11, 0x90],
                units: vec![vec![0x21, 0x10, 0, 0, 0, 0x1c]; count],
            },
        }
    }

    #[test]
    fn every_mask_keeps_order_and_excludes_partial_boundary_packets() -> Result<(), Error> {
        let tracks = [
            fixture(Source::Discord, 1500),
            fixture(Source::Microphone, 1500),
            fixture(Source::Game, 1500),
        ];
        for mask in 0..=ALL {
            let spans = select(&tracks, mask, Segment::Video)?;
            let mut selected = spans.iter();
            for (id, start, count) in [(0, 432, 1405), (1, 0, 1406), (2, 640, 1405)] {
                if mask & (1 << id) != 0 {
                    let span = selected.next().ok_or(Error::NoAudio)?;
                    assert_eq!(
                        (
                            span.header.source,
                            span.header.start_sample,
                            span.header.units
                        ),
                        (id, start, count)
                    );
                    let first = span.next(1, 0).ok_or(Error::NoAudio)?;
                    let last = span.next(1, count as usize - 1).ok_or(Error::NoAudio)?;
                    assert_eq!(first.pts, i64::from(start) * SECOND / RATE);
                    assert!(
                        last.end <= 30 * SECOND && last.end + BLOCK * SECOND / RATE > 30 * SECOND
                    );
                }
            }
            assert!(selected.next().is_none());
        }
        let game = tracks[2].select(Segment::Video)?;
        assert!(std::ptr::eq(&game.packets[0], &tracks[2].encoded.units[47]));
        Ok(())
    }

    #[test]
    fn audio_only_borrows_whole_packets_without_an_idr() -> Result<(), Error> {
        for source in SOURCES {
            let tracks = [fixture(source, 1500)];
            let request = Segment::Audio {
                source,
                cutoff: CUTOFF,
            };
            let spans = select(&tracks, ALL, request)?;
            assert_eq!(spans.len(), 1);
            let span = &spans[0];
            assert_eq!((span.header.start_sample, span.header.units), (0, 702));
            let first = (15 * RATE - source.start() + BLOCK - 1) / BLOCK;
            assert!(std::ptr::eq(
                &span.packets[0],
                &tracks[0].encoded.units[first as usize]
            ));
        }
        let game = fixture(Source::Game, 100);
        let early = game.select(Segment::Audio {
            source: Source::Game,
            cutoff: 0,
        })?;
        assert_eq!(early.header.units, 46);
        let discord = fixture(Source::Discord, 375);
        let short = discord.select(Segment::Audio {
            source: Source::Discord,
            cutoff: Source::Discord.start() + 8 * RATE,
        })?;
        assert_eq!(short.header.units, 375);
        Ok(())
    }

    #[test]
    fn disabled_empty_or_missing_tracks_cannot_open_an_output() {
        let game = fixture(Source::Game, 100);
        let request = Segment::Audio {
            source: Source::Game,
            cutoff: 0,
        };
        assert!(matches!(select(&[game], 6, request), Err(Error::NoAudio)));
        assert!(matches!(
            select(&[fixture(Source::Game, 0)], 1, request),
            Err(Error::NoAudio)
        ));
        assert!(matches!(
            select(&[fixture(Source::Game, 100)], 3, Segment::Video),
            Err(Error::NoAudio)
        ));
        assert!(matches!(
            select(&[], 8, Segment::Video),
            Err(Error::NoAudio)
        ));
        assert!(matches!(
            fixture(Source::Game, 5).select(Segment::Audio {
                source: Source::Game,
                cutoff: i64::MIN
            }),
            Err(Error::Clock)
        ));
    }

    #[test]
    fn audio_collision_does_not_replace_or_leave_a_temporary() -> Result<(), Error> {
        let dir = std::env::temp_dir().join(format!("kerwham-m0b-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let name = "Kerwham-M0b-Early.m4a";
        let path = dir.join(name);
        std::fs::write(&path, b"original")?;
        let tracks = [fixture(Source::Game, 50)];
        let spans = select(
            &tracks,
            ALL,
            Segment::Audio {
                source: Source::Game,
                cutoff: 0,
            },
        )?;
        assert!(matches!(
            save(&dir, name, None, &spans),
            Err(Error::Move(_))
        ));
        assert_eq!(std::fs::read(&path)?, b"original");
        assert_eq!(std::fs::read_dir(&dir)?.count(), 1);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
