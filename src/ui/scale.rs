//! The size of everything. The theme holds the scale: gpui-component takes the rem size of the
//! window from its font size, so all lengths in rems follow.

use gpui::{App, Pixels, Rems, Size, Window, px, rems, size};
use gpui_component::{ActiveTheme, Theme, red_800};

use crate::settings::UiScale;

/// What one rem is at 100%.
const REM: f32 = 16.;

/// A length that is this many pixels at 100%.
pub(super) const fn dp(px: f32) -> Rems {
    rems(px / REM)
}

/// The same in pixels of this window, for what has to be measured or painted.
pub(super) fn dp_px(px: f32, window: &Window) -> Pixels {
    dp(px).to_pixels(window.rem_size())
}

pub fn apply(scale: UiScale, cx: &mut App) {
    set(scale.factor(), cx);
}

/// Loading the light or dark theme undoes some of the sizes, so this is the only way to do that.
pub fn follow_system_appearance(window: &mut Window, cx: &mut App) {
    let factor = Theme::global(cx).font_size.as_f32() / REM;
    Theme::sync_system_appearance(Some(window), cx);
    if !cx.theme().is_dark() {
        // The red of the theme is too light for text on a red button.
        Theme::global_mut(cx).button_danger_foreground = red_800();
    }
    set(factor, cx);
}

fn set(factor: f32, cx: &mut App) {
    Theme::update(cx, |theme| resize(theme, factor));
    // Scrollbars have their sizes in pixels, and gpui-component has no setting for them.
    let bars = &mut cx.global_mut::<gpui_base::Theme>().scrollbar;
    let scaled = |size: f32| px(size * factor);
    let styles = bars.styles().clone();
    let styles = styles
        .track(|s| s.width(scaled(16.)))
        .thumb(|s| s.width(scaled(6.)).inset(scaled(4.)).min_length(scaled(48.)))
        .thumb_hover(|s| s.width(scaled(8.)))
        .thumb_active(|s| s.width(scaled(8.)));
    *bars = bars.clone().with_styles(styles);
}

fn resize(theme: &mut Theme, factor: f32) {
    let usual = Theme::default();
    theme.font_size = px(REM * factor);
    theme.mono_font_size = usual.mono_font_size * factor;
    theme.radius = usual.radius * factor;
    theme.radius_lg = usual.radius_lg * factor;
}

/// The default and the smallest size of a new window. Neither is larger than any of the screens,
/// since the compositor decides which one it is.
pub fn window_sizes(scale: UiScale, screens: &[Size<Pixels>]) -> [Size<Pixels>; 2] {
    // Some systems report a screen before they know its size.
    let known = screens.iter().filter(|s| s.width > px(0.) && s.height > px(0.));
    let screen = known.copied().reduce(|a, b| a.min(&b));
    [size(px(760.), px(800.)), size(px(480.), px(360.))].map(|usual| {
        let scaled = usual.map(|side| side * scale.factor());
        screen.map_or(scaled, |screen| scaled.min(&screen))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn percent(percent: usize) -> UiScale {
        UiScale::all().nth((percent - 100) / 10).unwrap()
    }

    fn sizes(scale: usize, screens: &[(f32, f32)]) -> [(f32, f32); 2] {
        let screens: Vec<_> = screens.iter().map(|&(w, h)| size(px(w), px(h))).collect();
        window_sizes(percent(scale), &screens).map(|s| (s.width.into(), s.height.into()))
    }

    #[test]
    fn a_new_window_grows_with_the_scale_up_to_the_screen() {
        let large = (3840., 2160.);
        assert_eq!(sizes(100, &[]), [(760., 800.), (480., 360.)]);
        assert_eq!(sizes(150, &[large]), [(1140., 1200.), (720., 540.)]);
        assert_eq!(sizes(200, &[]), [(1520., 1600.), (960., 720.)]);
        assert_eq!(sizes(200, &[(1920., 1080.)]), [(1520., 1080.), (960., 720.)]);
        assert_eq!(sizes(200, &[large, (1280., 1400.)]), [(1280., 1400.), (960., 720.)]);
        assert_eq!(sizes(200, &[(800., 480.)]), [(800., 480.), (800., 480.)]);
        assert_eq!(sizes(200, &[(0., 0.), large]), [(1520., 1600.), (960., 720.)]);
    }

    #[test]
    fn a_scale_changes_the_theme() {
        let usual = Theme::default();
        let mut theme = Theme::default();
        // One after the other, since a scale must not add to the one before.
        for scale in [200, 150, 100] {
            let factor = percent(scale).factor();
            resize(&mut theme, factor);
            assert_eq!(theme.font_size, px(REM * factor), "{scale}");
            assert_eq!(theme.mono_font_size, usual.mono_font_size * factor, "{scale}");
            assert_eq!(theme.radius, usual.radius * factor, "{scale}");
            assert_eq!(theme.radius_lg, usual.radius_lg * factor, "{scale}");
        }
        assert_eq!(theme.font_size, usual.font_size);
        assert!(usual.radius > px(0.) && usual.radius_lg > px(0.));
    }

    #[test]
    fn lengths_follow_the_rem_size() {
        for (scale, rem) in [(100, 16.), (110, 17.6), (200, 32.)] {
            let factor = percent(scale).factor();
            assert_eq!(px(REM * factor), px(rem));
            let length = dp(172.).to_pixels(px(rem)).as_f32();
            assert!((length - 172. * factor).abs() < 0.001, "{length}");
        }
    }
}
