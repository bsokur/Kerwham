//! Inspect the AVC prefix fields needed for replay, without decoding pixels.
//! The encoder adapter supplies one complete access unit per bounded sample,
//! four-byte NAL lengths and the single SPS/PPS pair produced by M0.

struct Parameters<'a> {
    sps: &'a [u8],
    pps: &'a [u8],
    pps_id: u32,
}

// Read unsigned Exp-Golomb fields from just the required RBSP prefix.
// Skip emulation prevention bytes lazily. No supported identifier or
// macroblock address needs more than 16 leading zero bits.
fn fields(bytes: &[u8]) -> impl FnMut() -> Option<u32> {
    let mut zeros = 0;
    let mut bits = bytes
        .iter()
        .copied()
        .filter(move |&byte| {
            let escape = zeros == 2 && byte == 3;
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            !escape
        })
        .flat_map(|byte| (0..8).rev().map(move |shift| (byte >> shift) & 1));
    move || {
        let mut width = 0;
        while bits.next()? == 0 {
            width += 1;
            if width > 16 {
                return None;
            }
        }
        let mut code = 1;
        for _ in 0..width {
            code = (code << 1) | u32::from(bits.next()?);
        }
        Some(code - 1)
    }
}

fn parameter(bytes: &[u8], kind: u8) -> Option<(&[u8], &[u8])> {
    let (len, bytes) = bytes.split_first_chunk::<2>()?;
    let (nal, rest) = bytes.split_at_checked(usize::from(u16::from_be_bytes(*len)))?;
    let header = *nal.first()?;
    (header & 0x9f == kind && header & 0x60 != 0).then_some((nal, rest))
}

fn parameters(avcc: &[u8]) -> Option<Parameters<'_>> {
    let [1, profile, compatibility, level, 255, 225, rest @ ..] = avcc else {
        return None;
    };
    let (sps, rest) = parameter(rest, 7)?;
    let (pps, tail) = parameter(rest.strip_prefix(&[1])?, 8)?;
    if !tail.is_empty() || sps.get(1..4)? != [*profile, *compatibility, *level] {
        return None;
    }
    let sps_id = fields(&sps[4..])()?;
    let mut ids = fields(&pps[1..]);
    let pps_id = ids()?;
    (sps_id <= 31 && pps_id <= 255 && ids()? == sps_id).then_some(Parameters { sps, pps, pps_id })
}

/// Accept a single linked SPS/PPS pair with the advertised profile and level.
pub(crate) fn valid_config(avcc: &[u8]) -> bool {
    parameters(avcc).is_some()
}

/// Classify a sample by its slices. A keyframe flag alone cannot start a group.
/// Return absence for a malformed prefix, changed configuration or unsupported
/// picture type. Full slice syntax and decode remain the media adapter's checks.
pub(crate) fn inspect(avcc: &[u8], mut sample: &[u8]) -> Option<bool> {
    let config = parameters(avcc)?;
    let mut idr = None;
    while !sample.is_empty() {
        let (len, data) = sample.split_first_chunk::<4>()?;
        let (nal, rest) = data.split_at_checked(usize::try_from(u32::from_be_bytes(*len)).ok()?)?;
        sample = rest;
        let (&header, body) = nal.split_first()?;
        if header & 0x80 != 0 || body.is_empty() {
            return None;
        }
        match header & 31 {
            kind @ (1 | 5) => {
                let mut read = fields(body);
                let first_mb = read()?;
                let slice = read()?;
                let refresh = kind == 5;
                if (first_mb == 0) != idr.is_none()
                    || read()? != config.pps_id
                    || !matches!(slice, 0 | 2 | 5 | 7)
                    || (refresh && (header & 0x60 == 0 || !matches!(slice, 2 | 7)))
                    || idr.is_some_and(|prior| prior != refresh)
                {
                    return None;
                }
                idr = Some(refresh);
            }
            7 if idr.is_none() && nal == config.sps => {}
            8 if idr.is_none() && nal == config.pps => {}
            6 | 9 if idr.is_none() => {}
            10..=12 if idr.is_some() => {}
            _ => return None,
        }
    }
    idr
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic prefixes carry just the fields the index reads.
    const AVC: [u8; 18] = [
        1, 100, 0, 42, 255, 225, 0, 5, 103, 100, 0, 42, 128, 1, 0, 2, 104, 192,
    ];
    const IDR: [u8; 6] = [0, 0, 0, 2, 0x65, 0xb8];
    const P: [u8; 6] = [0, 0, 0, 2, 0x41, 0xe0];

    #[test]
    fn independent_starts_require_slices_and_matching_parameter_ids() {
        assert!(valid_config(&AVC));
        assert_eq!(inspect(&AVC, &IDR), Some(true));
        assert_eq!(inspect(&AVC, &P), Some(false));
        let mut other = AVC;
        other[12] = 0x40; // SPS 1, PPS still refers to SPS 0.
        assert!(!valid_config(&other));
        other[17] = 0x48; // PPS 1 refers to SPS 1.
        assert!(valid_config(&other));
        assert_eq!(inspect(&other, &IDR), None);
        assert_eq!(inspect(&other, &[0, 0, 0, 2, 0x65, 0xb4]), Some(true));
        other[3] ^= 1;
        assert!(!valid_config(&other));
    }

    #[test]
    fn reject_changed_sets_mixed_slices_and_reordering() {
        let mut pair = [0, 0, 0, 5, 103, 100, 0, 42, 128, 0, 0, 0, 2, 104, 192];
        assert_eq!(inspect(&AVC, &pair), None);
        assert_eq!(inspect(&AVC, &[&pair[..], &IDR].concat()), Some(true));
        pair[8] ^= 1;
        assert_eq!(inspect(&AVC, &[&pair[..], &IDR].concat()), None);
        let second = [0, 0, 0, 2, 0x65, 0x4e];
        assert_eq!(inspect(&AVC, &[IDR, second].concat()), Some(true));
        assert_eq!(inspect(&AVC, &[P, second].concat()), None);
        assert_eq!(inspect(&AVC, &[IDR, IDR].concat()), None);
        for bad in [
            second,
            [0, 0, 0, 2, 0x41, 0xa8], // B slice
            [0, 0, 0, 2, 0xe5, 0xb8], // forbidden bit
            [0, 0, 0, 2, 0x05, 0xb8], // IDR without reference priority
            [0, 0, 0, 2, 0x65, 0],
            [255, 255, 255, 255, 0x65, 0xb8],
        ] {
            assert_eq!(inspect(&AVC, &bad), None);
        }
    }

    #[test]
    fn reject_truncated_config_and_sample_and_all_overlong_prefixes() {
        for end in 0..AVC.len() {
            assert!(!valid_config(&AVC[..end]));
        }
        for end in 0..IDR.len() {
            assert_eq!(inspect(&AVC, &IDR[..end]), None);
        }
        for n in 3..=250 {
            let mut packet = [0; 256];
            packet[3] = n;
            packet[4] = 0x65;
            packet[3 + usize::from(n)] = 1;
            assert_eq!(inspect(&AVC, &packet[..4 + usize::from(n)]), None);
        }
    }
}
