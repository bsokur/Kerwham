//! Requested output for one generation. The hardware must accept the full
//! request before admitting any frames. A preset never implies fallback.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Quality {
    #[default]
    Standard,
    Economy,
    Custom {
        height: u32,
        fps: u32,
        mbps: u32,
    },
}

impl Quality {
    pub(crate) fn height(self) -> u32 {
        match self {
            Self::Standard => 1080,
            Self::Economy => 720,
            Self::Custom { height, .. } => height,
        }
    }

    pub(crate) fn fps(self) -> u32 {
        match self {
            Self::Standard => 60,
            Self::Economy => 30,
            Self::Custom { fps, .. } => fps,
        }
    }

    pub(crate) fn mbps(self) -> u32 {
        match self {
            Self::Standard => 10,
            Self::Economy => 4,
            Self::Custom { mbps, .. } => mbps,
        }
    }

    pub(crate) fn valid(self) -> bool {
        matches!(self.height(), 720 | 1080)
            && matches!(self.fps(), 30 | 60)
            && (1..=20).contains(&self.mbps())
    }

    /// Invalid requests produce an empty extent, rejected by the replay
    /// format and both hardware adapters before any texture allocation.
    pub(crate) fn size(self) -> [u16; 2] {
        match (self.valid(), self.height()) {
            (true, 720) => [1280, 720],
            (true, 1080) => [1920, 1080],
            _ => [0, 0],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Quality;

    #[test]
    fn presets_and_custom_requests_are_exact() {
        for (quality, size, fps, mbps) in [
            (Quality::default(), [1920, 1080], 60, 10),
            (Quality::Economy, [1280, 720], 30, 4),
        ] {
            assert_eq!(quality.size(), size);
            assert_eq!(quality.fps(), fps);
            assert_eq!(quality.mbps(), mbps);
        }
        for height in [0, 720, 1080, 1440] {
            for fps in [0, 30, 59, 60] {
                for mbps in [0, 1, 20, 21, u32::MAX] {
                    let q = Quality::Custom { height, fps, mbps };
                    let valid = [720, 1080].contains(&height)
                        && [30, 60].contains(&fps)
                        && [1, 20].contains(&mbps);
                    assert_eq!(q.valid(), valid);
                    assert_eq!(q.size() == [0, 0], !valid);
                }
            }
        }
    }
}
