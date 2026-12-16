//! Keeps the screen awake while playing on AC power, through the GNOME session manager's idle
//! inhibitor (what Phosh honors; same as `gnome-session-inhibit --inhibit idle`).

use zbus::blocking::{Connection, Proxy};

const INHIBIT_IDLE: u32 = 8;

pub struct IdleInhibitor {
    conn: Option<Connection>,
    cookie: Option<u32>,
}

impl IdleInhibitor {
    pub fn new() -> Self {
        Self { conn: Connection::session().ok(), cookie: None }
    }

    pub fn active(&self) -> bool {
        self.cookie.is_some()
    }

    /// Holds or releases the inhibitor. Returns an error message if the session bus or the
    /// session manager isn't reachable.
    pub fn set(&mut self, on: bool) -> Result<(), String> {
        if on == self.cookie.is_some() {
            return Ok(());
        }
        let conn = self.conn.as_ref().ok_or("no D-Bus session bus")?;
        let proxy = Proxy::new(conn, "org.gnome.SessionManager", "/org/gnome/SessionManager", "org.gnome.SessionManager")
            .map_err(|e| e.to_string())?;
        if on {
            let cookie: u32 = proxy
                .call("Inhibit", &("projectx-player", 0u32, "Playing a visualization on AC power", INHIBIT_IDLE))
                .map_err(|e| e.to_string())?;
            self.cookie = Some(cookie);
        } else if let Some(cookie) = self.cookie.take() {
            proxy.call::<_, _, ()>("Uninhibit", &(cookie,)).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// True if any mains power supply reports online.
pub fn on_ac_power() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else { return false };
    dir.flatten().any(|e| {
        let p = e.path();
        std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Mains")
            && std::fs::read_to_string(p.join("online")).is_ok_and(|o| o.trim() == "1")
    })
}
