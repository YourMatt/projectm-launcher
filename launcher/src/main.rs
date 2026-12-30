//! projectm-launcher: the app for browsing, filtering and playing projectM presets.

mod audio;
mod awake;
mod browser;
mod details;
mod estimate;
mod film;
mod gradient_label;
mod intensity;
mod microphones;
mod onboarding;
mod player;
mod preferences;
mod progress;
mod ratio_bin;
mod runner;
mod scroller;
mod stop_slider;
mod storage;
mod tile_grid;
mod widgets;

use adw::prelude::*;
use gtk::{gdk, glib};
use projectm_inventory::Inventory;

const APP_ID: &str = "io.github.YourMatt.ProjectMLauncher";

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        // The design is dark only.
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        load_css();
    });
    app.connect_activate(|app| {
        // Starting the app again brings up the window that is already open.
        let window = app.active_window().unwrap_or_else(|| build_window(app).upcast());
        window.present();
    });
    app.run()
}

fn build_window(app: &adw::Application) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("ProjectM Launcher")
        .default_width(960)
        .default_height(640)
        .build();
    show_screen(&window);
    awake::keep_screen_on(window.upcast_ref());
    window.fullscreen();
    // GTK doesn't add this class itself when full screen is requested before the window is shown, and
    // without it libadwaita draws rounded corners and an outline.
    window.add_css_class("fullscreen");
    window
}

#[derive(Clone, Copy)]
enum Screen {
    Setup,
    Progress,
    Browser,
}

/// Shows the screen that fits where the inventory is: setup until a run has been started, its
/// progress while it is unfinished, also after restarting the app, then the browser.
fn show_screen(window: &adw::ApplicationWindow) {
    let screen = Inventory::open(&storage::data_dir()).and_then(|inventory| {
        Ok(if inventory.current_run()?.is_some() {
            Screen::Progress
        } else if inventory.has_finished_run()? {
            Screen::Browser
        } else {
            Screen::Setup
        })
    });
    match screen {
        Ok(screen) => show(window, screen),
        Err(e) => show_problem(window, &e),
    }
}

fn show(window: &adw::ApplicationWindow, screen: Screen) {
    let again = glib::clone!(
        #[weak]
        window,
        move || show_screen(&window)
    );
    let browse = glib::clone!(
        #[weak]
        window,
        move || show(&window, Screen::Browser)
    );
    let content = match screen {
        Screen::Setup => onboarding::screen(again),
        // Skipping ahead leaves the run unfinished, so a restart comes back here.
        Screen::Progress => progress::screen(again, browse),
        Screen::Browser => browser::screen(glib::clone!(
            #[weak]
            window,
            move || show(&window, Screen::Progress)
        )),
    };
    match content {
        Ok(content) => window.set_content(Some(&content)),
        Err(e) => show_problem(window, &e),
    }
}

fn show_problem(window: &adw::ApplicationWindow, e: &projectm_inventory::Error) {
    let problem = adw::StatusPage::builder()
        .title("The launcher’s data can’t be opened")
        .description(glib::markup_escape_text(&e.to_string()))
        .build();
    window.set_content(Some(&problem));
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().expect("GTK has started, so there is a display"),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
