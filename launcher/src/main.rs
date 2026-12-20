//! projectm-launcher: the app for browsing, filtering and playing projectM presets.

mod audio;
mod estimate;
mod film;
mod gradient_label;
mod intensity;
mod onboarding;
mod progress;
mod runner;
mod scroller;
mod storage;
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
    window.fullscreen();
    // GTK doesn't add this class itself when full screen is requested before the window is shown, and
    // without it libadwaita draws rounded corners and an outline.
    window.add_css_class("fullscreen");
    window
}

/// Shows the screen that fits where the inventory is: setup until a run has been started, then its
/// progress, also after restarting the app.
fn show_screen(window: &adw::ApplicationWindow) {
    let again = glib::clone!(
        #[weak]
        window,
        move || show_screen(&window)
    );
    let screen = Inventory::open(&storage::data_dir()).and_then(|inventory| {
        // Once there is a preset browser, it takes over when a run has finished.
        if inventory.current_run()?.is_some() || inventory.has_finished_run()? {
            progress::screen(again)
        } else {
            onboarding::screen(again)
        }
    });
    let screen = screen.unwrap_or_else(|e| {
        let problem = adw::StatusPage::builder()
            .title("The launcher’s data can’t be opened")
            .description(glib::markup_escape_text(&e.to_string()))
            .build();
        problem.upcast()
    });
    window.set_content(Some(&screen));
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
