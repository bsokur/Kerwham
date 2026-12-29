//! Drain a three-frame free-threaded pool on the sole MTA media owner.
//! Callbacks only signal the gate. They never enter D3D or retain a frame.
mod retire;
mod video;
pub(crate) use video::{Encoder, Picture};

use crate::{
    Error, encoder,
    gpu::Converter,
    picker::{self, Source},
    quality::Profile,
    stop::{self, Gate, Notice},
    timing::{Clock, Decision},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{IDXGIAdapter1, IDXGIDevice},
        },
        System::WinRT::Direct3D11::{
            CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
        },
    },
    core::{HRESULT, Interface},
};

pub(crate) fn device() -> Result<ID3D11Device, Error> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIFactory6,
    };
    // SAFETY: each typed query returns one owned reference. Never select WARP.
    let adapter: IDXGIAdapter1 = unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory1()?;
        let adapter: IDXGIAdapter1 =
            factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)?;
        if adapter.GetDesc1()?.Flags != 0 {
            return Err(Error::Device);
        }
        adapter
    };
    device_for(&adapter)
}

fn device_for(adapter: &IDXGIAdapter1) -> Result<ID3D11Device, Error> {
    let mut output = None;
    // SAFETY: factory supplied a live, non-software adapter. Explicit adapter
    // requires UNKNOWN. Only the local Option receives a new device reference.
    let desc = unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut output),
            None,
            None,
        )?;
        adapter.GetDesc1()?
    };
    let name = desc
        .Description
        .split(|v| *v == 0)
        .next()
        .unwrap_or_default();
    println!(
        "Capture adapter {} LUID {:08x}:{:08x}",
        String::from_utf16_lossy(name),
        desc.AdapterLuid.HighPart,
        desc.AdapterLuid.LowPart
    );
    output.ok_or(Error::Device)
}

pub(crate) fn check(gate: &Gate) -> Result<(), Error> {
    if stop::cancelled() {
        return Err(Error::Cancelled);
    }
    if gate.lost() {
        return Err(picker::Error::ItemClosed.into());
    }
    Ok(())
}

struct Frame(Direct3D11CaptureFrame, bool);
impl Frame {
    fn next(pool: &Direct3D11CaptureFramePool) -> Result<Option<Self>, Error> {
        match pool.TryGetNextFrame() {
            Ok(f) => Ok(Some(Self(f, false))),
            // WinRT success with a null object means the pool is empty.
            Err(e) if e.code() == HRESULT(0) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn close(mut self) -> Result<(), Error> {
        self.1 = true;
        Ok(self.0.Close()?)
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        if !self.1 && self.0.Close().is_err() {
            let _ = std::io::Write::write_all(
                &mut std::io::stderr(),
                b"Kerwham frame cleanup failed.\n",
            );
        }
    }
}

fn surface(frame: &Frame, size: SizeInt32) -> Result<ID3D11Texture2D, Error> {
    if frame.0.ContentSize()? != size {
        return Err(Error::Size);
    }
    let access = frame.0.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?;
    // SAFETY: request the texture IID on the media thread. The caller
    // releases this COM reference before returning the frame to its pool.
    Ok(unsafe { access.GetInterface()? })
}

/// Preserve the latest valid image for live replay, even if pacing or input
/// pressure prevents encoding this particular update. No WinRT lease escapes.
/// Return stale timestamps to the clock too. Only an empty pool is quiet.
pub(crate) fn remember_next(
    source: &Source,
    pool: &Direct3D11CaptureFramePool,
    gate: &Gate,
    size: SizeInt32,
    remember: impl FnOnce(i64, &ID3D11Texture2D) -> Result<(), Error>,
    observed: Option<i64>,
) -> Result<Option<i64>, Error> {
    let Some(frame) = Frame::next(pool)? else {
        return Ok(None);
    };
    source.check()?;
    check(gate)?;
    let timestamp = frame.0.SystemRelativeTime()?.Duration;
    if crate::timing::newer_frame(timestamp, observed) {
        remember(timestamp, &surface(&frame, size)?)?;
    } else if frame.0.ContentSize()? != size {
        return Err(Error::Size);
    }
    frame.close()?;
    Ok(Some(timestamp))
}

struct Pipeline<'a> {
    writer: &'a crate::writer::Input,
    converter: Converter,
    encoder: Encoder,
    outputs: u32,
    submitted: u32,
    bytes: u64,
    last_idr: Option<i64>,
    max_gap: i64,
}

impl<'a> Pipeline<'a> {
    fn new(converter: Converter, encoder: Encoder, writer: &'a crate::writer::Input) -> Self {
        Self {
            converter,
            writer,
            encoder,
            outputs: 0,
            submitted: 0,
            bytes: 0,
            last_idr: None,
            max_gap: 0,
        }
    }
    fn poll(&mut self) -> Result<(), Error> {
        while let Some(packet) = self.encoder.poll()? {
            if stop::cancelled() {
                return Err(Error::Cancelled);
            }
            let idr = packet
                .bytes
                .windows(4)
                .any(|s| matches!(s,[0,0,1,n] if n & 31 == 5));
            if self.last_idr.is_none() && !idr {
                return Err(Error::Clock);
            }
            if idr {
                let gap = packet.pts - self.last_idr.unwrap_or(0);
                self.max_gap = self.max_gap.max(gap);
                self.last_idr = Some(packet.pts);
            }
            self.bytes += packet.bytes.len() as u64;
            self.outputs += 1;
            self.writer.push(packet)?;
        }
        Ok(())
    }
    fn drain(&mut self) -> Result<(), Error> {
        self.encoder.begin_drain()?;
        let start = Instant::now();
        while !self.encoder.drained() {
            if stop::cancelled() {
                return Err(Error::Cancelled);
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(Error::Clock);
            }
            self.poll()?;
            std::thread::sleep(Duration::from_millis(1));
        }
        let tail = crate::timing::END - self.last_idr.ok_or(Error::Clock)?;
        println!(
            "Submitted={} output={} bytes={} peak NV12={} max IDR gap={} ticks, tail={} ticks",
            self.submitted,
            self.outputs,
            self.bytes,
            self.encoder.peak(),
            self.max_gap,
            tail
        );
        if self.outputs != self.submitted || self.max_gap.max(tail) > 2 * crate::timing::SECOND {
            return Err(Error::Clock);
        }
        Ok(())
    }
}

fn frames(
    source: &Source,
    pool: &Direct3D11CaptureFramePool,
    gate: &Gate,
    size: SizeInt32,
    pipeline: &mut Pipeline,
) -> Result<(), Error> {
    let mut clock = Clock::default();
    let mut received = 0_u64;
    let mut paced = 0_u64;
    let mut pressure = 0_u64;
    let mut submitted_at: Option<Instant> = None;
    let mut longest_wait = Duration::ZERO;
    let mut credit_timeouts = 0_u64;
    let mut last = Instant::now();
    let start = last;
    #[cfg(feature = "allocation-trace")]
    crate::allocations::mark("start");
    loop {
        check(gate)?;
        if last.elapsed() > Duration::from_secs(2) || start.elapsed() > Duration::from_secs(35) {
            return Err(Error::Clock);
        }
        pipeline.poll()?;
        // While the MFT is starting or catching up, leave frames in the bounded
        // WGC pool. Poll events without a frame or lease checked out. After one
        // period, resume dequeuing even under pressure and count actual skips.
        if let Some(sent) = submitted_at {
            let elapsed = sent.elapsed();
            let credited = pipeline.encoder.has_input_credit();
            if let Some(delay) = crate::timing::credit_backoff(elapsed, credited) {
                std::thread::sleep(delay);
                continue;
            }
            longest_wait = longest_wait.max(elapsed);
            credit_timeouts += u64::from(!credited);
            submitted_at = None;
        }
        let Some(frame) = Frame::next(pool)? else {
            if last.elapsed() > Duration::from_millis(100) {
                source.check()?;
            }
            std::thread::sleep(Duration::from_millis(1));
            continue;
        };
        last = Instant::now();
        source.check()?;
        check(gate)?;
        if frame.0.ContentSize()? != size {
            return Err(Error::Size);
        }
        let timestamp = frame.0.SystemRelativeTime()?.Duration;
        match clock.next(timestamp)? {
            Decision::Snapshot => {
                frame.close()?;
                continue;
            }
            Decision::End => {
                frame.close()?;
                break;
            }
            Decision::Pace => {
                frame.close()?;
                paced += 1;
            }
            Decision::Take(pts) => {
                if let Some(input) = pipeline.encoder.acquire()? {
                    let texture = surface(&frame, size)?;
                    pipeline
                        .converter
                        .blit(&texture, input.texture(), input.subresource())?;
                    drop(texture);
                    frame.close()?;
                    check(gate)?;
                    pipeline.encoder.submit(input, pts.0)?;
                    pipeline.submitted += 1;
                    submitted_at = Some(Instant::now());
                } else {
                    frame.close()?;
                    pressure += 1;
                    if pipeline.submitted == 0 {
                        clock.retry_origin();
                    }
                }
            }
        }
        received += 1;
    }
    #[cfg(feature = "allocation-trace")]
    crate::allocations::mark("cutoff");
    clock.report();
    println!(
        "Longest input credit check={} us, timeouts={credit_timeouts}",
        longest_wait.as_micros()
    );
    println!(
        "WGC received={received} paced={paced} capacity skips={pressure} accepted={}",
        pipeline.submitted
    );
    check(gate)
}

pub(crate) enum Mode {
    VideoOnly,
    Replay,
}

/// Evaluate each cleanup after its protected work. Source loss and cancellation
/// can be routine outcomes, but a failed retirement must never enable recovery.
pub(crate) fn retired(work: Result<(), Error>, cleanup: Result<(), Error>) -> Result<(), Error> {
    cleanup.and(work)
}

/// Closed is already registered. Revoke both successful registrations and
/// retire admitted visits even if the second registration or removal fails.
fn with_notifications(
    gate: &Gate,
    arrival: windows::core::Result<Option<i64>>,
    remove_arrival: impl FnOnce(i64) -> windows::core::Result<()>,
    remove_closed: impl FnOnce() -> windows::core::Result<()>,
    run: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    let (token, result) = match arrival {
        Ok(token) => (token, run()),
        Err(e) => (None, Err(e.into())),
    };
    gate.stop();
    let frames = token.map(remove_arrival).transpose();
    let closed = remove_closed();
    gate.retire();
    frames?;
    closed?;
    result.and(check(gate))
}

fn session(
    source: &Source,
    device: &IDirect3DDevice,
    size: SizeInt32,
    mode: Mode,
    run: impl FnOnce(&Direct3D11CaptureFramePool, &Gate) -> Result<(), Error>,
) -> Result<(), Error> {
    // The projected static method retains the first agile factory for the
    // process lifetime. Each capture instead releases its factory on this MTA
    // before RoUninitialize, including sequential sessions in one test process.
    let factory = windows::core::factory::<
        Direct3D11CaptureFramePool,
        windows::Graphics::Capture::IDirect3D11CaptureFramePoolStatics2,
    >()?;
    // SAFETY: use the typed WGC factory ABI with live, borrowed interfaces
    // and one exclusive output slot. After success from_abi checks for null
    // and takes the returned pool reference, closed below before the factory.
    let pool: Direct3D11CaptureFramePool = unsafe {
        let mut raw = std::ptr::null_mut();
        (factory.vtable().CreateFreeThreaded)(
            factory.as_raw(),
            device.as_raw(),
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            3,
            size,
            &mut raw,
        )
        .ok()?;
        windows::core::Type::from_abi(raw)?
    };
    let result = (|| {
        let gate = Arc::new(Gate::new()?);
        let session = pool.CreateCaptureSession(source.item())?;
        let callback = Arc::clone(&gate);
        let token = source.item().Closed(&TypedEventHandler::new(move |_, _| {
            callback.signal(Notice::Closed)
        }));
        let result = match token {
            Err(e) => Err(e.into()),
            Ok(token) => {
                let arrival = match mode {
                    Mode::VideoOnly => Ok(None),
                    Mode::Replay => {
                        let callback = Arc::clone(&gate);
                        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                            callback.signal(Notice::Frame)
                        }))
                        .map(Some)
                    }
                };
                let active = || {
                    source.check()?;
                    check(&gate)?;
                    session.SetIsCursorCaptureEnabled(false)?;
                    // The default 16 ms minimum on the test machine coalesced
                    // updates at 59.94 Hz. Let Clock alone limit the input rate.
                    // Older Windows builds may lack this session interface.
                    match session.MinUpdateInterval() {
                        Ok(default) => {
                            session.SetMinUpdateInterval(TimeSpan { Duration: 0 })?;
                            println!(
                                "WGC minimum update interval={} -> {} ticks",
                                default.Duration,
                                session.MinUpdateInterval()?.Duration
                            );
                        }
                        Err(e) if e.code() == windows::Win32::Foundation::E_NOINTERFACE => {
                            println!("WGC minimum update interval unavailable. Using OS default.");
                        }
                        Err(e) => return Err(e.into()),
                    }
                    match mode {
                        Mode::VideoOnly => println!(
                            "Kerwham recording one {} x {} SDR window. Video only. Press Ctrl+C to stop.",
                            size.Width, size.Height
                        ),
                        Mode::Replay => println!(
                            "Kerwham replay active on one {} x {} SDR window. Press Ctrl+C to stop.",
                            size.Width, size.Height
                        ),
                    }
                    session.StartCapture()?;
                    run(&pool, &gate)
                };
                with_notifications(
                    &gate,
                    arrival,
                    |id| pool.RemoveFrameArrived(id),
                    || source.item().RemoveClosed(token),
                    active,
                )
            }
        };
        retired(result, retire::close(&session))
    })();
    let closed = pool.Close();
    println!("Kerwham capture stopped.");
    retired(result, closed.map_err(Error::from))
}

pub(crate) struct Capture {
    device: ID3D11Device,
    pub(crate) size: SizeInt32,
}

/// Open the same hardware and format for both window capture paths.
pub(crate) fn setup(
    source: &Source,
    quality: Profile,
    display_gpu: bool,
) -> Result<(Capture, Converter, Encoder), Error> {
    let size = source.item().Size()?;
    // Converter::new rechecks this snapshot against the resolved source
    // before allocating textures or starting the WGC pool.
    // Use the adapter of the validated SDR output only when requested.
    // A generation never changes device or retries on a different adapter.
    let display = source.adapter()?;
    // SAFETY: source validation returned an owned adapter, no pointers escape.
    let display_id = unsafe { display.GetDesc1()? }.AdapterLuid;
    println!(
        "SDR display LUID {:08x}:{:08x}",
        display_id.HighPart, display_id.LowPart
    );
    if display_gpu {
        let device = device_for(&display)?;
        let converter = Converter::new(&device, size, quality)?;
        let encoder = Encoder::Display(encoder::display::Encoder::new(&device, quality)?);
        return Ok((Capture { device, size }, converter, encoder));
    }
    let device = device()?;
    let dxgi = device.cast::<IDXGIDevice>()?;
    let converter = Converter::new(&device, size, quality)?;
    // SAFETY: the same owned D3D11 device backs WGC, processing and the manager.
    let luid = unsafe { dxgi.GetAdapter()?.GetDesc()? }.AdapterLuid;
    let encoder = Encoder::Media(encoder::Encoder::new(&device, luid, quality)?);
    Ok((Capture { device, size }, converter, encoder))
}

impl Capture {
    pub(crate) fn stream(
        &self,
        source: &Source,
        mode: Mode,
        run: impl FnOnce(&Direct3D11CaptureFramePool, &Gate) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let dxgi = self.device.cast::<IDXGIDevice>()?;
        // SAFETY: owned reference on the sole immediate-context thread.
        let immediate = unsafe { self.device.GetImmediateContext()? };
        // SAFETY: wrap this same live hardware device. The WinRT wrapper is owned
        // on the MTA and closed after session and frame pool on every return path.
        let wrapped =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast::<IDirect3DDevice>()?;
        retired(
            session(source, &wrapped, self.size, mode, |pool, gate| {
                let result = run(pool, gate);
                // SAFETY: all frame leases have returned. Submit outstanding
                // copies on their owning thread before retiring the session.
                unsafe { immediate.Flush() };
                result
            }),
            wrapped.Close().map_err(Error::from),
        )
    }
}

pub(crate) fn record(source: &Source, writer: &crate::writer::Input) -> Result<(), Error> {
    let (capture, converter, encoder) = setup(source, Profile::DIAGNOSTIC, false)?;
    let mut pipeline = Pipeline::new(converter, encoder, writer);
    let result = capture
        .stream(source, Mode::VideoOnly, |pool, gate| {
            frames(source, pool, gate, capture.size, &mut pipeline)
        })
        .and_then(|()| pipeline.drain());
    retired(result, pipeline.encoder.close().map_err(Error::from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::Win32::Foundation::E_FAIL;

    #[test]
    fn failed_frame_subscription_revokes_closed_without_starting_capture() -> Result<(), Error> {
        let gate = Gate::new()?;
        let closed = Cell::new(false);
        let frames = Cell::new(false);
        let started = Cell::new(false);
        let result = with_notifications(
            &gate,
            Err(E_FAIL.into()),
            |_| {
                frames.set(true);
                Ok(())
            },
            || {
                closed.set(true);
                Ok(())
            },
            || {
                started.set(true);
                Ok(())
            },
        );
        assert!(matches!(result, Err(Error::Windows(_))));
        assert!(closed.get());
        assert!(!frames.get());
        assert!(!started.get());
        Ok(())
    }

    #[test]
    fn frame_revocation_failure_still_retires_closed_and_prevents_recovery() -> Result<(), Error> {
        let gate = Gate::new()?;
        let closed = Cell::new(false);
        let result = with_notifications(
            &gate,
            Ok(Some(42)),
            |id| {
                assert_eq!(id, 42);
                gate.signal(Notice::Closed)?;
                Err(E_FAIL.into())
            },
            || {
                closed.set(true);
                Ok(())
            },
            || Err(picker::Error::ItemClosed.into()),
        );
        assert!(matches!(result, Err(Error::Windows(_))));
        assert!(closed.get());
        assert!(!gate.lost());
        Ok(())
    }
}
