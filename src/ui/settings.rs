//! The menu with the settings of the app. It works without a GPU and at any time.

use std::{
    cell::Cell,
    mem::replace,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};
use gpui_base::FocusTrapElement;
use gpui_component::{
    ActiveTheme, Disableable, ElementExt, IconName, Selectable, ThemeStyled,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex, v_flex,
};

use super::{
    App, scale,
    scale::{dp, dp_px},
};
use crate::{
    settings::{self, Edit, Store, Trouble, UiScale},
    state::{NAME, Switch},
};

/// How long a window that is to close waits for the settings to be saved. Another window may be
/// saving.
const PATIENCE: Duration = Duration::from_secs(1);

/// What this window uses, which may not be what is saved: another window can save later.
pub struct Settings {
    store: Store,
    scale: UiScale,
    /// At the start. After that, the monitor knows.
    pub(super) experimental: bool,
    trouble: Option<Trouble>,
    /// Whether there can be a message even before a GPU was read. Its place is there before it is.
    pub(super) touched: bool,
    queue: Queue,
    saving: Task<()>,
    /// Closes the window.
    leaving: Option<Task<()>>,
    /// Where the button for the menu is.
    place: Rc<Cell<Bounds<Pixels>>>,
    menu: Option<Menu>,
}

/// The menu while it is open. It keeps its place and its size when the scale changes, so that its
/// buttons stay below the mouse.
struct Menu {
    /// Of its upper right corner, from the edges of the window.
    top: Pixels,
    right: Pixels,
    rem: Pixels,
    focus: FocusHandle,
    /// Of the buttons for a smaller and a larger scale.
    steps: [FocusHandle; 2],
    /// What had the focus before.
    before: Option<FocusHandle>,
}

/// Changes are saved one after the other, so that the last one stays.
#[derive(Default)]
struct Queue {
    next: Option<Edit>,
    /// Whether someone takes what is in here.
    busy: bool,
}

impl Queue {
    /// Returns whether the caller has to start saving.
    fn put(&mut self, edit: Edit) -> bool {
        self.next = Some(edit.over(self.next.unwrap_or_default()));
        !replace(&mut self.busy, true)
    }

    /// What to save now. After the last one, the next `put` starts again.
    fn take(&mut self) -> Option<Edit> {
        let next = self.next.take();
        self.busy = next.is_some();
        next
    }

    /// Takes back what could not be saved. Returns it if nothing else is waiting: otherwise it is
    /// tried again together with that.
    fn fail(&mut self, edit: Edit) -> Option<Edit> {
        match &mut self.next {
            Some(next) => {
                *next = next.over(edit);
                None
            }
            None => Some(edit),
        }
    }
}

impl Settings {
    pub fn load(store: Store) -> Self {
        let (settings::Settings { scale, experimental }, trouble) = store.load();
        Self {
            store,
            scale,
            experimental,
            touched: trouble.is_some() || experimental,
            trouble,
            queue: Queue::default(),
            saving: Task::ready(()),
            leaving: None,
            place: Rc::default(),
            menu: None,
        }
    }

    pub fn scale(&self) -> UiScale {
        self.scale
    }
}

impl App {
    pub(super) fn report_settings(&mut self) {
        if let Some(trouble) = self.settings.trouble.take() {
            self.monitor.settings_unread(&trouble);
            self.sync_messages();
        }
    }

    pub(super) fn settings_button(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let (place, menu) = (self.settings.place.clone(), self.settings.menu.as_ref());
        let button = Button::new("settings")
            .icon(IconName::Settings)
            .ghost()
            .selected(menu.is_some())
            .aria_expanded(menu.is_some())
            .accessibility_label("Settings")
            .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(window, cx)));
        div()
            .on_prepaint(move |bounds, _, _| place.set(bounds))
            .child(button)
            .children(menu.map(|menu| self.menu(menu, window, cx)))
    }

    fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.menu.is_some() {
            return self.close_menu(window, cx);
        }
        let place = self.settings.place.get();
        let menu = Menu {
            top: place.bottom() + dp_px(4., window),
            right: window.viewport_size().width - place.right(),
            rem: window.rem_size(),
            focus: cx.focus_handle(),
            steps: [cx.focus_handle(), cx.focus_handle()],
            before: window.focused(cx),
        };
        window.focus(&menu.focus, cx);
        self.settings.menu = Some(menu);
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.settings.menu.take() else { return };
        if menu.focus.contains_focused(window, cx) {
            match menu.before {
                Some(before) => window.focus(&before, cx),
                None => window.blur(cx),
            }
        }
        cx.notify();
    }

    fn menu(&self, menu: &Menu, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (scale, switch) = (self.settings.scale, self.monitor.switch());
        // Everything is measured with the rem size of the menu.
        let step = |up: bool| {
            let (icon, name) = match up {
                true => (IconName::Plus, "Larger UI"),
                false => (IconName::Minus, "Smaller UI"),
            };
            Button::new(name)
                .icon(icon)
                .accessibility_label(name)
                .track_focus(&menu.steps[usize::from(up)])
                .disabled(scale.step(up).is_none())
                .on_click(cx.listener(move |this, _, window, cx| this.step_scale(up, window, cx)))
        };
        let value = div()
            .id("value")
            .role(Role::Status)
            .aria_label(format!("UI scale {scale}"))
            .w(dp(56.))
            .flex_none()
            .text_center()
            .child(scale.to_string());
        let stepper = h_flex()
            .id("scale")
            .role(Role::Group)
            .aria_label("UI scale")
            .justify_between()
            .child("UI scale")
            .child(h_flex().gap_1().child(step(false)).child(value).child(step(true)));
        let size = window.viewport_size();
        let margin = px(8.);
        let place = self.settings.place.clone();
        let panel = v_flex()
            .id("panel")
            .role(Role::Dialog)
            .aria_label("Settings")
            .occlude()
            .popover_style(cx)
            .text_color(theme.popover_foreground)
            .text_size(dp(14.))
            .w(dp(240.))
            .max_w(size.width - margin * 2.)
            .max_h(size.height - margin * 2.)
            .p_3()
            .gap_3()
            .child(stepper)
            .child(div().h(px(1.)).flex_none().bg(theme.border))
            .child(checkbox(&switch, cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close_menu(window, cx);
                }
            }))
            // The button closes it by itself.
            .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if !place.get().contains(&event.position) {
                    this.close_menu(window, cx);
                }
            }))
            .focus_trap("settings-menu", &menu.focus);
        let at = point(size.width - menu.right, menu.top);
        deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .position(at)
                .snap_to_window_with_margin(margin)
                .child(Zoomed { rem: menu.rem, child: panel.into_any_element() }),
        )
        .with_priority(1)
    }

    fn step_scale(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scale) = self.settings.scale.step(up) else { return };
        self.set_scale(scale, window, cx);
        // The last step switches its button off, which would lose the focus. The other button does
        // not get it, since a key that is held down would go back.
        if let Some(menu) = &self.settings.menu
            && scale.step(up).is_none()
            && menu.steps[usize::from(up)].is_focused(window)
        {
            window.focus(&menu.focus, cx);
        }
    }

    fn set_scale(&mut self, to: UiScale, window: &mut Window, cx: &mut Context<Self>) {
        self.messages.zoom(to.factor() / self.settings.scale.factor());
        self.settings.scale = to;
        self.settings.touched = true;
        scale::apply(to, cx);
        // Also if it is the same as before, since another window may have saved something else.
        self.keep(Edit { scale: Some(to), ..Edit::default() }, window, cx);
        cx.notify();
    }

    fn set_experimental(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A write may have started since the menu opened.
        if self.monitor.set_experimental(on) {
            self.settings.touched = true;
            self.keep(Edit { experimental: Some(on), ..Edit::default() }, window, cx);
            self.changed(window, cx);
        }
    }

    fn keep(&mut self, edit: Edit, window: &Window, cx: &mut Context<Self>) {
        if self.settings.queue.put(edit) {
            self.settings.saving = self.save_settings(window, cx);
        }
    }

    fn save_settings(&self, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(Some((store, edit))) = this.update(cx, |this, _| {
                let next = this.settings.queue.take()?;
                Some((this.settings.store.clone(), next))
            }) {
                let result = cx.background_spawn(async move { store.save(edit) }).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Err(e) = result
                        && let Some(edit) = this.settings.queue.fail(edit)
                    {
                        this.monitor.settings_unsaved(edit, &e);
                        this.changed(window, cx);
                    }
                });
            }
        })
    }

    /// Whether the window may close at once. Otherwise it closes by itself as soon as the settings
    /// are saved, or did not get saved in time. A second try does not wait.
    pub(super) fn may_close(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if !self.settings.queue.busy || self.settings.leaving.is_some() {
            return true;
        }
        // Then the question was answered with yes.
        let asked = self.monitor.closing_question().is_some();
        self.settings.leaving = Some(cx.spawn_in(window, async move |this, cx| {
            let until = Instant::now() + PATIENCE;
            let busy = |this: &Self, _: &gpui::App| this.settings.queue.busy;
            while Instant::now() < until && this.read_with(cx, busy).unwrap_or(false) {
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }
            let _ = this.update_in(cx, |this, window, _| {
                this.settings.leaving = None;
                // A write may have started in the meantime.
                if asked || this.monitor.closing_question().is_none() {
                    window.remove_window();
                }
            });
        }));
        false
    }
}

fn checkbox(switch: &Switch, cx: &Context<App>) -> impl IntoElement + use<> {
    let Switch { on, free, note } = *switch;
    let said = note.map(|note| format!(". {note}")).unwrap_or_default();
    let note = note.map(|note| div().text_xs().text_color(cx.theme().muted_foreground).child(note));
    Checkbox::new("experimental")
        .label(NAME)
        .accessibility_label(format!("{NAME}{said}"))
        .checked(on)
        .disabled(!free)
        .children(note)
        .on_click(cx.listener(|this, on, window, cx| this.set_experimental(*on, window, cx)))
}

/// Something with a rem size of its own.
struct Zoomed {
    rem: Pixels,
    child: AnyElement,
}

impl Element for Zoomed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (LayoutId, ()) {
        (window.with_rem_size(Some(self.rem), |window| self.child.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        window.with_rem_size(Some(self.rem), |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        window.with_rem_size(Some(self.rem), |window| self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, Queue, UiScale};

    #[test]
    fn scales_are_saved_one_after_the_other_and_the_last_one_stays() {
        let [a, b, c] =
            [0, 5, 10].map(|i| Edit { scale: UiScale::all().nth(i), ..Edit::default() });
        let mut queue = Queue::default();
        assert!(queue.put(a));
        assert_eq!(queue.take(), Some(a));
        // While that is saved.
        assert!(!queue.put(b) && !queue.put(c));
        assert!(queue.busy);
        assert_eq!(queue.take(), Some(c));
        assert!(queue.busy);
        assert_eq!(queue.take(), None);
        assert!(!queue.busy);
        assert!(queue.put(b));
        assert_eq!((queue.take(), queue.take()), (Some(b), None));
    }

    #[test]
    fn a_change_of_one_setting_does_not_replace_a_change_of_another() {
        let scale = |i| Edit { scale: UiScale::all().nth(i), ..Edit::default() };
        let switch = |on| Edit { experimental: Some(on), ..Edit::default() };
        let mut queue = Queue::default();
        assert!(queue.put(scale(1)));
        assert_eq!(queue.take(), Some(scale(1)));
        assert!(!queue.put(switch(true)) && !queue.put(scale(2)) && !queue.put(switch(false)));
        // What failed goes along with what is waiting, but does not replace anything newer.
        assert_eq!(queue.fail(scale(1)), None);
        let both = Edit { experimental: Some(false), ..scale(2) };
        assert_eq!(queue.take(), Some(both));
        assert!(!queue.put(scale(3)));
        assert_eq!(queue.fail(switch(true)), None);
        assert_eq!(queue.take(), Some(Edit { experimental: Some(true), ..scale(3) }));
        assert_eq!(queue.fail(scale(3)), Some(scale(3)));
        assert_eq!(queue.take(), None);
    }
}
