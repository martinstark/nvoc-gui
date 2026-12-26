use std::{cell::Cell, rc::Rc};

use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, IconName, WindowExt,
    button::Button,
    h_flex,
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    searchable_list::SearchableListItem,
    select::{SearchableVec, Select, SelectEvent, SelectState},
    v_flex,
};

use super::{
    App,
    brief::{Names, menu_width, name_beside},
    controls::line,
    dialog,
    layout::Layout,
    scale::{dp, dp_px},
};
use crate::{
    nvoc::Target,
    profiles::{Edit, Name, Profile},
    state::Row,
};

pub(super) type Shelf = SelectState<SearchableVec<Item>>;

#[derive(Clone)]
pub(super) struct Item {
    name: Name,
    all: Names,
}

impl Item {
    fn all(names: &[Name]) -> Vec<Self> {
        let all = Names::new(names.iter().map(|name| name.to_string().into()));
        names.iter().map(|name| Self { name: name.clone(), all: all.clone() }).collect()
    }
}

impl SearchableListItem for Item {
    type Value = Name;

    fn title(&self) -> SharedString {
        self.name.to_string().into()
    }

    fn render(&self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        self.all.row(self.title(), window, cx)
    }

    fn value(&self) -> &Name {
        &self.name
    }
}

/// What a dialog for a name says.
struct Prompt {
    title: SharedString,
    detail: SharedString,
    yes: &'static str,
    name: String,
    /// The name that is to be changed.
    old: Option<Name>,
}

impl App {
    pub(super) fn new_shelf(
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Shelf> {
        let shelf = cx.new(|cx| Shelf::new(SearchableVec::new(vec![]), None, window, cx));
        subscriptions.push(cx.subscribe_in(&shelf, window, |this, _, event, window, cx| {
            if let SelectEvent::Confirm(Some(name)) = event {
                this.monitor.choose(name);
                // If that was refused, the list goes back to what it showed.
                this.changed(window, cx);
            }
        }));
        // Another window or an editor may have changed the file in the meantime.
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.monitor.forget_listing();
                this.changed(window, cx);
            }
        }));
        shelf
    }

    /// Makes the list show what the monitor says, and reads the profiles of another GPU.
    pub(super) fn sync_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(gpu) = self.monitor.begin_listing() {
            let store = self.store.clone();
            self.listing = cx.spawn_in(window, async move |this, cx| {
                let (gpu, list) = cx
                    .background_spawn(async move {
                        let list = store.list(&gpu);
                        (gpu, list)
                    })
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.monitor.shelve(&gpu, list);
                    this.changed(window, cx);
                });
            });
        }
        let names = self.monitor.profile_names();
        let picked = self.monitor.picked().map(|p| p.name.clone());
        if names == self.names && self.shelf.read(cx).selected_value() == picked.as_ref() {
            return;
        }
        self.shelf.update(cx, |shelf, cx| {
            if names != self.names {
                let items = Item::all(&names);
                shelf.set_items(SearchableVec::new(items), window, cx);
            }
            match &picked {
                Some(name) => shelf.set_selected_value(name, window, cx),
                None => shelf.set_selected_index(None, window, cx),
            }
        });
        self.names = names;
    }

    /// Changes the file, away from the thread that draws.
    fn file(&mut self, gpu: Target, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if !self.monitor.begin_filing() {
            return;
        }
        self.listing = Task::ready(());
        let store = self.store.clone();
        self.filing = cx.spawn_in(window, async move |this, cx| {
            let (gpu, edit, result, list) = cx
                .background_spawn(async move {
                    let result = store.change(&gpu, &edit);
                    let list = store.list(&gpu);
                    (gpu, edit, result, list)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let question = this.monitor.finish_filing(&gpu, edit, result, list);
                this.changed(window, cx);
                if let Some((question, edit)) = question {
                    Self::ask(
                        question,
                        "Replace",
                        |_| None,
                        window,
                        cx,
                        move |app, window, cx| {
                            app.file(gpu.clone(), edit.clone(), window, cx);
                        },
                    );
                }
            });
        });
        self.changed(window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.monitor.draft();
        // It may have said why there is none.
        self.changed(window, cx);
        let Some(draft) = draft else { return };
        let picked = self.monitor.picked().map(|p| p.name.clone());
        let prompt = Prompt {
            title: "Save as a profile".into(),
            detail: draft.detail.into(),
            yes: "Save",
            name: picked.as_ref().map(Name::to_string).unwrap_or_default(),
            old: None,
        };
        let (gpu, settings) = (draft.gpu, draft.values);
        Self::ask_name(prompt, window, cx, move |app, name, window, cx| {
            app.file(gpu.clone(), Edit::Save(Profile { name, settings }), window, cx);
        });
    }

    fn rename(&mut self, old: Name, window: &mut Window, cx: &mut Context<Self>) {
        // The dialog gives the focus back to what has it now, and the menu is gone by then.
        window.focus(&self.more, cx);
        let Some(question) = self.monitor.rename_question(&old) else { return };
        let gpu = question.target;
        let prompt = Prompt {
            title: question.title.into(),
            detail: question.detail.into(),
            yes: "Rename",
            name: old.to_string(),
            old: Some(old.clone()),
        };
        Self::ask_name(prompt, window, cx, move |app, name, window, cx| {
            if name != old {
                app.file(gpu.clone(), Edit::Rename(old.clone(), name), window, cx);
            }
        });
    }

    fn delete(&mut self, name: Name, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.more, cx);
        if let Some((question, edit)) = self.monitor.delete_question(&name) {
            let gpu = question.target.clone();
            Self::ask(
                question,
                "Delete",
                |_| None,
                window,
                cx,
                move |app, window, cx| {
                    app.file(gpu.clone(), edit.clone(), window, cx);
                },
            );
        }
    }

    fn ask_name(
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, Name, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Name");
            input.set_value(prompt.name.clone(), window, cx);
            input
        });
        let (app, then) = (cx.weak_entity(), Rc::new(then));
        let opening = Cell::new(true);
        window.open_alert_dialog(cx, move |alert, window, cx| {
            if opening.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let check = {
                let (app, input, old) = (app.clone(), input.clone(), prompt.old.clone());
                move |cx: &gpui::App| {
                    let text = input.read(cx).value();
                    let check =
                        |app: Entity<Self>| app.read(cx).monitor.check_name(&text, old.as_ref());
                    app.upgrade().map(check).unwrap_or_default()
                }
            };
            let (_, note) = check(cx);
            let (app, then) = (app.clone(), then.clone());
            let muted = cx.theme().muted_foreground;
            let note = div()
                .id("note")
                .role(Role::Status)
                .min_h(dp(20.))
                .text_sm()
                .text_color(muted)
                .child(text!(id = "text", note));
            let input = Input::new(&input).px(dp(10.)).aria_label("Name");
            let form = v_flex().gap_1().child(input).child(note).into_any_element();
            dialog(alert, &prompt.title, &[], &prompt.detail, Some(form), window, cx)
                .ok_text(prompt.yes)
                .on_ok(move |_, window, cx| {
                    let (Some(name), _) = check(cx) else { return false };
                    let _ = app.update(cx, |app, cx| then(app, name, window, cx));
                    true
                })
        });
    }

    pub(super) fn profiles(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        // Next to the list are a label, buttons and margins.
        let layout = Layout::of(window);
        let rest = if layout.stacked { 168. } else { 356. };
        let list = layout.width - dp_px(rest, window);
        let ready = self.monitor.can_file();
        let any = ready && !self.names.is_empty();
        let control = h_flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(
                div().flex_1().min_w(dp(150.)).child(
                    Select::new(&self.shelf)
                        .px(dp(10.))
                        .py(dp(8.))
                        .menu_width(menu_width(list, window))
                        .placeholder(self.monitor.profile_placeholder())
                        .accessibility_label("Profile")
                        .disabled(!any),
                ),
            )
            .child(
                Button::new("save")
                    .label("Save…")
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
            .child(
                // Another GPU gets another one, so that a menu with the names of this one closes.
                Button::new(SharedString::from(format!("more {:?}", self.monitor.selected())))
                    .track_focus(&self.more)
                    .icon(IconName::Ellipsis)
                    .accessibility_label("Rename or delete a profile")
                    .disabled(!any)
                    .dropdown_menu_with_anchor(Anchor::TopRight, filed(&self.names, cx)),
            );
        let (setting, hint) = (self.monitor.profile_setting(), self.monitor.profile_hint());
        let i = Row::ALL.len();
        self.followed(i, line(setting, control, hint, &self.hints[i], window, cx), window)
    }
}

/// The menu for one profile, with the space around it, in pixels at 100%.
const MORE: f32 = 156.;

type Filing = fn(&mut App, Name, &mut Window, &mut Context<App>);

/// The menu with what can be done to a profile that is there. It names the profile, since choosing
/// it in the list would fill in the controls.
fn filed(
    names: &[Name],
    cx: &Context<App>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
    let (names, app) = (names.to_vec(), cx.weak_entity());
    move |menu, window, cx| {
        let list = |act: Filing| {
            let (names, app) = (names.clone(), app.clone());
            move |menu: PopupMenu, window: &mut Window, _: &mut Context<PopupMenu>| {
                let room = window.viewport_size().height - px(16.);
                let menu = menu.scrollable(true).max_h(room);
                let item = |name: &Name| {
                    let (app, name) = (app.clone(), name.clone());
                    let title = SharedString::from(name.to_string());
                    let label = title.clone();
                    // The mouse has to get to the other item of the first menu.
                    let text = move |window: &mut Window, _: &mut gpui::App| {
                        name_beside(title.clone(), MORE, window)
                    };
                    PopupMenuItem::element(text).accessibility_label(label).on_click(
                        move |_, window, cx| {
                            let _ = app.update(cx, |app, cx| act(app, name.clone(), window, cx));
                        },
                    )
                };
                names.iter().map(item).fold(menu, PopupMenu::item)
            }
        };
        menu.submenu("Rename", window, cx, list(App::rename)).submenu(
            "Delete",
            window,
            cx,
            list(App::delete),
        )
    }
}
