//! A saved quality choice is a ceiling. Resolve one immutable output profile
//! from the window before starting replay, video conversion or the encoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Resolution {
    Native,
    P720,
    P1080,
    P1440,
    P2160,
}

impl Resolution {
    pub(crate) const ALL: [Self; 5] = [
        Self::Native,
        Self::P720,
        Self::P1080,
        Self::P1440,
        Self::P2160,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Native => "Native",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
            Self::P1440 => "1440p",
            Self::P2160 => "4K",
        }
    }

    fn bounds(self) -> [u16; 2] {
        match self {
            Self::Native | Self::P2160 => [3840, 2160],
            Self::P720 => [1280, 720],
            Self::P1080 => [1920, 1080],
            Self::P1440 => [2560, 1440],
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Bitrate {
    Auto,
    Manual(u32),
}

impl Bitrate {
    fn target(self, [width, height]: [u16; 2], fps: u32) -> u32 {
        if let Self::Manual(rate) = self {
            return rate;
        }
        // Interpolate by output pixel count, including ultrawide and portrait
        // windows. The last anchor bounds every supported profile.
        let pixels = u32::from(width) * u32::from(height);
        let mut previous = (0, 0);
        for (area, slow, fast) in [
            (1280 * 720, 4, 6),
            (1920 * 1080, 6, 10),
            (2560 * 1440, 12, 18),
            (3840 * 2160, 30, 45),
        ] {
            let rate = if fps == 30 { slow } else { fast };
            let (base, low) = previous;
            if pixels <= area {
                let span = area - base;
                return (low + ((pixels - base) * (rate - low) + span / 2) / span).max(1);
            }
            previous = (area, rate);
        }
        previous.1
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Quality {
    #[default]
    Standard,
    Economy,
    Custom {
        resolution: Resolution,
        fps: u32,
        bitrate: Bitrate,
    },
}

impl Quality {
    pub(crate) fn resolution(self) -> Resolution {
        match self {
            Self::Standard => Resolution::P1080,
            Self::Economy => Resolution::P720,
            Self::Custom { resolution, .. } => resolution,
        }
    }

    pub(crate) fn fps(self) -> u32 {
        match self {
            Self::Standard => 60,
            Self::Economy => 30,
            Self::Custom { fps, .. } => fps,
        }
    }

    pub(crate) fn bitrate(self) -> Bitrate {
        match self {
            Self::Standard | Self::Economy => Bitrate::Auto,
            Self::Custom { bitrate, .. } => bitrate,
        }
    }

    /// Target at the largest possible output, used only before selection.
    pub(crate) fn mbps(self) -> u32 {
        self.bitrate().target(self.size(), self.fps())
    }

    pub(crate) fn valid(self) -> bool {
        matches!(self.fps(), 30 | 60)
            && (1..=u32::from(kerwham::Policy::MAX_VIDEO_MBPS)).contains(&self.mbps())
    }

    pub(crate) fn size(self) -> [u16; 2] {
        self.resolution().bounds()
    }

    pub(crate) fn resolve(self, input: [u32; 2]) -> Option<Profile> {
        let [w, h] = input;
        // Bound the WGC pool and owned BGRA copy before allocating either.
        // This admits 5120x1440 ultrawide and portrait captures at a cap.
        if !self.valid()
            || !(2..=5120).contains(&w)
            || !(2..=5120).contains(&h)
            || w * h > 4096 * 2160
        {
            return None;
        }
        let [max_w, max_h] = self.size().map(u32::from);
        // Round the shorter scaled axis to the nearest even pixel. Bound
        // it by the source too, in case an odd dimension rounds upward.
        let even =
            |side: u32, cap: u32, axis: u32| ((side * cap + axis) / (2 * axis) * 2).min(side & !1);
        let size = if w <= max_w && h <= max_h {
            [w & !1, h & !1]
        } else if self.resolution() == Resolution::Native {
            return None;
        } else if w * max_h >= h * max_w {
            [max_w, even(h, max_w, w)]
        } else {
            [even(w, max_h, h), max_h]
        };
        if size.contains(&0) {
            return None;
        }
        let size = [u16::try_from(size[0]).ok()?, u16::try_from(size[1]).ok()?];
        Some(Profile {
            source: Some([i32::try_from(w).ok()?, i32::try_from(h).ok()?]),
            size,
            fps: self.fps(),
            mbps: self.bitrate().target(size, self.fps()),
        })
    }
}

/// Only the original fixed-canvas video diagnostic may letterbox or upscale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Profile {
    source: Option<[i32; 2]>,
    size: [u16; 2],
    fps: u32,
    mbps: u32,
}

impl Profile {
    pub(crate) const DIAGNOSTIC: Self = Self {
        source: None,
        size: [1920, 1080],
        fps: 60,
        mbps: 10,
    };

    pub(crate) fn source(self) -> Option<[i32; 2]> {
        self.source
    }
    pub(crate) fn size(self) -> [u16; 2] {
        self.size
    }
    pub(crate) fn fps(self) -> u32 {
        self.fps
    }
    pub(crate) fn mbps(self) -> u32 {
        self.mbps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(resolution: Resolution, fps: u32) -> Quality {
        Quality::Custom {
            resolution,
            fps,
            bitrate: Bitrate::Auto,
        }
    }

    #[test]
    fn preset_and_custom_rates_follow_output_pixels() {
        assert_eq!(Quality::default(), Quality::Standard);
        assert_eq!(Quality::Standard.mbps(), 10);
        assert_eq!(Quality::Economy.mbps(), 4);
        for (resolution, rates) in [
            (Resolution::P720, [4, 6]),
            (Resolution::P1080, [6, 10]),
            (Resolution::P1440, [12, 18]),
            (Resolution::P2160, [30, 45]),
            (Resolution::Native, [30, 45]),
        ] {
            for (fps, rate) in [30, 60].into_iter().zip(rates) {
                let q = auto(resolution, fps);
                assert_eq!(
                    q.resolve([3840, 2160])
                        .map(|p| (p.size(), p.fps(), p.mbps())),
                    Some((q.size(), fps, rate))
                );
                assert_eq!(
                    q.resolve([1280, 720]).map(Profile::mbps),
                    Some(if fps == 60 { 6 } else { 4 })
                );
            }
        }
    }

    #[test]
    fn caps_fit_both_axes_without_upscaling_and_native_refuses_oversize() {
        for (input, output) in [
            ([3840, 2160], [1920, 1080]),
            ([3440, 1440], [1920, 804]),
            ([5120, 1440], [1920, 540]),
            ([1080, 1920], [608, 1080]),
            ([800, 600], [800, 600]),
            ([1281, 721], [1280, 720]),
            ([320, 180], [320, 180]),
        ] {
            assert_eq!(
                Quality::Standard.resolve(input).map(Profile::size),
                Some(output)
            );
        }
        let native = auto(Resolution::Native, 60);
        assert_eq!(
            native.resolve([3440, 1440]).map(Profile::size),
            Some([3440, 1440])
        );
        assert!(native.resolve([5120, 1440]).is_none());
        for input in [
            [0, 1],
            [3, 1],
            [5121, 1440],
            [4096, 4096],
            [u32::MAX, u32::MAX],
        ] {
            assert!(Quality::Standard.resolve(input).is_none());
        }
    }

    #[test]
    fn manual_override_survives_scaling_and_rate_changes() {
        for fps in [0, 30, 59, 60] {
            for mbps in [0, 1, 20, 60, 61, u32::MAX] {
                let q = Quality::Custom {
                    resolution: Resolution::P720,
                    fps,
                    bitrate: Bitrate::Manual(mbps),
                };
                let valid = matches!(fps, 30 | 60) && (1..=60).contains(&mbps);
                assert_eq!(
                    q.resolve([3840, 2160]).map(Profile::mbps),
                    valid.then_some(mbps)
                );
            }
        }
    }
}
