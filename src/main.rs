mod files;
mod nvoc;
mod profiles;
mod settings;
mod state;
mod ui;

use std::process::exit;

use gpui::{prelude::*, *};
use gpui_component::{Root, Theme, scroll::ScrollbarMode};

fn main() {
    gpui_platform::application().with_assets(ui::Icons).run(|cx| {
        // Without a display server GPUI starts headless and opens windows nobody can see.
        if cx.graphical_environment().is_none() {
            eprintln!("nvoc-gui: no Wayland or X11 display found");
            exit(1);
        }
        gpui_component::init(cx);
        // Content below the edge must not go unnoticed.
        Theme::set_scrollbar_mode(ScrollbarMode::Always, cx);
        let config = files::config();
        let store = profiles::Store::within(config.as_deref());
        let settings = ui::Settings::load(settings::Store::within(config.as_deref()));
        // Before the window opens, so that its first frame has the right size.
        ui::scale::apply(settings.scale(), cx);
        let screens: Vec<_> = cx.displays().iter().map(|d| d.visible_bounds().size).collect();
        let [usual, smallest] = ui::scale::window_sizes(settings.scale(), &screens);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, usual, cx)),
            app_id: Some("nvoc-gui".into()),
            titlebar: Some(TitlebarOptions { title: Some("nvoc".into()), ..Default::default() }),
            window_min_size: Some(smallest),
            ..Default::default()
        };
        let window = cx.open_window(options, |window, cx| {
            ui::scale::follow_system_appearance(window, cx);
            window.observe_window_appearance(ui::scale::follow_system_appearance).detach();
            let nvoc::Programs { pkexec, read, write } = nvoc::Programs::find();
            let client = nvoc::Client::new(read, nvoc::TIMEOUT);
            let writer = nvoc::Writer::new(pkexec, write);
            let app = cx.new(|cx| ui::App::new(client, writer, store, settings, window, cx));
            cx.new(|cx| Root::new(app, window, cx))
        });
        cx.spawn(async move |_| {
            if let Err(e) = window.await {
                eprintln!("nvoc-gui: could not open a window: {e:#}");
                exit(1);
            }
        })
        .detach();
    });
}
