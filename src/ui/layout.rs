//! What goes below each other when there is little room. A tiling compositor does not care for the
//! smallest size, and an open window keeps its size when the scale grows.

use gpui::{Pixels, Size, Window};

use super::scale::dp;

// Pixels at 100%.
/// The name of a control, beside it.
pub(super) const NAME: f32 = 172.;
pub(super) const INPUT: f32 = 130.;
pub(super) const UNIT: f32 = 30.;
/// The row with both clocks is the widest one: margins, the name, two inputs, gaps, the unit, and
/// "to" in any usual font. The row with the profiles needs about as much.
const ROW: f32 = 2. * (16. + 12.) + NAME + 16. + 2. * INPUT + 3. * 8. + UNIT + 34.;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    /// Names go above their controls, and the summary goes above the buttons.
    pub(super) stacked: bool,
    /// The driver goes below the GPU, and every chart gets a row of its own.
    pub(super) narrow: bool,
    /// Messages and buttons scroll with the rest.
    pub(super) low: bool,
}

impl Layout {
    pub(super) fn of(window: &Window) -> Self {
        Self::fit(window.viewport_size(), window.rem_size())
    }

    fn fit(window: Size<Pixels>, rem: Pixels) -> Self {
        let below = |side: Pixels, least: f32| side < dp(least).to_pixels(rem);
        Self {
            stacked: below(window.width, ROW),
            narrow: below(window.width, 480.),
            low: below(window.height, 360.),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{px, size};

    use super::*;

    fn fit(width: f32, height: f32, percent: f32) -> [bool; 3] {
        let layout = Layout::fit(size(px(width), px(height)), px(16. * percent / 100.));
        [layout.stacked, layout.narrow, layout.low]
    }

    #[test]
    fn breakpoints_follow_the_scale() {
        for percent in (100..=200).step_by(10).map(|p| p as f32) {
            let fit = |width: f32, height| fit(width * percent / 100., height, percent);
            let height = 361. * percent / 100.;
            assert_eq!(fit(760., height), [false; 3], "{percent}");
            assert_eq!(fit(593., height), [false; 3], "{percent}");
            assert_eq!(fit(591., height), [true, false, false], "{percent}");
            assert_eq!(fit(481., height), [true, false, false], "{percent}");
            assert_eq!(fit(479., height), [true, true, false], "{percent}");
            assert_eq!(fit(760., 359. * percent / 100.), [false, false, true], "{percent}");
        }
    }

    /// Half of a large screen. Rows wrapped there before the breakpoint was moved.
    #[test]
    fn a_window_of_940_is_stacked_from_160_percent() {
        for (percent, stacked) in [(100., false), (150., false), (160., true), (200., true)] {
            assert_eq!(fit(940., 1040., percent), [stacked, percent > 195., false], "{percent}");
        }
    }

    /// The default and the smallest size of a window at 100%.
    #[test]
    fn a_new_window_has_room() {
        assert_eq!(fit(760., 800., 100.), [false; 3]);
        assert_eq!(fit(480., 360., 100.), [true, false, false]);
    }
}
