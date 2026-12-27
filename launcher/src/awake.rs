//! Keeps the screen on while the launcher is in front and the tablet is plugged in.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

/// Holds an idle inhibitor, which keeps the screen on, whenever `window` is the active window and
/// the tablet runs on mains power. On battery the screen turns off as usual, to save power.
///
/// Power comes from UPower. Without it the launcher can't tell, so it leaves the screen alone.
pub fn keep_screen_on(window: &gtk::ApplicationWindow) {
    let state = Rc::new(ScreenOn { window: window.downgrade(), on_mains: Cell::new(false), inhibitor: Cell::new(None) });
    window.connect_is_active_notify(glib::clone!(
        #[strong]
        state,
        move |_| state.update()
    ));
    glib::spawn_future_local(async move {
        let proxy = gio::DBusProxy::for_bus_future(
            gio::BusType::System,
            gio::DBusProxyFlags::DO_NOT_AUTO_START,
            None,
            "org.freedesktop.UPower",
            "/org/freedesktop/UPower",
            "org.freedesktop.UPower",
        )
        .await;
        let proxy = match proxy {
            Ok(proxy) => proxy,
            Err(e) => {
                eprintln!("projectm-launcher: power status unknown, so the screen may turn off: {e}");
                return;
            }
        };
        let read = |proxy: &gio::DBusProxy| {
            proxy.cached_property("OnBattery").and_then(|v| v.get::<bool>()).is_some_and(|battery| !battery)
        };
        state.on_mains.set(read(&proxy));
        state.update();
        proxy.connect_local("g-properties-changed", false, move |args| {
            if let Some(proxy) = args.first().and_then(|v| v.get::<gio::DBusProxy>().ok()) {
                state.on_mains.set(read(&proxy));
                state.update();
            }
            None
        });
        // The handler only runs while the proxy exists, and it is needed for as long as the app runs.
        std::mem::forget(proxy);
    });
}

struct ScreenOn {
    window: glib::WeakRef<gtk::ApplicationWindow>,
    on_mains: Cell<bool>,
    /// The cookie of the inhibitor, while held.
    inhibitor: Cell<Option<u32>>,
}

impl ScreenOn {
    fn update(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let Some(app) = window.application() else { return };
        let wanted = window.is_active() && self.on_mains.get();
        match (wanted, self.inhibitor.take()) {
            (true, None) => {
                let flags = gtk::ApplicationInhibitFlags::IDLE;
                let cookie = app.inhibit(Some(&window), flags, Some("Showing presets while plugged in"));
                self.inhibitor.set(Some(cookie).filter(|&c| c != 0));
            }
            (false, Some(cookie)) => app.uninhibit(cookie),
            (_, unchanged) => self.inhibitor.set(unchanged),
        }
    }
}
