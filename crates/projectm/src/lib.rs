//! Safe wrapper around libprojectM 4, shared by the ProjectM renderer and player.
//!
//! Holds the "exactly one preset" configuration used everywhere in ProjectM: the preset is
//! loaded directly, locked, with hard cuts and timed switching off. libprojectM's core has no
//! playlist, so nothing else can change the preset.

use projectm_sys as sys;
use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::sync::Mutex;

/// Something libprojectM reported through its callbacks.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The library wanted to switch presets (timer or hard cut). With no playlist attached it is
    /// ignored; seeing one means the single-preset configuration isn't fully effective.
    SwitchRequested { hard_cut: bool },
    /// Loading a preset failed; the library keeps showing whatever it showed before.
    PresetFailed { file: String, message: String },
}

/// Severity of a library log message (mirrors `projectm_log_level`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Trace = 1,
    Debug = 2,
    Info = 3,
    Warn = 4,
    Error = 5,
    Fatal = 6,
}

impl LogLevel {
    fn from_raw(raw: sys::projectm_log_level) -> Self {
        match raw {
            1 => Self::Trace,
            2 => Self::Debug,
            3 => Self::Info,
            4 => Self::Warn,
            5 => Self::Error,
            _ => Self::Fatal,
        }
    }
    fn to_raw(self) -> sys::projectm_log_level {
        self as sys::projectm_log_level
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
            Self::Fatal => "fatal",
        }
    }
}

static LOGS: Mutex<Vec<(LogLevel, String)>> = Mutex::new(Vec::new());

unsafe extern "C" fn log_trampoline(message: *const c_char, level: sys::projectm_log_level, _: *mut c_void) {
    if message.is_null() {
        return;
    }
    let text = unsafe { CStr::from_ptr(message) }.to_string_lossy().trim_end().to_owned();
    if let Ok(mut logs) = LOGS.lock() {
        logs.push((LogLevel::from_raw(level), text));
    }
}

/// Collect library log messages at `min_level` and above, for all threads.
/// Retrieve them with [`take_logs`].
pub fn capture_logs(min_level: LogLevel) {
    unsafe {
        sys::projectm_set_log_level(min_level.to_raw(), false);
        sys::projectm_set_log_callback(Some(log_trampoline), false, std::ptr::null_mut());
    }
}

/// Returns and clears the log messages collected since the last call.
pub fn take_logs() -> Vec<(LogLevel, String)> {
    LOGS.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default()
}

/// libprojectM's version string, e.g. "4.2.0".
pub fn version() -> String {
    unsafe {
        let raw = sys::projectm_get_version_string();
        if raw.is_null() {
            return String::new();
        }
        let s = CStr::from_ptr(raw).to_string_lossy().into_owned();
        sys::projectm_free_string(raw);
        s
    }
}

/// Rendering settings shared by the renderer and the player.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub width: usize,
    pub height: usize,
    pub fps: i32,
    pub mesh: (usize, usize),
    pub beat_sensitivity: f32,
    pub aspect_correction: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { width: 1280, height: 720, fps: 30, mesh: (48, 36), beat_sensitivity: 1.0, aspect_correction: true }
    }
}

#[derive(Debug)]
pub enum Error {
    /// `projectm_create` failed, usually because no OpenGL context is current.
    Create,
    /// The preset path can't be passed to C (contains a NUL byte).
    BadPath,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Create => write!(f, "projectm_create failed (is an OpenGL 3.3 context current?)"),
            Error::BadPath => write!(f, "preset path contains a NUL byte"),
        }
    }
}
impl std::error::Error for Error {}

/// One libprojectM instance. Not thread-safe: use it on the thread that owns the GL context.
pub struct ProjectM {
    handle: sys::projectm_handle,
    // Boxed so the address handed to the C callbacks stays fixed.
    events: Box<RefCell<Vec<Event>>>,
}

unsafe extern "C" fn switch_requested(hard_cut: bool, user: *mut c_void) {
    let events = unsafe { &*(user as *const RefCell<Vec<Event>>) };
    events.borrow_mut().push(Event::SwitchRequested { hard_cut });
}

unsafe extern "C" fn switch_failed(file: *const c_char, message: *const c_char, user: *mut c_void) {
    let events = unsafe { &*(user as *const RefCell<Vec<Event>>) };
    let text = |p: *const c_char| if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() };
    events.borrow_mut().push(Event::PresetFailed { file: text(file), message: text(message) });
}

impl ProjectM {
    /// Creates an instance configured to show exactly one preset.
    ///
    /// # Safety
    /// An OpenGL 3.3 (or later) core context must be current on this thread, and must stay
    /// current whenever this instance is used or dropped.
    pub unsafe fn new(settings: &Settings) -> Result<Self, Error> {
        let handle = unsafe { sys::projectm_create() };
        if handle.is_null() {
            return Err(Error::Create);
        }
        let pm = Self { handle, events: Box::new(RefCell::new(Vec::new())) };
        let user = &*pm.events as *const RefCell<Vec<Event>> as *mut c_void;
        unsafe {
            sys::projectm_set_preset_switch_requested_event_callback(handle, Some(switch_requested), user);
            sys::projectm_set_preset_switch_failed_event_callback(handle, Some(switch_failed), user);
            sys::projectm_set_window_size(handle, settings.width, settings.height);
            sys::projectm_set_mesh_size(handle, settings.mesh.0, settings.mesh.1);
            sys::projectm_set_fps(handle, settings.fps);
            sys::projectm_set_beat_sensitivity(handle, settings.beat_sensitivity);
            sys::projectm_set_aspect_correction(handle, settings.aspect_correction);
            // Exactly one preset: no transitions, no timed switch, no hard cuts, locked.
            sys::projectm_set_soft_cut_duration(handle, 0.0);
            sys::projectm_set_preset_duration(handle, 1.0e9);
            sys::projectm_set_hard_cut_enabled(handle, false);
            sys::projectm_set_preset_locked(handle, true);
        }
        Ok(pm)
    }

    /// Sets the folders searched (recursively) for textures that presets refer to by name,
    /// e.g. `sampler_seaweed`. Pass the presets folder: texture images ship alongside presets.
    /// Reloads all textures, so call it before loading a preset.
    pub fn set_texture_search_paths(&mut self, paths: &[&Path]) -> Result<(), Error> {
        let owned = paths
            .iter()
            .map(|p| CString::new(p.as_os_str().as_encoded_bytes()).map_err(|_| Error::BadPath))
            .collect::<Result<Vec<_>, _>>()?;
        let mut ptrs: Vec<*const std::ffi::c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        unsafe { sys::projectm_set_texture_search_paths(self.handle, ptrs.as_mut_ptr(), ptrs.len()) };
        Ok(())
    }

    /// Loads a preset file immediately (no blend from the previous one).
    /// A failure is reported as [`Event::PresetFailed`] by [`take_events`](Self::take_events).
    pub fn load_preset(&mut self, path: &Path) -> Result<(), Error> {
        let c = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|_| Error::BadPath)?;
        unsafe { sys::projectm_load_preset_file(self.handle, c.as_ptr(), false) };
        Ok(())
    }

    /// Adds interleaved stereo float samples (range -1..1). Any length; split as needed.
    pub fn add_pcm_stereo(&mut self, samples: &[f32]) {
        let max = unsafe { sys::projectm_pcm_get_max_samples() } as usize;
        for chunk in samples.chunks(max.max(1) * 2) {
            unsafe { sys::projectm_pcm_add_float(self.handle, chunk.as_ptr(), (chunk.len() / 2) as u32, sys::PROJECTM_STEREO) };
        }
    }

    /// Sets the animation time for the next frame, in seconds since the first frame.
    /// Pass a negative value to go back to the system clock.
    pub fn set_frame_time(&mut self, seconds: f64) {
        unsafe { sys::projectm_set_frame_time(self.handle, seconds) };
    }

    /// Changes the per-vertex mesh size; takes effect from the next frame.
    pub fn set_mesh_size(&mut self, width: usize, height: usize) {
        unsafe { sys::projectm_set_mesh_size(self.handle, width, height) };
    }

    /// Changes the frame rate the preset's animation expects.
    pub fn set_fps(&mut self, fps: i32) {
        unsafe { sys::projectm_set_fps(self.handle, fps) };
    }

    pub fn set_window_size(&mut self, width: usize, height: usize) {
        unsafe { sys::projectm_set_window_size(self.handle, width, height) };
    }

    /// Renders one frame into the currently bound default framebuffer.
    pub fn render_frame(&mut self) {
        unsafe { sys::projectm_opengl_render_frame(self.handle) };
    }

    /// Renders one frame into the given framebuffer object.
    pub fn render_frame_to(&mut self, framebuffer: u32) {
        unsafe { sys::projectm_opengl_render_frame_fbo(self.handle, framebuffer) };
    }

    /// Returns and clears the events reported since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

impl Drop for ProjectM {
    fn drop(&mut self) {
        unsafe { sys::projectm_destroy(self.handle) };
    }
}
