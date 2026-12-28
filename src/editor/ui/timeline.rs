//! The viewport only changes how source time maps onto the screen. Zoom and
//! pan never change edit history or the decoder's clock.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Viewport {
    pub level: u8,
    pub start: i64,
}

impl Viewport {
    pub const MAX: u8 = 6;

    pub fn span(self, duration: i64) -> i64 {
        (duration >> self.level).max(1)
    }

    pub fn pan(&mut self, to: i64, duration: i64) {
        self.start = to.clamp(0, duration - self.span(duration));
    }

    pub fn zoom(&mut self, level: u8, anchor: i64, duration: i64) {
        // The editor accepts at most 600 seconds, so products of two
        // microsecond offsets fit i64 even at the widest zoom.
        let old = self.span(duration);
        let anchor = anchor.clamp(self.start, self.start + old);
        let offset = anchor - self.start;
        self.level = level.min(Self::MAX);
        self.pan(
            anchor - (offset * self.span(duration) + old / 2) / old,
            duration,
        );
    }

    pub fn reveal(&mut self, t: i64, duration: i64) {
        let span = self.span(duration);
        if !(self.start..=self.start + span).contains(&t) {
            self.pan(t - span / 2, duration);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_the_source_under_the_pointer_and_clamps_both_edges() {
        for length in [1, 10_000_000, 599_999_999] {
            let mut view = Viewport::default();
            for at in [0, length / 3, length] {
                view.zoom(0, at, length);
                assert_eq!(view, Viewport::default());
                view.zoom(u8::MAX, at, length);
                let span = view.span(length);
                assert!(view.start >= 0 && view.start + span <= length);
                assert!(((at - view.start) * length - at * span).abs() <= length);
                view.reveal(0, length);
                assert_eq!(view.start, 0);
                view.reveal(length, length);
                assert_eq!(view.start + span, length);
            }
        }
    }
}
