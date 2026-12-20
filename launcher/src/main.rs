//! projectm-launcher: the app for browsing, filtering and playing projectM presets.

mod audio;
mod estimate;
mod gradient_label;
mod onboarding;
mod scroller;

use adw::prelude::*;
use gtk::{gdk, glib};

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
        .content(&onboarding::screen())
        .build();
    window.fullscreen();
    // GTK doesn't add this class itself when full screen is requested before the window is shown, and
    // without it libadwaita draws rounded corners and an outline.
    window.add_css_class("fullscreen");
    window
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().expect("GTK has started, so there is a display"),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
