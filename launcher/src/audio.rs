//! Preview audio: the bundled track and checking a clip the user picked.

use gtk::{gio, glib};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Previews use the first 10 seconds; shorter clips are looped.
pub const PREVIEW_SECONDS: f64 = 10.0;

const INSTALLED_TRACK: &str = "/usr/share/projectm-launcher/default-preview.wav";
const SOURCE_TRACK: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/audio/default-preview.wav");

/// The bundled track, or the one in the source tree if the app isn't installed.
pub fn default_track() -> PathBuf {
    let installed = Path::new(INSTALLED_TRACK);
    if installed.exists() { installed.into() } else { SOURCE_TRACK.into() }
}

/// Plays the part of a clip that previews use. The process exits by itself at the end.
///
/// `GtkMediaFile` isn't used because of GTK 4.24 and its GStreamer player: releasing one breaks the
/// window's OpenGL context, so that the window stops redrawing, and giving one a second file can
/// abort the app.
pub fn play(file: &Path) -> Result<gio::Subprocess, glib::Error> {
    let seconds = PREVIEW_SECONDS.to_string();
    let args = ["ffplay", "-v", "quiet", "-nodisp", "-autoexit", "-t", &seconds, "-i"].map(OsStr::new);
    let args: Vec<&OsStr> = args.into_iter().chain([file.as_os_str()]).collect();
    gio::Subprocess::newv(&args, gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE)
}

/// Decodes the start of a clip and returns how many seconds there are, up to [`PREVIEW_SECONDS`].
/// `None` if it can't be read or has no audio. Takes a moment, so don't call it on the UI thread.
pub fn decodable_seconds(file: &Path) -> Option<f64> {
    const RATE: usize = 8000;
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-t", &PREVIEW_SECONDS.to_string(), "-i"])
        .arg(file)
        .args(["-map", "0:a:0", "-ac", "1", "-ar", &RATE.to_string(), "-f", "s16le", "-"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let seconds = (output.stdout.len() / 2) as f64 / RATE as f64;
    (seconds > 0.0).then_some(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_clips() {
        let seconds = decodable_seconds(&default_track()).unwrap();
        assert!((seconds - PREVIEW_SECONDS).abs() < 0.1, "{seconds}");
        assert_eq!(decodable_seconds(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))), None);
        assert_eq!(decodable_seconds(Path::new("/nonexistent.wav")), None);
    }
}
