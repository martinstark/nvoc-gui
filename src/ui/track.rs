//! The look of a slider. The one of gpui-component fills from its left end and has one colour for
//! everything, so its bar is transparent, and this is drawn behind it.

use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, ThemeStyled,
    slider::{Slider, SliderState},
};

use super::scale::{dp, dp_px};
use crate::state::{Field, Track};

// Pixels at 100%.
const BAR: f32 = 6.;
/// The size of the slider's own handle.
const HANDLE: f32 = 16.;
const MARK: f32 = 2.;
/// As high as the handle, which covers it.
const STOCK: f32 = HANDLE;
const APPLIED: f32 = 12.;

/// `edge` is the colour of a value that is not applied, or not possible.
pub(super) fn slider(
    field: Field,
    track: &Track,
    state: &Entity<SliderState>,
    edge: Option<Hsla>,
    disabled: bool,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    // Nothing shines through, since the parts lie on top of each other.
    let solid = |color: Hsla, opacity: f32| {
        theme.background.blend(color.opacity(if disabled { opacity / 2. } else { opacity }))
    };
    let bar = theme.slider_bar;
    let span = |(from, to): (f32, f32), color: Hsla| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(from))
            .w(relative(to - from))
            .bg(color)
            // Where the bar ends, too.
            .when(from <= 0., |this| this.rounded_l(theme.radius_full()))
            .when(to >= 1., |this| this.rounded_r(theme.radius_full()))
    };
    let centered = |at, width, height| centered(at, width, height, window);
    let mark = |at: f32, height: f32, color: Hsla| centered(at, MARK, height).bg(solid(color, 1.));
    // In one piece. Every element is rounded to whole pixels by itself, so two of them would not
    // stay in each other's middle.
    let handle = centered(track.handle(), HANDLE, HANDLE)
        .rounded_full_style(cx)
        .bg(solid(theme.slider_thumb, 1.))
        .border_1()
        .border_color(edge.map_or(solid(bar, 0.5), |edge| solid(edge, 1.)));
    let bars = div()
        .absolute()
        .top(dp((24. - BAR) / 2.))
        .left_0()
        .right_0()
        .h(dp(BAR))
        .child(span((0., 1.), solid(bar, 0.2)))
        .children(track.fill().map(|fill| span(fill, solid(bar, 1.))))
        .children(track.change().map(|change| span(change, solid(edge.unwrap_or(bar), 1.))))
        .children(track.stock_mark().map(|at| mark(at, STOCK, theme.muted_foreground)))
        .children(track.applied_mark().map(|at| mark(at, APPLIED, theme.foreground)))
        .child(handle);
    // Only its ring for the mouse and the focus is left to see.
    let slider = Slider::new(state)
        .accessibility_label(field.label())
        .bg(transparent_black())
        .text_color(transparent_black())
        .disabled(disabled);
    div().relative().child(bars).child(slider)
}

/// On the bar, laid out like the slider's own handle.
/// Whole pixels keep it as wide as it is high, wherever it stands.
fn centered(at: f32, width: f32, height: f32, window: &Window) -> Div {
    let [width, height] = [width, height].map(|side| window.pixel_snap(dp_px(side, window)));
    div()
        .absolute()
        .top((dp_px(BAR, window) - height) / 2.)
        .left(relative(at))
        .ml(-width / 2.)
        .w(width)
        .h(height)
}
