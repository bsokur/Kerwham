//! Same-adapter, asynchronous H.264. One MTA owner polls events, with no Rust callbacks.
//! The fixed MF allocator recycles each DXGI sample only after its final COM release.

pub(crate) mod display;
use crate::quality::Profile;
use std::{
    collections::VecDeque,
    fmt,
    io::Write,
    mem::ManuallyDrop,
    ptr,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::LUID,
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::DXGI_FORMAT_NV12, IDXGIDevice},
        },
        Media::MediaFoundation::*,
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            Variant::VARIANT,
        },
    },
    core::{Error as WinError, GUID, Interface},
};

// One BGRA render target plus three allocator-owned NV12 textures.
const SLOTS: u32 = 3;
const MAX_AU: u32 = 4 * 1024 * 1024;
const MAX_HEADER: u32 = 64 * 1024;
const SECOND: i64 = 10_000_000;
const MAX_PENDING: usize = 32;

#[derive(Debug)]
pub(crate) enum Error {
    Native(&'static str, WinError),
    DisplayGpu(&'static str, i32),
    Unsupported(&'static str),
    Invalid(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Native(stage @ ("Set H.264" | "Set NV12"), e) => write!(
                f,
                "{stage} failed ({:#010X}). Try a smaller size or 30 fps in Advanced",
                e.code().0
            ),
            Self::Native(stage, e) => write!(f, "{stage} failed ({:#010X})", e.code().0),
            Self::DisplayGpu(stage, code) => write!(
                f,
                "Display GPU {stage} failed ({code:#010X}). Turn off Use display GPU in Advanced."
            ),
            Self::Unsupported(reason) => write!(f, "Hardware H.264 unavailable. {reason}"),
            Self::Invalid(reason) => write!(f, "H.264 encoder stopped. {reason}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Native(_, cause) => Some(cause),
            Self::DisplayGpu(_, _) | Self::Unsupported(_) | Self::Invalid(_) => None,
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

fn native(stage: &'static str) -> impl FnOnce(WinError) -> Error {
    move |error| Error::Native(stage, error)
}

struct Runtime {
    started: bool,
}
impl Runtime {
    fn start() -> Result<Self> {
        // SAFETY: The polling thread owns these balanced initializations, including
        // S_FALSE from an existing MTA. No MF work-queue thread enters this code.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(native("MTA"))?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(Error::Native("MFStartup", e));
            }
        }
        Ok(Self { started: true })
    }

    fn stop(&mut self) -> Result<()> {
        if !self.started {
            return Ok(());
        }
        self.started = false;
        // SAFETY: All COM references within this session are gone. The last
        // lease and all owners are confined to the initializing MTA by Rc.
        unsafe {
            let status = MFShutdown();
            CoUninitialize();
            status.map_err(native("MFShutdown"))
        }
    }
}

fn report_cleanup(result: Result<()>) {
    if let Err(e) = result {
        let _ = writeln!(std::io::stderr(), "Kerwham cleanup failed. {e}");
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        report_cleanup(self.stop());
    }
}

fn attributes() -> Result<IMFAttributes> {
    let mut attrs = None;
    // SAFETY: MF is live, the empty out-slot takes an owned reference.
    unsafe { MFCreateAttributes(&mut attrs, 2) }.map_err(native("MFCreateAttributes"))?;
    attrs.ok_or(Error::Invalid("Missing attribute store"))
}

// The ranked list can contain multiple registrations for one hardware MFT.
// On the reference GPU activating the more specific registration retains three
// handles per session. Keep Windows' filtered list and preferred class/device.
// Only accept a strict subset of its attributes, including both identity keys.
fn base_registration(candidate: &IMFAttributes, current: &IMFAttributes) -> Result<bool> {
    // SAFETY: Both stores are live, read-only and local to this MTA. Compare
    // checks every candidate key AND value without copying a device path out.
    unsafe {
        if candidate
            .GetCount()
            .map_err(native("Candidate attributes"))?
            >= current.GetCount().map_err(native("Selected attributes"))?
            || !candidate
                .GetGUID(&MFT_TRANSFORM_CLSID_Attribute)
                .is_ok_and(|id| id != GUID::zeroed())
            || !candidate
                .GetStringLength(&MFT_ENUM_HARDWARE_URL_Attribute)
                .is_ok_and(|len| len > 0)
        {
            return Ok(false);
        }
        candidate
            .Compare(current, MF_ATTRIBUTES_MATCH_OUR_ITEMS)
            .map(|same| same.as_bool())
            .map_err(native("Compare hardware registrations"))
    }
}

fn choose_registration(entries: &mut [Option<IMFActivate>]) -> Result<IMFActivate> {
    let mut ranked = entries.iter_mut().filter_map(Option::take);
    let mut choice = ranked.next().ok_or(Error::Unsupported(
        "No NV12 to H.264 hardware transform on this adapter",
    ))?;
    for candidate in ranked {
        if base_registration(&candidate, &choice)? {
            choice = candidate;
        }
    }
    Ok(choice)
}

fn select(device: &ID3D11Device, luid: LUID) -> Result<IMFActivate> {
    let attrs = attributes()?;
    let mut items = ptr::null_mut();
    let mut count = 0;
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut key = [0; 8];
    key[..4].copy_from_slice(&luid.LowPart.to_le_bytes());
    key[4..].copy_from_slice(&luid.HighPart.to_le_bytes());
    // SAFETY: The caller retains this device. All COM calls are on the MTA.
    // SetBlob copies the x64 LUID before return. Enumeration borrows its filters
    // and writes an owned CoTaskMem array and its element count to unique slots.
    unsafe {
        let dxgi = device
            .cast::<IDXGIDevice>()
            .map_err(native("DXGI device"))?;
        let actual = dxgi
            .GetAdapter()
            .and_then(|a| a.GetDesc())
            .map_err(native("DXGI adapter"))?
            .AdapterLuid;
        if actual != luid {
            return Err(Error::Unsupported("Capture adapter mismatch"));
        }
        let mt = device
            .GetImmediateContext()
            .and_then(|c| c.cast::<ID3D11Multithread>())
            .map_err(native("D3D11 multithreading"))?;
        let _ = mt.SetMultithreadProtected(true);
        if !mt.GetMultithreadProtected().as_bool() {
            return Err(Error::Unsupported("D3D11 multithreading unavailable"));
        }
        attrs
            .SetBlob(&MFT_ENUM_ADAPTER_LUID, &key)
            .map_err(native("Adapter filter"))?;
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &attrs,
            &mut items,
            &mut count,
        )
        .map_err(native("MFTEnum2"))?;
    }
    if items.is_null() {
        return Err(Error::Unsupported("No hardware encoder list"));
    }
    // SAFETY: MFTEnum2 returned count initialized, aligned, nullable COM slots.
    // A u32 count times one pointer fits isize on x64. Taken entries become
    // None. Release any unvisited entries and the array even if comparison fails.
    unsafe {
        let entries = std::slice::from_raw_parts_mut(items, count as usize);
        let choice = choose_registration(entries);
        ptr::drop_in_place(entries);
        CoTaskMemFree(Some(items.cast()));
        choice
    }
}

struct Active {
    activation: IMFActivate,
    mft: IMFTransform,
    running: bool,
}

impl Active {
    fn open(activation: IMFActivate) -> Result<Self> {
        // SAFETY: Activation remains owned on this MTA until ShutdownObject.
        let mft = unsafe { activation.ActivateObject() }.map_err(native("Activate H.264 MFT"))?;
        Ok(Self {
            activation,
            mft,
            running: true,
        })
    }

    fn shutdown(&mut self) -> Result<()> {
        if self.running {
            self.running = false;
            // SAFETY: Same activation and MTA, no further processing after shutdown.
            unsafe { self.activation.ShutdownObject() }.map_err(native("ShutdownObject"))?;
        }
        Ok(())
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        report_cleanup(self.shutdown());
    }
}

// Media Foundation packs width/rate numerator in the high 32 bits.
fn frame_size(quality: Profile) -> u64 {
    let [width, height] = quality.size().map(u64::from);
    (width << 32) | height
}

fn frame_rate(quality: Profile) -> u64 {
    (u64::from(quality.fps()) << 32) | 1
}

fn media(subtype: &GUID, quality: Profile) -> windows::core::Result<IMFMediaType> {
    // SAFETY: Fresh media type owned on this MTA. Setters copy scalar values
    // and borrowed GUIDs. No pointer to this stack escapes.
    unsafe {
        let ty = MFCreateMediaType()?;
        ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        ty.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        ty.SetUINT64(&MF_MT_FRAME_SIZE, frame_size(quality))?;
        ty.SetUINT64(&MF_MT_FRAME_RATE, frame_rate(quality))?;
        ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
        ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        ty.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        ty.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        ty.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        ty.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        if *subtype == MFVideoFormat_H264 {
            ty.SetUINT32(&MF_MT_AVG_BITRATE, quality.mbps() * 1_000_000)?;
            ty.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        }
        Ok(ty)
    }
}

fn require_capabilities(asynchronous: u32, d3d11: u32) -> Result<()> {
    if asynchronous != 1 || d3d11 != 1 {
        return Err(Error::Unsupported("Async D3D11 input required"));
    }
    Ok(())
}

fn configure(
    active: &Active,
    manager: &IMFDXGIDeviceManager,
    quality: Profile,
) -> Result<(ICodecAPI, IMFMediaType, GUID)> {
    let mft = &active.mft;
    let fps = quality.fps();
    let [width, height] = quality.size();
    // SAFETY: All references belong to the same active MTA session. The manager
    // outlives the MFT. SetValue borrows correctly tagged, initialized VARIANTs
    // synchronously. SetType retains references or copies the media types.
    unsafe {
        let attrs = mft
            .GetAttributes()
            .map_err(native("Transform attributes"))?;
        require_capabilities(
            attrs
                .GetUINT32(&MF_TRANSFORM_ASYNC)
                .map_err(native("Require async transform"))?,
            attrs
                .GetUINT32(&MF_SA_D3D11_AWARE)
                .map_err(native("Require D3D11"))?,
        )?;
        attrs
            .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
            .map_err(native("Unlock async transform"))?;
        mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
            .map_err(native("Bind D3D11 manager"))?;
        let codec = mft
            .cast::<ICodecAPI>()
            .map_err(native("Encoder controls"))?;
        codec
            .SetValue(
                &CODECAPI_AVEncCommonRateControlMode,
                &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
            )
            .map_err(native("Set CBR"))?;
        codec
            .SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(fps))
            .map_err(native("Set one-second GOP"))?;
        let low = codec
            .SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true))
            .is_ok();
        let no_b = codec
            .SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32))
            .is_ok();
        let output = media(&MFVideoFormat_H264, quality).map_err(native("H.264 media type"))?;
        let input = media(&MFVideoFormat_NV12, quality).map_err(native("NV12 media type"))?;
        mft.SetOutputType(0, &output, 0)
            .map_err(native("Set H.264"))?;
        mft.SetInputType(0, &input, 0).map_err(native("Set NV12"))?;
        let input = mft.GetInputCurrentType(0).map_err(native("Get NV12"))?;
        let output = mft.GetOutputCurrentType(0).map_err(native("Get H.264"))?;
        for (ty, subtype) in [(&input, MFVideoFormat_NV12), (&output, MFVideoFormat_H264)] {
            if ty
                .GetGUID(&MF_MT_SUBTYPE)
                .map_err(native("Get negotiated subtype"))?
                != subtype
                || ty
                    .GetUINT64(&MF_MT_FRAME_SIZE)
                    .map_err(native("Get dimensions"))?
                    != frame_size(quality)
                || ty
                    .GetUINT64(&MF_MT_FRAME_RATE)
                    .map_err(native("Get rate"))?
                    != frame_rate(quality)
            {
                return Err(Error::Unsupported(
                    "Negotiated video format differs from request",
                ));
            }
        }
        for (key, expected) in [
            (MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32),
            (MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32),
            (MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32),
            (MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32),
        ] {
            if input.GetUINT32(&key).map_err(native("Get NV12 color"))? != expected
                || output.GetUINT32(&key).map_err(native("Get H.264 color"))? != expected
            {
                return Err(Error::Unsupported("Color negotiation changed"));
            }
        }
        let bitrate = output
            .GetUINT32(&MF_MT_AVG_BITRATE)
            .map_err(native("Get bitrate"))?;
        let profile = output
            .GetUINT32(&MF_MT_MPEG2_PROFILE)
            .map_err(native("Get profile"))?;
        if bitrate != quality.mbps() * 1_000_000 || profile != eAVEncH264VProfile_High.0 as u32 {
            return Err(Error::Unsupported(
                "Negotiated H.264 bitrate or profile differs from request",
            ));
        }
        let clsid = active
            .activation
            .GetGUID(&MFT_TRANSFORM_CLSID_Attribute)
            .map_err(native("Get encoder CLSID"))?;
        let _ = writeln!(
            std::io::stderr(),
            "Kerwham hardware H.264 {clsid:?}, MFTEnum2 capture LUID filter, D3D11 manager accepted"
        );
        let _ = writeln!(
            std::io::stderr(),
            "NV12 to H.264 {width}x{height} {fps}/1, Rec.709 limited, profile {profile}, {bitrate} bit/s. Control accepted for low latency={low}, no B={no_b}, GOP={fps}"
        );
        Ok((codec, input, clsid))
    }
}

struct Pool {
    allocator: IMFVideoSampleAllocatorEx,
    counter: IMFVideoSampleAllocatorCallback,
    _manager: IMFDXGIDeviceManager,
    runtime: Rc<Runtime>,
    initialized: bool,
}

impl Pool {
    fn new(
        manager: IMFDXGIDeviceManager,
        input: &IMFMediaType,
        runtime: Rc<Runtime>,
    ) -> Result<Self> {
        let attrs = attributes()?;
        let mut raw = ptr::null_mut();
        // SAFETY: Success returns one reference of exactly the requested IID.
        // Manager and media type live through initialization on the owner MTA.
        // The allocator retains the device and recycles exclusively after release.
        unsafe {
            MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut raw)
                .map_err(native("Create NV12 pool"))?;
            if raw.is_null() {
                return Err(Error::Invalid("Null sample pool"));
            }
            let allocator = IMFVideoSampleAllocatorEx::from_raw(raw);
            let counter = allocator.cast().map_err(native("Pool counter"))?;
            allocator
                .SetDirectXManager(&manager)
                .map_err(native("Pool device manager"))?;
            attrs
                .SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)
                .map_err(native("Render target flags"))?;
            allocator
                .InitializeSampleAllocatorEx(SLOTS, SLOTS, &attrs, input)
                .map_err(native("Initialize NV12 pool"))?;
            Ok(Self {
                allocator,
                counter,
                _manager: manager,
                runtime,
                initialized: true,
            })
        }
    }

    fn used(&self) -> Result<u32> {
        // SAFETY: Read-only count on the initialized, retained allocator.
        let free =
            unsafe { self.counter.GetFreeSampleCount() }.map_err(native("Count free samples"))?;
        u32::try_from(free)
            .ok()
            .and_then(|n| SLOTS.checked_sub(n))
            .ok_or(Error::Invalid("Bad allocator count"))
    }
}

impl Pool {
    fn stop(&mut self) -> Result<()> {
        if !self.initialized {
            return Ok(());
        }
        self.initialized = false;
        // SAFETY: Last lease, manager and runtime still held on this MTA. Every
        // submitted sample is independently COM-retained for its native lifetime.
        unsafe { self.allocator.UninitializeSampleAllocator() }
            .map_err(native("Uninitialize sample allocator"))
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        report_cleanup(self.stop());
    }
}

/// Unique allocator lease. Drop after submitting or abandoning this conversion.
/// Never retain a copy of the texture beyond this input.
pub(crate) struct Input {
    texture: ID3D11Texture2D,
    subresource: u32,
    sample: IMFSample,
    pool: Rc<Pool>,
}
impl Input {
    pub(crate) fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }
    pub(crate) fn subresource(&self) -> u32 {
        self.subresource
    }
}

#[derive(Default)]
pub(crate) struct Packet {
    /// PTS equals DTS in signed 100 ns units. The encoder returns relative
    /// timestamps. Live replay adds the session origin before delivery.
    pub(crate) pts: i64,
    /// Annex B access unit, including the sequence header on first output.
    pub(crate) bytes: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Encoding,
    Draining,
    Complete,
}

pub(crate) struct Encoder {
    pub(crate) clsid: GUID,
    quality: Profile,
    active: Active,
    codec: ICodecAPI,
    events: IMFMediaEventGenerator,
    info: MFT_OUTPUT_STREAM_INFO,
    credits: u32,
    pending: VecDeque<i64>,
    last: Option<i64>,
    first: bool,
    peak: u32,
    state: State,
    pool: Rc<Pool>,
}

impl Encoder {
    /// Open one GPU-only transform. Remain on the calling MTA until close.
    pub(crate) fn new(device: &ID3D11Device, luid: LUID, quality: Profile) -> Result<Self> {
        let runtime = Rc::new(Runtime::start()?);
        let mut token = 0;
        let mut manager = None;
        // SAFETY: Unique initialized out-slots. The manager retains this device
        // after ResetDevice and is kept alive through transform shutdown.
        unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager) }
            .map_err(native("Create DXGI manager"))?;
        let manager = manager.ok_or(Error::Invalid("Null DXGI manager"))?;
        // SAFETY: Same manager and token. The caller retains the D3D11 device.
        unsafe { manager.ResetDevice(device, token) }.map_err(native("Reset DXGI device"))?;
        let active = Active::open(select(device, luid)?)?;
        let (codec, input, clsid) = configure(&active, &manager, quality)?;
        let pool = Rc::new(Pool::new(manager, &input, Rc::clone(&runtime))?);
        let events = active.mft.cast().map_err(native("MFT event queue"))?;
        // SAFETY: Configured single stream 0. No application callbacks. The
        // session retains the device, transform and allocator during processing.
        let info = unsafe {
            let info = active
                .mft
                .GetOutputStreamInfo(0)
                .map_err(native("Output requirements"))?;
            active
                .mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(native("Begin streaming"))?;
            active
                .mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(native("Start stream"))?;
            info
        };
        Ok(Self {
            clsid,
            quality,
            active,
            codec,
            events,
            info,
            credits: 0,
            pending: VecDeque::with_capacity(MAX_PENDING),
            last: None,
            first: true,
            peak: 0,
            state: State::Encoding,
            pool,
        })
    }

    #[cfg(test)]
    pub(crate) fn leased(&self) -> Result<u32> {
        self.pool.used()
    }

    #[cfg(test)]
    pub(crate) fn hold_free_slots(&self) -> Result<Vec<IMFSample>> {
        let mut held = Vec::with_capacity(SLOTS as usize);
        for _ in 0..SLOTS {
            // SAFETY: this test runs on the allocator's MTA. Each successful
            // checkout transfers one reference to the loop-local guard, which
            // releases all samples before encoder shutdown, even on error.
            match unsafe { self.pool.allocator.AllocateSample() } {
                Ok(sample) => held.push(sample),
                Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => break,
                Err(e) => return Err(Error::Native("Test NV12 exhaustion", e)),
            }
        }
        if held.len() != SLOTS as usize || self.pool.used()? != SLOTS {
            return Err(Error::Invalid("Test requires a fully available NV12 pool"));
        }
        Ok(held)
    }

    pub(crate) fn queued(&self) -> usize {
        self.pending.len()
    }

    pub(crate) fn peak(&self) -> u32 {
        self.peak
    }

    /// NeedInput permits a submission. Allocator availability is independent.
    pub(crate) fn has_input_credit(&self) -> bool {
        self.credits != 0
    }

    /// None means no input credit or no free surface. Drop the raw frame.
    pub(crate) fn acquire(&mut self) -> Result<Option<Input>> {
        if self.state != State::Encoding {
            return Err(Error::Invalid("Acquisition after end of stream"));
        }
        if !self.has_input_credit()
            || self.pending.len() >= MAX_PENDING
            || Rc::strong_count(&self.pool) != 1
        {
            return Ok(None);
        }
        // AllocateSample can wait about a second before reporting an empty
        // pool. This MTA is the only borrower. A concurrent final release
        // can only add capacity, so skip the frame before a blocking call.
        if self.pool.used()? == SLOTS {
            self.peak = SLOTS;
            return Ok(None);
        }
        // SAFETY: Each allocator checkout owns one sample. The DXGI buffer owns
        // its resource. GetResource adds one texture reference of the requested
        // IID. Only the pool hands out surfaces, never on submission alone.
        unsafe {
            let sample = match self.pool.allocator.AllocateSample() {
                Ok(sample) => sample,
                Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => {
                    self.peak = SLOTS;
                    return Ok(None);
                }
                Err(e) => return Err(Error::Native("Acquire sample", e)),
            };
            self.peak = self.peak.max(self.pool.used()?);
            let buffer = sample
                .GetBufferByIndex(0)
                .map_err(native("Get input buffer"))?;
            let dxgi = buffer
                .cast::<IMFDXGIBuffer>()
                .map_err(native("Require DXGI buffer"))?;
            let mut raw = ptr::null_mut();
            dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw)
                .map_err(native("NV12 texture"))?;
            if raw.is_null() {
                return Err(Error::Invalid("Null NV12 texture"));
            }
            let texture = ID3D11Texture2D::from_raw(raw);
            let subresource = dxgi
                .GetSubresourceIndex()
                .map_err(native("NV12 subresource"))?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            if desc.Format != DXGI_FORMAT_NV12
                || [desc.Width, desc.Height] != self.quality.size().map(u32::from)
                || desc.MipLevels != 1
                || subresource >= desc.ArraySize
            {
                return Err(Error::Unsupported("Incompatible allocator texture"));
            }
            Ok(Some(Input {
                texture,
                subresource,
                sample,
                pool: Rc::clone(&self.pool),
            }))
        }
    }

    /// Transfer a completed NV12 frame with a relative PTS in 100 ns units.
    pub(crate) fn submit(&mut self, input: Input, pts: i64) -> Result<()> {
        self.submit_frame(input, pts, false)
    }

    /// A validated static heartbeat needs an independent start even when
    /// a pending save requests it before the next normal one-second refresh.
    pub(crate) fn heartbeat(&mut self, input: Input, pts: i64) -> Result<()> {
        self.submit_frame(input, pts, true)
    }

    fn submit_frame(&mut self, input: Input, pts: i64, heartbeat: bool) -> Result<()> {
        if self.state != State::Encoding
            || self.credits == 0
            || !Rc::ptr_eq(&input.pool, &self.pool)
            || self.pending.len() >= MAX_PENDING
        {
            return Err(Error::Invalid("Invalid input credit or stale sample"));
        }
        let force = force_keyframe(self.last, pts)? || heartbeat;
        let fps = i64::from(self.quality.fps());
        // SAFETY: The sample lease belongs to this MTA pool and remains live
        // through ProcessInput. The transform must retain its own reference
        // for asynchronous work. Each timestamp setter copies a scalar.
        unsafe {
            input
                .sample
                .SetSampleTime(pts)
                .map_err(native("Set sample PTS"))?;
            input
                .sample
                .SetSampleDuration((SECOND + fps / 2) / fps)
                .map_err(native("Set sample duration"))?;
            if force {
                self.codec
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))
                    .map_err(native("Request IDR"))?;
            }
            self.active
                .mft
                .ProcessInput(0, &input.sample, 0)
                .map_err(native("ProcessInput"))?;
        }
        self.credits -= 1;
        self.pending.push_back(pts);
        self.last = Some(pts);
        Ok(())
    }

    /// Read at most one complete access unit without blocking for an event.
    pub(crate) fn poll(&mut self) -> Result<Option<Packet>> {
        let mut packet = Packet::default();
        let ready = self.poll_into(&mut packet)?.is_some();
        Ok(ready.then_some(packet))
    }

    /// Replay consumes each packet synchronously. Lend it the same bounded
    /// compressed buffer on every output, with no borrow of the MFT sample.
    pub(crate) fn poll_into<'a>(
        &mut self,
        packet: &'a mut Packet,
    ) -> Result<Option<&'a mut Packet>> {
        if self.drained() {
            return Ok(None);
        }
        for _ in 0..64 {
            // SAFETY: Sole consumer on the owner MTA, no BeginGetEvent request.
            // Every successful call returns an owned COM event, dropped here.
            let kind = unsafe {
                let event = match self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Ok(e) => e,
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(None),
                    Err(e) => return Err(Error::Native("Get MFT event", e)),
                };
                event
                    .GetStatus()
                    .and_then(|hr| hr.ok())
                    .map_err(native("Encoder event"))?;
                event.GetType().map_err(native("Encoder event type"))?
            };
            if kind == METransformNeedInput.0 as u32 {
                if self.state == State::Encoding {
                    self.credits = self
                        .credits
                        .checked_add(1)
                        .ok_or(Error::Invalid("Credit overflow"))?;
                }
            } else if kind == METransformHaveOutput.0 as u32 {
                let sample = get_output(&self.active.mft, self.info)?;
                let expected = self
                    .pending
                    .pop_front()
                    .ok_or(Error::Invalid("Unsolicited output"))?;
                // SAFETY: Only metadata is read from the owned output sample.
                let (pts, dts) = unsafe {
                    let pts = sample.GetSampleTime().map_err(native("Get PTS"))?;
                    let dts = match sample.GetUINT64(&MFSampleExtension_DecodeTimestamp) {
                        Ok(raw) => {
                            Some(i64::try_from(raw).map_err(|_| Error::Invalid("DTS overflow"))?)
                        }
                        Err(e) if e.code() == MF_E_ATTRIBUTENOTFOUND => None,
                        Err(e) => return Err(Error::Native("Get DTS", e)),
                    };
                    (pts, dts)
                };
                validate_time(expected, pts, dts)?;
                read_bytes(&sample, &mut packet.bytes)?;
                if self.first {
                    ensure_header(&mut packet.bytes, &self.active.mft)?;
                    self.first = false;
                }
                packet.pts = pts;
                return Ok(Some(packet));
            } else if kind == METransformDrainComplete.0 as u32 {
                if self.state != State::Draining || !self.pending.is_empty() {
                    return Err(Error::Invalid("Unexpected drain or missing output"));
                }
                self.state = State::Complete;
                return Ok(None);
            } else if kind == MEError.0 as u32 {
                return Err(Error::Invalid("Transform reported failure"));
            }
        }
        Ok(None)
    }

    pub(crate) fn begin_drain(&mut self) -> Result<()> {
        if self.state != State::Encoding {
            return Err(Error::Invalid("Duplicate drain"));
        }
        // SAFETY: Single input stream, live transform, no later ProcessInput.
        unsafe {
            self.active
                .mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)
                .map_err(native("End input"))?;
            self.active
                .mft
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
                .map_err(native("Drain"))?;
        }
        self.state = State::Draining;
        self.credits = 0;
        Ok(())
    }

    pub(crate) fn drained(&self) -> bool {
        self.state == State::Complete
    }

    /// On cancellation flush instead of consuming any further compressed data.
    pub(crate) fn close(mut self) -> Result<()> {
        // SAFETY: Exclusive terminal operation. ShutdownObject runs even if
        // these messages fail, before the pool and runtime may be released.
        let result = unsafe {
            let flush = if !self.drained() {
                self.active.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)
            } else {
                Ok(())
            };
            flush.and(
                self.active
                    .mft
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0),
            )
        };
        let shutdown = self.active.shutdown();
        let pool = Rc::clone(&self.pool);
        drop(self);
        let mut pool =
            Rc::try_unwrap(pool).map_err(|_| Error::Invalid("Unsubmitted input during stop"))?;
        let start = Instant::now();
        let mut late = false;
        while pool.used()? != 0 {
            if !late && start.elapsed() > Duration::from_secs(2) {
                late = true;
                let _ = writeln!(
                    std::io::stderr(),
                    "Kerwham still waiting for native NV12 references"
                );
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let release = pool.stop();
        let runtime = Rc::clone(&pool.runtime);
        drop(pool);
        let mut runtime =
            Rc::try_unwrap(runtime).map_err(|_| Error::Invalid("Outstanding MF references"))?;
        let mut outcome = result.map_err(native("Stop stream"));
        for status in [shutdown, release, runtime.stop()] {
            if outcome.is_err() {
                report_cleanup(status);
            } else {
                outcome = status;
            }
        }
        if late {
            outcome.and(Err(Error::Invalid("Slow NV12 shutdown")))
        } else {
            outcome
        }
    }
}

fn force_keyframe(last: Option<i64>, pts: i64) -> Result<bool> {
    match last {
        None if pts == 0 => Ok(true),
        Some(prev) if pts > prev => Ok(pts / SECOND != prev / SECOND),
        _ => Err(Error::Invalid("Non-increasing or nonzero initial PTS")),
    }
}

fn validate_time(expected: i64, pts: i64, dts: Option<i64>) -> Result<()> {
    if expected != pts || dts.is_some_and(|value| value != pts) {
        return Err(Error::Invalid("Missing, reordered or retimed output"));
    }
    Ok(())
}

fn get_output(mft: &IMFTransform, info: MFT_OUTPUT_STREAM_INFO) -> Result<IMFSample> {
    let mut output = MFT_OUTPUT_DATA_BUFFER::default();
    let mut status = 0;
    if info.dwFlags
        & ((MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32)
        == 0
    {
        if !(1..=MAX_AU).contains(&info.cbSize)
            || info.cbAlignment > 65536
            || (info.cbAlignment != 0 && !info.cbAlignment.is_power_of_two())
        {
            return Err(Error::Unsupported("Unbounded output requirements"));
        }
        // SAFETY: One fresh sample, holding one bounded, aligned compressed
        // buffer. The alignment argument is the byte alignment minus one.
        let sample = unsafe {
            let sample = MFCreateSample().map_err(native("Create output sample"))?;
            let buf = MFCreateAlignedMemoryBuffer(info.cbSize, info.cbAlignment.saturating_sub(1))
                .map_err(native("Output allocation"))?;
            sample
                .AddBuffer(&buf)
                .map_err(native("Attach compressed buffer"))?;
            sample
        };
        output.pSample = ManuallyDrop::new(Some(sample));
    }
    // SAFETY: Exactly one HaveOutput event authorizes this call. Both nullable
    // output fields start initialized. Recover each caller/transform reference
    // from ManuallyDrop once, even on errors, then release by normal scope exit.
    let result = unsafe { mft.ProcessOutput(0, std::slice::from_mut(&mut output), &mut status) };
    let sample = ManuallyDrop::into_inner(output.pSample);
    let _events = ManuallyDrop::into_inner(output.pEvents);
    result.map_err(native("ProcessOutput"))?;
    if status != 0 || output.dwStatus != 0 {
        return Err(Error::Invalid("Incomplete output or stream change"));
    }
    sample.ok_or(Error::Invalid("Missing output sample"))
}

fn read_bytes(sample: &IMFSample, bytes: &mut Vec<u8>) -> Result<()> {
    // SAFETY: The owned output sample stays live. Only the compressed buffer
    // is locked. Reserve before Lock, read exactly the initialized prefix with
    // validated non-null pointer and length, release the borrow before Unlock.
    unsafe {
        let len = sample.GetTotalLength().map_err(native("Output length"))?;
        if !(1..=MAX_AU).contains(&len) {
            return Err(Error::Invalid("Invalid access unit size"));
        }
        bytes.clear();
        bytes.reserve_exact(len as usize);
        let buffer = sample
            .ConvertToContiguousBuffer()
            .map_err(native("Output buffer"))?;
        let mut ptr = ptr::null_mut();
        let mut max = 0;
        let mut current = 0;
        buffer
            .Lock(&mut ptr, Some(&mut max), Some(&mut current))
            .map_err(native("Lock compressed buffer"))?;
        let valid = !ptr.is_null() && current == len && current <= max;
        if valid {
            bytes.extend_from_slice(std::slice::from_raw_parts(ptr, len as usize));
        }
        buffer
            .Unlock()
            .map_err(native("Unlock compressed buffer"))?;
        if !valid {
            return Err(Error::Invalid("Invalid compressed buffer"));
        }
        Ok(())
    }
}

fn parameter_sets(bytes: &[u8]) -> bool {
    let mut sps = false;
    for window in bytes.windows(4) {
        if let [0, 0, 1, nal] = window {
            if nal & 31 == 7 {
                sps = true
            }
            if nal & 31 == 8 && sps {
                return true;
            }
        }
    }
    false
}

fn ensure_header(bytes: &mut Vec<u8>, mft: &IMFTransform) -> Result<()> {
    if parameter_sets(bytes) {
        return Ok(());
    }
    // SAFETY: Current output type stays live on the MTA. GetBlob is bounded by
    // the initialized header slice. Only the first access unit may need a prefix.
    let mut header = unsafe {
        let ty = mft
            .GetOutputCurrentType(0)
            .map_err(native("Get codec configuration"))?;
        let len = ty
            .GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)
            .map_err(native("Missing SPS/PPS"))?;
        if !(1..=MAX_HEADER).contains(&len) || bytes.len() > (MAX_AU - len) as usize {
            return Err(Error::Invalid("Invalid sequence header length"));
        }
        let mut data = Vec::with_capacity(len as usize + bytes.len());
        data.resize(len as usize, 0);
        ty.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut data, None)
            .map_err(native("Read SPS/PPS"))?;
        data
    };
    if !parameter_sets(&header) {
        return Err(Error::Unsupported("Expected Annex B SPS/PPS"));
    }
    header.extend_from_slice(bytes);
    *bytes = header;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_only_a_strict_subset_with_the_same_hardware_identity() -> Result<()> {
        let _runtime = Runtime::start()?;
        let preferred = attributes()?;
        let candidate = attributes()?;
        // SAFETY: These independent test stores live on this MTA until before
        // MFShutdown. Setters copy the GUIDs, test strings and scalar values.
        unsafe {
            preferred
                .SetGUID(&MFT_TRANSFORM_CLSID_Attribute, &MFVideoFormat_H264)
                .map_err(native("Test class"))?;
            preferred
                .SetString(
                    &MFT_ENUM_HARDWARE_URL_Attribute,
                    windows::core::w!("fixture"),
                )
                .map_err(native("Test device"))?;
            preferred
                .SetUINT32(&MF_TRANSFORM_ASYNC, 1)
                .map_err(native("Test capability"))?;
            preferred
                .SetUINT32(&MF_SA_D3D11_AWARE, 1)
                .map_err(native("Test extra"))?;
            candidate
                .SetGUID(&MFT_TRANSFORM_CLSID_Attribute, &MFVideoFormat_H264)
                .map_err(native("Test class"))?;
            assert!(!base_registration(&candidate, &preferred)?);
            candidate
                .SetString(&MFT_ENUM_HARDWARE_URL_Attribute, windows::core::w!("other"))
                .map_err(native("Test different device"))?;
            assert!(!base_registration(&candidate, &preferred)?);
            candidate
                .SetString(
                    &MFT_ENUM_HARDWARE_URL_Attribute,
                    windows::core::w!("fixture"),
                )
                .map_err(native("Test same device"))?;
            assert!(base_registration(&candidate, &preferred)?);
            candidate
                .SetGUID(&MFT_TRANSFORM_CLSID_Attribute, &MFVideoFormat_NV12)
                .map_err(native("Test different class"))?;
            assert!(!base_registration(&candidate, &preferred)?);
            candidate
                .SetGUID(&MFT_TRANSFORM_CLSID_Attribute, &MFVideoFormat_H264)
                .map_err(native("Test same class"))?;
            candidate
                .SetUINT32(&MF_TRANSFORM_ASYNC, 0)
                .map_err(native("Test conflict"))?;
            assert!(!base_registration(&candidate, &preferred)?);
            preferred
                .CopyAllItems(&candidate)
                .map_err(native("Test identical stores"))?;
            assert!(!base_registration(&candidate, &preferred)?);
        }
        Ok(())
    }

    #[test]
    fn unsupported_hardware_never_admits_system_memory_or_sync_mode() {
        for (async_flag, dxgi) in [(0, 0), (0, 1), (1, 0)] {
            assert!(matches!(
                require_capabilities(async_flag, dxgi),
                Err(Error::Unsupported(_))
            ));
        }
        assert!(require_capabilities(1, 1).is_ok());
    }

    #[test]
    fn requests_idr_across_dropped_inputs_and_rejects_bad_pts() -> Result<()> {
        assert!(force_keyframe(None, 0)?);
        assert!(!force_keyframe(Some(0), SECOND - 1)?);
        assert!(force_keyframe(Some(SECOND - 1), SECOND + 1)?);
        assert!(force_keyframe(Some(SECOND), 3 * SECOND)?);
        assert!(force_keyframe(None, i64::MIN).is_err());
        assert!(force_keyframe(None, 1).is_err());
        assert!(force_keyframe(Some(20), 20).is_err());
        assert!(force_keyframe(Some(20), 19).is_err());
        Ok(())
    }

    #[test]
    fn rejects_output_loss_and_reordering() {
        assert!(validate_time(0, 1, None).is_err());
        assert!(validate_time(2, 2, Some(1)).is_err());
        assert!(validate_time(3, 3, Some(3)).is_ok());
        assert!(validate_time(4, 4, None).is_ok());
    }

    #[test]
    fn detects_in_band_parameter_sets_with_mixed_annex_b_start_codes() {
        assert!(parameter_sets(&[0, 0, 0, 1, 0x67, 3, 0, 0, 1, 0x68, 3]));
        assert!(!parameter_sets(&[0, 0, 1, 0x67, 3, 0, 0, 1, 0x65]));
        assert!(!parameter_sets(&[0, 0, 1, 0x68, 3, 0, 0, 1, 0x67]));
        assert!(!parameter_sets(&[0, 0, 1]));
    }
}
