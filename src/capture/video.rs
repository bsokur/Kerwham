//! The capture owner keeps its encoder and input leases on the same MTA.
//! A lease can only be submitted to the backend that issued it.

use crate::encoder::{self, Error, Packet, display};
#[cfg(test)]
use windows::Win32::Media::MediaFoundation::IMFSample;
use windows::{Win32::Graphics::Direct3D11::ID3D11Texture2D, core::GUID};

pub(crate) enum Encoder {
    Media(encoder::Encoder),
    Display(display::Encoder),
}

pub(crate) enum Input {
    Media(encoder::Input),
    Display(display::Input),
}

impl Input {
    pub(crate) fn texture(&self) -> &ID3D11Texture2D {
        match self {
            Self::Media(input) => input.texture(),
            Self::Display(input) => input.texture(),
        }
    }

    pub(crate) fn subresource(&self) -> u32 {
        match self {
            Self::Media(input) => input.subresource(),
            Self::Display(input) => input.subresource(),
        }
    }
}

impl Encoder {
    pub(crate) fn clsid(&self) -> Option<GUID> {
        match self {
            Self::Media(encoder) => Some(encoder.clsid),
            Self::Display(_) => None,
        }
    }

    pub(crate) fn queued(&self) -> usize {
        match self {
            Self::Media(encoder) => encoder.queued(),
            Self::Display(encoder) => encoder.queued(),
        }
    }

    pub(crate) fn peak(&self) -> u32 {
        match self {
            Self::Media(encoder) => encoder.peak(),
            Self::Display(encoder) => encoder.peak(),
        }
    }

    pub(crate) fn has_input_credit(&self) -> bool {
        match self {
            Self::Media(encoder) => encoder.has_input_credit(),
            Self::Display(encoder) => encoder.has_input_credit(),
        }
    }

    pub(crate) fn acquire(&mut self) -> Result<Option<Input>, Error> {
        match self {
            Self::Media(encoder) => Ok(encoder.acquire()?.map(Input::Media)),
            Self::Display(encoder) => Ok(encoder.acquire()?.map(Input::Display)),
        }
    }

    pub(crate) fn submit(&mut self, input: Input, pts: i64) -> Result<(), Error> {
        match (self, input) {
            (Self::Media(encoder), Input::Media(input)) => encoder.submit(input, pts),
            (Self::Display(encoder), Input::Display(input)) => encoder.submit(input, pts),
            _ => Err(Error::Invalid("Input lease belongs to a different backend")),
        }
    }

    pub(crate) fn heartbeat(&mut self, input: Input, pts: i64) -> Result<(), Error> {
        match (self, input) {
            (Self::Media(encoder), Input::Media(input)) => encoder.heartbeat(input, pts),
            (Self::Display(encoder), Input::Display(input)) => encoder.heartbeat(input, pts),
            _ => Err(Error::Invalid("Input lease belongs to a different backend")),
        }
    }

    pub(crate) fn poll(&mut self) -> Result<Option<Packet>, Error> {
        match self {
            Self::Media(encoder) => encoder.poll(),
            Self::Display(encoder) => encoder.poll(),
        }
    }

    pub(crate) fn poll_into<'a>(
        &mut self,
        packet: &'a mut Packet,
    ) -> Result<Option<&'a mut Packet>, Error> {
        match self {
            Self::Media(encoder) => encoder.poll_into(packet),
            Self::Display(encoder) => encoder.poll_into(packet),
        }
    }

    pub(crate) fn begin_drain(&mut self) -> Result<(), Error> {
        match self {
            Self::Media(encoder) => encoder.begin_drain(),
            Self::Display(encoder) => encoder.begin_drain(),
        }
    }

    pub(crate) fn drained(&self) -> bool {
        match self {
            Self::Media(encoder) => encoder.drained(),
            Self::Display(encoder) => encoder.drained(),
        }
    }

    pub(crate) fn close(self) -> Result<(), Error> {
        match self {
            Self::Media(encoder) => encoder.close(),
            Self::Display(encoder) => encoder.close(),
        }
    }

    #[cfg(test)]
    pub(crate) fn leased(&self) -> Result<u32, Error> {
        match self {
            Self::Media(encoder) => encoder.leased(),
            Self::Display(_) => Err(Error::Unsupported("Lease sampling requires the MF pool")),
        }
    }

    #[cfg(test)]
    pub(crate) fn hold_free_slots(&self) -> Result<Vec<IMFSample>, Error> {
        match self {
            Self::Media(encoder) => encoder.hold_free_slots(),
            Self::Display(_) => Err(Error::Unsupported("Slot injection requires the MF pool")),
        }
    }
}

/// The most recent valid image is either the converter's BGRA snapshot or
/// one of the three display encoder slots. The initial input lease can span
/// a scheduled presentation wait. No capture frame or input view escapes.
#[derive(Default)]
pub(crate) enum Picture {
    #[default]
    Bgra,
    Display {
        slot: u32,
        prepared: Option<display::Input>,
    },
}

impl Picture {
    pub(crate) fn prepared(&self) -> bool {
        matches!(
            self,
            Self::Display {
                prepared: Some(_),
                ..
            }
        )
    }

    pub(crate) fn remember(
        &mut self,
        encoder: &mut Encoder,
        converter: &mut crate::gpu::Converter,
        texture: &ID3D11Texture2D,
        eligible: bool,
    ) -> Result<(), crate::Error> {
        *self = Self::Bgra;
        if eligible
            && let Encoder::Display(display) = encoder
            && let Some(input) = display.prepare_picture()?
        {
            if converter.direct_or_remember(texture, input.texture())? {
                *self = Self::Display {
                    slot: input.slot(),
                    prepared: Some(input),
                };
            }
            return Ok(());
        }
        // Preserve a paced image for a future heartbeat even if no encoder
        // input was available.
        converter.remember(texture)
    }

    pub(crate) fn input(
        &mut self,
        encoder: &mut Encoder,
        converter: &mut crate::gpu::Converter,
    ) -> Result<Option<Input>, crate::Error> {
        match self {
            Self::Bgra => {
                let Some(input) = encoder.acquire()? else {
                    return Ok(None);
                };
                converter.convert(input.texture(), input.subresource())?;
                Ok(Some(input))
            }
            Self::Display { slot, prepared } => {
                if let Some(input) = prepared.take() {
                    return Ok(Some(Input::Display(input)));
                }
                // The slot is immutable until FFmpeg and its fence both
                // release it. A different slot could contain an older frame.
                let Encoder::Display(display) = encoder else {
                    return Err(crate::Error::Device);
                };
                Ok(display.acquire_slot(Some(*slot))?.map(Input::Display))
            }
        }
    }
}
