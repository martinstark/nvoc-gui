//! The area for messages. Its size depends on the window alone, so nothing in it moves the rest.

use std::time::Duration;

use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, StyledExt, ThemeStyled,
    button::{Button, ButtonVariants},
    h_flex,
    live_region::LiveRegion,
    scroll::ScrollableElement,
    spinner::Spinner,
    v_flex,
};
use jiff::ZonedDateTime;

use super::{
    App,
    brief::{explained, is_cut},
    icon,
    scale::{dp, dp_px},
};
use crate::state::{Entry, Report, Severity};

/// How far an arrow key scrolls.
const STEP: f32 = 40.;

/// How far the list was scrolled, and which message was the newest then.
pub(super) struct Messages {
    scroll: ScrollHandle,
    focus: FocusHandle,
    status: FocusHandle,
    newest: Option<u64>,
}

impl Messages {
    pub(super) fn new(cx: &mut gpui::App) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        Self { scroll: ScrollHandle::new(), focus, status: cx.focus_handle(), newest: None }
    }

    /// Keeps the same messages in view when everything gets larger by this factor.
    pub(super) fn zoom(&self, factor: f32) {
        zoom(&self.scroll, factor);
    }
}

fn zoom(scroll: &ScrollHandle, factor: f32) {
    scroll.set_offset(scroll.offset() * factor);
}

impl App {
    pub(super) fn sync_messages(&mut self) {
        self.monitor.stamp(ZonedDateTime::now().datetime());
        let newest = self.monitor.news().map(|n| n.id);
        if newest > self.messages.newest {
            self.messages.scroll.set_offset(Point::default());
        }
        self.messages.newest = newest;
    }

    pub(super) fn message_area(
        &self,
        now: Duration,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        // At the default size, a result of four settings fits.
        let height = window.viewport_size().height * 0.175;
        let height = height.clamp(dp_px(84., window), dp_px(240., window));
        v_flex()
            .relative()
            .flex_none()
            .h(height)
            .gap_1()
            .child(self.status_line(now, window, cx))
            .child(self.message_list(window, cx))
            .child(self.announcements(now))
    }

    /// What goes on right now.
    fn status_line(&self, now: Duration, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let line = h_flex().id("status").role(Role::Status).flex_1().min_w_0().gap_2();
        let line = match self.monitor.status(now) {
            None => line.text_color(muted).child(text!(id = "text", "Messages")),
            Some(status) => {
                let text = SharedString::from(status.text);
                let mark = if status.busy {
                    Spinner::new().small().into_any_element()
                } else {
                    icon(status.severity, cx).small().into_any_element()
                };
                // Next to it are the mark, Clear and margins.
                let room = window.viewport_size().width - dp_px(120., window);
                let focus = &self.messages.status;
                let line = line
                    .aria_label(text.clone())
                    .child(mark)
                    .child(div().flex_1().min_w_0().truncate().child(text.clone()));
                if is_cut(&text, rems(0.875), room, window, cx) || focus.is_focused(window) {
                    explained(line, text, focus, window, cx)
                } else {
                    line
                }
            }
        };
        h_flex().flex_none().h(dp(24.)).gap_2().text_sm().child(line).child(
            Button::new("clear")
                .label("Clear")
                .accessibility_label("Clear the messages")
                .ghost()
                .xsmall()
                .disabled(self.monitor.news().is_none())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.monitor.clear_messages();
                    this.changed(window, cx);
                })),
        )
    }

    fn message_list(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let focused = self.messages.focus.is_focused(window) && window.last_input_was_keyboard();
        let entries: Vec<_> = self.monitor.messages(ZonedDateTime::now().date()).collect();
        let empty = entries.is_empty().then(|| {
            div().text_color(theme.muted_foreground).child(text!(id = "empty", "No messages yet."))
        });
        let scroll = self.messages.scroll.clone();
        let list = v_flex()
            .id("list")
            .size_full()
            .pl_2()
            // Room for the scrollbar.
            .pr_4()
            .py_1()
            .gap_1()
            .overflow_y_scroll()
            .track_scroll(&self.messages.scroll)
            .children(empty)
            .children(entries.into_iter().map(|entry| self.message(entry, cx)));
        div()
            .id("messages")
            .role(Role::List)
            .aria_label("Messages")
            .relative()
            .flex_1()
            .min_h_0()
            .text_sm()
            .line_height(rems(1.25))
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius)
            .track_focus(&self.messages.focus)
            .when(focused, |this| this.focus_ring_style(window, cx))
            .on_key_down(move |event, window, cx| {
                if scroll_by_key(&scroll, &event.keystroke, dp_px(STEP, window)) {
                    cx.stop_propagation();
                    window.refresh();
                }
            })
            .child(list)
            .vertical_scrollbar(&self.messages.scroll)
    }

    fn message(&self, entry: Entry, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let spoken = entry.spoken();
        let Entry { id, time, report, retry } = entry;
        let Report { message, lines, stale, unsure } = report;
        let retry = retry.map(|act| {
            Button::new("retry").label("Try again").xsmall().on_click(cx.listener(
                move |this, _, window, cx| {
                    // Something may have changed since this was drawn.
                    if this.monitor.retry(id) == Some(act) {
                        this.act(act, window, cx);
                    }
                },
            ))
        });
        let lines = lines.into_iter().map(|line| {
            h_flex()
                .items_start()
                .gap_2()
                .child(icon(line.severity, cx).xsmall().mt(dp(3.)))
                .child(div().flex_1().min_w_0().child(line.text))
        });
        h_flex()
            .id(("message", id))
            .role(Role::ListItem)
            .aria_label(spoken)
            .flex_none()
            .items_start()
            .gap_2()
            .px_1()
            .rounded(theme.radius)
            .when(unsure, |this| this.bg(danger.opacity(0.15)))
            .child(icon(message.severity, cx).small().mt(dp(2.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_medium().child(message.title))
                    .when(!message.detail.is_empty(), |this| {
                        this.child(div().text_color(muted).child(message.detail))
                    })
                    .child(v_flex().when(stale, |this| this.opacity(0.6)).children(lines)),
            )
            .children(retry)
            .child(div().flex_none().text_color(muted).child(time))
    }

    /// Says each new message and each new state once. The list and the line cannot do that: their
    /// texts also change when nothing is new.
    fn announcements(&self, now: Duration) -> impl IntoElement {
        let hidden = |region: LiveRegion| region.absolute().size_0().overflow_hidden();
        let news = self.monitor.news().map(|news| {
            let region = hidden(LiveRegion::new(("news", news.id), news.text.to_owned()));
            if news.severity == Severity::Error { region.assertive() } else { region }
        });
        let status = self.monitor.status(now).map(|s| hidden(LiveRegion::new("now", s.spoken)));
        div().absolute().children(status).children(news)
    }
}

fn scroll_by_key(scroll: &ScrollHandle, key: &Keystroke, step: Pixels) -> bool {
    if key.modifiers.modified() {
        return false;
    }
    let (at, page) = (scroll.offset().y, scroll.bounds().size.height - step / 2.);
    let end = -scroll.max_offset().y;
    let to = match key.key.as_str() {
        "up" => at + step,
        "down" => at - step,
        "pageup" => at + page,
        "pagedown" => at - page,
        "home" => px(0.),
        "end" => end,
        _ => return false,
    };
    scroll.set_offset(point(px(0.), to.clamp(end.min(px(0.)), px(0.))));
    true
}

#[cfg(test)]
mod tests {
    use gpui::{ScrollHandle, point, px};

    #[test]
    fn a_new_scale_keeps_the_place_in_the_list() {
        let scroll = ScrollHandle::new();
        scroll.set_offset(point(px(0.), px(-120.)));
        super::zoom(&scroll, 1.5);
        assert_eq!(scroll.offset(), point(px(0.), px(-180.)));
        super::zoom(&scroll, 1. / 1.5);
        assert!((scroll.offset().y - px(-120.)).abs() < px(0.01));
    }
}
