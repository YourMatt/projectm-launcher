//! What goes into and comes out of the inventory.

use crate::{Error, Result};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use serde::Deserialize;
use std::path::PathBuf;

/// A clip whose brightest frame averages below this (0-255) is black. In the 300-preset test, black
/// clips peaked at 0.0 and the darkest real ones at 2.8.
const BLACK_PEAK: f64 = 1.0;

/// Flashes per second from which a preset gets the flashing warning.
pub const FLASHING_WARNING: f64 = 2.0;

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($(#[$vmeta])* $variant),+ }

        impl ToSql for $name {
            fn to_sql(&self, a: Assign<'_>) -> rusqlite::Result<()> {
                match self { $(Self::$variant => $text),+ }.to_sql(a)
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                match value.as_str()? {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(FromSqlError::InvalidType),
                }
            }
        }
    };
}

text_enum! {
    /// Why a preset is considered broken on this machine.
    Broken {
        LoadFailed = "load_failed",
        Crashed = "crashed",
        TimedOut = "timed_out",
        /// It rendered, but with shader or preset code errors, so it shows a fallback.
        PresetError = "preset_error",
        /// Black, or as good as, throughout the clip.
        Black = "black",
    }
}

text_enum! {
    PowerSource { Ac = "ac", Battery = "battery" }
}

text_enum! {
    /// What the player visualizes.
    AudioSource {
        /// What's playing on the device.
        System = "system",
        Microphone = "microphone",
    }
}

/// The user's settings. Microphone gain is kept per microphone instead; see
/// [`crate::Inventory::microphone_gain`].
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub presets_folder: PathBuf,
    pub audio_source: AudioSource,
    /// PulseAudio source name; `None` for the default input.
    pub microphone: Option<String>,
    /// Name of the clip the user chose, to show in the app; `None` for the bundled track. The
    /// converted copy is at [`crate::Inventory::custom_audio_file`].
    pub preview_audio: Option<String>,
    /// Width and height, each even and from 50 to 3,600.
    pub preview_size: (u32, u32),
    pub fps: u32,
    pub mesh: (u32, u32),
    /// Player render size relative to the screen, above 0 and up to 1.
    pub render_scale: f64,
    /// Whether the player uses [`Settings::eco`] instead, as last chosen with its leaf.
    pub eco_mode: bool,
    /// Lighter values for Eco mode, chosen separately.
    pub eco: Performance,
}

/// How the player renders in Eco mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Performance {
    pub fps: u32,
    pub mesh: (u32, u32),
    /// Render size relative to the screen, above 0 and up to 1.
    pub render_scale: f64,
}

impl Settings {
    /// What the player uses now: the Eco values while Eco mode is on.
    pub fn performance(&self) -> Performance {
        if self.eco_mode { self.eco } else { Performance { fps: self.fps, mesh: self.mesh, render_scale: self.render_scale } }
    }
}

/// How demanding a preset is for a chosen frame rate.
///
/// This is about sustained speed: what the tablet still reaches after minutes of playing, when its
/// firmware caps the power and the CPU runs at about 800 MHz. Profiles from a long inventory run are
/// measured like that. Ones from its first minutes can read up to twice as fast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cost {
    /// Reaches the chosen frame rate, with the GPU busy for less than [`LIGHT_GPU_SHARE`] of each
    /// frame's time.
    Light,
    /// Reaches at least two thirds of it.
    Medium,
    /// Reaches at least a third of it.
    Heavy,
    Extreme,
}

/// The most of each frame's time a Light preset keeps the GPU busy: 20 ms at 30 fps.
pub const LIGHT_GPU_SHARE: f64 = 0.6;

impl Cost {
    /// `gpu_ms` is the average GPU time per frame; without it a preset is at best Medium.
    pub fn new(est_fps: f64, gpu_ms: Option<f64>, target_fps: u32) -> Self {
        let target = f64::from(target_fps);
        let gpu_light = gpu_ms.is_some_and(|ms| ms * target < LIGHT_GPU_SHARE * 1000.0);
        if est_fps >= target && gpu_light {
            Self::Light
        } else if est_fps * 3.0 >= target * 2.0 {
            // Including presets fast enough for Light whose GPU is too busy for it.
            Self::Medium
        } else if est_fps * 3.0 >= target {
            Self::Heavy
        } else {
            Self::Extreme
        }
    }
}

/// What previews are rendered with. Changing any of it makes existing previews out of date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSettings {
    /// [`crate::hash_file`] of the preview audio.
    pub audio_hash: String,
    pub width: u32,
    pub height: u32,
}

/// A preset that needs work, and which steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub preset_id: i64,
    /// Relative to the presets folder.
    pub path: String,
    /// The contents being rendered. Results are recorded against this, so a preset that changes
    /// during its render is simply due again.
    pub content_hash: String,
    pub preview: bool,
    pub profile: bool,
    pub intensity: bool,
}

/// Where the renderer should write a job's files (`--clip` and `--thumb`).
/// [`crate::Inventory::record_preview`] moves them into place.
#[derive(Debug, Clone)]
pub struct StagedFiles {
    pub clip: PathBuf,
    pub thumb: PathBuf,
}

/// How a renderer process ended.
#[derive(Debug, Clone)]
pub enum RunResult {
    /// It exited by itself and printed its summary.
    Finished(Summary),
    Crashed,
    TimedOut,
}

/// The parts of `projectm-renderer`'s JSON summary that the inventory uses.
#[derive(Debug, Clone, Deserialize)]
pub struct Summary {
    pub status: Status,
    pub message: Option<String>,
    #[serde(default)]
    pub errors: Vec<String>,
    pub libprojectm: Option<String>,
    pub size: (u32, u32),
    pub cpu_ms: Option<Millis>,
    pub gpu_ms: Option<Millis>,
    pub frame_ms: Option<Millis>,
    pub est_fps: Option<f64>,
    pub brightness: Option<Brightness>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    /// The preset failed to load.
    Failed,
    /// Something other than the preset went wrong, e.g. ffmpeg or the audio file.
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Millis {
    pub avg: f64,
    pub p95: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Brightness {
    pub avg: f64,
    pub max: f64,
}

impl Summary {
    pub fn parse(json: &str) -> Result<Self> {
        Ok(serde_json::from_str(json)?)
    }
}

/// A [`RunResult`] reduced to what is stored.
pub(crate) struct Verdict<'a> {
    pub broken: Option<Broken>,
    pub errors: Vec<String>,
    /// Present only if the preset rendered.
    pub rendered: Option<&'a Summary>,
}

impl RunResult {
    /// Fails if the run says nothing about the preset, so that it stays due.
    pub(crate) fn verdict(&self) -> Result<Verdict<'_>> {
        let failed = |broken| Verdict { broken: Some(broken), errors: vec![], rendered: None };
        let summary = match self {
            Self::Crashed => return Ok(failed(Broken::Crashed)),
            Self::TimedOut => return Ok(failed(Broken::TimedOut)),
            Self::Finished(summary) => summary,
        };
        let mut errors = summary.errors.clone();
        match summary.status {
            Status::Error => Err(Error::Renderer(summary.message.clone().unwrap_or_default())),
            Status::Failed => {
                errors.extend(summary.message.clone());
                Ok(Verdict { errors, ..failed(Broken::LoadFailed) })
            }
            Status::Ok => {
                let broken = if !errors.is_empty() {
                    Some(Broken::PresetError)
                } else if summary.brightness.is_some_and(|b| b.max < BLACK_PEAK) {
                    Some(Broken::Black)
                } else {
                    None
                };
                Ok(Verdict { broken, errors, rendered: Some(summary) })
            }
        }
    }
}

/// Conditions a profile was measured under.
#[derive(Debug, Clone, Copy)]
pub struct ProfileConditions {
    /// Render size; used when the run ended without a summary.
    pub size: (u32, u32),
    pub power_source: PowerSource,
    pub cpu_mhz: Option<u32>,
    pub gpu_mhz: Option<u32>,
}

/// Measures taken from a preview clip, over the whole clip from 1 s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IntensityMeasures {
    pub color_change: f64,
    pub motion: f64,
    pub flashes_per_s: f64,
}

impl IntensityMeasures {
    /// Intensity from 1 (mellow) to 5 (intense). The constants come from the 2026-12-16
    /// calibration and stay fixed, so scores don't shift as the inventory grows.
    pub fn score(&self) -> f64 {
        let raw = 0.5 * self.color_change_level() + 0.5 * self.motion_level();
        (1.15 * raw + 2.54).clamp(1.0, 5.0)
    }

    /// How the color change compares with the calibration presets: their average is 0, and each
    /// step of 1 is one standard deviation.
    pub fn color_change_level(&self) -> f64 {
        (self.color_change.ln_1p() - 1.687) / 0.991
    }

    /// How the motion compares with the calibration presets, like [`Self::color_change_level`].
    pub fn motion_level(&self) -> f64 {
        (self.motion.ln_1p() - 2.228) / 0.899
    }
}

/// Everything known about a preset.
#[derive(Debug, Clone)]
pub struct Preset {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub collection: String,
    pub content_hash: String,
    pub active: bool,
    pub favorite: bool,
    pub user_rating: Option<u8>,
    pub last_launched_at: Option<i64>,
    /// Whether it has its own warp or composite shader code; `None` until its file has been read
    /// for it (see [`crate::uses_shaders`]).
    pub shaders: Option<bool>,
    pub preview: Option<Preview>,
    pub profile: Option<Profile>,
}

impl Preset {
    /// Why the preset is broken, if it is. `None` for presets not rendered yet (no `preview`).
    pub fn broken(&self) -> Option<Broken> {
        self.preview.as_ref().and_then(|p| p.broken).or(self.profile.as_ref().and_then(|p| p.broken))
    }
}

#[derive(Debug, Clone)]
pub struct Preview {
    pub broken: Option<Broken>,
    pub errors: Vec<String>,
    /// `None` if the render failed.
    pub files: Option<PreviewFiles>,
    pub width: u32,
    pub height: u32,
    pub brightness: Option<Brightness>,
    pub rendered_at: i64,
    pub intensity: Option<Intensity>,
}

#[derive(Debug, Clone)]
pub struct PreviewFiles {
    pub clip: PathBuf,
    pub thumb: PathBuf,
}

#[derive(Debug, Clone, Copy)]
pub struct Intensity {
    pub score: f64,
    pub measures: IntensityMeasures,
}

impl Intensity {
    pub fn flashing_warning(&self) -> bool {
        self.measures.flashes_per_s >= FLASHING_WARNING
    }
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub broken: Option<Broken>,
    pub errors: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub cpu_ms: Option<Millis>,
    pub gpu_ms: Option<Millis>,
    pub frame_ms: Option<Millis>,
    pub est_fps: Option<f64>,
    pub power_source: PowerSource,
    pub cpu_mhz: Option<u32>,
    pub gpu_mhz: Option<u32>,
    pub profiled_at: i64,
}

impl Profile {
    /// Cost at the frame rate chosen in the settings; `None` if the profile run failed.
    pub fn cost(&self, target_fps: u32) -> Option<Cost> {
        self.est_fps.map(|fps| Cost::new(fps, self.gpu_ms.map(|ms| ms.avg), target_fps))
    }
}

/// What [`crate::Inventory::apply_scan`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanChanges {
    pub added: usize,
    /// Contents changed, so they are due for rendering again.
    pub changed: usize,
    pub reactivated: usize,
    pub deactivated: usize,
}

/// State of an inventory run, for the progress screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    /// Active presets.
    pub total: u64,
    /// Active presets with nothing left to do.
    pub done: u64,
    /// Clips and thumbnails written since the run started.
    pub bytes_written: u64,
    /// Average time of the last 50 presets of this run; `None` until there are 5.
    pub seconds_per_preset: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub id: i64,
    pub started_at: i64,
}

/// Presets no longer in the folder, for the cleanup in preferences.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InactiveTotals {
    pub presets: u64,
    /// Size of their clips and thumbnails.
    pub bytes: u64,
}
