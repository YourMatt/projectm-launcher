//! projectm-player: plays exactly one projectM preset full screen, driven by live audio.
//!
//! Started by the launcher. Standard input takes commands, one per line:
//!   load <path>       switch to another preset without restarting
//!   title <name>      the name shown with the controls
//!   favorite on|off   whether the heart is filled
//!   gain <dB>         microphone gain, applied to the samples before projectM
//!   noise <hex>|off   background noise to take out of the sound (a projectm-noise profile)
//!   quit              close the player
//! Standard output carries one JSON event per line (started, first_frame, preset_loaded,
//! preset_failed, stats, paused, resumed, inhibit, window, tap, favorite, eco, performance, closed).
//!
//! Touch: tap to show the controls at the top: the preset's name, a leaf that turns Eco mode on
//! or off (reported as an `eco` event), a heart that marks it as a favorite (reported as a
//! `favorite` event), and a close button. Eco mode swaps the frame rate, mesh size and render
//! scale for the `--eco-*` values without restarting the preset. A footer at the bottom left
//! shows the live frame rate and each frame's CPU and GPU time. They stay up for 10 seconds, then fade out.
//! Keyboard: Esc or Q closes.
//!
//! The player stops rendering while its window is hidden or unfocused (unless more than one
//! display is connected, where it may be showing on the other one), and keeps the screen awake
//! only while it's rendering on AC power.

mod audio;
mod inhibit;
mod overlay;
mod timing;

use clap::Parser;
use glow::HasContext;
use sdl2::event::{Event, WindowEvent};
use sdl2::keyboard::Keycode;
use sdl2::video::{GLProfile, SwapInterval};
use serde_json::{Value, json};
use std::fs::File;
use std::io::{BufRead, Write};
use std::os::fd::FromRawFd;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const APP_ID: &str = "projectm-player";
const TOUCH_MOUSE_ID: u32 = u32::MAX; // SDL_TOUCH_MOUSEID: mouse events synthesized from touch

#[derive(Parser, Debug)]
#[command(version, about = "Play one projectM preset full screen with live audio")]
struct Args {
    /// Preset file (.milk)
    #[arg(long)]
    preset: PathBuf,
    /// Name shown with the controls; default: the preset's file name
    #[arg(long)]
    title: Option<String>,
    /// Show the heart filled: the preset is a favorite
    #[arg(long)]
    favorite: bool,
    /// PulseAudio source to visualize (e.g. a microphone, or a sink's ".monitor"); default source if omitted
    #[arg(long)]
    source: Option<String>,
    /// Gain in dB applied to the captured samples before projectM (for a microphone)
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    gain: f32,
    /// Background noise to take out of the captured sound, as a projectm-noise profile in hex
    #[arg(long, value_parser = parse_noise)]
    noise: Option<projectm_noise::Profile>,
    /// Target frame rate
    #[arg(long, default_value_t = 30)]
    fps: u32,
    /// Per-vertex mesh size, WIDTHxHEIGHT
    #[arg(long, default_value = "48x36", value_parser = parse_size)]
    mesh: (usize, usize),
    /// Folder to search (recursively) for textures presets use by name; pass the presets folder.
    /// Repeatable.
    #[arg(long = "textures", value_name = "DIR")]
    textures: Vec<PathBuf>,
    /// Render resolution relative to the screen (e.g. 0.5 renders at half size and scales up)
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// Start in Eco mode, with the leaf lit
    #[arg(long)]
    eco: bool,
    /// Eco mode's frame rate
    #[arg(long, default_value_t = 20)]
    eco_fps: u32,
    /// Eco mode's mesh size, WIDTHxHEIGHT
    #[arg(long, default_value = "32x24", value_parser = parse_size)]
    eco_mesh: (usize, usize),
    /// Eco mode's render scale
    #[arg(long, default_value_t = 0.5)]
    eco_scale: f32,
    /// Display to go full screen on (0 = main)
    #[arg(long, default_value_t = 0)]
    display: i32,
    /// Open a 1280x720 window instead of full screen (for development)
    #[arg(long)]
    windowed: bool,
    /// Seconds between stats events
    #[arg(long, default_value_t = 5.0)]
    stats_every: f64,
    /// Size of touch controls relative to 96 DPI (the launcher passes its GTK scale factor).
    /// Default: estimated from the display's DPI.
    #[arg(long)]
    ui_scale: Option<f32>,
    /// Seconds the controls stay fully visible after a tap, before they fade out
    #[arg(long, default_value_t = 10.0)]
    bar_seconds: f64,
}

/// Frame rate, mesh size and render scale, for normal or Eco mode.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Performance {
    fps: u32,
    mesh: (usize, usize),
    scale: f32,
}

impl Args {
    fn performance(&self, eco: bool) -> Performance {
        if eco {
            Performance { fps: self.eco_fps, mesh: self.eco_mesh, scale: self.eco_scale }
        } else {
            Performance { fps: self.fps, mesh: self.mesh, scale: self.scale }
        }
    }
}

/// How long the controls take to fade out, after their time is up.
const FADE_SECONDS: f64 = 0.3;

/// The sample multiplier for a gain in dB.
fn gain_factor(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

fn parse_noise(s: &str) -> Result<projectm_noise::Profile, String> {
    projectm_noise::Profile::from_hex(s).ok_or_else(|| "not a noise profile".into())
}

fn parse_size(s: &str) -> Result<(usize, usize), String> {
    let (w, h) = s.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    Ok((w.parse().map_err(|_| "bad width")?, h.parse().map_err(|_| "bad height")?))
}

/// JSON event lines on the real stdout (libprojectM or the driver may print to stdout, which is
/// redirected to stderr).
struct Events {
    out: File,
    start: Instant,
}

impl Events {
    fn emit(&mut self, event: &str, extra: Value) {
        let mut v = json!({ "event": event, "t": (self.start.elapsed().as_secs_f64() * 1000.0).round() / 1000.0 });
        if let (Value::Object(m), Value::Object(e)) = (&mut v, extra) {
            m.extend(e);
        }
        let _ = writeln!(self.out, "{v}");
        let _ = self.out.flush();
    }
}

/// Offscreen target for rendering below screen resolution.
struct ScaledTarget {
    fbo: glow::Framebuffer,
    tex: glow::Texture,
    size: (i32, i32),
}

impl ScaledTarget {
    fn new(gl: &glow::Context, w: i32, h: i32) -> Result<Self, String> {
        unsafe {
            let tex = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            let fbo = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
            let ok = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            if !ok {
                return Err("incomplete framebuffer".into());
            }
            Ok(Self { fbo, tex, size: (w, h) })
        }
    }

    fn blit_to_screen(&self, gl: &glow::Context, screen: (i32, i32)) {
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
            gl.blit_framebuffer(0, 0, self.size.0, self.size.1, 0, 0, screen.0, screen.1, glow::COLOR_BUFFER_BIT, glow::LINEAR);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }

    fn delete(self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.fbo);
            gl.delete_texture(self.tex);
        }
    }
}

/// A preset's name from its file: the file name without ".milk".
fn file_title(preset: &std::path::Path) -> String {
    preset.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

fn even(x: f32) -> usize {
    ((x.round() as usize) / 2 * 2).max(2)
}

fn percentile(mut v: Vec<f64>, p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() as f64 * p) as usize).min(v.len() - 1)]
}

fn main() -> std::process::ExitCode {
    let start = Instant::now();
    let out = unsafe {
        let fd = libc::dup(1);
        libc::dup2(2, 1);
        File::from_raw_fd(fd)
    };
    let mut ev = Events { out, start };
    let args = Args::parse();
    match run(&args, &mut ev) {
        Ok(code) => std::process::ExitCode::from(code),
        Err(e) => {
            ev.emit("closed", json!({ "reason": "error", "message": e }));
            std::process::ExitCode::from(1)
        }
    }
}

fn run(args: &Args, ev: &mut Events) -> Result<u8, String> {
    let start = ev.start;
    if !args.preset.is_file() {
        ev.emit("preset_failed", json!({ "preset": args.preset, "message": "preset not found" }));
        ev.emit("closed", json!({ "reason": "preset_failed" }));
        return Ok(3);
    }

    // Window identity on Wayland (app_id), for the compositor and helpers.
    unsafe {
        std::env::set_var("SDL_APP_ID", APP_ID);
        std::env::set_var("SDL_VIDEO_WAYLAND_WMCLASS", APP_ID);
    }
    sdl2::hint::set("SDL_APP_ID", APP_ID);
    // SDL blocks the screensaver by default; the player decides that itself (see inhibit.rs).
    sdl2::hint::set("SDL_VIDEO_ALLOW_SCREENSAVER", "1");

    // SDL2 programs default to X11 (XWayland) when both are available; prefer native Wayland,
    // which gives full-resolution HiDPI rendering and proper frame pacing.
    let prefer_wayland = std::env::var_os("SDL_VIDEODRIVER").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_some();
    if prefer_wayland {
        unsafe { std::env::set_var("SDL_VIDEODRIVER", "wayland") };
    }
    let sdl = sdl2::init()?;
    let video = match sdl.video() {
        Ok(v) => v,
        Err(e) if prefer_wayland => {
            ev.emit("error", json!({ "message": format!("Wayland video failed ({e}); using X11") }));
            unsafe { std::env::set_var("SDL_VIDEODRIVER", "x11") };
            sdl.video()?
        }
        Err(e) => return Err(e),
    };
    video.enable_screen_saver();
    let gl_attr = video.gl_attr();
    gl_attr.set_context_profile(GLProfile::Core);
    gl_attr.set_context_version(3, 3);
    gl_attr.set_depth_size(0);

    let displays = video.num_video_displays()?.max(1);
    let display = args.display.clamp(0, displays - 1);
    let centered = 0x2FFF_0000 | display; // SDL_WINDOWPOS_CENTERED_DISPLAY(display)
    let mut builder = if args.windowed {
        let mut b = video.window("ProjectM Player", 1280, 720);
        b.resizable();
        b
    } else {
        let mut b = video.window("ProjectM Player", 1280, 720);
        b.fullscreen_desktop();
        b
    };
    let window = builder.opengl().allow_highdpi().position(centered, centered).build().map_err(|e| e.to_string())?;
    // SDL turns text input on for every window, which on Wayland tells the compositor a text field
    // has focus, so Phosh shows the on-screen keyboard. Key presses (Esc, Q) don't need it.
    video.text_input().stop();
    let gl_ctx = window.gl_create_context()?;
    window.gl_make_current(&gl_ctx)?;
    if video.gl_set_swap_interval(SwapInterval::VSync).is_err() {
        let _ = video.gl_set_swap_interval(SwapInterval::Immediate);
    }
    let gl = unsafe { glow::Context::from_loader_function(|s| video.gl_get_proc_address(s) as *const _) };

    let mut drawable = window.drawable_size();
    // Scale between window coordinates and drawable pixels (for mouse input).
    let input_scale = drawable.0 as f32 / window.size().0.max(1) as f32;
    // Size of touch controls. SDL may report the window size in pixels, so the HiDPI factor
    // can't be derived from it; estimate from the display's DPI unless the launcher passes it.
    let dpi = video.display_dpi(display).map(|d| d.0).ok();
    let ui_scale = args.ui_scale.unwrap_or_else(|| dpi.map_or(1.0, |d| ((d / 96.0) * 4.0).round() / 4.0).max(1.0));
    let mut layout = overlay::Layout::new(drawable, ui_scale);
    let mut eco = args.eco;
    let mut perf = args.performance(eco);
    let render_size = |d: (u32, u32), scale: f32| (even(d.0 as f32 * scale), even(d.1 as f32 * scale));
    let mut rsize = render_size(drawable, perf.scale);

    projectm::capture_logs(projectm::LogLevel::Warn);
    let settings = projectm::Settings { width: rsize.0, height: rsize.1, fps: perf.fps as i32, mesh: perf.mesh, ..Default::default() };
    // SAFETY: the GL context is current on this thread and outlives `pm` (dropped before it).
    let mut pm = unsafe { projectm::ProjectM::new(&settings) }.map_err(|e| e.to_string())?;
    if !args.textures.is_empty() {
        let dirs: Vec<&std::path::Path> = args.textures.iter().map(|p| p.as_path()).collect();
        pm.set_texture_search_paths(&dirs).map_err(|e| e.to_string())?;
    }
    pm.load_preset(&args.preset).map_err(|e| e.to_string())?;
    let mut target = if perf.scale < 0.999 { Some(ScaledTarget::new(&gl, rsize.0 as i32, rsize.1 as i32)?) } else { None };
    let title = args.title.clone().unwrap_or_else(|| file_title(&args.preset));
    let mut overlay = overlay::Overlay::new(&gl, title, args.favorite, eco)?;
    let mut timings = timing::Timings::new(&gl)?;

    ev.emit("started", json!({
        "preset": args.preset, "libprojectm": projectm::version(), "video_driver": video.current_video_driver(),
        "displays": displays, "display": display, "drawable": [drawable.0, drawable.1],
        "render_size": [rsize.0, rsize.1], "ui_scale": ui_scale, "display_dpi": dpi, "fps": perf.fps, "eco": eco,
        "source": args.source.as_deref().unwrap_or("(default)"), "noise": args.noise.is_some(),
        "gl": unsafe { gl.get_parameter_string(glow::RENDERER) },
    }));

    let audio = audio::start(args.source.clone(), args.noise.as_ref());
    let mut gain = gain_factor(args.gain);
    let (cmd_tx, cmd_rx) = mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("stdin".into())
        .spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if cmd_tx.send(line).is_err() {
                    break;
                }
            }
            let _ = cmd_tx.send("eof".into());
        })
        .map_err(|e| e.to_string())?;

    let mut pump = sdl.event_pump()?;
    let mut inhibitor = inhibit::IdleInhibitor::new();
    let (mut focused, mut shown) = (true, true);
    let mut paused = false;
    let mut bar_until: Option<Instant> = None;
    let mut first_frame = true;
    // (preset, when the load was requested, whether it is the initial preset)
    let mut pending_load: Option<(PathBuf, Instant, bool)> = Some((args.preset.clone(), start, true));
    let mut switch_requests = 0u32;
    let mut last_power_check = Instant::now() - Duration::from_secs(10);
    let mut on_ac = false;
    let budget = |p: &Performance| Duration::from_secs_f64(1.0 / p.fps.max(1) as f64);
    let mut frame_budget = budget(&perf);
    let mut next_frame = Instant::now();
    // Stats since the last stats event.
    let mut stat_start = Instant::now();
    let (mut stat_frames, mut intervals, mut work_ms) = (0u32, Vec::<f64>::new(), Vec::<f64>::new());
    let (mut audio_sq, mut audio_n) = (0.0f64, 0usize);
    let mut last_frame_at: Option<Instant> = None;
    let mut audio_error_reported = false;

    let exit_code: u8 = 'main: loop {
        // ---- events
        let first = if paused { pump.wait_event_timeout(250) } else { pump.poll_event() };
        let mut events: Vec<Event> = first.into_iter().collect();
        events.extend(pump.poll_iter());
        for e in events {
            let mut tap: Option<(f32, f32)> = None;
            match e {
                Event::Quit { .. } => {
                    ev.emit("closed", json!({ "reason": "window_closed" }));
                    break 'main 0;
                }
                Event::KeyDown { keycode: Some(Keycode::Escape | Keycode::Q), .. } => {
                    ev.emit("closed", json!({ "reason": "key" }));
                    break 'main 0;
                }
                Event::FingerUp { x, y, .. } => tap = Some((x * layout.width, y * layout.height)),
                Event::MouseButtonUp { which, x, y, .. } if which != TOUCH_MOUSE_ID => {
                    tap = Some((x as f32 * input_scale, y as f32 * input_scale))
                }
                Event::Window { win_event, .. } => {
                    let name = match win_event {
                        WindowEvent::FocusGained => { focused = true; Some("focus_gained") }
                        WindowEvent::FocusLost => { focused = false; Some("focus_lost") }
                        WindowEvent::Shown | WindowEvent::Restored | WindowEvent::Exposed => {
                            let was = shown;
                            shown = true;
                            (!was).then_some("shown")
                        }
                        WindowEvent::Hidden => { shown = false; Some("hidden") }
                        WindowEvent::Minimized => { shown = false; Some("minimized") }
                        WindowEvent::SizeChanged(..) | WindowEvent::Resized(..) => {
                            let d = window.drawable_size();
                            if d != drawable {
                                drawable = d;
                                layout = overlay::Layout::new(drawable, ui_scale);
                                rsize = render_size(drawable, perf.scale);
                                pm.set_window_size(rsize.0, rsize.1);
                                if let Some(t) = target.take() {
                                    t.delete(&gl);
                                    target = Some(ScaledTarget::new(&gl, rsize.0 as i32, rsize.1 as i32)?);
                                }
                                ev.emit("window", json!({ "change": "resized", "drawable": [d.0, d.1], "render_size": [rsize.0, rsize.1] }));
                            }
                            None
                        }
                        _ => None,
                    };
                    if let Some(n) = name {
                        ev.emit("window", json!({ "change": n }));
                    }
                }
                _ => {}
            }
            if let Some((x, y)) = tap {
                let visible = bar_until.is_some_and(|t| Instant::now() < t);
                let action = match () {
                    _ if !visible => "show_bar",
                    _ if layout.hits_close(x, y) => "close",
                    _ if layout.hits_heart(x, y) => "favorite",
                    _ if layout.hits_leaf(x, y) => "eco",
                    _ => "hide_bar",
                };
                ev.emit("tap", json!({ "x": x.round(), "y": y.round(), "action": action }));
                match action {
                    "close" => {
                        ev.emit("closed", json!({ "reason": "close_button" }));
                        break 'main 0;
                    }
                    "hide_bar" => bar_until = None,
                    _ => {
                        if action == "favorite" {
                            let favorite = !overlay.favorite();
                            overlay.set_favorite(favorite);
                            ev.emit("favorite", json!({ "on": favorite }));
                        } else if action == "eco" {
                            eco = !eco;
                            overlay.set_eco(eco);
                            ev.emit("eco", json!({ "on": eco }));
                        }
                        // Shown, or kept up a while longer after the heart or the leaf.
                        bar_until = Some(Instant::now() + Duration::from_secs_f64(args.bar_seconds + FADE_SECONDS));
                    }
                }
            }
        }

        // ---- commands from the launcher
        while let Ok(line) = cmd_rx.try_recv() {
            let line = line.trim();
            if line == "quit" {
                ev.emit("closed", json!({ "reason": "quit_command" }));
                break 'main 0;
            } else if let Some(path) = line.strip_prefix("load ") {
                let path = PathBuf::from(path.trim());
                if !path.is_file() {
                    ev.emit("preset_failed", json!({ "preset": path, "message": "preset not found" }));
                } else {
                    pm.load_preset(&path).map_err(|e| e.to_string())?;
                    pending_load = Some((path, Instant::now(), false));
                }
            } else if let Some(db) = line.strip_prefix("gain ") {
                match db.trim().parse::<f32>() {
                    Ok(db) => gain = gain_factor(db),
                    Err(_) => ev.emit("error", json!({ "message": format!("bad gain: {db}") })),
                }
            } else if let Some(noise) = line.strip_prefix("noise ") {
                match noise.trim() {
                    "off" => audio.set_noise(None),
                    hex => match projectm_noise::Profile::from_hex(hex) {
                        Some(profile) => audio.set_noise(Some(&profile)),
                        None => ev.emit("error", json!({ "message": "bad noise profile" })),
                    },
                }
            } else if let Some(title) = line.strip_prefix("title ") {
                overlay.set_title(title.trim().to_string());
            } else if let Some(state) = line.strip_prefix("favorite ") {
                match state.trim() {
                    "on" => overlay.set_favorite(true),
                    "off" => overlay.set_favorite(false),
                    other => ev.emit("error", json!({ "message": format!("unknown favorite state: {other}") })),
                }
            } else if !line.is_empty() && line != "eof" {
                ev.emit("error", json!({ "message": format!("unknown command: {line}") }));
            }
        }

        // ---- Eco mode: switch the performance values in place, keeping the preset running
        if args.performance(eco) != perf {
            perf = args.performance(eco);
            frame_budget = budget(&perf);
            next_frame = Instant::now();
            pm.set_fps(perf.fps as i32);
            pm.set_mesh_size(perf.mesh.0, perf.mesh.1);
            rsize = render_size(drawable, perf.scale);
            pm.set_window_size(rsize.0, rsize.1);
            if let Some(t) = target.take() {
                t.delete(&gl);
            }
            if perf.scale < 0.999 {
                target = Some(ScaledTarget::new(&gl, rsize.0 as i32, rsize.1 as i32)?);
            }
            timings.restart();
            ev.emit("performance", json!({
                "eco": eco, "fps": perf.fps, "mesh": [perf.mesh.0, perf.mesh.1], "render_size": [rsize.0, rsize.1],
            }));
        }

        // ---- pause state: hidden, or unfocused with a single display
        let multi_display = video.num_video_displays().unwrap_or(1) > 1;
        let should_pause = !shown || (!focused && !multi_display);
        if should_pause != paused {
            paused = should_pause;
            ev.emit(if paused { "paused" } else { "resumed" }, json!({ "focused": focused, "shown": shown, "multi_display": multi_display }));
            next_frame = Instant::now();
            last_frame_at = None;
            timings.restart();
        }

        // ---- screen awake only while rendering on AC power
        if last_power_check.elapsed() >= Duration::from_secs(2) {
            last_power_check = Instant::now();
            on_ac = inhibit::on_ac_power();
        }
        let want_inhibit = !paused && on_ac;
        if want_inhibit != inhibitor.active() {
            match inhibitor.set(want_inhibit) {
                Ok(()) => ev.emit("inhibit", json!({ "on": want_inhibit, "on_ac": on_ac })),
                Err(e) if !inhibitor.active() && want_inhibit => {
                    ev.emit("error", json!({ "message": format!("idle inhibit: {e}") }));
                    on_ac = false; // don't retry every frame
                }
                Err(e) => ev.emit("error", json!({ "message": format!("idle inhibit: {e}") })),
            }
        }

        // ---- audio (always drained; discarded while paused)
        let samples = audio.take();
        if let Some(err) = audio.error().filter(|_| !audio_error_reported) {
            ev.emit("error", json!({ "message": err }));
            audio_error_reported = true;
        }
        if paused {
            continue;
        }
        if !samples.is_empty() {
            let mut samples = samples;
            if gain != 1.0 {
                for s in &mut samples {
                    *s *= gain;
                }
            }
            audio_sq += samples.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>();
            audio_n += samples.len();
            pm.add_pcm_stereo(&samples);
        }

        // ---- frame pacing
        let now = Instant::now();
        if now < next_frame {
            std::thread::sleep(next_frame - now);
        }
        next_frame = (next_frame + frame_budget).max(Instant::now());

        // ---- render
        let work_start = Instant::now();
        // Only projectM's own frame is timed, as in the cost profiles.
        match &target {
            Some(t) => {
                timings.begin(&gl);
                pm.render_frame_to(t.fbo.0.get());
                timings.end(&gl);
                t.blit_to_screen(&gl, (drawable.0 as i32, drawable.1 as i32));
            }
            None => {
                unsafe { gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
                timings.begin(&gl);
                pm.render_frame();
                timings.end(&gl);
            }
        }
        let live = timings.shown();
        if let Some(until) = bar_until {
            let left = until.saturating_duration_since(Instant::now()).as_secs_f32();
            if left > 0.0 {
                overlay.set_stats(timing::format(&live));
                if let Err(e) = overlay.draw(&gl, &layout, (left / FADE_SECONDS as f32).min(1.0)) {
                    ev.emit("error", json!({ "message": format!("controls: {e}") }));
                    bar_until = None;
                }
            } else {
                bar_until = None;
            }
        }
        work_ms.push(work_start.elapsed().as_secs_f64() * 1000.0);
        window.gl_swap_window();
        let swapped = Instant::now();
        if let Some(prev) = last_frame_at {
            intervals.push((swapped - prev).as_secs_f64() * 1000.0);
        }
        last_frame_at = Some(swapped);
        stat_frames += 1;
        timings.frame_shown();

        if first_frame {
            first_frame = false;
            ev.emit("first_frame", json!({ "ms_since_start": (start.elapsed().as_secs_f64() * 1000.0).round() }));
        }

        // ---- preset events
        let mut failed = false;
        for e in pm.take_events() {
            match e {
                projectm::Event::PresetFailed { file, message } => {
                    failed = true;
                    ev.emit("preset_failed", json!({ "preset": file, "message": message }));
                }
                projectm::Event::SwitchRequested { .. } => switch_requests += 1,
            }
        }
        if let Some((path, since, initial)) = pending_load.take() {
            if !failed {
                let errors: Vec<String> = projectm::take_logs().into_iter().filter(|(l, _)| *l >= projectm::LogLevel::Error).map(|(_, m)| m).collect();
                ev.emit("preset_loaded", json!({ "preset": path, "ms": (since.elapsed().as_secs_f64() * 1000.0).round(), "errors": errors }));
            } else if initial {
                // The initial preset failing closes the player (the launcher reports it);
                // a failed `load` keeps showing the previous preset.
                ev.emit("closed", json!({ "reason": "preset_failed" }));
                break 'main 3;
            }
        }

        // ---- periodic stats
        let elapsed = stat_start.elapsed().as_secs_f64();
        if elapsed >= args.stats_every {
            let rms = if audio_n > 0 { (audio_sq / audio_n as f64).sqrt() } else { 0.0 };
            // Drain library messages so they can't accumulate during long sessions.
            let log_errors = projectm::take_logs().iter().filter(|(l, _)| *l >= projectm::LogLevel::Error).count();
            ev.emit("stats", json!({
                "fps": ((stat_frames as f64 / elapsed) * 10.0).round() / 10.0,
                "frame_interval_ms_p95": (percentile(std::mem::take(&mut intervals), 0.95) * 10.0).round() / 10.0,
                "work_ms_p95": (percentile(std::mem::take(&mut work_ms), 0.95) * 10.0).round() / 10.0,
                "cpu_ms": live.cpu_ms.map(|v| (v * 10.0).round() / 10.0),
                "gpu_ms": live.gpu_ms.map(|v| (v * 10.0).round() / 10.0),
                "audio_samples_per_s": ((audio_n / 2) as f64 / elapsed).round(),
                "audio_rms": (rms * 10000.0).round() / 10000.0,
                "switch_requests": switch_requests,
                "log_errors": log_errors,
                "inhibit": inhibitor.active(),
            }));
            stat_start = Instant::now();
            stat_frames = 0;
            audio_sq = 0.0;
            audio_n = 0;
        }
    };

    let _ = inhibitor.set(false);
    drop(pm);
    timings.delete(&gl);
    if let Some(t) = target.take() {
        t.delete(&gl);
    }
    Ok(exit_code)
}
