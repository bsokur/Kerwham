//! Hardware-only smoke test. Generated pixels, no WGC. Only the test directory receives media.
use crate::{Error, capture, encoder::Encoder, gpu::Converter, timing::SECOND};
use std::time::{Duration, Instant};
use windows::{
    Graphics::SizeInt32,
    Win32::Graphics::{
        Direct3D11::*,
        Dxgi::{Common::*, IDXGIDevice},
    },
    core::Interface,
};

#[test]
#[ignore = "requires a D3D11 video processor and hardware H.264 on one adapter"]
fn synthetic_video_drains_and_cancels() -> Result<(), Error> {
    let device = capture::device()?;
    let dxgi = device.cast::<IDXGIDevice>()?;
    // SAFETY: Same device for upload, conversion and encoding. The owning
    // thread keeps the device alive across all test sessions.
    let luid = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
    let dir = std::env::temp_dir().join(format!("kerwham-hardware-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let clip = dir.join("Kerwham-M0.mp4");
    for cancel in [Some(0), Some(3), Some(16), None] {
        let result = crate::writer::run(dir.clone(), |input| {
            let mut encoder = Encoder::new(&device, luid)?;
            let result = generate(&device, &mut encoder, cancel, input);
            let close = encoder.close();
            close?;
            result
        });
        if cancel.is_some() {
            assert!(matches!(result, Err(Error::Cancelled)));
            assert_eq!(std::fs::read_dir(&dir)?.count(), 0);
        } else {
            result?;
            assert!(clip.metadata()?.len() > 0);
        }
        println!("Synthetic stop OK, cancel after {cancel:?}");
    }
    std::fs::remove_file(clip)?;
    std::fs::remove_dir(dir)?;
    Ok(())
}

fn generate(
    device: &ID3D11Device,
    encoder: &mut Encoder,
    cancel: Option<i64>,
    writer: &crate::writer::Input,
) -> Result<(), Error> {
    const TOTAL: i64 = 1800;
    let mut converter = Converter::new(
        device,
        SizeInt32 {
            Width: 1920,
            Height: 1080,
        },
    )?;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1920,
        Height: 1080,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let mut texture = None;
    // SAFETY: One owned test texture, initialized in full before each blit.
    // Its immediate context is used only from this thread.
    let context = unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        device.GetImmediateContext()?
    };
    let texture = texture.ok_or(Error::Device)?;
    let mut pixels = vec![0u32; 1920 * 1080];
    let (mut submitted, mut received) = (0i64, 0i64);
    let (mut last_idr, mut peak_bytes) = (0i64, 0usize);
    let start = Instant::now();
    while !encoder.drained() {
        if cancel == Some(submitted) {
            return Err(Error::Cancelled);
        }
        if start.elapsed() > Duration::from_secs(60) {
            return Err(Error::Clock);
        }
        while let Some(packet) = encoder.poll()? {
            assert_eq!(packet.pts, received * SECOND / 60);
            let idr = packet
                .bytes
                .windows(4)
                .any(|s| matches!(s,[0,0,1,n] if n&31==5));
            assert!(received != 0 || idr);
            assert!(packet.pts - last_idr <= 2 * SECOND);
            if idr {
                last_idr = packet.pts;
                println!("Synthetic IDR at frame {received}, PTS {}", packet.pts);
            }
            received += 1;
            peak_bytes = peak_bytes.max(packet.bytes.len());
            writer.push(packet)?;
        }
        if submitted < TOTAL
            && let Some(input) = encoder.acquire()?
        {
            // A changing gray value for each generated frame.
            let gray = u8::try_from(48 + submitted % 160).map_err(|_| Error::Size)?;
            pixels.fill(u32::from_le_bytes([gray, gray, gray, 255]));
            // SAFETY: The synchronous upload reads exactly the initialized
            // BGRA plane at a pitch of 1920 * 4 bytes. No CPU readback.
            unsafe {
                context.UpdateSubresource(&texture, 0, None, pixels.as_ptr().cast(), 1920 * 4, 0);
            }
            converter.blit(&texture, input.texture(), input.subresource())?;
            encoder.submit(input, submitted * SECOND / 60)?;
            submitted += 1;
            if submitted == TOTAL {
                encoder.begin_drain()?;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(submitted, TOTAL);
    assert_eq!(received, submitted);
    assert!((1..=3).contains(&encoder.peak()));
    println!(
        "Synthetic frames={received} peak NV12={} largest AU={peak_bytes}",
        encoder.peak()
    );
    Ok(())
}
