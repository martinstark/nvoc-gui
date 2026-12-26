mod brief;
mod chart;
mod controls;
mod icons;
mod layout;
mod messages;
mod profiles;
pub mod scale;
mod settings;
mod track;
mod typing;

use std::time::{Duration, Instant};

use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Icon, IconName, InteractiveElementExt, Sizable, StyledExt, WindowExt,
    dialog::{AlertDialog, DialogDescription, DialogId},
    h_flex,
    input::InputState,
    scroll::ScrollableElement,
    searchable_list::SearchableListItem,
    select::{SearchableVec, Select, SelectEvent, SelectState},
    slider::SliderState,
    v_flex,
};
use rustix::time::{ClockId, clock_gettime};

use crate::{
    nvoc::{Client, Writer},
    profiles::{Name, Store},
    state::{Choice, Field, GpuId, Message, Metric, Monitor, Poll, Row, Severity, Value, interval},
};
use brief::{Names, explain, is_cut, menu_width};
use chart::chart;
pub use icons::Icons;
use layout::{CHART, CHART_GAP, GAP, Layout};
use messages::Messages;
use scale::{dp, dp_px};
pub use settings::Settings;
use typing::Typing;

const TICK: Duration = Duration::from_secs(1);

/// Time since boot, which goes on during suspend, unlike `Instant`.
fn now() -> Duration {
    clock_gettime(ClockId::Boottime).try_into().unwrap_or_default()
}

#[derive(Clone)]
struct Item {
    choice: Choice,
    all: Names,
}

impl SearchableListItem for Item {
    type Value = GpuId;

    fn title(&self) -> SharedString {
        self.choice.label.clone().into()
    }

    fn render(&self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        self.all.row(self.title(), window, cx)
    }

    fn value(&self) -> &GpuId {
        &self.choice.id
    }
}

type Picker = SelectState<SearchableVec<Item>>;

pub struct App {
    monitor: Monitor,
    picker: Entity<Picker>,
    /// Of the picker while its list is closed.
    picker_focus: FocusHandle,
    /// What the picker holds.
    choices: Vec<Choice>,
    /// Whether the latest reading was drawn. GPUI draws only when the compositor asks for a frame.
    drawn: bool,
    client: Client,
    writer: Writer,
    store: Store,
    sliders: Vec<(Field, Entity<SliderState>)>,
    inputs: Vec<(Field, Entity<InputState>)>,
    typing: Typing,
    /// Which fields had edits when the inputs were last brought up to date.
    edited: [bool; Field::ALL.len()],
    /// The slider that the mouse button went down on, until it is up.
    held: Option<Field>,
    shelf: Entity<profiles::Shelf>,
    /// What the shelf holds.
    names: Vec<Name>,
    /// Of the button that renames and deletes profiles.
    more: FocusHandle,
    messages: Messages,
    settings: Settings,
    /// Of everything above the messages, and of the controls while the charts stay.
    page: ScrollHandle,
    rows: ScrollHandle,
    /// Of the hints below the settings and the profiles.
    hints: [FocusHandle; Row::ALL.len() + 1],
    /// Of everything in the same lines. They never have the focus themselves.
    lines: [FocusHandle; Row::ALL.len() + 1],
    /// Where the focus was when the window was last drawn, and what scrolled.
    seen: Option<(Option<WeakFocusHandle>, [bool; 3])>,
    /// The line that comes into view, because it got the focus or something else scrolls now.
    reveal: Option<usize>,
    /// The question before the window closes, while it is open.
    closing: Option<DialogId>,
    poll: Task<()>,
    work: Task<()>,
    listing: Task<()>,
    filing: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl App {
    pub fn new(
        client: Client,
        writer: Writer,
        store: Store,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let picker = cx.new(|cx| Picker::new(SearchableVec::new(vec![]), None, window, cx));
        let picked = cx.subscribe_in(&picker, window, |this, _, event, window, cx| {
            if let SelectEvent::Confirm(Some(id)) = event {
                this.monitor.select(id.clone());
                this.changed(window, cx);
            }
        });
        let (sliders, inputs, mut _subscriptions) = Self::new_controls(window, cx);
        _subscriptions.push(picked);
        _subscriptions.push(cx.on_focus_lost(window, Self::leave_hidden_input));
        let shelf = Self::new_shelf(&mut _subscriptions, window, cx);
        Self::ask_before_closing(window, cx);
        let mut app = Self {
            monitor: Monitor::new(settings.experimental),
            picker_focus: picker.focus_handle(cx),
            picker,
            choices: vec![],
            drawn: false,
            poll: Self::start_polling(client.clone(), window, cx),
            client,
            writer,
            store,
            sliders,
            inputs,
            typing: Typing::default(),
            edited: [false; Field::ALL.len()],
            held: None,
            shelf,
            names: vec![],
            more: cx.focus_handle(),
            messages: Messages::new(cx),
            settings,
            page: ScrollHandle::new(),
            rows: ScrollHandle::new(),
            hints: std::array::from_fn(|_| cx.focus_handle()),
            lines: std::array::from_fn(|_| cx.focus_handle()),
            seen: None,
            reveal: None,
            closing: None,
            work: Task::ready(()),
            listing: Task::ready(()),
            filing: Task::ready(()),
            _subscriptions,
        };
        app.report_settings();
        app
    }

    fn start_polling(client: Client, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            // Ends with the window.
            let _ = poll(client, this, cx).await;
        })
    }

    /// Call this after every change of the monitor.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_picker(window, cx);
        self.sync_controls(window, cx);
        self.sync_profiles(window, cx);
        self.sync_messages();
        cx.notify();
    }

    fn sync_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choices = self.monitor.choices();
        if choices == self.choices {
            return;
        }
        let all = Names::new(choices.iter().map(|c| c.label.clone().into()));
        let items = choices.iter().cloned().map(|choice| Item { choice, all: all.clone() });
        let items = SearchableVec::new(items.collect::<Vec<_>>());
        self.picker.update(cx, |picker, cx| {
            picker.set_items(items, window, cx);
            if let Some(id) = self.monitor.selected() {
                picker.set_selected_value(id, window, cx);
            }
        });
        self.choices = choices;
    }

    /// As high with a GPU as without one.
    fn header(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let driver = self.monitor.driver().map(|d| format!("Driver {d}"));
        // Keeps its place also without a text.
        let driver = div()
            .flex_none()
            .truncate()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .children(driver.map(|d| text!(id = "driver", d)));
        let (beside, below) = if Layout::of(window).narrow {
            (None, Some(driver.h(dp(20.))))
        } else {
            (Some(driver.w(dp(140.)).text_right()), None)
        };
        let gpu = (!self.choices.is_empty()).then(|| self.gpu(window, cx));
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .h_8()
                    .gap_4()
                    .justify_between()
                    .child(div().flex_1().min_w_0().max_w(dp(WIDEST)).children(gpu))
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .children(beside)
                            .child(self.settings_button(window, cx)),
                    ),
            )
            .children(below)
    }

    fn gpu(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        // Next to it are the driver, the settings and margins.
        let rest = if Layout::of(window).narrow { 80. } else { 228. };
        let width = (window.viewport_size().width - dp_px(rest, window)).min(dp_px(WIDEST, window));
        let selected = self.choices.iter().find(|c| Some(&c.id) == self.monitor.selected());
        // The label is next to an arrow and margins.
        let closed = self.picker.focus_handle(cx) == self.picker_focus;
        let cut = selected
            .filter(|_| closed)
            .map(|c| SharedString::from(c.label.clone()))
            .filter(|label| is_cut(label, rems(0.875), width - dp_px(48., window), window, cx));
        // The list has every name in full.
        div()
            .id("gpu")
            .when_some(cut, |this, name| {
                this.tooltip(move |window, cx| explain(name.clone(), window, cx))
            })
            .child(
                Select::new(&self.picker)
                    .px(dp(10.))
                    .py(dp(8.))
                    .menu_width(menu_width(width, window))
                    .accessibility_label("GPU"),
            )
    }

    fn charts(&self, now: Duration, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let card = |metric: Metric| {
            v_flex()
                .flex_1()
                .min_w_0()
                .min_h(dp(CHART))
                .px_3()
                .py_1()
                .border_1()
                .border_color(cx.theme().border)
                .rounded(cx.theme().radius)
                .child(
                    h_flex()
                        .justify_between()
                        .items_baseline()
                        .child(label(metric.label(), cx))
                        .child(value(self.monitor.value(metric), cx).text_xl()),
                )
                .child(div().flex_1().min_h_0().child(chart(
                    metric,
                    self.monitor.spoken(metric),
                    self.monitor.history(metric),
                    now,
                    cx,
                )))
        };
        let layout = Layout::of(window);
        let across = match layout.columns {
            Some(columns) => columns.charts,
            None if layout.narrow => 1,
            None => 2,
        };
        // Beside the controls, they have all the height for themselves.
        let highest = if layout.columns.is_some() { 960. } else { 314. };
        let rows = Metric::ALL.chunks(across);
        let row = |r: &[Metric]| {
            let cards = r.iter().map(|&m| card(m));
            h_flex().flex_1().items_stretch().gap(dp(CHART_GAP)).children(cards)
        };
        let max = rows.len() as f32 * (highest + CHART_GAP) - CHART_GAP;
        let max = if layout.narrow { 640. } else { max };
        v_flex()
            .flex_1()
            .min_w_0()
            .max_h(dp(max))
            .gap(dp(CHART_GAP))
            .children(rows.map(row).collect::<Vec<_>>())
    }

    /// The controls with the charts below or beside them. Elements keep their ids in every layout,
    /// and so the focus and open menus.
    fn body(&self, now: Duration, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let columns = Layout::of(window).columns;
        let still = columns.is_some_and(|c| c.still);
        // Room for the ring of the first control, and for the scrollbar.
        let (above, beside) = (dp(4.), dp(8.));
        let rows = div().id("controls").child(self.controls(window, cx)).when(still, |this| {
            this.size_full()
                .pt(above)
                .pr(beside)
                .overflow_y_scroll()
                .lock_scroll_axis()
                .track_scroll(&self.rows)
        });
        let rows = div()
            .relative()
            .child(rows)
            .when_some(columns, |this, columns| this.flex_none().w(columns.controls))
            .when(still, |this| this.mt(-above).vertical_scrollbar(&self.rows));
        div()
            .flex()
            .flex_1()
            .map(|this| match columns {
                Some(_) => this.flex_row().gap(dp(GAP)),
                None => this.flex_col().gap_3(),
            })
            .when(still, |this| this.min_h_0())
            .child(rows)
            .child(self.charts(now, window, cx))
    }
}

/// How wide the list of GPUs gets, in pixels at 100%.
const WIDEST: f32 = 380.;

/// Reads until the window closes.
async fn poll(client: Client, app: WeakEntity<App>, cx: &mut AsyncWindowContext) -> Result<()> {
    let mut every = TICK;
    loop {
        let started = Instant::now();
        let info = {
            let client = client.clone();
            cx.background_spawn(async move { client.info() }).await
        };
        let poll = Poll { at: now(), took: started.elapsed(), every };
        let check = app.update_in(cx, |app, window, cx| {
            app.monitor.record(info, poll);
            app.changed(window, cx);
            app.drawn = false;
            app.monitor.check_due(poll.at)
        })?;
        if check {
            let client = client.clone();
            let result = cx.background_spawn(async move { client.capabilities() }).await;
            app.update_in(cx, |app, window, cx| {
                app.monitor.record_check(result, now());
                app.changed(window, cx);
            })?;
        }
        // Short waits, so a window that is shown again does not wait for the slow interval.
        every = TICK;
        loop {
            let wait = TICK.saturating_sub(started.elapsed());
            cx.background_executor().timer(if wait.is_zero() { TICK } else { wait }).await;
            // Some compositors, like Sway 1.12, never report hidden windows but stop drawing them.
            let interval =
                app.update_in(cx, |app, window, _| interval(window.is_visible() && app.drawn))?;
            every = every.max(interval);
            if started.elapsed() >= interval {
                break;
            }
        }
    }
}

/// Asks something. In a small window everything between the title and the buttons scrolls, and
/// what one has to fill in comes first. So it does if there are `lines` with facts to go through.
fn dialog(
    alert: AlertDialog,
    title: &str,
    lines: &[String],
    detail: &str,
    form: Option<AnyElement>,
    window: &Window,
    cx: &gpui::App,
) -> AlertDialog {
    let detail = SharedString::from(detail.to_owned());
    let alert = alert
        .width(dp_px(448., window))
        .p(dp(16.))
        .title(SharedString::from(title.to_owned()))
        .confirm();
    let layout = Layout::of(window);
    if !(layout.narrow || layout.low || !lines.is_empty()) {
        return alert.description(detail).children(form);
    }
    let line = |(i, line): (usize, &String)| {
        let line = SharedString::from(line.clone());
        div().id(i).role(Role::ListItem).aria_label(line.clone()).child(line)
    };
    let lines = (!lines.is_empty()).then(|| {
        v_flex()
            .id("lines")
            .role(Role::List)
            .gap_0p5()
            .text_sm()
            .text_color(cx.theme().foreground)
            .children(lines.iter().enumerate().map(line))
    });
    // Screen readers find it as a text of its own.
    let detail =
        (!detail.is_empty()).then(|| DialogDescription::new().child(text!(id = "detail", detail)));
    alert.child(v_flex().gap_2().children(form).children(lines).children(detail))
}

fn label(text: &'static str, cx: &gpui::App) -> Div {
    div().text_sm().text_color(cx.theme().muted_foreground).child(text)
}

fn value(value: Value, cx: &gpui::App) -> Div {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .items_baseline()
        .gap_1()
        .font_medium()
        .when(value.unit.is_empty() && value.number == "n/a", |this| this.text_color(muted))
        .child(value.number)
        .when(!value.unit.is_empty(), |this| {
            this.child(div().text_sm().font_normal().text_color(muted).child(value.unit))
        })
}

/// Stands in for the readings when there are none.
fn placeholder(message: Message, cx: &gpui::App) -> impl IntoElement {
    let theme = cx.theme();
    let icon = (message.severity > Severity::Info).then(|| icon(message.severity, cx).large());
    v_flex()
        .id("problem")
        .role(Role::Alert)
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .p_4()
        .text_center()
        .children(icon)
        .child(div().text_lg().font_medium().child(text!(id = "title", message.title)))
        .child(
            div()
                .max_w(dp(440.))
                .text_color(theme.muted_foreground)
                .child(text!(id = "detail", message.detail)),
        )
}

fn icon(severity: Severity, cx: &gpui::App) -> Icon {
    let theme = cx.theme();
    let (icon, color) = match severity {
        Severity::Success => (IconName::Check, theme.success),
        Severity::Info => (IconName::Info, theme.muted_foreground),
        Severity::Warning => (IconName::TriangleAlert, theme.warning),
        Severity::Error => (IconName::CircleX, theme.danger),
    };
    Icon::new(icon).text_color(color)
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = true;
        let now = now();
        let layout = Layout::of(window);
        if window.has_active_dialog(cx) {
            // It would lie on top of that.
            self.close_menu(window, cx);
        }
        self.follow_focus(&layout, window, cx);
        let page = v_flex().flex_1().p_4().gap_3().child(self.header(window, cx));
        // Then only the controls scroll.
        let still = self.monitor.has_readings() && layout.columns.is_some_and(|c| c.still);
        let page = if self.monitor.has_readings() {
            page.child(self.body(now, window, cx)).when(still, |this| this.min_h_0())
        } else {
            page.children(self.monitor.problem().map(|m| placeholder(m, cx)))
        };
        let footer =
            (self.monitor.ready() || self.settings.touched).then(|| self.footer(now, window, cx));
        let (within, below) = if layout.low { (footer, None) } else { (None, footer) };
        let content = v_flex()
            .map(|this| if still { this.h_full() } else { this.min_h_full().flex_none() })
            .child(page)
            .children(within);
        let page = v_flex().id("page").size_full().child(content).when(!still, |this| {
            this.overflow_y_scroll().lock_scroll_axis().track_scroll(&self.page)
        });
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(page)
                    .when(!still, |this| this.vertical_scrollbar(&self.page)),
            )
            .children(below)
    }
}
