use std::{rc::Rc, time::Duration};

use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, StyledExt, WindowExt, amber_500,
    button::{Button, ButtonVariant, ButtonVariants},
    dialog::DialogId,
    h_flex,
    input::{InputEvent, InputState, NumberInput, NumberInputEvent, StepAction},
    slider::{Slider, SliderEvent, SliderState},
    v_flex,
};

use super::{
    App,
    brief::{explain, explained, is_cut, width},
    dialog,
    layout::{INPUT, Layout, NAME, UNIT},
    now,
    scale::{dp, dp_px},
};
use crate::{
    nvoc::Ending,
    state::{Act, Field, Hint, Job, Press, Question, Row, Setting, Track},
};

/// How often to look whether a write has ended.
const LOOK: Duration = Duration::from_millis(100);

type Controls =
    (Vec<(Field, Entity<SliderState>)>, Vec<(Field, Entity<InputState>)>, Vec<Subscription>);

impl App {
    pub(super) fn new_controls(window: &mut Window, cx: &mut Context<Self>) -> Controls {
        let mut subscriptions = vec![];
        let sliders = Row::ALL.into_iter().filter_map(|row| match row {
            Row::Slider(field) => Some(field),
            Row::Clocks => None,
        });
        let sliders = sliders.map(|field| {
            let slider = cx.new(|_| SliderState::new());
            subscriptions.push(cx.subscribe_in(
                &slider,
                window,
                move |this, _, event, window, cx| {
                    if let SliderEvent::Change(value) = event {
                        this.edit(field, &whole(value.end()).to_string(), window, cx);
                    }
                },
            ));
            (field, slider)
        });
        let sliders = sliders.collect();
        // Without limits and steps of its own, the input leaves every value to `state`.
        let inputs = Field::ALL.map(|field| {
            // Screen readers get no other name for the text inside a `NumberInput`.
            let empty = match field {
                Field::Core => "Core",
                Field::Memory => "Mem",
                Field::Power => "Power",
                Field::MinClock => "Min",
                Field::MaxClock => "Max",
                // There is no room for more.
                Field::Xbar | Field::XbarVolts => "XBAR",
                Field::Sys | Field::SysVolts => "SYS",
            };
            let input = cx.new(|cx| {
                let mut input = InputState::new(window, cx).placeholder(empty);
                input.set_step(None, window, cx);
                input
            });
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event, window, cx| {
                    if let InputEvent::Change = event {
                        let text = input.read(cx).value();
                        this.edit(field, &text, window, cx);
                    }
                },
            ));
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, NumberInputEvent::Step(step), window, cx| {
                    this.monitor.step(field, *step == StepAction::Increment);
                    this.changed(window, cx);
                },
            ));
            (field, input)
        });
        (sliders, inputs.into(), subscriptions)
    }

    fn edit(&mut self, field: Field, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.monitor.edit(field, text);
        self.changed(window, cx);
    }

    /// Makes sliders and inputs show what the monitor says. Neither reports this as a change.
    pub(super) fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (field, input) in &self.inputs {
            if let Some(text) = self.monitor.correction(*field, &input.read(cx).value()) {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        for (field, slider) in &self.sliders {
            let Some(track) = self.monitor.slider(*field) else { continue };
            let (low, high) = (*track.range.start() as f32, *track.range.end() as f32);
            let value = track.value as f32;
            let state = slider.read(cx);
            if (state.min_value(), state.max_value()) != (low, high) {
                slider.update(cx, |slider, cx| {
                    slider.set_min(low, window, cx);
                    slider.set_max(high, window, cx);
                });
            }
            if slider.read(cx).value().end() != value {
                slider.update(cx, |slider, cx| slider.set_value(value, window, cx));
            }
        }
    }

    pub(super) fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match self.monitor.press(act) {
            Some(Press::Start(target)) => {
                let job = self.monitor.begin(act, &target, now());
                self.start(job, window, cx);
            }
            Some(Press::Ask(question)) => {
                let asked = question.clone();
                Self::ask(question, "Reset", window, cx, move |app, window, cx| {
                    let job = app.monitor.begin_reset(&asked, now());
                    app.start(job, window, cx);
                });
            }
            None => {}
        }
    }

    fn start(&mut self, job: Option<Job>, window: &mut Window, cx: &mut Context<Self>) {
        match job {
            None => return,
            Some(Job::Preview(preview)) => {
                let client = self.client.clone();
                self.work = cx.spawn_in(window, async move |this, cx| {
                    let result = cx.background_spawn(async move { client.preview(&preview) }).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.monitor.finish_preview(result);
                        this.changed(window, cx);
                    });
                });
            }
            Some(Job::Write(change)) => match self.writer.start(&change) {
                Err(ending) => self.finish(ending, window, cx),
                Ok(mut write) => {
                    self.work = cx.spawn_in(window, async move |this, cx| {
                        let ending = loop {
                            cx.background_executor().timer(LOOK).await;
                            if let Some(ending) = write.poll() {
                                break ending;
                            }
                        };
                        let _ =
                            this.update_in(cx, |this, window, cx| this.finish(ending, window, cx));
                    });
                }
            },
        }
        self.changed(window, cx);
    }

    fn finish(&mut self, ending: Ending, window: &mut Window, cx: &mut Context<Self>) {
        self.monitor.finish(ending);
        if let Some(id) = self.closing.take() {
            window.close_dialog_by_id(id, cx);
        }
        // Reads at once, and forgets a reading that began before the write ended.
        self.poll = Self::start_polling(self.client.clone(), window, cx);
        self.changed(window, cx);
    }

    /// Before something is lost.
    pub(super) fn ask(
        question: Question,
        yes: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let (app, then) = (cx.weak_entity(), Rc::new(then));
        window.open_alert_dialog(cx, move |alert, window, _| {
            let (app, then) = (app.clone(), then.clone());
            dialog(alert, &question.title, &question.detail, None, window)
                .ok_text(yes)
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = app.update(cx, |app, cx| then(app, window, cx));
                    true
                })
        });
    }

    pub(super) fn ask_before_closing(window: &mut Window, cx: &mut Context<Self>) {
        let app = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            app.update(cx, |app, cx| {
                let Some(question) = app.monitor.closing_question() else {
                    return app.may_close(window, cx);
                };
                if app.closing.is_none() {
                    app.closing = Some(Self::open_closing_dialog(question, window, cx));
                }
                false
            })
            .unwrap_or(true)
        });
    }

    fn open_closing_dialog(
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DialogId {
        let app = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, window, _| {
            let app = app.clone();
            dialog(alert, &question.title, &question.detail, None, window)
                .ok_text("Close anyway")
                .cancel_text("Keep open")
                .on_ok({
                    let app = app.clone();
                    move |_, window, cx| {
                        if app.update(cx, |app, cx| app.may_close(window, cx)).unwrap_or(true) {
                            window.remove_window();
                        }
                        true
                    }
                })
                .on_close(move |_, _, cx| {
                    let _ = app.update(cx, |app, _| app.closing = None);
                })
        })
    }

    pub(super) fn controls(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_2()
            .px_3()
            .child(self.profiles(window, cx))
            .children(self.monitor.settings().map(|(row, now)| self.row(row, now, window, cx)))
    }

    fn row(
        &self,
        row: Row,
        setting: Setting,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let blocked = self.monitor.blocked().is_some();
        let disabled = match row {
            Row::Slider(field) => blocked || !self.monitor.takes(field),
            Row::Clocks => blocked,
        };
        let slider = match row {
            Row::Slider(field) => self.slider(field),
            Row::Clocks => None,
        };
        let at = slider.as_ref().map(|(_, slider)| whole(slider.read(cx).value().end()));
        let hint = self.monitor.hint(row, at);
        let pending = matches!(hint, Hint::Pending(_));
        let edge = mark(&hint, cx).filter(|_| pending || matches!(hint, Hint::Problem(_)));
        let input = |field: Field| {
            let input = self.inputs.iter().find(|(f, _)| *f == field).map(|(_, input)| {
                NumberInput::new(input)
                    .accessibility_label(format!("{} in {}", field.label(), field.unit()))
                    .disabled(disabled)
                    .when_some(edge, |this, color| this.border_color(color))
                    // Focus replaces the border, but not the tint. A disabled one is gray.
                    .when_some(edge.filter(|_| !disabled), |this, color| {
                        this.bg(color.opacity(TINT))
                    })
            });
            h_flex().w(dp(INPUT)).flex_none().children(input)
        };
        let unit =
            |unit| div().w(dp(UNIT)).text_sm().text_color(theme.muted_foreground).child(unit);
        let control = match row {
            Row::Slider(field) => {
                let drawn = slider.map(|(track, slider)| {
                    let slider = Slider::new(slider)
                        .accessibility_label(field.label())
                        .when(pending, |this| this.bg(unapplied()));
                    // Unlike the input, the slider does not look disabled by itself.
                    div()
                        .relative()
                        .when(disabled, |this| this.opacity(0.5))
                        .children(track.mark().map(|at| stock_mark(at, cx)))
                        .child(slider.disabled(disabled))
                });
                let track = div().flex_1().mr_2().children(drawn);
                h_flex()
                    .gap_2()
                    .map(|this| {
                        if Layout::of(window).stacked {
                            this.flex_wrap().justify_end().child(track.min_w(dp(100.)))
                        } else {
                            this.child(track.min_w_0())
                        }
                    })
                    .child(input(field))
                    .child(unit(field.unit()))
            }
            Row::Clocks => {
                let to = div().text_sm().text_color(theme.muted_foreground).child("to");
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .justify_end()
                    .child(input(Field::MinClock))
                    .child(to)
                    .child(input(Field::MaxClock))
                    .child(unit(Field::MaxClock.unit()))
            }
        };
        let focus = &self.hints[Row::ALL.iter().position(|r| *r == row).unwrap_or_default()];
        line(setting, control, hint, focus, window, cx)
    }

    /// The slider of a field, if nvoc reports enough to draw one.
    fn slider(&self, field: Field) -> Option<(Track, &Entity<SliderState>)> {
        let slider = self.sliders.iter().find(|(f, _)| *f == field).map(|(_, s)| s);
        self.monitor.slider(field).zip(slider)
    }

    /// Stays in place while the rest scrolls.
    pub(super) fn footer(
        &self,
        now: Duration,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_none()
            .gap_2()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(self.message_area(now, window, cx))
            .child(self.actions(window, cx))
    }

    fn actions(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let button = |act: Act| {
            Button::new(act.label())
                .label(act.label())
                .disabled(!self.monitor.can(act))
                .on_click(cx.listener(move |this, _, window, cx| this.act(act, window, cx)))
        };
        let summary = SharedString::from(self.monitor.summary());
        // As high as the buttons, with room for two lines.
        let summary = h_flex()
            .id("summary")
            .role(Role::Status)
            .aria_label(summary.clone())
            .min_w_0()
            .h_8()
            .text_xs()
            .line_height(rems(1.))
            .text_color(cx.theme().muted_foreground)
            .child(div().min_w_0().line_clamp(2).child(summary));
        let (above, between) = if Layout::of(window).stacked {
            (Some(summary), div().flex_1())
        } else {
            (None, div().flex_1().min_w_0().child(summary))
        };
        let buttons = h_flex()
            .when(above.is_some(), |this| this.flex_wrap().justify_end())
            .gap_2()
            .child(button(Act::Reset))
            .child(between)
            .child(
                Button::new("discard")
                    .label("Discard")
                    .ghost()
                    .disabled(!self.monitor.can_discard())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.monitor.discard();
                        this.changed(window, cx);
                    })),
            )
            .child(button(Act::Preview))
            .child(button(Act::Apply).primary());
        v_flex().gap_2().children(above).child(buttons)
    }
}

/// How much of the colour of its border is behind the text of an input.
const TINT: f32 = 0.15;

/// The colour of everything that Apply would send. The theme's own warning colour is a lemon
/// yellow, and has another meaning.
fn unapplied() -> Hsla {
    amber_500()
}

/// Shows where the stock value is. Behind the slider, whose bar and thumb cover all but the ends.
/// The slider puts the centre of its thumb at the same fraction of the same width.
fn stock_mark(at: f32, cx: &gpui::App) -> Div {
    let (width, height) = (2., 12.);
    h_flex()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(at))
        .ml(-dp(width / 2.))
        .child(div().w(dp(width)).h(dp(height)).bg(cx.theme().muted_foreground))
}

/// The colour of the dot in front of a hint, if it has one.
fn mark(hint: &Hint, cx: &gpui::App) -> Option<Hsla> {
    let theme = cx.theme();
    match hint {
        Hint::Plain(_) => None,
        Hint::Note(_) => Some(theme.info),
        Hint::Match(_) => Some(theme.success),
        Hint::Pending(_) => Some(unapplied()),
        Hint::Problem(_) => Some(theme.danger),
    }
}

/// A control with its name, what is set now, and a hint. As high as the control and one line,
/// whatever the texts are.
pub(super) fn line(
    setting: Setting,
    control: impl IntoElement,
    hint: Hint,
    focus: &FocusHandle,
    window: &Window,
    cx: &gpui::App,
) -> impl IntoElement {
    let theme = cx.theme();
    let mark = mark(&hint, cx);
    let (color, hint) = match hint {
        Hint::Plain(text) => (theme.muted_foreground, text),
        Hint::Note(text) | Hint::Match(text) | Hint::Pending(text) => (theme.foreground, text),
        Hint::Problem(text) => (theme.danger, text),
    };
    let mark = mark.map(|color| div().size(dp(6.)).flex_none().rounded_full().bg(color));
    let summary = setting.summary();
    let stacked = Layout::of(window).stacked;
    // Next to it are the name, the mark and margins.
    let rest = if stacked { 82. } else { 270. };
    let room = window.viewport_size().width - dp_px(rest, window);
    let more = hint.full != hint.short || is_cut(&hint.short, rems(0.75), room, window, cx);
    let full = SharedString::from(hint.full);
    let name = div().text_sm().font_medium().child(setting.label);
    let now =
        div().text_xs().text_color(theme.muted_foreground).truncate().child(summary.short.clone());
    // Next to it are the name, which is a little wider than normal text, and margins.
    let used = width(setting.label, rems(0.875), window, cx) + dp_px(80., window);
    let room = window.viewport_size().width - used;
    let cut = stacked && is_cut(&summary.short, rems(0.75), room, window, cx);
    let head = if stacked {
        h_flex().gap_2().child(name.flex_none()).child(now.flex_1().min_w_0().text_right())
    } else {
        v_flex().w(dp(NAME)).flex_none().child(name).child(now)
    };
    let head = head.id(setting.label).role(Role::Label).aria_value(setting.spoken()).when(
        cut || summary.full != summary.short,
        |this| {
            let full = SharedString::from(summary.full);
            this.tooltip(move |window, cx| explain(full.clone(), window, cx))
        },
    );
    let whole = if stacked { v_flex().gap_1() } else { h_flex().items_start().gap_4() };
    whole.child(head).child(
        v_flex().when(!stacked, |this| this.flex_1().min_w_0()).gap_0p5().child(control).child(
            h_flex()
                .id((setting.label, 1usize))
                .role(Role::Status)
                .aria_label(full.clone())
                .h_5()
                .gap_1p5()
                .text_xs()
                .text_color(color)
                .children(mark)
                .child(div().min_w_0().truncate().child(hint.short))
                .when((more || focus.is_focused(window)) && !full.is_empty(), |this| {
                    explained(this, full, focus, window, cx)
                }),
        ),
    )
}

/// Sliders hold whole numbers as `f32`, which has room for every offset.
fn whole(value: f32) -> i64 {
    value.round() as i64
}
