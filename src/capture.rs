//! Poll a three-frame free-threaded pool on the sole MTA media owner.
//! Only source closure is a callback. It never enters D3D or retains a native frame.
use crate::{
    Error,
    picker::{self, Source},
    stop::{self, Gate},
    timing::{Clock, Decision},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Graphics::{Direct3D::D3D_DRIVER_TYPE_UNKNOWN, Direct3D11::*, Dxgi::IDXGIDevice},
        System::WinRT::Direct3D11::{
            CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
        },
    },
    core::{HRESULT, Interface},
};

pub(crate) fn device() -> Result<ID3D11Device, Error> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory6,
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
    let mut output = None;
    // SAFETY: factory supplied a live, non-software adapter. Explicit adapter
    // requires UNKNOWN. Only the local Option receives a new device reference.
    let desc = unsafe {
        D3D11CreateDevice(
            &adapter,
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

fn check(gate: &Gate) -> Result<(), Error> {
    if stop::cancelled() {
        return Err(Error::Cancelled);
    }
    if gate.lost() {
        return Err(picker::Error::SourceLost.into());
    }
    Ok(())
}

struct Frame(Direct3D11CaptureFrame);
impl Drop for Frame {
    fn drop(&mut self) {
        let _ = self.0.Close();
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

fn frames(
    source: &Source,
    pool: &Direct3D11CaptureFramePool,
    gate: &Gate,
    size: SizeInt32,
    device: &ID3D11Device,
) -> Result<(), Error> {
    let mut converter = crate::gpu::Converter::new(device, size)?;
    let output = crate::gpu::target(device)?;
    let mut clock = Clock::default();
    let mut received = 0_u64;
    let mut paced = 0_u64;
    let mut submitted = 0_u64;
    let mut last = Instant::now();
    let start = last;
    loop {
        check(gate)?;
        if last.elapsed() > Duration::from_secs(2) || start.elapsed() > Duration::from_secs(35) {
            return Err(Error::Clock);
        }
        let frame = match pool.TryGetNextFrame() {
            Ok(f) => Frame(f),
            // WinRT success with a null object means the pool is empty.
            Err(e) if e.code() == HRESULT(0) => {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        last = Instant::now();
        source.check()?;
        check(gate)?;
        match clock.next(frame.0.SystemRelativeTime()?.Duration)? {
            Decision::End => break,
            Decision::Pace => paced += 1,
            Decision::Take(_pts) => {
                let texture = surface(&frame, size)?;
                converter.blit(&texture, &output, 0)?;
                submitted += 1;
            }
        }
        received += 1;
    }
    println!("WGC received={received} paced={paced} accepted={submitted}");
    check(gate)
}

fn session(
    source: &Source,
    device: &IDirect3DDevice,
    size: SizeInt32,
    d3d: &ID3D11Device,
) -> Result<(), Error> {
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        3,
        size,
    )?;
    let result = (|| {
        let session = pool.CreateCaptureSession(source.item())?;
        let gate = Arc::new(Gate::default());
        let callback = Arc::clone(&gate);
        let token = source.item().Closed(&TypedEventHandler::new(move |_, _| {
            // Atomic operations only. No user data, panicking arithmetic or borrowed stack.
            callback.source_closed();
            Ok(())
        }));
        let result = match token {
            Err(e) => Err(e.into()),
            Ok(token) => {
                let active = (|| {
                    source.check()?;
                    check(&gate)?;
                    session.SetIsCursorCaptureEnabled(false)?;
                    println!(
                        "Kerwham recording one {} × {} SDR window. Video only. Press Ctrl+C to stop.",
                        size.Width, size.Height
                    );
                    session.StartCapture()?;
                    frames(source, &pool, &gate, size, d3d)
                })();
                gate.stop();
                let revoked = source.item().RemoveClosed(token);
                gate.retire();
                active.and(revoked.map_err(Error::from)).and(check(&gate))
            }
        };
        result.and(session.Close().map_err(Error::from))
    })();
    let closed = pool.Close();
    println!("Kerwham capture stopped.");
    result.and(closed.map_err(Error::from))
}

pub(crate) fn record(source: &Source) -> Result<(), Error> {
    let size = source.item().Size()?;
    if !(2..=1920).contains(&size.Width) || !(2..=1080).contains(&size.Height) {
        return Err(Error::Size);
    }
    // Hybrid desktops can be composed on a different GPU. Bind all three
    // application stages to the same high-performance device from the start.
    let display = source.adapter()?;
    // SAFETY: source validation returned an owned adapter, no pointers escape.
    let display_id = unsafe { display.GetDesc1()? }.AdapterLuid;
    println!(
        "SDR display LUID {:08x}:{:08x}",
        display_id.HighPart, display_id.LowPart
    );
    let device = device()?;
    let dxgi = device.cast::<IDXGIDevice>()?;
    // SAFETY: wrap this same live hardware device. The WinRT wrapper is owned
    // on the MTA and closed after session and frame pool on every return path.
    let wrapped =
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast::<IDirect3DDevice>()?;
    let result = session(source, &wrapped, size, &device);
    result.and(wrapped.Close().map_err(Error::from))
}
