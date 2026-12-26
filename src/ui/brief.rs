//! Texts that are cut off or shortened, and how to get at the rest of them.

use std::{cell::Cell, rc::Rc};

use gpui::{prelude::*, *};
use gpui_component::{ActiveTheme, ThemeStyled, h_flex, tooltip::Tooltip};

use super::scale::{dp, dp_px};

// Pixels at 100%.
/// Wide enough for most names in a list. Longer ones take several lines.
const MENU: f32 = 340.;
/// What the menu needs besides the names.
const REST: f32 = 50.;
const LINE: f32 = 20.;
const TEXT: f32 = 14.;
/// Left of a name, which the list itself does not scale.
const EDGE: f32 = 11.;
/// For whole sentences.
const EXPLANATION: f32 = 440.;

/// As much of `width` as fits into the window, at 100%.
fn fit(width: f32, window: &Window) -> f32 {
    width.min(window.viewport_size().width / dp_px(1., window) - 16.)
}

/// The width of the list below a control, which is as wide as that or wider.
pub(super) fn menu_width(control: Pixels, window: &Window) -> Length {
    let menu = fit(MENU, window);
    if control < dp_px(menu, window) { dp(menu).into() } else { Length::Auto }
}

/// One of the names in a menu that has another one beside it.
pub(super) fn name_beside(name: SharedString, beside: f32, window: &Window) -> Div {
    let room = fit(MENU + beside, window) - beside - REST;
    div().max_w(dp(room)).py(dp(3.)).line_height(dp(LINE)).whitespace_normal().child(name)
}

/// The names in a list. Every row is as high as the longest name needs it.
#[derive(Clone, Default)]
pub(super) struct Names {
    names: Rc<[SharedString]>,
    /// For the room that the names had last.
    lines: Rc<Cell<Option<(f32, usize)>>>,
}

impl Names {
    pub(super) fn new(names: impl IntoIterator<Item = SharedString>) -> Self {
        Self { names: names.into_iter().collect(), lines: Rc::default() }
    }

    fn lines(&self, window: &Window, cx: &gpui::App) -> usize {
        let room = fit(MENU, window) - REST;
        if let Some((known, lines)) = self.lines.get()
            && known == room
        {
            return lines;
        }
        let font = font(cx.theme().font_family.clone());
        let mut wrapper = cx.text_system().line_wrapper(font, px(TEXT));
        let mut lines = |name: &SharedString| {
            let name = [LineFragment::text(name)];
            1 + wrapper.wrap_line(&name, px(room), IndentAdjustment::NoIndent).count()
        };
        let lines = self.names.iter().map(&mut lines).max().unwrap_or(1);
        self.lines.set(Some((room, lines)));
        lines
    }

    /// One of the names in full, since names may differ only at the end.
    pub(super) fn row(
        &self,
        name: SharedString,
        window: &Window,
        cx: &gpui::App,
    ) -> impl IntoElement + use<> {
        let lines = self.lines(window, cx);
        h_flex()
            .h(dp(LINE * lines as f32))
            // Below the text of the closed list.
            .pl(dp_px(EDGE, window) - px(EDGE))
            .text_size(dp(TEXT))
            .line_height(dp(LINE))
            .whitespace_normal()
            .child(div().w_full().line_clamp(lines).child(name))
    }
}

/// Whether one line of `text` needs more than `room`.
pub(super) fn is_cut(
    text: &str,
    size: Rems,
    room: Pixels,
    window: &Window,
    cx: &gpui::App,
) -> bool {
    width(text, size, window, cx) > room
}

pub(super) fn width(text: &str, size: Rems, window: &Window, cx: &gpui::App) -> Pixels {
    let text = SharedString::from(text.replace('\n', " "));
    let run = TextRun {
        len: text.len(),
        font: font(cx.theme().font_family.clone()),
        color: cx.theme().foreground,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let size = size.to_pixels(window.rem_size());
    window.text_system().shape_line(text, size, &[run], None).width
}

/// Shows `full` to who points at the line or gets there with the keyboard. It floats, so that
/// nothing moves.
pub(super) fn explained(
    line: Stateful<Div>,
    full: SharedString,
    focus: &FocusHandle,
    window: &Window,
    cx: &gpui::App,
) -> Stateful<Div> {
    let shown = (focus.is_focused(window) && window.last_input_was_keyboard()).then(|| {
        let text = div()
            .max_w(dp(fit(EXPLANATION, window)))
            .px_2()
            .py_1()
            .popover_style(cx)
            .text_sm()
            .whitespace_normal()
            .child(full.clone());
        let place = anchored().snap_to_window_with_margin(dp_px(8., window)).child(text);
        div().absolute().top_full().left_0().child(deferred(place))
    });
    line.track_focus(&focus.clone().tab_stop(true))
        .relative()
        .tooltip(move |window, cx| explain(full.clone(), window, cx))
        .when(shown.is_some(), |this| this.rounded(cx.theme().radius).focus_ring_style(window, cx))
        .children(shown)
}

pub(super) fn explain(text: SharedString, window: &mut Window, cx: &mut gpui::App) -> AnyView {
    Tooltip::new(text).max_w(dp(fit(EXPLANATION, window))).build(window, cx)
}
