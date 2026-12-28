//! One shared-mode render stream on its own COM thread. No callback or
//! application-owned storage survives a submission.
use super::{QUEUE, RATE};
use crate::{Error, Result};
use windows::Win32::{Media::Audio::*, System::Com::*};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after successful CoInitializeEx on this worker.
        unsafe { CoUninitialize() };
    }
}

pub(super) struct Output {
    render: IAudioRenderClient,
    client: IAudioClient,
    capacity: usize,
    started: bool,
    // Declaration order releases render, then client, before leaving COM.
    _apartment: Apartment,
}

impl Output {
    pub(super) fn open() -> Result<Self> {
        // SAFETY: dedicated worker. Each successful init gets a matching
        // thread-local guard, including all early returns below.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let apartment = Apartment;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // SAFETY: all COM interfaces are created, used and released on this
        // worker. The fixed-size PCM format is borrowed only by Initialize.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let client: IAudioClient = device.Activate(CLSCTX_INPROC_SERVER, None)?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                400_000,
                0,
                &format,
                None,
            )?;
            let capacity = (client.GetBufferSize()? as usize).min(QUEUE);
            if capacity == 0 {
                return Err(Error::Invalid("Audio output buffer unavailable."));
            }
            Ok(Self {
                render: client.GetService()?,
                client,
                capacity,
                started: false,
                _apartment: apartment,
            })
        }
    }

    pub(super) fn capacity(&self) -> usize {
        self.capacity
    }

    pub(super) fn padding(&self) -> Result<usize> {
        // SAFETY: initialized shared-mode client, no buffer outstanding.
        Ok(unsafe { self.client.GetCurrentPadding()? } as usize)
    }

    pub(super) fn write(&mut self, frames: &[[i16; 2]]) -> Result<()> {
        if frames.is_empty() || frames.len() > self.capacity {
            return Err(Error::Worker);
        }
        let count = frames.len() as u32;
        let bytes = size_of_val(frames);
        // SAFETY: GetBuffer grants exclusive access to count nonzero stereo
        // frames of four bytes each. The local slice is disjoint. No fallible
        // or panicking work intervenes before matching ReleaseBuffer here.
        unsafe {
            let target = self.render.GetBuffer(count)?;
            std::ptr::copy_nonoverlapping(frames.as_ptr().cast(), target, bytes);
            self.render.ReleaseBuffer(count, 0)?;
            if !self.started {
                self.client.Start()?;
                self.started = true;
            }
        }
        Ok(())
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if self.started {
            // SAFETY: the owning worker is retiring a started client with
            // no pending buffer access. Releasing the interfaces closes it.
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }
}
