//! The menu with the settings of the app. It works without a GPU and at any time.

use std::{
    mem::replace,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};
use gpui_base::actions::SelectDown;
use gpui_component::{
    ActiveTheme, Icon, IconName,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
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

    pub(super) fn settings_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let (app, current) = (cx.weak_entity(), self.settings.scale);
        let switch = self.monitor.switch();
        Button::new("settings")
            .icon(IconName::Settings)
            .ghost()
            .accessibility_label("Settings")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                start_at(current, switch.free, menu.focus_handle(cx), window);
                let item = |scale: UiScale| {
                    let app = app.clone();
                    // Only an element can have a name of its own.
                    PopupMenuItem::element(move |_, _| scale.to_string())
                        .accessibility_label(format!("UI scale {scale}"))
                        .checked(scale == current)
                        .on_click(move |_, window, cx| {
                            let _ = app.update(cx, |app, cx| app.set_scale(scale, window, cx));
                        })
                };
                // Below the button, with a margin.
                let room = window.viewport_size().height - dp_px(64., window);
                let menu = menu
                    .accessibility_label("Settings")
                    .scrollable(true)
                    .max_h(room)
                    .item(checkbox(&switch, app.clone()))
                    .separator()
                    .label("UI scale");
                UiScale::all().map(item).fold(menu, |menu, item| menu.item(item))
            })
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

fn checkbox(switch: &Switch, app: WeakEntity<App>) -> PopupMenuItem {
    let Switch { on, free, note } = *switch;
    let state = if on { "on" } else { "off" };
    let said = note.map(|note| format!(". {note}")).unwrap_or_default();
    let name = move |_: &mut Window, cx: &mut gpui::App| {
        let note = note.map(|note| {
            div().pb(dp(4.)).text_xs().text_color(cx.theme().muted_foreground).child(note)
        });
        v_flex().child(NAME).children(note)
    };
    let icon = if on { "icons/square-check.svg" } else { "icons/square.svg" };
    PopupMenuItem::element(name)
        .icon(Icon::empty().path(icon))
        // A menu item reports only that it is checked, not that it is not.
        .accessibility_label(format!("{NAME}, {state}{said}"))
        .checked(on)
        .disabled(!free)
        .on_click(move |_, window, cx| {
            let _ = app.update(cx, |app, cx| app.set_experimental(!on, window, cx));
        })
}

/// Opens the menu with this step selected, as if one had gone down to it. `above` says whether
/// there is another item before the first step.
fn start_at(scale: UiScale, above: bool, menu: FocusHandle, window: &Window) {
    // Keys only reach what was drawn.
    window.on_next_frame(move |window, cx| {
        let steps = UiScale::all().take_while(|&s| s.factor() <= scale.factor()).count();
        for _ in 0..steps + usize::from(above) {
            menu.dispatch_action(&SelectDown, window, cx);
        }
    });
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
