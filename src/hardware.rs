//! Hardware-only video fixture. Upload only synthetic pixels, never read back a capture surface.
use crate::{
    Error, capture,
    encoder::{Encoder, Packet},
    gpu::Converter,
    quality::{Profile, Quality},
    timing::SECOND,
};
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
    let dir = std::env::temp_dir().join(format!("kerwham-hardware-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let clip = dir.join("Kerwham-M0.mp4");
    for cancel in [Some(0), Some(3), Some(16), None] {
        let result = crate::writer::run(dir.clone(), |input| {
            synthetic(cancel, |packet| input.push(packet))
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

/// Produce one bounded session in presentation order. No device or texture
/// escapes the encoder owner. The sink receives only owned Annex B packets.
pub(crate) fn synthetic(
    cancel: Option<i64>,
    sink: impl FnMut(Packet) -> Result<(), Error>,
) -> Result<(), Error> {
    synthetic_profile(Quality::Standard, [1920, 1080], 30, cancel, sink)
}

pub(crate) fn synthetic_profile(
    quality: Quality,
    source: [u32; 2],
    seconds: u8,
    cancel: Option<i64>,
    sink: impl FnMut(Packet) -> Result<(), Error>,
) -> Result<(), Error> {
    // The synthetic tile and sync flash require at least a 720p canvas.
    if !(1280..=3840).contains(&source[0]) || !(720..=2160).contains(&source[1]) {
        return Err(Error::Size);
    }
    let profile = quality.resolve(source).ok_or(Error::Size)?;
    let device = capture::device()?;
    let dxgi = device.cast::<IDXGIDevice>()?;
    // SAFETY: Same device for upload, conversion and encoding. The owning
    // thread keeps the device alive across all test sessions.
    let luid = unsafe { dxgi.GetAdapter()?.GetDesc()?.AdapterLuid };
    let mut encoder = Encoder::new(&device, luid, profile)?;
    let result = generate(
        &device,
        &mut encoder,
        profile,
        source,
        seconds,
        cancel,
        sink,
    );
    let closed = encoder.close().map_err(Error::from);
    if result.is_err() && closed.is_err() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "Synthetic encoder cleanup failed");
    }
    result.and(closed)
}

fn draw(pixels: &mut [u32], width: usize, frame: usize) {
    // One moving tile and a separate 100 ms sync flash every five seconds.
    let x = (frame * 7) % (width - 160);
    let y = 240 + (frame * 3) % (pixels.len() / width - 420);
    pixels.fill(0xff182030);
    for row in pixels.chunks_exact_mut(width).skip(y).take(160) {
        row[x..x + 160].fill(0xff40c090);
    }
    if (60..66).contains(&(frame % 300)) {
        for row in pixels.chunks_exact_mut(width).take(128) {
            row[..128].fill(0xffffffff);
        }
    }
}

fn generate(
    device: &ID3D11Device,
    encoder: &mut Encoder,
    profile: Profile,
    [width, height]: [u32; 2],
    seconds: u8,
    cancel: Option<i64>,
    mut sink: impl FnMut(Packet) -> Result<(), Error>,
) -> Result<(), Error> {
    let fps = i64::from(profile.fps());
    let total = i64::from(seconds) * fps;
    let mut converter = Converter::new(
        device,
        SizeInt32 {
            Width: width as i32,
            Height: height as i32,
        },
        profile,
    )?;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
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
    let mut pixels = vec![0u32; (width * height) as usize];
    let (mut submitted, mut received) = (0i64, 0i64);
    let (mut last_idr, mut peak_bytes) = (0i64, 0usize);
    let start = Instant::now();
    while !encoder.drained() {
        if crate::stop::cancelled() || cancel == Some(submitted) {
            return Err(Error::Cancelled);
        }
        if start.elapsed() > Duration::from_secs(60) {
            return Err(Error::Clock);
        }
        while let Some(packet) = encoder.poll()? {
            if received >= total || packet.pts != received * SECOND / fps {
                return Err(Error::Clock);
            }
            let idr = packet
                .bytes
                .windows(4)
                .any(|s| matches!(s,[0,0,1,n] if n&31==5));
            if (received == 0 && !idr) || packet.pts - last_idr > 2 * SECOND {
                return Err(Error::Avc);
            }
            if idr {
                last_idr = packet.pts;
                #[cfg(test)]
                println!("Synthetic IDR at frame {received}, PTS {}", packet.pts);
            }
            received += 1;
            peak_bytes = peak_bytes.max(packet.bytes.len());
            sink(packet)?;
        }
        if submitted < total
            && let Some(input) = encoder.acquire()?
        {
            draw(&mut pixels, width as usize, (submitted * 60 / fps) as usize);
            // SAFETY: The synchronous upload reads exactly the initialized
            // BGRA plane at a pitch of width * 4 bytes. The checked source
            // bounds cover both the texture and pixel buffer. No CPU readback.
            unsafe {
                context.UpdateSubresource(&texture, 0, None, pixels.as_ptr().cast(), width * 4, 0);
            }
            converter.blit(&texture, input.texture(), input.subresource())?;
            encoder.submit(input, submitted * SECOND / fps)?;
            submitted += 1;
            if submitted == total {
                encoder.begin_drain()?;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if submitted != total || received != total || !(1..=3).contains(&encoder.peak()) {
        return Err(Error::Clock);
    }
    println!(
        "Synthetic frames={received} peak NV12={} largest AU={peak_bytes}",
        encoder.peak()
    );
    Ok(())
}
