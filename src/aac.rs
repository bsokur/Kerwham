//! One synchronous Windows AAC-LC transform per synthetic source.
//! No callbacks, device inputs or native buffer references leave the owner MTA.

use std::{fmt, io::Write, mem::ManuallyDrop, ptr};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    },
    core::Error as Native,
};

const MAX_BLOCKS: u32 = 1_500;
const MAX_UNIT: u32 = 8_192;
const RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const SAMPLES: u32 = 1_024;
const VALUES: usize = (SAMPLES * CHANNELS) as usize;
const PCM_BYTES: u32 = SAMPLES * CHANNELS * 2;
const BYTES_PER_SECOND: u32 = 128_000 / 8;

pub(crate) struct Encoded {
    /// Negotiated MPEG-4 AudioSpecificConfig, without Windows wave metadata.
    pub(crate) config: Vec<u8>,
    /// One owned raw 1,024-frame access unit per element. No ADTS headers.
    pub(crate) units: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub(crate) enum Error {
    Cancelled,
    Native(&'static str, Native),
    Invalid(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("AAC encoding canceled"),
            Self::Native(stage, e) => write!(f, "AAC {stage} failed ({:#010X})", e.code().0),
            Self::Invalid(reason) => write!(f, "AAC encoding stopped. {reason}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Native(_, cause) => Some(cause),
            Self::Cancelled | Self::Invalid(_) => None,
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

fn native(stage: &'static str) -> impl FnOnce(Native) -> Error {
    move |e| Error::Native(stage, e)
}

fn cleanup(status: Result<()>) {
    if let Err(error) = status {
        let _ = writeln!(std::io::stderr(), "Kerwham cleanup failed. {error}");
    }
}

struct Runtime {
    started: bool,
}
impl Runtime {
    fn start() -> Result<Self> {
        // SAFETY: S_OK and S_FALSE both require one CoUninitialize. This local
        // guard stays on the calling MTA and outlives all transform objects.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(native("MTA"))?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(Error::Native("startup", e));
            }
        }
        Ok(Self { started: true })
    }

    fn stop(&mut self) -> Result<()> {
        if !self.started {
            return Ok(());
        }
        self.started = false;
        // SAFETY: The synchronous transform and samples are already released.
        // Balance exactly one successful pair on the initializing thread.
        unsafe {
            let result = MFShutdown();
            CoUninitialize();
            result.map_err(native("shutdown"))
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        cleanup(self.stop());
    }
}

/// Encode 1 to 1,500 contiguous blocks on the calling MTA. Each callback fills
/// a freshly cleared stereo PCM16 slice, 1,024 frames interleaved left/right.
/// Block indices start at zero. The callback runs before native buffers lock.
/// Returns no partial track on transform, format or finalization failure.
pub(crate) fn encode(blocks: u32, mut pcm: impl FnMut(u32, &mut [i16])) -> Result<Encoded> {
    if !(1..=MAX_BLOCKS).contains(&blocks) {
        return Err(Error::Invalid("Invalid PCM block count"));
    }
    if crate::stop::cancelled() {
        return Err(Error::Cancelled);
    }
    let mut runtime = Runtime::start()?;
    let result = transform(blocks, &mut pcm);
    let shutdown = runtime.stop();
    match result {
        Ok(track) => {
            shutdown?;
            Ok(track)
        }
        Err(e) => {
            cleanup(shutdown);
            Err(e)
        }
    }
}

fn transform(blocks: u32, pcm: &mut impl FnMut(u32, &mut [i16])) -> Result<Encoded> {
    // SAFETY: A fresh in-process AAC transform, no aggregation. The installed
    // Windows class and its stream 0 are used only synchronously on this MTA.
    let mft: IMFTransform = unsafe { CoCreateInstance(&AACMFTEncoder, None, CLSCTX_INPROC_SERVER) }
        .map_err(native("activation"))?;
    let output = configure(&mft).map_err(native("format negotiation"))?;
    let config = config(&output)?;
    // SAFETY: Negotiation succeeded and the transform holds its own media types.
    let info = unsafe { mft.GetOutputStreamInfo(0) }.map_err(native("output requirements"))?;

    // At most 1,500 owned packets and 12,288,000 payload bytes per track.
    let mut units = Vec::with_capacity(blocks as usize);
    message(&mft, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING)?;
    let result = (|| {
        message(&mft, MFT_MESSAGE_NOTIFY_START_OF_STREAM)?;
        let mut samples = [0i16; VALUES];
        for index in 0..blocks {
            if crate::stop::cancelled() {
                return Err(Error::Cancelled);
            }
            samples.fill(0);
            pcm(index, &mut samples);
            if crate::stop::cancelled() {
                return Err(Error::Cancelled);
            }
            let input = sample_for(index, &samples)?;
            // SAFETY: The input owns its data and remains live through ProcessInput.
            // The transform retains its own COM reference if it needs the sample.
            unsafe { mft.ProcessInput(0, &input, 0) }.map_err(native("submit"))?;
            receive(&mft, info, &mut units, blocks)?;
        }
        message(&mft, MFT_MESSAGE_NOTIFY_END_OF_STREAM)?;
        message(&mft, MFT_MESSAGE_COMMAND_DRAIN)?;
        receive(&mft, info, &mut units, blocks)
    })();
    if result.is_err() {
        cleanup(message(&mft, MFT_MESSAGE_COMMAND_FLUSH));
    }
    let stop = message(&mft, MFT_MESSAGE_NOTIFY_END_STREAMING);
    if let Err(e) = result {
        cleanup(stop);
        return Err(e);
    }
    stop?;
    if units.len() != blocks as usize {
        return Err(Error::Invalid("Missing AAC access unit"));
    }
    Ok(Encoded { config, units })
}

fn message(mft: &IMFTransform, kind: MFT_MESSAGE_TYPE) -> Result<()> {
    // SAFETY: Synchronous control messages carry no borrowed address, only
    // reserved zero or the single stream ID. The MTA owns this live transform.
    unsafe { mft.ProcessMessage(kind, 0) }.map_err(native("stream control"))
}

fn configure(mft: &IMFTransform) -> windows::core::Result<IMFMediaType> {
    // SAFETY: Both media types are local, and setters copy the GUIDs and
    // scalar values. SetType retains or copies each type on the owner MTA.
    unsafe {
        let input = MFCreateMediaType()?;
        let output = MFCreateMediaType()?;
        for (ty, subtype) in [(&input, MFAudioFormat_PCM), (&output, MFAudioFormat_AAC)] {
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            ty.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            ty.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS)?;
            ty.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            ty.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        }
        output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, BYTES_PER_SECOND)?;
        output.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
        output.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
        mft.SetInputType(0, &input, 0)?;
        mft.SetOutputType(0, &output, 0)?;
        mft.GetOutputCurrentType(0)
    }
}

fn config(output: &IMFMediaType) -> Result<Vec<u8>> {
    // SAFETY: Read the negotiated type while it is owned by this MTA. The
    // bounded stack buffer and exact length out-parameter stay live for GetBlob.
    unsafe {
        if output
            .GetGUID(&MF_MT_SUBTYPE)
            .map_err(native("read negotiated subtype"))?
            != MFAudioFormat_AAC
        {
            return Err(Error::Invalid("Unexpected audio subtype"));
        }
        for (attr, expected) in [
            (MF_MT_AUDIO_BITS_PER_SAMPLE, 16),
            (MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE),
            (MF_MT_AUDIO_NUM_CHANNELS, CHANNELS),
            (MF_MT_AUDIO_AVG_BYTES_PER_SECOND, BYTES_PER_SECOND),
            (MF_MT_AAC_PAYLOAD_TYPE, 0),
        ] {
            if output
                .GetUINT32(&attr)
                .map_err(native("read negotiated format"))?
                != expected
            {
                return Err(Error::Invalid("Unexpected negotiated audio format"));
            }
        }
        let mut blob = [0u8; 64];
        let mut len = 0;
        output
            .GetBlob(&MF_MT_USER_DATA, &mut blob, Some(&mut len))
            .map_err(native("read codec data"))?;
        parse_config(
            blob.get(..len as usize)
                .ok_or(Error::Invalid("Oversized codec data"))?,
        )
    }
}

fn parse_config(blob: &[u8]) -> Result<Vec<u8>> {
    // HEAACWAVEINFO after WAVEFORMATEX comprises four WORDs and one DWORD.
    // Require raw payload, profile L2, struct type zero, then a two-byte ASC
    // for AAC-LC, frequency index 3, stereo, ordinary 1,024-sample frames.
    match blob {
        [0, 0, 0x29, 0, 0, 0, 0, 0, 0, 0, 0, 0, asc @ ..] if asc == [0x11, 0x90] => {
            Ok(asc.to_vec())
        }
        _ => Err(Error::Invalid("Expected raw stereo AAC-LC at 48 kHz")),
    }
}

fn ticks(block: u32) -> i64 {
    // Cancel a factor of 1,000 first so even u32::MAX fits in i64.
    i64::from(block) * i64::from(SAMPLES) * 10_000 / i64::from(RATE / 1_000)
}

fn sample_for(index: u32, pcm: &[i16; VALUES]) -> Result<IMFSample> {
    let time = ticks(index);
    let next = index
        .checked_add(1)
        .ok_or(Error::Invalid("PCM index overflow"))?;
    let duration = ticks(next) - time;
    // SAFETY: Prepare one fresh owned input buffer on the owner MTA. The source
    // is exactly 4,096 initialized little-endian bytes, disjoint from the native
    // allocation. No fallible operation or callback between Lock and Unlock.
    unsafe {
        let buffer = MFCreateMemoryBuffer(PCM_BYTES).map_err(native("PCM allocation"))?;
        let mut data = ptr::null_mut();
        let mut capacity = 0;
        buffer
            .Lock(&mut data, Some(&mut capacity), None)
            .map_err(native("lock PCM"))?;
        let valid = !data.is_null() && capacity >= PCM_BYTES;
        if valid {
            ptr::copy_nonoverlapping(pcm.as_ptr().cast::<u8>(), data, PCM_BYTES as usize);
        }
        buffer.Unlock().map_err(native("unlock PCM"))?;
        if !valid {
            return Err(Error::Invalid("Short PCM buffer"));
        }
        buffer
            .SetCurrentLength(PCM_BYTES)
            .map_err(native("set PCM length"))?;
        let sample = MFCreateSample().map_err(native("PCM sample"))?;
        sample.AddBuffer(&buffer).map_err(native("attach PCM"))?;
        sample.SetSampleTime(time).map_err(native("PCM start"))?;
        sample
            .SetSampleDuration(duration)
            .map_err(native("PCM duration"))?;
        Ok(sample)
    }
}

fn receive(
    mft: &IMFTransform,
    info: MFT_OUTPUT_STREAM_INFO,
    units: &mut Vec<Vec<u8>>,
    blocks: u32,
) -> Result<()> {
    loop {
        if crate::stop::cancelled() {
            return Err(Error::Cancelled);
        }
        let mut status = 0;
        let mut output = MFT_OUTPUT_DATA_BUFFER::default();
        if info.dwFlags
            & ((MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                as u32)
            == 0
        {
            if !(1..=MAX_UNIT).contains(&info.cbSize)
                || info.cbAlignment > MAX_UNIT
                || (info.cbAlignment != 0 && !info.cbAlignment.is_power_of_two())
            {
                return Err(Error::Invalid("Unsupported output requirements"));
            }
            // SAFETY: Fresh bounded aligned output for the synchronous call.
            // The sample retains the buffer, and alignment masks use n - 1.
            let sample = unsafe {
                let sample = MFCreateSample().map_err(native("create output sample"))?;
                let buffer =
                    MFCreateAlignedMemoryBuffer(info.cbSize, info.cbAlignment.saturating_sub(1))
                        .map_err(native("output allocation"))?;
                sample.AddBuffer(&buffer).map_err(native("attach output"))?;
                sample
            };
            output.pSample = ManuallyDrop::new(Some(sample));
        }
        // SAFETY: Stream zero, one initialized in/out descriptor on this MTA.
        // Recover both references once on every HRESULT before inspecting it.
        let result =
            unsafe { mft.ProcessOutput(0, std::slice::from_mut(&mut output), &mut status) };
        let sample = ManuallyDrop::into_inner(output.pSample);
        let _events = ManuallyDrop::into_inner(output.pEvents);
        match result {
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
            Err(e) => return Err(Error::Native("retrieve", e)),
            Ok(()) => {}
        }
        if status != 0
            || output.dwStatus & !(MFT_OUTPUT_DATA_BUFFER_INCOMPLETE.0 as u32) != 0
            || units.len() >= blocks as usize
        {
            return Err(Error::Invalid("Unexpected AAC output count or status"));
        }
        let sample = sample.ok_or(Error::Invalid("Missing output"))?;
        // SAFETY: The owned output is live on this MTA. Verify sample order
        // by its PTS. Derive duration from cumulative PCM positions, as a
        // one-block drain can report zero duration for a complete output.
        let pts = unsafe { sample.GetSampleTime() }.map_err(native("output timestamp"))?;
        let index = u32::try_from(units.len()).map_err(|_| Error::Invalid("AAC index overflow"))?;
        if pts != ticks(index) {
            return Err(Error::Invalid("Discontinuous AAC timestamps"));
        }
        units.push(read_unit(&sample)?);
    }
}

fn read_unit(sample: &IMFSample) -> Result<Vec<u8>> {
    // SAFETY: Only one compressed frame at a time. Check size before joining
    // any buffers. The MTA retains the sample and buffer, copies exactly the
    // initialized prefix during Lock and relinquishes the borrow before Unlock.
    unsafe {
        let len = sample
            .GetTotalLength()
            .map_err(native("access unit length"))?;
        if !(1..=MAX_UNIT).contains(&len) {
            return Err(Error::Invalid("Invalid AAC frame length"));
        }
        let mut bytes = Vec::with_capacity(len as usize);
        let buffer = sample
            .ConvertToContiguousBuffer()
            .map_err(native("access unit buffer"))?;
        let mut data = ptr::null_mut();
        let (mut cap, mut used) = (0, 0);
        buffer
            .Lock(&mut data, Some(&mut cap), Some(&mut used))
            .map_err(native("lock output"))?;
        let valid = !data.is_null() && used == len && used <= cap;
        if valid {
            bytes.extend_from_slice(std::slice::from_raw_parts(data, len as usize));
        }
        buffer.Unlock().map_err(native("unlock output"))?;
        if !valid {
            return Err(Error::Invalid("Bad AAC output buffer"));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_or_oversized_input_before_calling_pcm() {
        for blocks in [0, MAX_BLOCKS + 1, u32::MAX] {
            let mut called = false;
            let result = encode(blocks, |_, _| called = true);
            assert!(matches!(result, Err(Error::Invalid(_))));
            assert!(!called);
        }
    }

    #[test]
    fn strips_wave_metadata_and_rejects_adts_or_wrong_rate() -> Result<()> {
        let mut blob = [0, 0, 0x29, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0x90];
        assert_eq!(parse_config(&blob)?, [0x11, 0x90]);
        assert!(parse_config(&blob[..13]).is_err());
        blob[0] = 1;
        assert!(parse_config(&blob).is_err());
        blob[0] = 0;
        blob[12] = 0x12;
        assert!(parse_config(&blob).is_err());
        Ok(())
    }

    #[test]
    fn cumulative_timing_preserves_fractional_ticks() {
        assert_eq!([0, 1, 2, 3].map(ticks), [0, 213_333, 426_666, 640_000]);
        assert_eq!(ticks(MAX_BLOCKS), 320_000_000);
    }

    #[test]
    #[ignore = "requires the Windows Media Foundation AAC encoder"]
    fn windows_aac_drains_complete_units() -> Result<()> {
        for count in [1, 50, MAX_BLOCKS] {
            let mut next = 0;
            let output = encode(count, |index, pcm| {
                assert_eq!(next, index);
                assert_eq!(pcm.len(), 2048);
                assert!(pcm.iter().all(|v| *v == 0));
                next += 1;
                if index % 10 == 0 {
                    pcm[500..502].fill(30000);
                }
            })?;
            assert_eq!(next, count);
            assert_eq!(output.config, [0x11, 0x90]);
            assert_eq!(output.units.len(), count as usize);
            assert!(
                output
                    .units
                    .iter()
                    .all(|unit| (1..=MAX_UNIT as usize).contains(&unit.len()))
            );
        }
        Ok(())
    }
}
