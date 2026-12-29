//! One MTA owns the display encoder and at most one unsubmitted texture.
//! A pending picture is charged until its Annex B output is checked.
use super::{Error, MAX_AU, Packet, Profile, Result, SLOTS, State, force_keyframe, validate_time};
use std::{
    collections::VecDeque,
    ffi::c_void,
    ptr::{self, NonNull},
    rc::Rc,
};
use windows::{
    Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D},
    core::Interface,
};

unsafe extern "C" {
    fn kw_display_open(
        device: *mut c_void,
        width: u32,
        height: u32,
        fps: u32,
        mbps: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn kw_display_compact(enc: *mut c_void) -> i32;
    fn kw_display_acquire(
        enc: *mut c_void,
        requested: u32,
        slot: *mut u32,
        texture: *mut *mut c_void,
    ) -> i32;
    fn kw_display_submit(enc: *mut c_void, slot: u32, pts: i64, idr: i32) -> i32;
    fn kw_display_poll(
        enc: *mut c_void,
        data: *mut *const u8,
        len: *mut u32,
        pts: *mut i64,
        dts: *mut i64,
    ) -> i32;
    fn kw_display_drain(enc: *mut c_void) -> i32;
    fn kw_display_close(enc: *mut c_void);
}

struct Native(NonNull<c_void>);

impl Drop for Native {
    fn drop(&mut self) {
        // SAFETY: the last same-thread Rc consumes the sole native handle.
        // Native close retires its work even when cancellation bypassed drain.
        unsafe { kw_display_close(self.0.as_ptr()) };
    }
}

pub(crate) struct Input {
    // Release the independent COM reference before the final native owner.
    texture: ID3D11Texture2D,
    slot: u32,
    owner: Rc<Native>,
}

impl Input {
    pub(crate) fn slot(&self) -> u32 {
        self.slot
    }

    pub(crate) fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    pub(crate) fn subresource(&self) -> u32 {
        0
    }
}

pub(crate) struct Encoder {
    owner: Rc<Native>,
    compact: bool,
    pending: VecDeque<(i64, bool)>,
    last: Option<i64>,
    peak: u32,
    state: State,
}

impl Encoder {
    pub(crate) fn new(device: &ID3D11Device, quality: Profile) -> Result<Self> {
        let [width, height] = quality.size().map(u32::from);
        let mut raw = ptr::null_mut();
        // SAFETY: open borrows this MTA's live device, retaining its own COM
        // reference if needed. Only success transfers a handle to our output.
        let status = unsafe {
            kw_display_open(
                device.as_raw(),
                width,
                height,
                quality.fps(),
                quality.mbps(),
                &mut raw,
            )
        };
        if status != 0 {
            return Err(Error::DisplayGpu("open", status));
        }
        let native = Native(NonNull::new(raw).ok_or(Error::Invalid("Null display encoder"))?);
        Ok(Self {
            // SAFETY: open returned a live encoder on this MTA. The backend
            // cannot change during the lifetime of this generation.
            compact: unsafe { kw_display_compact(native.0.as_ptr()) != 0 },
            owner: Rc::new(native),
            pending: VecDeque::with_capacity(SLOTS as usize),
            last: None,
            peak: 0,
            state: State::Encoding,
        })
    }

    pub(crate) fn queued(&self) -> usize {
        self.pending.len()
    }

    /// Conservative peak including checked-out and submitted pictures.
    pub(crate) fn peak(&self) -> u32 {
        self.peak
    }

    pub(crate) fn has_input_credit(&self) -> bool {
        self.state == State::Encoding
            && Rc::strong_count(&self.owner) == 1
            && self.queued() < SLOTS as usize
    }

    pub(crate) fn acquire(&mut self) -> Result<Option<Input>> {
        self.acquire_slot(None)
    }

    /// Heartbeats can reuse a converted image only after the exact slot is
    /// released by the encoder and its GPU completion fence has advanced.
    pub(crate) fn acquire_slot(&mut self, requested: Option<u32>) -> Result<Option<Input>> {
        if self.waiting_for_output() {
            return Ok(None);
        }
        self.take_slot(requested)
    }

    pub(crate) fn waiting_for_output(&self) -> bool {
        self.compact && !self.pending.is_empty()
    }

    /// Only the live pump can prepare the next conversion ahead of the
    /// current encode. The slot still has to pass its own fence checks.
    pub(crate) fn prepare_picture(&mut self) -> Result<Option<Input>> {
        self.take_slot(None)
    }

    fn take_slot(&mut self, requested: Option<u32>) -> Result<Option<Input>> {
        if requested.is_some_and(|i| i >= SLOTS) {
            return Err(Error::Invalid("Invalid display cache index"));
        }
        if self.state != State::Encoding {
            return Err(Error::Invalid("Acquisition after end of stream"));
        }
        if !self.has_input_credit() {
            return Ok(None);
        }
        let mut slot = u32::MAX;
        let mut raw = ptr::null_mut();
        // SAFETY: one live MTA owner and exclusive scratch outputs. Only
        // readiness transfers an AddRef. No native slot is reserved until submit.
        match unsafe {
            kw_display_acquire(
                self.owner.0.as_ptr(),
                requested.unwrap_or(SLOTS),
                &mut slot,
                &mut raw,
            )
        } {
            0 => return Ok(None),
            1 if !raw.is_null() => {}
            code if code < 0 => return Err(Error::DisplayGpu("input", code)),
            _ => return Err(Error::Invalid("Display NV12 acquisition failed")),
        }
        // SAFETY: exactly one transferred ID3D11Texture2D reference, including
        // when slot validation fails and this local immediately releases it.
        let texture = unsafe { ID3D11Texture2D::from_raw(raw) };
        if slot >= SLOTS || requested.is_some_and(|i| i != slot) {
            return Err(Error::Invalid("Invalid display texture slot"));
        }
        self.peak = self.peak.max(self.queued() as u32 + 1);
        Ok(Some(Input {
            texture,
            slot,
            owner: Rc::clone(&self.owner),
        }))
    }

    pub(crate) fn submit(&mut self, input: Input, pts: i64) -> Result<()> {
        self.submit_frame(input, pts, false)
    }

    pub(crate) fn heartbeat(&mut self, input: Input, pts: i64) -> Result<()> {
        self.submit_frame(input, pts, true)
    }

    fn submit_frame(&mut self, input: Input, pts: i64, heartbeat: bool) -> Result<()> {
        if self.state != State::Encoding
            || !Rc::ptr_eq(&self.owner, &input.owner)
            || self.queued() >= SLOTS as usize
        {
            return Err(Error::Invalid("Invalid display credit or stale input"));
        }
        let idr = force_keyframe(self.last, pts)? || heartbeat;
        // SAFETY: the unique, non-cloneable input belongs to this owner and
        // lives through submission. Native code owns all asynchronous references.
        let status =
            unsafe { kw_display_submit(self.owner.0.as_ptr(), input.slot, pts, i32::from(idr)) };
        if status != 0 {
            return Err(Error::DisplayGpu("submit", status));
        }
        self.pending.push_back((pts, idr));
        self.last = Some(pts);
        Ok(())
    }

    pub(crate) fn poll(&mut self) -> Result<Option<Packet>> {
        let mut packet = Packet::default();
        let ready = self.poll_into(&mut packet)?.is_some();
        Ok(ready.then_some(packet))
    }

    pub(crate) fn poll_into<'a>(
        &mut self,
        packet: &'a mut Packet,
    ) -> Result<Option<&'a mut Packet>> {
        // The compact backend can produce exactly one packet per submission.
        // An idle poll cannot return a packet. Drain must still observe native
        // EOF, including the poll immediately after the last packet.
        if self.drained()
            || (self.compact && self.state == State::Encoding && self.pending.is_empty())
        {
            return Ok(None);
        }
        let mut data = ptr::null();
        let (mut len, mut pts, mut dts) = (0, -1, -1);
        // SAFETY: only this thread calls the live encoder. All four outputs
        // are separate initialized locals valid through this synchronous call.
        match unsafe {
            kw_display_poll(
                self.owner.0.as_ptr(),
                &mut data,
                &mut len,
                &mut pts,
                &mut dts,
            )
        } {
            0 => return Ok(None),
            1 if !data.is_null() && (1..=MAX_AU).contains(&len) => {}
            2 if self.state == State::Draining && self.pending.is_empty() => {
                self.state = State::Complete;
                return Ok(None);
            }
            2 => return Err(Error::Invalid("Unexpected drain or missing output")),
            code if code < 0 => return Err(Error::DisplayGpu("output", code)),
            _ => return Err(Error::Invalid("Invalid display H.264 output")),
        }
        let &(expected, idr) = self
            .pending
            .front()
            .ok_or(Error::Invalid("Unsolicited output"))?;
        validate_time(expected, pts, Some(dts))?;
        // SAFETY: ready yields one initialized contiguous access unit whose
        // checked length fits isize. Copy before any further native access.
        let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
        if idr {
            check_refresh(bytes, pts == 0)?;
        }
        packet.bytes.clear();
        packet
            .bytes
            .try_reserve_exact(bytes.len())
            .map_err(|_| Error::Invalid("Display packet allocation failed"))?;
        packet.bytes.extend_from_slice(bytes);
        packet.pts = pts;
        self.pending.pop_front();
        Ok(Some(packet))
    }

    pub(crate) fn begin_drain(&mut self) -> Result<()> {
        if self.state != State::Encoding || Rc::strong_count(&self.owner) != 1 {
            return Err(Error::Invalid("Duplicate drain or unsubmitted input"));
        }
        // SAFETY: exclusive MTA access. No unsubmitted texture remains and
        // successful drain disables all subsequent submissions.
        let status = unsafe { kw_display_drain(self.owner.0.as_ptr()) };
        if status != 0 {
            return Err(Error::DisplayGpu("drain", status));
        }
        self.state = State::Draining;
        Ok(())
    }

    pub(crate) fn drained(&self) -> bool {
        self.state == State::Complete
    }

    pub(crate) fn close(self) -> Result<()> {
        if Rc::strong_count(&self.owner) != 1 {
            return Err(Error::Invalid("Unsubmitted input during stop"));
        }
        drop(self);
        Ok(())
    }
}

// Inspect only the refresh prefix. Avc::convert validates the full access
// unit, including matching VCL kinds and immutable SPS/PPS, before admission.
fn check_refresh(bytes: &[u8], first: bool) -> Result<()> {
    let (mut sps, mut pps) = (false, false);
    for prefix in bytes.windows(5) {
        if let [0, 0, 1, nal, _] = prefix {
            if nal & 0x80 != 0 {
                break;
            }
            match nal & 31 {
                7 => sps = true,
                8 => pps = sps,
                5 if !first || pps => return Ok(()),
                6 | 9 | 12 => {}
                _ => break,
            }
        }
    }
    Err(Error::Invalid("Missing display IDR or initial SPS/PPS"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_refresh_needs_in_band_configuration_before_vcl() -> Result<()> {
        let idr = [0, 0, 1, 0x65, 0x80];
        check_refresh(&idr, false)?;
        assert!(check_refresh(&idr, true).is_err());
        let mut unit = vec![0, 0, 0, 1, 0x67, 100, 0, 42, 0, 0, 1, 0x68, 0xc0];
        unit.extend_from_slice(&idr);
        check_refresh(&unit, true)?;
        assert!(check_refresh(&[idr.as_slice(), &unit].concat(), true).is_err());
        Ok(())
    }

    #[test]
    fn invalid_or_predicted_refresh_is_rejected() {
        for nal in [0x41, 0xe5, 0x06, 0x09] {
            assert!(check_refresh(&[0, 0, 1, nal, 0x80], false).is_err());
        }
        assert!(check_refresh(&[0, 0, 1, 0x65], false).is_err());
        assert!(check_refresh(&[0, 0, 1, 0x41, 0x20, 0, 0, 1, 0x65, 0x80], false).is_err());
    }
}
