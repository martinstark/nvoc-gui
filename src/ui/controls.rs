use std::{cell::RefCell, rc::Rc, time::Duration};

use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, ElementExt, FocusableExt, StyledExt, WindowExt, amber_500, amber_600,
    amber_700,
    button::{Button, ButtonVariant, ButtonVariants},
    dialog::DialogId,
    h_flex,
    input::{InputEvent, InputState, NumberInput, NumberInputEvent, StepAction},
    slider::{SliderEvent, SliderState},
    v_flex,
};

use super::{
    App,
    brief::{explain, explained, is_cut, width},
    dialog,
    layout::{INPUT, Layout, NAME, UNIT, shift},
    now,
    scale::{dp, dp_px},
    track,
};
use crate::{
    nvoc::Ending,
    state::{Act, Field, Hint, Job, Monitor, Press, Question, Row, Setting, Track},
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
                move |this, slider, event, window, cx| {
                    let SliderEvent::Change(value) = event else { return };
                    let held = this.held == Some(field);
                    match pointed(held, slider.read(cx), value.end(), window) {
                        Some((at, width)) => this.monitor.drag(field, at, width),
                        None => this.monitor.edit(field, &whole(value.end()).to_string()),
                    }
                    this.changed(window, cx);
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
                move |this, input, event, window, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value();
                        this.monitor.edit(field, &text);
                        this.changed(window, cx);
                        this.typing.typed();
                    }
                    // What is typed next replaces the value. A click does this when it ends.
                    InputEvent::Focus => {
                        if this.typing.focus() && window.last_input_was_keyboard() {
                            input.update(cx, |input, cx| input.select_all(window, cx));
                        }
                    }
                    InputEvent::Blur => {
                        this.typing.blur(input.focus_handle(cx).is_focused(window));
                    }
                    _ => {}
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

    /// The end of a click into an input. It does not select everything if it selected something
    /// itself.
    fn enter(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entered) = self.typing.release()
            && let Some((_, input)) = self.inputs.iter().find(|(field, _)| *field == entered)
            && input.focus_handle(cx).is_focused(window)
            && input.read(cx).selected_range().is_empty()
        {
            input.update(cx, |input, cx| input.select_all(window, cx));
        }
    }

    /// Makes sliders and inputs show what the monitor says. Neither reports this as a change.
    pub(super) fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (field, input) in &self.inputs {
            let (text, selected) = (input.read(cx).value(), input.read(cx).selected_range());
            let focused = input.focus_handle(cx).is_focused(window);
            let edited = self.monitor.edited(*field);
            let was_edited = std::mem::replace(&mut self.edited[*field as usize], edited);
            let correction = self.monitor.correction(*field, &text, focused);
            let renewed = correction.is_some() || (was_edited && !edited);
            if let Some(correction) = correction {
                let all = focused && !text.is_empty() && selected == (0..text.len());
                input.update(cx, |input, cx| {
                    input.set_value(correction, window, cx);
                    if all {
                        input.select_all(window, cx);
                    }
                });
            }
            if focused && renewed {
                self.typing.renew(*field, input.read(cx).selected_range());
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
                let (asked, first) = (question.clone(), question.clone());
                // The lines follow the readings, since a reset clears what is set by then.
                let renewed = move |monitor: &Monitor| monitor.renewed(&first);
                Self::ask(question, "Reset", renewed, window, cx, move |app, window, cx| {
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

    /// Before something is lost. `renewed` is what it says after another reading, if anything.
    pub(super) fn ask(
        question: Question,
        yes: &'static str,
        renewed: impl Fn(&Monitor) -> Option<Question> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let (app, then) = (cx.weak_entity(), Rc::new(then));
        let question = RefCell::new(question);
        window.open_alert_dialog(cx, move |alert, window, cx| {
            let (app, then) = (app.clone(), then.clone());
            let mut question = question.borrow_mut();
            if let Some(now) = app.upgrade().and_then(|app| renewed(&app.read(cx).monitor)) {
                *question = now;
            }
            let Question { title, lines, detail, .. } = &*question;
            dialog(alert, title, lines, detail, None, window, cx)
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
        window.open_alert_dialog(cx, move |alert, window, cx| {
            let app = app.clone();
            dialog(alert, &question.title, &[], &question.detail, None, window, cx)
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

    /// Finds out whether a line has to come into view.
    pub(super) fn follow_focus(&mut self, layout: &Layout, window: &Window, cx: &gpui::App) {
        let focus = window.focused(cx).map(|focus| focus.downgrade());
        let still = layout.columns.is_some_and(|c| c.still);
        let scrolls = [layout.columns.is_some(), still, layout.low];
        let (before, scrolled) = self.seen.replace((focus.clone(), scrolls)).unwrap_or_default();
        let tab = focus != before && window.last_input_was_keyboard();
        let with_focus = || self.lines.iter().position(|line| line.contains_focused(window, cx));
        self.reveal = if tab || scrolls != scrolled { with_focus() } else { None };
    }

    /// Tab itself brings only the control into view, not its name and the hint.
    pub(super) fn followed(
        &self,
        i: usize,
        line: impl IntoElement,
        window: &Window,
    ) -> impl IntoElement {
        let still = Layout::of(window).columns.is_some_and(|c| c.still);
        let scroll = if still { &self.rows } else { &self.page }.clone();
        let reveal = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut gpui::App| {
            window.defer(cx, move |window, _| {
                let view = scroll.bounds();
                let by = shift((bounds.top(), bounds.bottom()), (view.top(), view.bottom()));
                if by != px(0.) {
                    let mut to = scroll.offset();
                    to.y = (to.y + by).clamp(-scroll.max_offset().y, px(0.));
                    scroll.set_offset(to);
                    window.refresh();
                }
            });
        };
        // A click beside the controls leaves the focus where it is.
        let line = div()
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(line);
        div()
            .track_focus(&self.lines[i])
            .when(self.reveal == Some(i), |this| this.on_prepaint(reveal))
            .child(line)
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
        let hint = self.monitor.hint(row);
        let edge = |field| match hint {
            Hint::Problem(_) => Some(theme.danger),
            _ => self.monitor.differs(field).then(|| unapplied(cx)),
        };
        let input = |field: Field| {
            let input = self.inputs.iter().find(|(f, _)| *f == field);
            let input =
                input.map(|(_, input)| self.input(field, input, edge(field), disabled, window, cx));
            h_flex().w(dp(INPUT)).flex_none().children(input)
        };
        let unit =
            |unit| div().w(dp(UNIT)).text_sm().text_color(theme.muted_foreground).child(unit);
        let control = match row {
            Row::Slider(field) => {
                let drawn = slider.map(|(track, slider)| {
                    let slider =
                        track::slider(field, &track, slider, edge(field), disabled, window, cx);
                    self.held(field, slider.into_any_element(), cx)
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
        let i = Row::ALL.iter().position(|r| *r == row).unwrap_or_default();
        self.followed(i, line(setting, control, hint, &self.hints[i], window, cx), window)
    }

    /// Shows by its colour that the value differs, also with the focus.
    fn input(
        &self,
        field: Field,
        input: &Entity<InputState>,
        edge: Option<Hsla>,
        disabled: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let entered = input.clone();
        let edge_bg = edge.filter(|_| !disabled);
        let number = NumberInput::new(input)
            .accessibility_label(format!("{} in {}", field.label(), field.unit()))
            .disabled(disabled)
            .focus_ring(edge.is_none())
            .when_some(edge, |this, color| this.border_color(color))
            // A disabled one is gray.
            .when_some(edge_bg, |this, color| this.bg(color.opacity(TINT)));
        // The ring of gpui-component comes with a border of its own.
        let ring = edge_bg.filter(|_| input.focus_handle(cx).is_focused(window)).map(|color| {
            let (width, radius) = (px(3.), cx.theme().radius);
            div()
                .absolute()
                .inset(-width)
                .border(width)
                .border_color(color.opacity(0.5))
                .rounded(radius + width)
        });
        div()
            .id(("input", field as usize))
            .relative()
            .flex_1()
            .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if event.button == MouseButton::Left {
                    let focused = entered.focus_handle(cx).is_focused(window);
                    let selection = focused.then(|| entered.read(cx).selected_range());
                    this.typing.press(field, selection);
                }
            }))
            .capture_any_mouse_up(cx.listener(Self::enter))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::enter))
            .child(number)
            .children(ring)
    }

    /// Knows while the mouse holds a slider.
    fn held(
        &self,
        field: Field,
        slider: AnyElement,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        // Before and after the slider itself gets the click.
        div()
            .id(("slider", field as usize))
            .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, _| {
                if event.button == MouseButton::Left {
                    this.held = Some(field);
                }
            }))
            .capture_any_mouse_up(cx.listener(Self::let_go))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::let_go))
            .child(slider)
    }

    fn let_go(&mut self, event: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if event.button == MouseButton::Left {
            self.held = None;
        }
    }

    /// Tab does nothing from an input that is not there any more. The clock lock is above
    /// everything that can be hidden.
    pub(super) fn leave_hidden_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let shown = if self.monitor.has_readings() { self.monitor.rows() } else { vec![] };
        let input = |field| self.inputs.iter().find(|(f, _)| *f == field).map(|(_, input)| input);
        let focused =
            |field: &Field| input(*field).is_some_and(|i| i.focus_handle(cx).is_focused(window));
        let mut gone =
            Row::ALL.into_iter().zip(&self.hints).filter(|(row, _)| !shown.contains(row));
        let hidden =
            gone.any(|(row, hint)| hint.is_focused(window) || row.fields().iter().any(focused));
        if !hidden {
            return;
        }
        match input(Field::MaxClock) {
            Some(input) if !shown.is_empty() && self.monitor.blocked().is_none() => {
                window.focus(&input.focus_handle(cx), cx);
            }
            // Then Tab starts at the top.
            _ => window.blur(cx),
        }
        // The focus moved after the window was drawn.
        window.defer(cx, |window, _| window.refresh());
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
        // As wide with any number, so that nothing moves.
        let count = self.monitor.count();
        let widths = (0..=Row::ALL.len())
            .map(|n| width(&Act::Apply.counted(n), rems(0.875), window, cx))
            .fold(px(0.), Pixels::max);
        let button = |act: Act| {
            Button::new(act.label())
                .label(act.counted(if act == Act::Apply { count } else { 0 }))
                .when(act == Act::Apply, |this| this.w(widths + dp_px(28., window)))
                .disabled(!self.monitor.can(act))
                .on_click(cx.listener(move |this, _, window, cx| this.act(act, window, cx)))
        };
        let summary = SharedString::from(self.monitor.summary());
        // As high as the buttons, with room for two lines.
        let summary = h_flex()
            .id("summary")
            .role(Role::Status)
            .aria_label(self.monitor.spoken_summary())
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

/// The colour of what Apply would change. The theme's own warning colour is a lemon yellow, and has
/// another meaning. On white, it has to be darker.
fn unapplied(cx: &gpui::App) -> Hsla {
    if cx.theme().is_dark() { amber_500() } else { amber_600() }
}

/// The same for text, which needs more contrast.
fn unapplied_text(cx: &gpui::App) -> Hsla {
    if cx.theme().is_dark() { amber_500() } else { amber_700() }
}

/// Where the mouse is on a slider that it just moved to `value`, from 0 to 1, and the width of that
/// in pixels at 100%. `None` if something else moved it, which counts in the slider's own steps.
/// Even while the mouse holds it, that can be a key or a screen reader.
fn pointed(held: bool, slider: &SliderState, value: f32, window: &Window) -> Option<(f32, f32)> {
    let bounds = slider.bounds();
    let at = (window.mouse_position().x - bounds.left()) / bounds.size.width;
    let at = at.clamp(0., 1.);
    let there = slider.min_value() + at * (slider.max_value() - slider.min_value());
    // The slider itself only rounds.
    let is_mouse = held && !window.last_input_was_keyboard() && (there - value).abs() < 0.6;
    is_mouse.then(|| (at, bounds.size.width / dp_px(1., window)))
}

/// The colour of the dot in front of a hint, if it has one.
fn mark(hint: &Hint, cx: &gpui::App) -> Option<Hsla> {
    let theme = cx.theme();
    match hint {
        Hint::Plain(_) => None,
        Hint::Note(_) => Some(theme.info),
        Hint::Match(_) => Some(theme.success),
        Hint::Pending(_) => Some(unapplied(cx)),
        Hint::Again(_) => Some(theme.muted_foreground),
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
        Hint::Note(text) | Hint::Match(text) | Hint::Again(text) => (theme.foreground, text),
        Hint::Pending(text) => (unapplied_text(cx), text),
        Hint::Problem(text) => (theme.danger, text),
    };
    let mark = mark.map(|color| div().size(dp(6.)).flex_none().rounded_full().bg(color));
    let summary = setting.summary();
    let Layout { stacked, width: all, .. } = Layout::of(window);
    // Next to it are the name, the mark and margins.
    let rest = if stacked { 82. } else { 270. };
    let room = all - dp_px(rest, window);
    let more = hint.full != hint.short || is_cut(&hint.short, rems(0.75), room, window, cx);
    let full = SharedString::from(hint.full);
    let name = div().text_sm().font_medium().child(setting.label);
    let now =
        div().text_xs().text_color(theme.muted_foreground).truncate().child(summary.short.clone());
    // Next to it are the name, which is a little wider than normal text, and margins.
    let used = width(setting.label, rems(0.875), window, cx) + dp_px(80., window);
    let room = all - used;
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
