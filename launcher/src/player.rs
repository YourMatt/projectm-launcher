//! Starts the player on a preset, or switches the open player to it.
//!
//! The player is its own program (`projectm-player`), full screen with live audio. It takes
//! commands on its standard input; `load <path>` changes the preset without restarting it.

use gtk::prelude::*;
use gtk::{gio, glib};
use projectm_inventory::{AudioSource, Settings};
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

/// Shows `preset` (a full path) on `screen`. An open player on that screen switches to it; one on
/// another screen is closed first. `ui_scale` sizes the player's touch controls like the
/// launcher's.
pub fn play(preset: &Path, settings: &Settings, screen: Screen, ui_scale: f64) -> Result<(), glib::Error> {
    let switched = RUNNING.with_borrow(|running| match running {
        Some(running) if running.screen == screen => Some(send(&running.stdin, &format!("load {}", preset.display()))),
        _ => None,
    });
    if let Some(Ok(())) = switched {
        return Ok(());
    }
    // On the other screen, or not answering.
    close();

    let mut args: Vec<OsString> = vec![program().into(), "--preset".into(), preset.into()];
    let mut add = |name: &str, value: OsString| {
        args.push(name.into());
        args.push(value);
    };
    add("--fps", settings.fps.to_string().into());
    add("--mesh", format!("{}x{}", settings.mesh.0, settings.mesh.1).into());
    add("--scale", settings.render_scale.to_string().into());
    add("--textures", settings.presets_folder.clone().into());
    add("--display", screen.display().to_string().into());
    add("--ui-scale", format!("{ui_scale:.2}").into());
    if let Some(source) = audio_source(settings) {
        add("--source", source.into());
    }
    let args: Vec<&std::ffi::OsStr> = args.iter().map(OsString::as_os_str).collect();
    // Its events aren't read yet, so they go nowhere rather than filling a pipe.
    let process = gio::Subprocess::newv(&args, gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_SILENCE)?;
    let stdin = process.stdin_pipe().expect("the player was started with a pipe for its input");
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

/// Closes the open player, if there is one.
pub fn close() {
    let Some(running) = RUNNING.take() else { return };
    if send(&running.stdin, "quit").is_err() {
        running.process.force_exit();
    }
    stopped();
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
