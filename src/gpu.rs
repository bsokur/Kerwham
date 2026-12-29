//! BGRA to limited-range NV12 on the capture device's video processor.
//! Only the MTA owner issues immediate-context work.
use crate::{Error, quality::Profile};
use std::mem::ManuallyDrop;
use windows::{
    Graphics::SizeInt32,
    Win32::{
        Foundation::RECT,
        Graphics::{Direct3D11::*, Dxgi::Common::*},
    },
    core::Interface,
};

const RGB: DXGI_COLOR_SPACE_TYPE = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
const YUV: DXGI_COLOR_SPACE_TYPE = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;

fn fit(size: SizeInt32, quality: Profile) -> Result<RECT, Error> {
    let (w, h) = (size.Width, size.Height);
    if let Some(input) = quality.source() {
        // Live replay already fitted both axes to an even NV12 output.
        // Fitting a second time would add bars to rounded, non-16:9 sizes.
        if [w, h] != input {
            return Err(Error::Size);
        }
        let [right, bottom] = quality.size().map(i32::from);
        return Ok(RECT {
            right,
            bottom,
            ..Default::default()
        });
    }
    if !(2..=1920).contains(&w) || !(2..=1080).contains(&h) {
        return Err(Error::Size);
    }
    let [out_w, out_h] = quality.size().map(i32::from);
    let width = (out_h * w / h).min(out_w) & !1;
    let height = (out_w * h / w).min(out_h) & !1;
    if width == 0 || height == 0 {
        return Err(Error::Size);
    }
    let left = ((out_w - width) / 2) & !1;
    let top = ((out_h - height) / 2) & !1;
    Ok(RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

pub(crate) struct Converter {
    device: ID3D11Device,
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    processor: ID3D11VideoProcessor,
    formats: ID3D11VideoProcessorEnumerator,
    input: (u32, u32),
    output: [u32; 2],
    immediate: ID3D11DeviceContext,
    bgra: Option<ID3D11Texture2D>,
    stream: D3D11_VIDEO_PROCESSOR_STREAM,
    initialized: bool,
}

impl Drop for Converter {
    fn drop(&mut self) {
        // The binding uses ManuallyDrop. Release the one owned input view
        // on this MTA before the BGRA texture and its device go away.
        drop(self.stream.pInputSurface.take());
    }
}

impl Converter {
    pub(crate) fn new(
        device: &ID3D11Device,
        size: SizeInt32,
        quality: Profile,
    ) -> Result<Self, Error> {
        let dest = fit(size, quality)?;
        let [width, height] = quality.size();
        let output = RECT {
            right: width.into(),
            bottom: height.into(),
            ..Default::default()
        };
        let src = RECT {
            right: size.Width,
            bottom: size.Height,
            ..Default::default()
        };
        let input = (
            u32::try_from(src.right).map_err(|_| Error::Size)?,
            u32::try_from(src.bottom).map_err(|_| Error::Size)?,
        );
        let rate = DXGI_RATIONAL {
            Numerator: quality.fps(),
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputWidth: input.0,
            InputHeight: input.1,
            InputFrameRate: rate,
            OutputWidth: width.into(),
            OutputHeight: height.into(),
            OutputFrameRate: rate,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let video = device.cast::<ID3D11VideoDevice>()?;
        let black = D3D11_VIDEO_COLOR {
            Anonymous: D3D11_VIDEO_COLOR_0 {
                RGBA: D3D11_VIDEO_COLOR_RGBA {
                    A: 1.0,
                    ..Default::default()
                },
            },
        };
        // SAFETY: descriptors, progressive stream zero and nonempty rectangles
        // are local to this call. All COM references come from the same live
        // device, remain on the owner and release automatically on any failure.
        unsafe {
            let immediate = device.GetImmediateContext()?;
            let context = immediate.cast::<ID3D11VideoContext1>()?;
            let formats = video.CreateVideoProcessorEnumerator(&desc)?;
            if !formats
                .cast::<ID3D11VideoProcessorEnumerator1>()?
                .CheckVideoProcessorFormatConversion(
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    RGB,
                    DXGI_FORMAT_NV12,
                    YUV,
                )?
                .as_bool()
            {
                return Err(Error::Device);
            }
            let processor = video.CreateVideoProcessor(&formats, 0)?;
            context.VideoProcessorSetStreamFrameFormat(&processor, 0, desc.InputFrameFormat);
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src));
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dest));
            context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&output));
            context.VideoProcessorSetStreamColorSpace1(&processor, 0, RGB);
            context.VideoProcessorSetOutputColorSpace1(&processor, YUV);
            context.VideoProcessorSetOutputBackgroundColor(&processor, false, &black);
            println!(
                "D3D11 BGRA to NV12 {width} x {height}, Rec.709 limited. Active {} x {}",
                dest.right - dest.left,
                dest.bottom - dest.top
            );
            Ok(Self {
                device: device.clone(),
                video,
                context,
                processor,
                formats,
                input,
                output: [desc.OutputWidth, desc.OutputHeight],
                immediate,
                bgra: None,
                stream: D3D11_VIDEO_PROCESSOR_STREAM {
                    Enable: true.into(),
                    ..Default::default()
                },
                initialized: false,
            })
        }
    }

    /// Write one complete frame to a free NV12 array slice. Never retain the WGC input.
    pub(crate) fn blit(
        &mut self,
        src: &ID3D11Texture2D,
        dst: &ID3D11Texture2D,
        slice: u32,
    ) -> Result<(), Error> {
        self.remember(src)?;
        self.convert(dst, slice)
    }

    /// Copy the valid rectangle into the single session-owned BGRA target.
    /// A new frame replaces the cache, including on a paced update.
    pub(crate) fn remember(&mut self, src: &ID3D11Texture2D) -> Result<(), Error> {
        self.initialized = false;
        self.validate_source(src)?;
        self.copy_source(src)
    }

    fn validate_source(&self, src: &ID3D11Texture2D) -> Result<D3D11_TEXTURE2D_DESC, Error> {
        let mut a = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: exclusive descriptor and live source on the media MTA.
        // GetDevice returns an owned COM reference released here.
        unsafe {
            src.GetDesc(&mut a);
            if src.GetDevice()? != self.device {
                return Err(Error::Device);
            }
        }
        if a.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || a.SampleDesc.Count != 1
            || a.Width < self.input.0
            || a.Height < self.input.1
        {
            return Err(Error::Size);
        }
        Ok(a)
    }

    // Direct replay holds its last NV12 slot for heartbeats. Allocate the
    // full-size BGRA fallback only on the first update that needs a copy.
    fn ensure_cache(&mut self) -> Result<(), Error> {
        if self.bgra.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.input.0,
                Height: self.input.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let read = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let mut bgra = None;
            let mut view = None;
            // SAFETY: This MTA owns the converter. Both outputs are exclusive,
            // on the same device and installed only after both calls succeed.
            unsafe {
                self.device.CreateTexture2D(&desc, None, Some(&mut bgra))?;
                let target = bgra.as_ref().ok_or(Error::Device)?;
                self.video.CreateVideoProcessorInputView(
                    target,
                    &self.formats,
                    &read,
                    Some(&mut view),
                )?;
            }
            self.stream.pInputSurface = ManuallyDrop::new(Some(view.ok_or(Error::Device)?));
            self.bgra = bgra;
        }
        Ok(())
    }

    fn copy_source(&mut self, src: &ID3D11Texture2D) -> Result<(), Error> {
        self.ensure_cache()?;
        let rect = D3D11_BOX {
            right: self.input.0,
            bottom: self.input.1,
            back: 1,
            ..Default::default()
        };
        // SAFETY: Both resources are on this device. The source and the
        // checked region live through submission. This immediate context
        // orders copies and blits, with no lease on the capture pool.
        unsafe {
            self.immediate.CopySubresourceRegion(
                self.bgra.as_ref().ok_or(Error::Device)?,
                0,
                0,
                0,
                0,
                src,
                0,
                Some(&rect),
            );
        }
        self.initialized = true;
        Ok(())
    }

    /// Convert an eligible capture frame into a free display-encoder slot
    /// while its WGC lease is live. False means we cached BGRA instead.
    pub(crate) fn direct_or_remember(
        &mut self,
        src: &ID3D11Texture2D,
        dst: &ID3D11Texture2D,
    ) -> Result<bool, Error> {
        self.initialized = false;
        let desc = self.validate_source(src)?;
        if desc.BindFlags & D3D11_BIND_RENDER_TARGET.0 as u32 == 0
            || desc.ArraySize != 1
            || desc.MipLevels != 1
            || desc.Usage != D3D11_USAGE_DEFAULT
            || (desc.Width, desc.Height) != self.input
        {
            self.copy_source(src)?;
            return Ok(false);
        }
        let read = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        // SAFETY: the validated source is on this processor's device and
        // stays checked out until the view is released below.
        if let Err(err) = unsafe {
            self.video
                .CreateVideoProcessorInputView(src, &self.formats, &read, Some(&mut view))
        } {
            if err.code() == windows::Win32::Foundation::E_INVALIDARG {
                self.copy_source(src)?;
                return Ok(false);
            }
            return Err(err.into());
        }
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(view.ok_or(Error::Device)?)),
            ..Default::default()
        };
        let result = self.process(dst, 0, &stream);
        drop(stream.pInputSurface.take());
        result.map(|()| true)
    }

    /// Convert the latest owned BGRA image into a newly leased NV12 slice.
    pub(crate) fn convert(&mut self, dst: &ID3D11Texture2D, slice: u32) -> Result<(), Error> {
        if !self.initialized {
            return Err(Error::Device);
        }
        self.process(dst, slice, &self.stream)
    }

    fn process(
        &self,
        dst: &ID3D11Texture2D,
        slice: u32,
        stream: &D3D11_VIDEO_PROCESSOR_STREAM,
    ) -> Result<(), Error> {
        let mut b = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the caller owns the output lease through the blit.
        // The local descriptor and returned device references do not escape.
        unsafe {
            dst.GetDesc(&mut b);
            if dst.GetDevice()? != self.device {
                return Err(Error::Device);
            }
        }
        if b.Format != DXGI_FORMAT_NV12
            || [b.Width, b.Height] != self.output
            || b.MipLevels != 1
            || slice >= b.ArraySize
        {
            return Err(Error::Size);
        }
        let write = if b.ArraySize == 1 {
            D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                ..Default::default()
            }
        } else {
            D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                        MipSlice: 0,
                        FirstArraySlice: slice,
                        ArraySize: 1,
                    },
                },
            }
        };
        let mut output = None;
        // SAFETY: checked devices, dimensions and slice. The immutable stream
        // owns the input view and has no temporal references. D3D orders GPU
        // work on this context. The output view releases on every path before
        // the caller can return its NV12 lease to the sample allocator.
        unsafe {
            self.video.CreateVideoProcessorOutputView(
                dst,
                &self.formats,
                &write,
                Some(&mut output),
            )?;
            let output = output.ok_or(Error::Device)?;
            self.context.VideoProcessorBlt(
                &self.processor,
                &output,
                0,
                std::slice::from_ref(stream),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
fn target(device: &ID3D11Device) -> Result<ID3D11Texture2D, Error> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1920,
        Height: 1080,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let mut texture = None;
    // SAFETY: one GPU-only texture, no initial pointer. First use overwrites
    // the entire output including the black border. Owner releases after blits.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
    texture.ok_or(Error::Device)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cached_fixture(device: &ID3D11Device) -> Result<Converter, Error> {
        let mut converter = Converter::new(
            device,
            SizeInt32 {
                Width: 640,
                Height: 480,
            },
            Profile::DIAGNOSTIC,
        )?;
        let texture = fixture_texture(device, D3D11_BIND_SHADER_RESOURCE)?;
        assert!(matches!(
            converter.convert(&target(device)?, 0),
            Err(Error::Device)
        ));
        converter.blit(&texture, &target(device)?, 0)?;
        Ok(converter)
    }

    fn fixture_texture(
        device: &ID3D11Device,
        bind: D3D11_BIND_FLAG,
    ) -> Result<ID3D11Texture2D, Error> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 640,
            Height: 480,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: bind.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        let pixels = vec![0xff55aa55u32; 640 * 480];
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: 640 * 4,
            SysMemSlicePitch: 0,
        };
        // SAFETY: single initialized BGRA plane with matching dimensions and pitch.
        unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture))? };
        texture.ok_or(Error::Device)
    }

    #[test]
    #[ignore = "requires a hardware D3D11 video processor"]
    fn hardware_blit_uses_one_device() -> Result<(), Error> {
        let device = crate::capture::device()?;
        let mut converter = cached_fixture(&device)?;
        let view = converter
            .stream
            .pInputSurface
            .as_ref()
            .ok_or(Error::Device)?
            .clone();
        let other = crate::capture::device()?;
        assert!(matches!(
            converter.convert(&target(&other)?, 0),
            Err(Error::Device)
        ));
        // The temporary shader-only source above has gone away. A heartbeat
        // must still work with a different output allocation on this device.
        let dst = target(&device)?;
        converter.convert(&dst, 0)?;
        assert_eq!(converter.stream.pInputSurface.as_ref(), Some(&view));
        // Even a live input view must not expose stale pixels after a bad update.
        assert!(matches!(converter.remember(&dst), Err(Error::Size)));
        assert!(matches!(converter.convert(&dst, 0), Err(Error::Device)));
        Ok(())
    }

    #[test]
    #[ignore = "requires a D3D11 processor and same-device hardware AVC"]
    fn cached_image_yields_independent_heartbeats() -> Result<(), Error> {
        use windows::Win32::Graphics::Dxgi::IDXGIDevice;

        let device = crate::capture::device()?;
        let dxgi = device.cast::<IDXGIDevice>()?;
        // SAFETY: the device and owned adapter references outlive the LUID query.
        let luid = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
        let encoder = crate::encoder::Encoder::new(&device, luid, Profile::DIAGNOSTIC)?;
        check_heartbeats(&device, crate::capture::Encoder::Media(encoder))
    }

    #[test]
    #[ignore = "generated window selects the SDR display adapter for hardware D3D12 AVC"]
    fn display_adapter_releases_the_cached_slot_for_heartbeats() -> Result<(), Error> {
        let _mta = crate::initialize()?;
        let child = crate::fixture_window::Window::silent_motion()?;
        let source = child.source()?;
        let (_capture, converter, encoder) =
            crate::capture::setup(&source, Profile::DIAGNOSTIC, true)?;
        check_heartbeats(&converter.device, encoder)
    }

    #[test]
    #[ignore = "requires the two-picture display encoder on the integrated Radeon 1638"]
    fn compact_encoder_preserves_two_gops_and_drains_pending_idr() -> Result<(), Error> {
        use crate::{avc::Avc, timing::SECOND};
        let _mta = crate::initialize()?;
        let child = crate::fixture_window::Window::silent_motion()?;
        let source = child.source()?;
        let (_capture, converter, mut encoder) =
            crate::capture::setup(&source, Profile::DIAGNOSTIC, true)?;
        assert!(converter.bgra.is_none() && converter.stream.pInputSurface.is_none());
        let mut fixture = cached_fixture(&converter.device)?;
        let mut avc = Avc::default();
        let mut scratch = Vec::new();
        let mut packet = crate::encoder::Packet::default();
        for frame in 0..=120 {
            let input = encoder.acquire()?.ok_or(Error::Device)?;
            fixture.convert(input.texture(), input.subresource())?;
            let pts = frame * SECOND / 60;
            encoder.submit(input, pts)?;
            // One output buffer. A second submit must not overwrite it.
            assert_eq!(encoder.queued(), 1);
            assert!(matches!(
                &encoder,
                crate::capture::Encoder::Display(display) if display.waiting_for_output()
            ));
            assert!(encoder.acquire()?.is_none());
            if frame == 120 {
                encoder.begin_drain()?;
            }
            let started = std::time::Instant::now();
            let ready = loop {
                if let Some(packet) = encoder.poll_into(&mut packet)? {
                    break packet;
                }
                if started.elapsed() > std::time::Duration::from_secs(2) {
                    return Err(Error::Clock);
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            };
            assert_eq!(ready.pts, pts);
            assert_eq!(encoder.queued(), 0);
            assert!(matches!(
                &encoder,
                crate::capture::Encoder::Display(display) if !display.waiting_for_output()
            ));
            assert_eq!(avc.convert(&ready.bytes, &mut scratch)?, frame % 60 == 0);
            assert!(encoder.poll_into(&mut packet)?.is_none());
            assert_eq!(encoder.drained(), frame == 120);
        }
        assert_eq!(encoder.peak(), 1);
        encoder.close().map_err(Error::from)
    }

    #[test]
    #[ignore = "requires the two-picture display encoder on the integrated Radeon 1638"]
    fn prepare_during_encode_and_cancel_with_a_pending_picture() -> Result<(), Error> {
        let _mta = crate::initialize()?;
        let child = crate::fixture_window::Window::silent_motion()?;
        let source = child.source()?;
        let (_capture, converter, mut encoder) =
            crate::capture::setup(&source, Profile::DIAGNOSTIC, true)?;
        let mut fixture = Converter::new(
            &converter.device,
            SizeInt32 {
                Width: 640,
                Height: 480,
            },
            Profile::DIAGNOSTIC,
        )?;
        let src = fixture_texture(&converter.device, D3D11_BIND_RENDER_TARGET)?;
        let mut picture = crate::capture::Picture::default();
        picture.remember(&mut encoder, &mut fixture, &src, true)?;
        let first = picture
            .input(&mut encoder, &mut fixture)?
            .ok_or(Error::Device)?;
        encoder.submit(first, 0)?;
        // Leave output deliberately unpolled, even on a fast GPU.
        assert!(encoder.acquire()?.is_none());
        picture.remember(&mut encoder, &mut fixture, &src, true)?;
        assert!(picture.prepared() && fixture.bgra.is_none());
        assert_eq!(encoder.peak(), 2);
        assert_eq!(encoder.queued(), 1);
        assert!(encoder.begin_drain().is_err());
        let started = std::time::Instant::now();
        while encoder.poll()?.is_none() {
            if started.elapsed() > std::time::Duration::from_secs(2) {
                return Err(Error::Clock);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let second = picture
            .input(&mut encoder, &mut fixture)?
            .ok_or(Error::Device)?;
        encoder.submit(second, crate::timing::SECOND / 60)?;
        let shader = fixture_texture(&converter.device, D3D11_BIND_SHADER_RESOURCE)?;
        picture.remember(&mut encoder, &mut fixture, &shader, true)?;
        assert!(!picture.prepared() && fixture.bgra.is_some());
        assert!(fixture.stream.pInputSurface.is_some());
        // Cancel without polling. Native close must retire the fence.
        encoder.close().map_err(Error::from)
    }

    #[test]
    #[ignore = "requires D3D12 hardware AVC on the high-performance adapter"]
    fn shared_inputs_survive_heartbeats_and_drain() -> Result<(), Error> {
        let _mta = crate::initialize()?;
        let device = crate::capture::device()?;
        let mut encoder = crate::encoder::display::Encoder::new(&device, Profile::DIAGNOSTIC)?;
        assert!(encoder.acquire_slot(Some(3)).is_err());
        let last = encoder.acquire_slot(Some(2))?.ok_or(Error::Device)?;
        assert_eq!(last.slot(), 2);
        drop(last);
        let unused = encoder.acquire()?.ok_or(Error::Device)?;
        assert!(encoder.acquire()?.is_none());
        assert!(encoder.begin_drain().is_err());
        drop(unused);
        check_heartbeats(&device, crate::capture::Encoder::Display(encoder))
    }

    fn check_heartbeats(
        device: &ID3D11Device,
        mut encoder: crate::capture::Encoder,
    ) -> Result<(), Error> {
        use crate::{avc::Avc, timing::SECOND};
        use std::time::{Duration, Instant};
        let mut converter = cached_fixture(device)?;
        let result = (|| {
            let mut picture = crate::capture::Picture::default();
            if matches!(encoder, crate::capture::Encoder::Display(_)) {
                let src = fixture_texture(device, D3D11_BIND_RENDER_TARGET)?;
                picture.remember(&mut encoder, &mut converter, &src, true)?;
                assert!(picture.prepared());
                // Replacing an unsubmitted direct image must release its lease.
                picture.remember(&mut encoder, &mut converter, &src, false)?;
                assert!(!picture.prepared() && encoder.has_input_credit());
                let shader = fixture_texture(device, D3D11_BIND_SHADER_RESOURCE)?;
                picture.remember(&mut encoder, &mut converter, &shader, true)?;
                assert!(!picture.prepared() && encoder.has_input_credit());
                drop(
                    picture
                        .input(&mut encoder, &mut converter)?
                        .ok_or(Error::Device)?,
                );
                picture.remember(&mut encoder, &mut converter, &src, true)?;
                assert!(picture.prepared());
                // Both temporary source textures die before the first submit.
            }
            let mut avc = Avc::default();
            let mut scratch = Vec::new();
            let mut compressed = crate::encoder::Packet::default();
            let mut reused = 0;
            let (mut sent, mut received) = (0, 0);
            let start = Instant::now();
            // Include an on-demand refresh before the first periodic one.
            let pts = |i: i64| match i {
                0 => 0,
                1 => SECOND / 4,
                _ => (i - 1) * SECOND,
            };
            while !encoder.drained() {
                if start.elapsed() > Duration::from_secs(15) {
                    return Err(Error::Clock);
                }
                loop {
                    let capacity = compressed.bytes.capacity();
                    let Some(packet) = encoder.poll_into(&mut compressed)? else {
                        break;
                    };
                    if packet.bytes.len() <= capacity {
                        assert_eq!(packet.bytes.capacity(), capacity);
                        reused += 1;
                    }
                    assert_eq!(packet.pts, pts(received));
                    assert!(avc.convert(&packet.bytes, &mut scratch)?);
                    received += 1;
                }
                if sent < 182
                    && let Some(input) = picture.input(&mut encoder, &mut converter)?
                {
                    assert!(!picture.prepared());
                    encoder.heartbeat(input, pts(sent))?;
                    sent += 1;
                    if sent == 182 {
                        encoder.begin_drain()?;
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(received, 182);
            assert!(reused > 0);
            assert!((1..=3).contains(&encoder.peak()));
            Ok(())
        })();
        result.and(encoder.close().map_err(Error::from))
    }

    #[test]
    fn recheck_source_before_allocating_live_textures() -> Result<(), Error> {
        let profile = crate::quality::Quality::Standard
            .resolve([3440, 1440])
            .ok_or(Error::Size)?;
        let mut window = SizeInt32 {
            Width: 3440,
            Height: 1440,
        };
        assert_eq!(
            fit(window, profile)?,
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 804
            }
        );
        window.Width -= 1;
        assert!(matches!(fit(window, profile), Err(Error::Size)));
        Ok(())
    }

    #[test]
    fn aspect_fit_centers_even_letterbox_and_pillarbox() -> Result<(), Error> {
        let full = SizeInt32 {
            Width: 1920,
            Height: 1080,
        };
        assert_eq!(
            fit(full, Profile::DIAGNOSTIC)?,
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080
            }
        );
        assert_eq!(
            fit(
                full,
                crate::quality::Quality::Economy
                    .resolve([1920, 1080])
                    .ok_or(Error::Size)?
            )?,
            RECT {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 720
            }
        );
        assert_eq!(
            fit(
                SizeInt32 {
                    Width: 800,
                    Height: 600
                },
                crate::quality::Quality::Economy
                    .resolve([800, 600])
                    .ok_or(Error::Size)?
            )?,
            RECT {
                left: 0,
                top: 0,
                right: 800,
                bottom: 600
            }
        );
        assert_eq!(
            fit(
                SizeInt32 {
                    Width: 800,
                    Height: 600
                },
                Profile::DIAGNOSTIC
            )?,
            RECT {
                left: 240,
                top: 0,
                right: 1680,
                bottom: 1080
            }
        );
        assert_eq!(
            fit(
                SizeInt32 {
                    Width: 1920,
                    Height: 800
                },
                Profile::DIAGNOSTIC
            )?,
            RECT {
                left: 0,
                top: 140,
                right: 1920,
                bottom: 940
            }
        );
        assert!(
            fit(
                SizeInt32 {
                    Width: 0,
                    Height: i32::MAX
                },
                Profile::DIAGNOSTIC
            )
            .is_err()
        );
        Ok(())
    }
}
