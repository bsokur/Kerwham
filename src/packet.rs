//! Checked admission and shared allocation lifetime.
use crate::{Error, SECOND, Save, Time, avc_sample};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Relaxed},
};

/// Stable AAC stream order. Each source has its own audio configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    /// Primary audio slot. Game process or explicitly selected system output.
    Game,
    /// Selected input endpoint.
    Microphone,
    /// Authorized desktop Discord process or the first automatic app.
    Discord,
    /// First selected application process tree or the second automatic app.
    App1,
    /// Second selected application process tree or the third automatic app.
    App2,
}

impl Source {
    /// File label for a selected render endpoint in place of the game process.
    pub const SYSTEM_LABEL: &'static str = "System audio";

    /// Fixed sources understood by older recordings and the console probes.
    pub const BASE: [Self; 3] = [Self::Game, Self::Microphone, Self::Discord];
    /// Stable slots for explicitly selected application trees.
    pub const APPS: [Self; 2] = [Self::App1, Self::App2];
    /// Automatic capture reuses the three auxiliary encoders in file order.
    pub const AUTOMATIC: [Self; 3] = [Self::Discord, Self::App1, Self::App2];
    /// Iterate in file order, skipping disabled sources at the call site.
    pub const ALL: [Self; 5] = [
        Self::Game,
        Self::Microphone,
        Self::Discord,
        Self::App1,
        Self::App2,
    ];

    /// Recognize original handler names in a clip. Application labels are
    /// display text only and must never be used to authorize capture.
    pub fn from_label(label: &str) -> Option<Self> {
        let (slot, name) = match label {
            "Game" | Self::SYSTEM_LABEL => return Some(Self::Game),
            "Microphone" => return Some(Self::Microphone),
            "Discord" => return Some(Self::Discord),
            _ => label.split_once(" - ")?,
        };
        if !Self::valid_app_name(name) {
            return None;
        }
        match slot {
            "Auto 1" => Some(Self::Discord),
            "Auto 2" => Some(Self::App1),
            "Auto 3" => Some(Self::App2),
            "App 1" => Some(Self::App1),
            "App 2" => Some(Self::App2),
            _ => None,
        }
    }

    /// Safe UTF-8 executable basename for a handler and its editor label.
    /// This file-format check never authorizes a process for recording.
    pub fn valid_app_name(name: &str) -> bool {
        (5..=80).contains(&name.len())
            && name.trim() == name
            && name
                .get(name.len() - 4..)
                .is_some_and(|ext| ext.eq_ignore_ascii_case(".exe"))
            && !name.chars().any(|c| {
                c.is_control()
                    || r#"\/:*?"<>|"#.contains(c)
                    || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
    }
}

/// One independently timed encoded stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Track {
    /// Low-delay AVC without presentation reordering.
    Video,
    /// A single 48 kHz stereo AAC-LC source.
    Audio(Source),
    /// Derived stereo AAC-LC playback track shared by F8 and F9.
    Mix,
}

impl Track {
    pub(crate) const AUDIO_COUNT: usize = Source::ALL.len() + 1;
    pub(crate) const COUNT: usize = 1 + Self::AUDIO_COUNT;

    pub(crate) fn slot(self) -> usize {
        match self {
            Self::Video => 0,
            Self::Audio(source) => source as usize + 1,
            Self::Mix => Source::ALL.len() + 1,
        }
    }
}

/// The generation identifies one approved session, including its source identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Key {
    generation: u64,
    format: u64,
}

impl Key {
    /// Tag packets at the producer, before they can be delayed in a queue.
    pub const fn new(generation: u64, format: u64) -> Self {
        Self { generation, format }
    }
    /// Monotonically increasing session number.
    pub fn generation(self) -> u64 {
        self.generation
    }
    /// Immutable codec revision for this session.
    pub fn format_id(self) -> u64 {
        self.format
    }
}

#[derive(Clone, Debug)]
enum Routing {
    Individual([Option<String>; 2]),
    System,
    Automatic([Option<String>; 3]),
}

/// One negotiated square-pixel, limited Rec.709 session with optional AAC tracks.
#[derive(Clone, Debug)]
pub struct Format {
    key: Key,
    size: [u16; 2],
    avcc: Arc<[u8]>,
    audio: [Option<[u8; 2]>; 3],
    routing: Routing,
    mix: bool,
}

impl Format {
    /// Start with independently negotiated AAC sources while awaiting the
    /// first hardware AVC configuration. Video admission remains unavailable.
    ///
    /// # Errors
    /// Both dimensions must be even and at least two pixels, with a maximum
    /// of 3840 × 2160. Rejects an incompatible AudioSpecificConfig.
    pub fn awaiting_video(
        key: Key,
        size: [u16; 2],
        audio: [Option<[u8; 2]>; 3],
    ) -> Result<Self, Error> {
        let [width, height] = size;
        if !(2..=3840).contains(&width)
            || !(2..=2160).contains(&height)
            || (width | height) & 1 != 0
            || audio.iter().flatten().any(|c| *c != [0x11, 0x90])
        {
            return Err(Error::Format);
        }
        Ok(Self {
            key,
            size,
            avcc: Arc::default(),
            audio,
            routing: Routing::Individual([None, None]),
            mix: false,
        })
    }

    /// Copy the decoder configuration once. `audio` follows [Source::BASE].
    ///
    /// # Errors
    /// Requires the dimensions and AAC configuration of [Self::awaiting_video]
    /// and one SPS/PPS pair. The adapter verifies the negotiated dimensions.
    pub fn new(
        key: Key,
        size: [u16; 2],
        avcc: &[u8],
        audio: [Option<[u8; 2]>; 3],
    ) -> Result<Self, Error> {
        let mut format = Self::awaiting_video(key, size, audio)?;
        if avcc.len() > 11 + 2 * usize::from(u16::MAX) || !avc_sample::valid_config(avcc) {
            return Err(Error::Format);
        }
        format.avcc = avcc.into();
        Ok(format)
    }

    /// Assign the primary slot to one system output. Device IDs never
    /// travel with a clip. The microphone retains its independent slot.
    ///
    /// # Errors
    /// Reject missing primary audio and simultaneous process inputs.
    pub fn with_system_audio(mut self) -> Result<Self, Error> {
        if self.audio(Source::Game).is_none()
            || self.audio(Source::Discord).is_some()
            || !matches!(self.routing, Routing::Individual([None, None]))
        {
            return Err(Error::Format);
        }
        self.routing = Routing::System;
        Ok(self)
    }

    /// Reserve three continuous AAC timelines for automatic application capture.
    /// The producer must supply silence until [crate::Replay::assign_application].
    /// Unassigned tracks stay out of saved files.
    ///
    /// # Errors
    /// Requires game sound and no previously selected application or system
    /// routing. The Discord slot is reserved even if its base ASC was absent.
    pub fn with_automatic(mut self) -> Result<Self, Error> {
        if self.audio(Source::Game).is_none()
            || !matches!(self.routing, Routing::Individual([None, None]))
        {
            return Err(Error::Format);
        }
        self.routing = Routing::Automatic([None, None, None]);
        Ok(self)
    }

    pub(crate) fn assign_application(&mut self, source: Source, name: &str) -> Result<(), Error> {
        let Routing::Automatic(slots) = &mut self.routing else {
            return Err(Error::Disabled);
        };
        let slot = Source::AUTOMATIC
            .iter()
            .position(|&s| s == source)
            .ok_or(Error::Disabled)?;
        if slots[slot].is_some() || !Source::valid_app_name(name) {
            return Err(Error::Format);
        }
        let normalized = name.to_lowercase();
        if slots.iter().flatten().any(|label| {
            label
                .split_once(" - ")
                .is_some_and(|(_, app)| app.to_lowercase() == normalized)
        }) {
            return Err(Error::Format);
        }
        slots[slot] = Some(format!("Auto {} - {name}", slot + 1));
        Ok(())
    }

    /// Enable a separate 48 kHz stereo AAC-LC stream in a stable app slot.
    /// Only the executable basename travels with a sealed job.
    ///
    /// # Errors
    /// Rejects fixed sources, duplicate slots and invalid executable names.
    pub fn with_application(mut self, source: Source, name: &str) -> Result<Self, Error> {
        let Routing::Individual(slots) = &mut self.routing else {
            return Err(Error::Format);
        };
        let slot = Source::APPS
            .iter()
            .position(|&s| s == source)
            .ok_or(Error::Format)?;
        if slots[slot].is_some() || !Source::valid_app_name(name) {
            return Err(Error::Format);
        }
        slots[slot] = Some(format!("App {} - {name}", slot + 1));
        Ok(self)
    }

    /// MP4 handler name, or an empty string for an unassigned app slot.
    pub fn label(&self, source: Source) -> &str {
        match (&self.routing, source) {
            (Routing::System, Source::Game) => Source::SYSTEM_LABEL,
            (_, Source::Game) => "Game",
            (_, Source::Microphone) => "Microphone",
            (Routing::Automatic(slots), Source::Discord) => slots[0].as_deref().unwrap_or_default(),
            (Routing::Automatic(slots), Source::App1) => slots[1].as_deref().unwrap_or_default(),
            (Routing::Automatic(slots), Source::App2) => slots[2].as_deref().unwrap_or_default(),
            (_, Source::Discord) => "Discord",
            (Routing::Individual(slots), Source::App1) => slots[0].as_deref().unwrap_or_default(),
            (Routing::Individual(slots), Source::App2) => slots[1].as_deref().unwrap_or_default(),
            (Routing::System, _) => "",
        }
    }

    /// Require a common 48 kHz stereo AAC-LC playback stream (ASC 11 90).
    /// The producer must supply [Track::Mix] alongside the original sources.
    ///
    /// # Errors
    /// Returns [Error::Format] if there are no originals. A single input can
    /// need a separate playback level while retaining its original samples.
    pub fn with_mix(mut self) -> Result<Self, Error> {
        if !Source::ALL.into_iter().any(|s| self.audio(s).is_some()) {
            return Err(Error::Format);
        }
        self.mix = true;
        Ok(self)
    }

    /// Whether playback uses a derived mix instead of an original track.
    pub fn has_mix(&self) -> bool {
        self.mix
    }

    pub(crate) fn configured(&self, avcc: &[u8]) -> Result<Self, Error> {
        let mut format = Self::new(self.key, self.size, avcc, self.audio)?;
        format.routing.clone_from(&self.routing);
        format.mix = self.mix;
        Ok(format)
    }

    pub(crate) fn audio_tracks(&self, kind: Save) -> impl Iterator<Item = Track> + '_ {
        Source::ALL
            .into_iter()
            .filter(|&s| self.audio(s).is_some())
            .map(Track::Audio)
            .chain(self.mix.then_some(Track::Mix))
            .filter(move |&track| kind.includes(track))
    }

    pub(crate) fn check_save(&self, kind: Save) -> Result<(), Error> {
        match kind {
            Save::Audio(source) if self.audio(source).is_none() => Err(Error::Disabled),
            Save::SoundMix if !self.mix => Err(Error::Disabled),
            _ => Ok(()),
        }
    }

    /// Required session and format identity.
    pub fn key(&self) -> Key {
        self.key
    }
    /// Width and height in pixels.
    pub fn size(&self) -> [u16; 2] {
        self.size
    }
    /// AVC decoder configuration for four-byte NAL lengths, empty during video startup.
    pub fn avcc(&self) -> &[u8] {
        &self.avcc
    }
    /// Return the named track's AudioSpecificConfig, or absence if disabled
    /// or still reserved for a future automatic assignment.
    pub fn audio(&self, source: Source) -> Option<[u8; 2]> {
        if self.automatic(source) || Source::APPS.contains(&source) {
            return (!self.label(source).is_empty()).then_some([0x11, 0x90]);
        }
        self.audio[source as usize]
    }

    fn automatic(&self, source: Source) -> bool {
        matches!(self.routing, Routing::Automatic(_)) && Source::AUTOMATIC.contains(&source)
    }

    fn accepts(&self, source: Source) -> bool {
        self.automatic(source) || self.audio(source).is_some()
    }

    pub(crate) fn check(&self, sample: Sample<'_>) -> Result<bool, Error> {
        if sample.key.generation != self.key.generation {
            return Err(Error::Stale);
        }
        if sample.key != self.key {
            return Err(Error::Format);
        }
        if sample.duration <= 0
            || sample.pts != sample.dts
            || sample.pts.0.checked_add(sample.duration).is_none()
        {
            return Err(Error::Clock);
        }
        match sample.track {
            Track::Video => {
                if self.avcc.is_empty() {
                    return Err(Error::Waiting);
                }
                if sample.duration > 2 * SECOND {
                    return Err(Error::Clock);
                }
                if sample.bytes.len() > 4 * 1024 * 1024 {
                    return Err(Error::Packet);
                }
                avc_sample::inspect(&self.avcc, sample.bytes).ok_or(Error::Packet)
            }
            Track::Audio(source) if !self.accepts(source) => Err(Error::Disabled),
            Track::Mix if !self.mix => Err(Error::Disabled),
            Track::Audio(_) | Track::Mix => {
                // Adjacent cumulative sample positions differ by either rounded width.
                if !matches!(sample.duration, 213_333 | 213_334) {
                    return Err(Error::Clock);
                }
                if !(1..=8192).contains(&sample.bytes.len()) {
                    return Err(Error::Packet);
                }
                Ok(false)
            }
        }
    }
}

/// One borrowed, finalized access unit. The source retains the bytes until admission returns.
#[derive(Clone, Copy)]
pub struct Sample<'a> {
    pub(crate) key: Key,
    pub(crate) track: Track,
    pub(crate) pts: Time,
    dts: Time,
    pub(crate) duration: i64,
    pub(crate) bytes: &'a [u8],
}

impl<'a> Sample<'a> {
    /// Describe bytes from a single encoder. Duration is in 100 ns ticks.
    /// Admission checks identity, timestamps and size before copying.
    pub fn new(
        key: Key,
        track: Track,
        pts: Time,
        dts: Time,
        duration: i64,
        bytes: &'a [u8],
    ) -> Self {
        Self {
            key,
            track,
            pts,
            dts,
            duration,
            bytes,
        }
    }
}

/// Immutable byte and unique-record ceilings for one recorder.
#[derive(Clone, Copy, Debug)]
pub struct Limits(Usage);

impl Default for Limits {
    fn default() -> Self {
        Self(Usage {
            bytes: 176 * 1024 * 1024,
            records: 65_536,
        })
    }
}
impl Limits {
    /// Configured byte ceiling.
    pub fn bytes(self) -> usize {
        self.0.bytes
    }
    /// Maximum number of simultaneously retained access units across all tracks.
    pub fn records(self) -> usize {
        self.0.records
    }
    /// Lower one or both hard ceilings for a constrained recorder or a test.
    ///
    /// # Errors
    /// Rejects zero or more than 176 MiB or 65,536 records.
    pub fn new(bytes: usize, records: usize) -> Result<Self, Error> {
        let max = Self::default().0;
        if !(1..=max.bytes).contains(&bytes) || !(1..=max.records).contains(&records) {
            return Err(Error::Settings);
        }
        Ok(Self(Usage { bytes, records }))
    }
}

/// An instantaneous observation including queued, live, frozen and writer-only owners.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Usage {
    bytes: usize,
    records: usize,
}
impl Usage {
    /// Exact charged encoded payload capacity in bytes, excluding metadata.
    pub fn bytes(self) -> usize {
        self.bytes
    }
    /// Unique charged access units, regardless of the number of references.
    pub fn records(self) -> usize {
        self.records
    }
}

// A single coordinator reserves. Other threads can only return permits.
// Neither field can carry into the other under the hard limits. One atomic
// provides coherent counts without a lock or any publication of packet data.
const ONE: u64 = 1 << 32;

#[derive(Debug)]
struct Permit {
    counter: Arc<AtomicU64>,
    charge: u64,
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.counter.fetch_sub(self.charge, Relaxed);
    }
}

// An automatic lane keeps one timestamped record per AAC unit. Only the
// immutable bytes may outlive an individual record, including in the writer.
// Drop the allocation before returning its separate byte permit.
struct SharedBytes {
    bytes: Box<[u8]>,
    _permit: Permit,
}

enum Payload {
    Owned(Box<[u8]>),
    Shared(Arc<SharedBytes>),
}

enum Allocation {
    Owned,
    First,
    Repeat(Arc<SharedBytes>),
}

pub(crate) struct Admission<'a> {
    sample: Sample<'a>,
    idr: bool,
    allocation: Allocation,
}

impl<'a> Admission<'a> {
    pub(crate) fn checked(format: &Format, sample: Sample<'a>) -> Result<Self, Error> {
        Ok(Self {
            sample,
            idr: format.check(sample)?,
            allocation: Allocation::Owned,
        })
    }

    pub(crate) fn share_silence(
        &mut self,
        format: &Format,
        queue: &crate::index::Packets,
        index: &crate::index::Index,
    ) {
        let Track::Audio(source) = self.sample.track else {
            return;
        };
        // Validation rejected disabled tracks. Only an unassigned automatic
        // lane accepts packets without a published audio configuration.
        if format.audio(source).is_some() {
            return;
        }
        // The encoder repeats a three-unit cycle. Never assume all transforms
        // do so, or that two same-sized AAC packets are interchangeable.
        let recent = queue
            .iter()
            .rev()
            .filter(|p| p.track == self.sample.track)
            .chain(index.audio[source as usize].iter().rev())
            .take(3);
        self.allocation = Allocation::First;
        for packet in recent {
            if let Payload::Shared(shared) = &packet.bytes
                && shared.bytes.as_ref() == self.sample.bytes
            {
                // Keep the permit live through any index eviction below.
                self.allocation = Allocation::Repeat(Arc::clone(shared));
                break;
            }
        }
    }

    pub(crate) fn additional_bytes(&self) -> usize {
        match self.allocation {
            Allocation::Repeat(_) => 0,
            _ => self.sample.bytes.len(),
        }
    }
}

/// Admission owner. Keep one instance across generations, even while a writer drains.
pub struct Pool {
    limits: Limits,
    counter: Arc<AtomicU64>,
}
impl Pool {
    /// Start with zero charged packets and no preallocated media.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            counter: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Sample both counters together without waiting on the writer.
    pub fn usage(&self) -> Usage {
        let word = self.counter.load(Relaxed);
        Usage {
            bytes: (word & (ONE - 1)) as usize,
            records: (word >> 32) as usize,
        }
    }

    pub(crate) fn fits_with_queue(
        &self,
        next: &Admission<'_>,
        queue: &crate::index::Packets,
    ) -> bool {
        // Pressure only, at most 96 entries. Count the incoming allocation
        // once even if its last indexed reference has just been evicted.
        let mut bytes = next.sample.bytes.len();
        for (i, packet) in queue.iter().enumerate() {
            if let Payload::Shared(shared) = &packet.bytes
                && (matches!(&next.allocation, Allocation::Repeat(p) if Arc::ptr_eq(p, shared))
                    || queue
                        .iter()
                        .take(i)
                        .any(|p| std::ptr::eq(p.bytes(), packet.bytes())))
            {
                continue;
            }
            bytes += packet.bytes().len();
        }
        queue.len() < self.limits.0.records && bytes <= self.limits.0.bytes
    }
    pub(crate) fn fits(&self, bytes: usize) -> Result<(), Error> {
        let used = self.usage();
        if bytes > self.limits.0.bytes - used.bytes {
            return Err(Error::Bytes);
        }
        if used.records >= self.limits.0.records {
            return Err(Error::Records);
        }
        Ok(())
    }

    /// Validate and reserve before making the sole encoded payload copy.
    ///
    /// # Errors
    /// Rejects an invalid, stale or disabled sample or either quota limit.
    pub fn store(&mut self, format: &Format, sample: Sample<'_>) -> Result<Packet, Error> {
        self.store_checked(Admission::checked(format, sample)?)
    }

    pub(crate) fn store_checked(&mut self, next: Admission<'_>) -> Result<Packet, Error> {
        let additional = next.additional_bytes();
        self.fits(additional)?;
        let Admission {
            sample,
            idr,
            allocation,
        } = next;
        let mut permit = Permit {
            counter: Arc::clone(&self.counter),
            charge: ONE + additional as u64,
        };
        self.counter.fetch_add(permit.charge, Relaxed);
        let bytes = match allocation {
            Allocation::Owned => Payload::Owned(sample.bytes.into()),
            Allocation::Repeat(shared) => Payload::Shared(shared),
            Allocation::First => {
                // Reserve both atomically, then separate their lifetimes.
                permit.charge = ONE;
                let payload = Permit {
                    counter: Arc::clone(&self.counter),
                    charge: additional as u64,
                };
                Payload::Shared(Arc::new(SharedBytes {
                    bytes: sample.bytes.into(),
                    _permit: payload,
                }))
            }
        };
        Ok(Packet {
            key: sample.key,
            track: sample.track,
            pts: sample.pts,
            end: Time(
                sample
                    .pts
                    .0
                    .checked_add(sample.duration)
                    .ok_or(Error::Clock)?,
            ),
            idr,
            bytes,
            _permit: permit,
        })
    }
}

/// Immutable encoded sample. A shared reference keeps the original allocation charged.
pub struct Packet {
    key: Key,
    track: Track,
    pts: Time,
    end: Time,
    idr: bool,
    // Struct field destruction order releases the exact-size allocation before credit.
    bytes: Payload,
    _permit: Permit,
}
impl Packet {
    /// Producer identity, retained through the last writer reference.
    pub fn key(&self) -> Key {
        self.key
    }
    /// Original stream identity.
    pub fn track(&self) -> Track {
        self.track
    }
    /// Session presentation time, also the decode time under the no-B contract.
    pub fn pts(&self) -> Time {
        self.pts
    }
    /// Exclusive sample end before any clip-boundary trimming.
    pub fn end(&self) -> Time {
        self.end
    }
    /// True only for a checked AVC independent start.
    pub fn idr(&self) -> bool {
        self.idr
    }
    /// Borrow the payload. Never exposes the permit or a mutable byte slice.
    pub fn bytes(&self) -> &[u8] {
        match &self.bytes {
            Payload::Owned(bytes) => bytes,
            Payload::Shared(shared) => &shared.bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::*;

    #[test]
    fn replay_keeps_even_output_dimensions_through_avc_startup() -> Result<(), Error> {
        let key = Key::new(1, 1);
        for size in [
            [2, 2],
            [320, 180],
            [1366, 768],
            [1080, 1920],
            [2560, 1440],
            [3440, 1440],
            [3840, 2160],
        ] {
            let format = Format::awaiting_video(key, size, [None; 3])?;
            assert_eq!(format.configured(AVC)?.size(), size);
        }
        for size in [
            [0, 2],
            [2, 0],
            [1279, 720],
            [1920, 1079],
            [3842, 1080],
            [1280, 2162],
        ] {
            assert!(matches!(
                Format::new(key, size, AVC, [None; 3]),
                Err(Error::Format)
            ));
        }
        Ok(())
    }

    #[test]
    fn system_audio_is_exclusive_and_keeps_its_label_after_video_start() -> Result<(), Error> {
        let system = Format::awaiting_video(
            Key::new(1, 1),
            [1920, 1080],
            [Some([0x11, 0x90]), Some([0x11, 0x90]), None],
        )?
        .with_system_audio()?
        .with_mix()?
        .configured(AVC)?;
        assert_eq!(system.label(Source::Game), "System audio");
        assert_eq!(system.label(Source::Microphone), "Microphone");
        assert_eq!(Source::from_label("System audio"), Some(Source::Game));
        assert!(system.has_mix());
        assert!(system.with_application(Source::App1, "Chat.exe").is_err());
        assert!(
            format(1, 1)?
                .with_application(Source::App2, "Chat.exe")?
                .with_system_audio()
                .is_err()
        );
        for mask in [0, 2, 5, 7] {
            assert!(format(1, mask)?.with_system_audio().is_err());
        }
        assert_eq!(format(1, 1)?.label(Source::Game), "Game");
        Ok(())
    }

    #[test]
    fn one_charge_survives_until_the_final_reader() -> Result<(), Error> {
        let fmt = format(1, 1)?;
        let mut pool = Pool::new(Limits::new(12, 1)?);
        let sample = video(1, 0, true);
        let original = Arc::new(pool.store(&fmt, sample)?);
        let writer = Arc::clone(&original);
        drop(original);
        assert_eq!(pool.usage().bytes(), 6);
        assert!(matches!(pool.store(&fmt, sample), Err(Error::Records)));
        assert_eq!(writer.bytes(), IDR);
        drop(writer);
        assert_eq!(pool.usage(), Usage::default());
        assert!(Limits::new(176 * 1024 * 1024 + 1, 1).is_err());
        assert!(Limits::new(1, 65_537).is_err());
        Ok(())
    }

    #[test]
    fn invalid_units_never_consume_capacity() -> Result<(), Error> {
        let mut pool = Pool::new(Limits::new(5, 1)?);
        let fmt = format(1, 1)?;
        let sample = video(1, 0, true);
        for (bad, reason) in [
            (sample, Error::Bytes),
            (video(0, 0, true), Error::Stale),
            (
                Sample {
                    key: Key::new(1, 2),
                    ..sample
                },
                Error::Format,
            ),
            (
                Sample {
                    duration: 0,
                    ..sample
                },
                Error::Clock,
            ),
            (
                Sample {
                    dts: Time(1),
                    ..sample
                },
                Error::Clock,
            ),
            (
                Sample {
                    pts: Time(i64::MAX),
                    dts: Time(i64::MAX),
                    ..sample
                },
                Error::Clock,
            ),
            (
                Sample {
                    track: Track::Audio(Source::Discord),
                    ..sample
                },
                Error::Disabled,
            ),
            (
                Sample {
                    bytes: &[],
                    ..sample
                },
                Error::Packet,
            ),
        ] {
            assert_eq!(pool.store(&fmt, bad).err(), Some(reason));
            assert_eq!(pool.usage(), Usage::default());
        }
        assert_eq!(Time::from_counter(i64::MIN, 1), Err(Error::Clock));
        assert_eq!(Time::from_counter(1, 0), Err(Error::Clock));
        assert_eq!(Time::from_counter(-1, 2)?, Time(-SECOND / 2));
        Ok(())
    }
}
