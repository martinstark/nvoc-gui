//! The menu with the settings of the app. It works without a GPU and at any time.

use std::{
    mem::replace,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};
use gpui_base::actions::SelectDown;
use gpui_component::{
    IconName,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

use super::{App, scale};
use crate::settings::{Store, Trouble, UiScale};

/// How long a window that is to close waits for the scale to be saved. Another window may be saving.
const PATIENCE: Duration = Duration::from_secs(1);

/// What this window uses, which may not be what is saved: another window can save later.
pub struct Settings {
    store: Store,
    scale: UiScale,
    trouble: Option<Trouble>,
    /// Whether there can be a message even before a GPU was read. Its place is there before it is.
    pub(super) touched: bool,
    queue: Queue,
    saving: Task<()>,
    /// Closes the window.
    leaving: Option<Task<()>>,
}

/// Scales are saved one after the other, so that the last one stays.
#[derive(Default)]
struct Queue {
    next: Option<UiScale>,
    /// Whether someone takes what is in here.
    busy: bool,
}

impl Queue {
    /// Returns whether the caller has to start saving.
    fn put(&mut self, scale: UiScale) -> bool {
        self.next = Some(scale);
        !replace(&mut self.busy, true)
    }

    /// What to save now. After the last one, the next `put` starts again.
    fn take(&mut self) -> Option<UiScale> {
        let next = self.next.take();
        self.busy = next.is_some();
        next
    }
}

impl Settings {
    pub fn load(store: Store) -> Self {
        let (scale, trouble) = match store.load() {
            Ok(scale) => (scale, None),
            Err(trouble) => (UiScale::default(), Some(trouble)),
        };
        Self {
            store,
            scale,
            touched: trouble.is_some(),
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
        Button::new("settings")
            .icon(IconName::Settings)
            .ghost()
            .accessibility_label("Settings")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                start_at(current, menu.focus_handle(cx), window);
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
                let menu = menu.accessibility_label("Settings").scrollable(true).label("UI scale");
                UiScale::all().map(item).fold(menu, |menu, item| menu.item(item))
            })
    }

    fn set_scale(&mut self, to: UiScale, window: &mut Window, cx: &mut Context<Self>) {
        self.messages.zoom(to.factor() / self.settings.scale.factor());
        self.settings.scale = to;
        self.settings.touched = true;
        scale::apply(to, cx);
        // Also if it is the same as before, since another window may have saved something else.
        if self.settings.queue.put(to) {
            self.settings.saving = self.save_settings(window, cx);
        }
        cx.notify();
    }

    fn save_settings(&self, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(Some((store, scale))) = this.update(cx, |this, _| {
                let next = this.settings.queue.take()?;
                Some((this.settings.store.clone(), next))
            }) {
                let result = cx.background_spawn(async move { store.save(scale) }).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if let (Err(e), None) = (result, this.settings.queue.next) {
                        this.monitor.scale_unsaved(scale, &e);
                        this.changed(window, cx);
                    }
                });
            }
        })
    }

    /// Whether the window may close at once. Otherwise it closes by itself as soon as the scale is
    /// saved, or did not get saved in time. A second try does not wait.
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

/// Opens the menu with this step selected, as if one had gone down to it.
fn start_at(scale: UiScale, menu: FocusHandle, window: &Window) {
    // Keys only reach what was drawn.
    window.on_next_frame(move |window, cx| {
        for _ in UiScale::all().take_while(|&s| s.factor() <= scale.factor()) {
            menu.dispatch_action(&SelectDown, window, cx);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Queue, UiScale};

    #[test]
    fn scales_are_saved_one_after_the_other_and_the_last_one_stays() {
        let [a, b, c] = [0, 5, 10].map(|i| UiScale::all().nth(i).unwrap());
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
}
