//! Starts the player on a preset, or switches the open player to it.
//!
//! The player is its own program (`projectm-player`), full screen with live audio. It takes
//! commands on its standard input; `load <path>` changes the preset without restarting it, and
//! `title` and `favorite` set what its controls show. It reports on its standard output, one JSON
//! event per line; the heart in its controls is reported as a `favorite` event, and the Eco mode
//! leaf as an `eco` event.

use gtk::prelude::*;
use gtk::{gio, glib};
use projectm_inventory::{AudioSource, Settings};
use projectm_noise::Profile;
use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Which screen the player goes full screen on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    /// The tablet's own.
    #[default]
    This,
    /// The first other one attached.
    External,
}

impl Screen {
    /// The player's `--display`, which counts the main screen as 0.
    fn display(self) -> u32 {
        match self {
            Self::This => 0,
            Self::External => 1,
        }
    }
}

struct Running {
    process: gio::Subprocess,
    stdin: gio::OutputStream,
    screen: Screen,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
    static ON_STOPPED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    static ON_FAVORITE: RefCell<Option<Box<dyn Fn(bool)>>> = const { RefCell::new(None) };
    static ON_ECO: RefCell<Option<Box<dyn Fn(bool)>>> = const { RefCell::new(None) };
}

/// Calls `f` when the leaf in the player's controls is tapped, with whether Eco mode is now on.
/// Replaces any earlier one.
pub fn connect_eco(f: impl Fn(bool) + 'static) {
    ON_ECO.set(Some(Box::new(f)));
}

/// Calls `f` when the heart in the player's controls is tapped, with whether the preset is now a
/// favorite. Replaces any earlier one.
pub fn connect_favorite(f: impl Fn(bool) + 'static) {
    ON_FAVORITE.set(Some(Box::new(f)));
}

/// Fills or empties the open player's heart, if a player is open.
pub fn show_favorite(favorite: bool) {
    RUNNING.with_borrow(|running| {
        if let Some(running) = running {
            let _ = send(&running.stdin, if favorite { "favorite on" } else { "favorite off" });
        }
    });
}

/// Calls `f` whenever the player stops: closed from here, from its own close button, or by
/// failing. Replaces any earlier one.
pub fn connect_stopped(f: impl Fn() + 'static) {
    ON_STOPPED.set(Some(Box::new(f)));
}

fn stopped() {
    ON_STOPPED.with_borrow(|f| {
        if let Some(f) = f {
            f();
        }
    });
}

/// Shows `preset` (a full path) on `screen`, with its `title` and whether it is a `favorite` in
/// the controls. An open player on that screen switches to it; one on another screen is closed
/// first. `ui_scale` sizes the player's touch controls like the launcher's. `gain_db` is applied to
/// a microphone's sound, after `noise` is taken out of it; an open player keeps the gain and noise
/// it has (see [`set_gain`] and [`set_noise`]).
pub fn play(
    preset: &Path,
    title: &str,
    favorite: bool,
    settings: &Settings,
    gain_db: f64,
    noise: Option<&Profile>,
    screen: Screen,
    ui_scale: f64,
) -> Result<(), glib::Error> {
    // A name can't break the line its command is on.
    let title = title.replace(['\n', '\r'], " ");
    let switched = RUNNING.with_borrow(|running| match running {
        Some(running) if running.screen == screen => Some((|| {
            send(&running.stdin, &format!("load {}", preset.display()))?;
            send(&running.stdin, &format!("title {title}"))?;
            send(&running.stdin, if favorite { "favorite on" } else { "favorite off" })
        })()),
        _ => None,
    });
    if let Some(Ok(())) = switched {
        return Ok(());
    }
    // On the other screen, or not answering.
    close();

    let mut args: Vec<OsString> = vec![program().into(), "--preset".into(), preset.into()];
    if favorite {
        args.push("--favorite".into());
    }
    if settings.eco_mode {
        args.push("--eco".into());
    }
    let mut add = |name: &str, value: OsString| {
        args.push(name.into());
        args.push(value);
    };
    add("--fps", settings.fps.to_string().into());
    add("--mesh", format!("{}x{}", settings.mesh.0, settings.mesh.1).into());
    add("--scale", settings.render_scale.to_string().into());
    add("--eco-fps", settings.eco.fps.to_string().into());
    add("--eco-mesh", format!("{}x{}", settings.eco.mesh.0, settings.eco.mesh.1).into());
    add("--eco-scale", settings.eco.render_scale.to_string().into());
    add("--textures", settings.presets_folder.clone().into());
    add("--display", screen.display().to_string().into());
    add("--ui-scale", format!("{ui_scale:.2}").into());
    add("--title", title.into());
    if let Some(source) = audio_source(settings) {
        add("--source", source.into());
    }
    if settings.audio_source == AudioSource::Microphone && gain_db != 0.0 {
        add("--gain", format!("{gain_db:.1}").into());
    }
    if let Some(noise) = noise.filter(|_| settings.audio_source == AudioSource::Microphone) {
        add("--noise", noise.to_hex().into());
    }
    let args: Vec<&std::ffi::OsStr> = args.iter().map(OsString::as_os_str).collect();
    let process = gio::Subprocess::newv(&args, gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE)?;
    let stdin = process.stdin_pipe().expect("the player was started with a pipe for its input");
    read_events(process.stdout_pipe().expect("the player was started with a pipe for its output"));
    // Forgotten once it ends, by itself or from its close button.
    process.wait_async(
        None::<&gio::Cancellable>,
        glib::clone!(
            #[strong]
            process,
            move |_| {
                let ended = RUNNING.with_borrow_mut(|running| {
                    let ended = running.as_ref().is_some_and(|r| r.process == process);
                    if ended {
                        *running = None;
                    }
                    ended
                });
                if ended {
                    stopped();
                }
            }
        ),
    );
    RUNNING.set(Some(Running { process, stdin, screen }));
    Ok(())
}

/// Changes the gain of the open player, if there is one.
pub fn set_gain(gain_db: f64) {
    RUNNING.with_borrow(|running| {
        if let Some(running) = running
            && let Err(e) = send(&running.stdin, &format!("gain {gain_db:.1}"))
        {
            eprintln!("projectm-launcher: the player’s gain can’t be changed: {e}");
        }
    });
}

/// Changes the background noise the open player takes out of a microphone's sound; `None` stops.
pub fn set_noise(noise: Option<&Profile>) {
    RUNNING.with_borrow(|running| {
        if let Some(running) = running {
            let command = noise.map_or("noise off".to_owned(), |noise| format!("noise {}", noise.to_hex()));
            if let Err(e) = send(&running.stdin, &command) {
                eprintln!("projectm-launcher: the player’s background noise can’t be changed: {e}");
            }
        }
    });
}

/// Closes the open player, if there is one.
pub fn close() {
    let Some(running) = RUNNING.take() else { return };
    if send(&running.stdin, "quit").is_err() {
        running.process.force_exit();
    }
    stopped();
}

/// Reads the player's events until it closes its output, so that the pipe never fills, and passes
/// on the ones the launcher acts on.
fn read_events(stdout: gio::InputStream) {
    let lines = gio::DataInputStream::new(&stdout);
    glib::spawn_future_local(async move {
        while let Ok(Some(line)) = lines.read_line_utf8_future(glib::Priority::DEFAULT).await {
            if let Some(favorite) = toggle_event(&line, "favorite") {
                ON_FAVORITE.with_borrow(|f| {
                    if let Some(f) = f {
                        f(favorite);
                    }
                });
            }
            if let Some(eco) = toggle_event(&line, "eco") {
                ON_ECO.with_borrow(|f| {
                    if let Some(f) = f {
                        f(eco);
                    }
                });
            }
        }
    });
}

/// Whether the heart (`favorite`) or the leaf (`eco`) is now on, if `line` reports it being tapped.
fn toggle_event(line: &str, name: &str) -> Option<bool> {
    let event: serde_json::Value = serde_json::from_str(line).ok()?;
    (event["event"] == name).then(|| event["on"].as_bool())?
}

fn send(stdin: &gio::OutputStream, command: &str) -> Result<(), glib::Error> {
    stdin.write_all(format!("{command}\n").as_bytes(), None::<&gio::Cancellable>)?;
    stdin.flush(None::<&gio::Cancellable>)
}

/// What the player listens to: what's playing for System audio, or the chosen microphone.
fn audio_source(settings: &Settings) -> Option<String> {
    match settings.audio_source {
        AudioSource::System => Some("@DEFAULT_MONITOR@".into()),
        AudioSource::Microphone => settings.microphone.clone(),
    }
}

/// The player next to this program, or wherever it is installed.
fn program() -> PathBuf {
    const NAME: &str = "projectm-player";
    let sibling = std::env::current_exe().ok().map(|exe| exe.with_file_name(NAME));
    sibling.filter(|path| path.exists()).unwrap_or_else(|| NAME.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_heart_and_leaf_events() {
        assert_eq!(toggle_event(r#"{"event":"favorite","on":true,"t":3.2}"#, "favorite"), Some(true));
        assert_eq!(toggle_event(r#"{"event":"favorite","on":false,"t":3.2}"#, "favorite"), Some(false));
        assert_eq!(toggle_event(r#"{"event":"tap","action":"favorite","t":3.2}"#, "favorite"), None);
        assert_eq!(toggle_event("not json", "favorite"), None);
        assert_eq!(toggle_event(r#"{"event":"eco","on":true,"t":3.2}"#, "eco"), Some(true));
        assert_eq!(toggle_event(r#"{"event":"eco","on":true,"t":3.2}"#, "favorite"), None);
    }
}
