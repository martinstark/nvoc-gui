//! What goes below each other when there is little room, and beside each other when there is much.
//! A tiling compositor does not care for the smallest size, and an open window keeps its size when
//! the scale grows.

use gpui::{Pixels, Size, Window};

use super::scale::dp;
use crate::state::Metric;

// Pixels at 100%.
/// The name of a control, beside it.
pub(super) const NAME: f32 = 172.;
pub(super) const INPUT: f32 = 130.;
pub(super) const UNIT: f32 = 30.;
/// The row with both clocks is the widest one: margins, the name, two inputs, gaps, the unit, and
/// "to" in any usual font. The row with the profiles needs about as much.
const ROW: f32 = 2. * (16. + 12.) + NAME + 16. + 2. * INPUT + 3. * 8. + UNIT + 34.;

/// Around the page, on every side.
const MARGIN: f32 = 16.;
/// From this width on, the charts go beside the controls.
const WIDE: f32 = 1050.;
/// Most of the width that the controls get then, as much as in a window of the default size, and
/// their part of a window that has less.
const CONTROLS: f32 = 760. - 2. * MARGIN;
const SHARE: f32 = 0.66;
pub(super) const GAP: f32 = 24.;
/// The least room for two charts beside each other, beside the controls.
const CHARTS: f32 = 1200.;
/// A chart, and the space between two.
pub(super) const CHART: f32 = 98.;
pub(super) const CHART_GAP: f32 = 12.;
/// Everything above and below the charts, except for the messages.
const REST: f32 = 60. + MARGIN + 57.;

/// The charts beside the controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Columns {
    pub(super) controls: Pixels,
    /// Charts beside each other.
    pub(super) charts: usize,
    /// All charts fit, so they stay while the controls scroll. Otherwise both scroll together.
    pub(super) still: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    /// Names go above their controls, and the summary goes above the buttons.
    pub(super) stacked: bool,
    /// The driver goes below the GPU, and every chart gets a row of its own.
    pub(super) narrow: bool,
    /// Messages and buttons scroll with the rest.
    pub(super) low: bool,
    pub(super) columns: Option<Columns>,
    /// How wide the window would be if there were only the controls.
    pub(super) width: Pixels,
}

impl Layout {
    pub(super) fn of(window: &Window) -> Self {
        Self::fit(window.viewport_size(), window.rem_size())
    }

    fn fit(window: Size<Pixels>, rem: Pixels) -> Self {
        let px = |length: f32| dp(length).to_pixels(rem);
        let below = |side: Pixels, least: f32| side < px(least);
        let columns = (!below(window.width, WIDE)).then(|| {
            let room = window.width - px(2. * MARGIN + GAP);
            let controls = px(CONTROLS).min(room * SHARE);
            let charts = if below(room - controls, CHARTS) { 1 } else { 2 };
            let rows = Metric::ALL.len().div_ceil(charts) as f32;
            let least = px(REST + rows * CHART + (rows - 1.) * CHART_GAP);
            let still = window.height >= least + messages(window.height, rem);
            Columns { controls, charts, still }
        });
        Self {
            stacked: below(window.width, ROW),
            narrow: below(window.width, 480.),
            low: below(window.height, 360.),
            columns,
            width: columns.map_or(window.width, |c| c.controls + px(2. * MARGIN)),
        }
    }
}

/// How far to scroll so that a row is within the view, from the top of it if it does not fit.
pub(super) fn shift((top, bottom): (Pixels, Pixels), view: (Pixels, Pixels)) -> Pixels {
    let (above, below) = (view.0 - top, view.1 - bottom);
    if above > Pixels::ZERO || bottom - top > view.1 - view.0 {
        above
    } else {
        below.min(Pixels::ZERO)
    }
}

/// The height of the messages. At the default size, a result of four settings fits.
pub(super) fn messages(window: Pixels, rem: Pixels) -> Pixels {
    (window * 0.175).clamp(dp(84.).to_pixels(rem), dp(240.).to_pixels(rem))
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

    /// Width of the controls at 100%, charts beside each other, and whether they stay.
    fn columns(width: f32, height: f32, percent: f32) -> Option<(f32, usize, bool)> {
        let window = size(px(width), px(height));
        let layout = Layout::fit(window, px(16. * percent / 100.));
        let columns = layout.columns?;
        let controls = columns.controls / px(percent / 100.);
        assert!((layout.width / px(percent / 100.) - controls - 32.).abs() < 0.01);
        assert!(!layout.stacked && !layout.narrow);
        Some((controls.round(), columns.charts, columns.still))
    }

    #[test]
    fn charts_go_beside_the_controls_in_wide_windows() {
        for percent in (100..=200).step_by(10).map(|p| p as f32) {
            let factor = percent / 100.;
            let columns =
                |width: f32, height: f32| columns(width * factor, height * factor, percent);
            assert_eq!(columns(1049., 900.), None, "{percent}");
            assert_eq!(columns(1051., 900.), Some((657., 1, true)), "{percent}");
            // Never wider than in a window of the default size.
            assert_eq!(columns(1200., 900.), Some((728., 1, true)), "{percent}");
            assert_eq!(columns(1983., 900.), Some((728., 1, true)), "{percent}");
            assert_eq!(columns(1985., 900.), Some((728., 2, true)), "{percent}");
            // Four charts below each other need more height than two.
            assert_eq!(columns(1200., 675.), Some((728., 1, false)), "{percent}");
            assert_eq!(columns(1200., 685.), Some((728., 1, true)), "{percent}");
            assert_eq!(columns(1985., 420.), Some((728., 2, false)), "{percent}");
            assert_eq!(columns(1985., 430.), Some((728., 2, true)), "{percent}");
        }
    }

    #[test]
    fn usual_windows() {
        // The default size, and half of a 4K screen.
        assert_eq!(columns(760., 800., 100.), None);
        assert_eq!(columns(1292., 1360., 170.), None);
        assert_eq!(columns(1920., 2160., 170.), Some((708., 1, true)));
        assert_eq!(columns(1920., 2160., 200.), None);
        assert_eq!(columns(1920., 1080., 100.), Some((728., 1, true)));
        assert_eq!(columns(1920., 1080., 170.), Some((708., 1, false)));
        assert_eq!(columns(3840., 2160., 100.), Some((728., 2, true)));
        assert_eq!(columns(3840., 2160., 200.), Some((728., 1, true)));
    }

    /// Half of a large screen. Rows wrapped there before the breakpoint was moved.
    #[test]
    fn a_window_of_940_is_stacked_from_160_percent() {
        for (percent, stacked) in [(100., false), (150., false), (160., true), (200., true)] {
            assert_eq!(fit(940., 1040., percent), [stacked, percent > 195., false], "{percent}");
        }
    }

    #[test]
    fn a_row_comes_into_view_as_a_whole() {
        let shift =
            |top: f32, bottom: f32| shift((px(top), px(bottom)), (px(100.), px(300.))).as_f32();
        assert_eq!([shift(100., 160.), shift(150., 210.), shift(240., 300.)], [0.; 3]);
        assert_eq!([shift(90., 150.), shift(20., 80.)], [10., 80.]);
        assert_eq!([shift(250., 310.), shift(400., 460.)], [-10., -160.]);
        // More than there is room for.
        assert_eq!([shift(150., 400.), shift(50., 400.)], [-50., 50.]);
    }

    /// The default and the smallest size of a window at 100%.
    #[test]
    fn a_new_window_has_room() {
        assert_eq!(fit(760., 800., 100.), [false; 3]);
        assert_eq!(fit(480., 360., 100.), [true, false, false]);
    }
}
