//! projectm-renderer: renders one preset offscreen, driven by a WAV file, faster than real time.
//!
//! Produces any of: a preview clip (H.264 MP4 via ffmpeg, video only unless --clip-audio), a
//! thumbnail (JPEG), and a cost profile (CPU and GPU time per frame). Prints a JSON summary on
//! stdout for the launcher. Before it, while the clip is still rendering, a line
//! `{"thumb_ready":"P.jpg"}` as soon as the thumbnail is written.
//!
//! The launcher runs one renderer process per preset, so a preset that crashes the renderer
//! can't take the launcher down. Exit codes: 0 rendered, 3 preset failed to load, 1 other error.
//!
//! Examples:
//!   projectm-renderer --preset P.milk --audio sample-audio.wav --clip P.mp4 --thumb P.jpg
//!   projectm-renderer --preset P.milk --audio sample-audio.wav --size 2160x1440   (profile only)

mod audio;
mod gpu;
mod overrides;

use clap::Parser;
use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::thread::{self, JoinHandle};
use std::time::Instant;

#[derive(Parser, Debug)]
#[command(version, about = "Render one projectM preset offscreen: preview clip, thumbnail, cost profile")]
struct Args {
    /// Preset file (.milk)
    #[arg(long)]
    preset: PathBuf,
    /// WAV file that drives the visualization (any sample rate; mono or stereo)
    #[arg(long)]
    audio: PathBuf,
    /// Write a preview clip (MP4, H.264; video only unless --clip-audio) here
    #[arg(long)]
    clip: Option<PathBuf>,
    /// Write a thumbnail (JPEG) here
    #[arg(long)]
    thumb: Option<PathBuf>,
    /// Time of the thumbnail frame, in seconds
    #[arg(long, default_value_t = 5.0)]
    thumb_at: f64,
    /// Render size, WIDTHxHEIGHT
    #[arg(long, default_value = "600x400", value_parser = parse_size)]
    size: (usize, usize),
    #[arg(long, default_value_t = 30)]
    fps: i32,
    /// Length to render, in seconds
    #[arg(long, default_value_t = 10.0)]
    seconds: f64,
    /// Seconds at the start left out of the timing stats (preset load, shader compile)
    #[arg(long, default_value_t = 1.0)]
    warmup: f64,
    /// Per-vertex mesh size, WIDTHxHEIGHT
    #[arg(long, default_value = "48x36", value_parser = parse_size)]
    mesh: (usize, usize),
    /// Folder to search (recursively) for textures presets use by name; pass the presets folder.
    /// Repeatable.
    #[arg(long = "textures", value_name = "DIR")]
    textures: Vec<PathBuf>,
    /// x264 quality for the clip (lower is better and larger)
    #[arg(long, default_value_t = 30)]
    crf: u32,
    /// Include the audio in the clip. Off by default: every clip would carry the same preview
    /// audio, so the launcher plays it alongside the clip instead.
    #[arg(long)]
    clip_audio: bool,
}

fn parse_size(s: &str) -> Result<(usize, usize), String> {
    let (w, h) = s.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    let w: usize = w.parse().map_err(|_| "bad width")?;
    let h: usize = h.parse().map_err(|_| "bad height")?;
    if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 {
        return Err("width and height must be even and non-zero".into());
    }
    Ok((w, h))
}

/// Average, 95th percentile and maximum of a series of milliseconds.
fn stats(mut v: Vec<f64>) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(f64::total_cmp);
    let avg = v.iter().sum::<f64>() / v.len() as f64;
    let p95 = v[((v.len() as f64 * 0.95) as usize).min(v.len() - 1)];
    let r = |x: f64| (x * 100.0).round() / 100.0;
    json!({ "avg": r(avg), "p95": r(p95), "max": r(*v.last().unwrap()) })
}

fn thread_cpu_seconds() -> f64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.tv_sec as f64 + ts.tv_nsec as f64 * 1e-9
}

/// ffmpeg reading raw RGBA frames (bottom row first) on stdin.
fn spawn_ffmpeg(input_size: (usize, usize), fps: i32, extra_inputs: &[&str], output_args: &[&str]) -> std::io::Result<Child> {
    Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .args(["-s", &format!("{}x{}", input_size.0, input_size.1), "-r", &fps.to_string(), "-i", "-"])
        .args(extra_inputs)
        .args(output_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
}

/// Average brightness (0–255, Rec. 709 luma) of an RGBA frame, sampled every 16th pixel.
fn mean_luma(rgba: &[u8]) -> f64 {
    let (mut sum, mut n) = (0.0, 0u32);
    for px in rgba.chunks_exact(4).step_by(16) {
        sum += 0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
        n += 1;
    }
    if n == 0 { 0.0 } else { sum / n as f64 }
}

struct Failure {
    code: u8,
    message: String,
}

fn fail(code: u8, message: impl Into<String>) -> Failure {
    Failure { code, message: message.into() }
}

fn main() -> ExitCode {
    // libprojectM or the GL driver may print to stdout; keep stdout for the JSON summary only.
    let mut json_out = unsafe {
        let fd = libc::dup(1);
        libc::dup2(2, 1);
        File::from_raw_fd(fd)
    };
    let args = Args::parse();
    let started = Instant::now();
    let mut summary = json!({
        "preset": args.preset,
        "libprojectm": projectm::version(),
        "size": [args.size.0, args.size.1],
        "fps": args.fps,
        "seconds": args.seconds,
    });

    let result = run(&args, &mut summary, &json_out);
    let mut errors: Vec<String> = Vec::new();
    for (level, message) in projectm::take_logs() {
        if level >= projectm::LogLevel::Error && !errors.contains(&message) {
            errors.push(message);
        }
    }
    summary["errors"] = json!(errors);
    summary["total_s"] = json!((started.elapsed().as_secs_f64() * 100.0).round() / 100.0);
    let code = match result {
        Ok(()) => {
            summary["status"] = json!("ok");
            0
        }
        Err(f) => {
            summary["status"] = json!(if f.code == 3 { "failed" } else { "error" });
            summary["message"] = json!(f.message);
            f.code
        }
    };
    let _ = writeln!(json_out, "{summary}");
    ExitCode::from(code)
}

fn run(args: &Args, summary: &mut Value, json_out: &File) -> Result<(), Failure> {
    let mut thumbnail = None;
    let result = render(args, summary, json_out, &mut thumbnail);
    // Always waits for the thumbnail: nothing may be written after the summary.
    let written = thumbnail.map_or(Ok(()), |t| t.join().unwrap_or_else(|_| Err("writing the thumbnail panicked".into())));
    let result = result.and(written.map_err(|e| fail(1, e)));
    if result.is_err()
        && let Some(path) = &args.thumb
    {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// The thumbnail being written in the background.
type Thumbnail = JoinHandle<Result<(), String>>;

fn render(args: &Args, summary: &mut Value, json_out: &File, thumbnail: &mut Option<Thumbnail>) -> Result<(), Failure> {
    if !args.preset.is_file() {
        return Err(fail(3, format!("preset not found: {}", args.preset.display())));
    }
    let audio = audio::read_wav(&args.audio).map_err(|e| fail(1, e))?;
    summary["audio"] = json!({ "file": args.audio, "sample_rate": audio.sample_rate, "seconds": (audio.duration() * 1000.0).round() / 1000.0 });

    let (w, h) = args.size;
    let gpu = gpu::Gpu::new(w as i32, h as i32).map_err(|e| fail(1, e))?;
    summary["gl"] = json!(gpu.renderer_name());

    projectm::capture_logs(projectm::LogLevel::Warn);
    let settings = projectm::Settings { width: w, height: h, fps: args.fps, mesh: args.mesh, ..Default::default() };
    let t0 = Instant::now();
    // SAFETY: gpu's context is current on this thread and outlives `pm` (dropped first, below).
    let mut pm = unsafe { projectm::ProjectM::new(&settings) }.map_err(|e| fail(1, e.to_string()))?;
    if !args.textures.is_empty() {
        let dirs: Vec<&std::path::Path> = args.textures.iter().map(|p| p.as_path()).collect();
        pm.set_texture_search_paths(&dirs).map_err(|e| fail(1, e.to_string()))?;
    }
    pm.load_preset(&args.preset).map_err(|e| fail(3, e.to_string()))?;

    let fps = args.fps as f64;
    let total = (args.seconds * fps).round() as usize;
    let warmup = (args.warmup * fps).round() as usize;
    let thumb_frame = ((args.thumb_at * fps).round() as usize).min(total.saturating_sub(1));
    let need_pixels = args.clip.is_some() || args.thumb.is_some();

    let mut encoder: Option<(Child, ChildStdin)> = match &args.clip {
        Some(path) => {
            let audio_in = args.audio.to_string_lossy();
            let crf = args.crf.to_string();
            let out = path.to_string_lossy();
            let video = ["-vf", "vflip", "-c:v", "libx264", "-preset", "veryfast", "-crf", &crf, "-pix_fmt", "yuv420p"];
            let (inputs, mut outputs): (Vec<&str>, Vec<&str>) = if args.clip_audio {
                (vec!["-i", &audio_in], [&video[..], &["-c:a", "aac", "-b:a", "96k", "-shortest"]].concat())
            } else {
                (vec![], [&video[..], &["-an"]].concat())
            };
            outputs.extend(["-movflags", "+faststart", &out]);
            let mut child = spawn_ffmpeg(args.size, args.fps, &inputs, &outputs)
            .map_err(|e| fail(1, format!("starting ffmpeg: {e}")))?;
            let stdin = child.stdin.take().unwrap();
            Some((child, stdin))
        }
        None => None,
    };

    let mut pixels = vec![0u8; if need_pixels { w * h * 4 } else { 0 }];
    let (mut cpu_ms, mut gpu_ms, mut frame_ms, mut luma) = (vec![], vec![], vec![], vec![]);
    let (mut render_s, mut switch_requests) = (0.0, 0u32);
    let mut audio_pos = 0usize;
    let rate = audio.sample_rate as f64;

    for f in 0..total {
        // Audio for this frame: the samples up to the end of the frame's time slot.
        let target = (((f + 1) as f64 * rate / fps) as usize).min(audio.frames());
        if target > audio_pos {
            pm.add_pcm_stereo(&audio.samples[audio_pos * 2..target * 2]);
            audio_pos = target;
        }
        overrides::advance(1.0 / fps);
        pm.set_frame_time(f as f64 / fps);

        let (wall0, cpu0) = (Instant::now(), thread_cpu_seconds());
        gpu.timestamp(0);
        pm.render_frame();
        gpu.timestamp(1);
        let cpu1 = thread_cpu_seconds();
        gpu.finish();
        let wall = wall0.elapsed().as_secs_f64();
        render_s += wall;
        if f >= warmup {
            cpu_ms.push((cpu1 - cpu0) * 1e3);
            frame_ms.push(wall * 1e3);
            if let Some(g) = gpu.elapsed_ms() {
                gpu_ms.push(g);
            }
        }

        for event in pm.take_events() {
            match event {
                projectm::Event::PresetFailed { message, .. } => {
                    if let Some((mut child, stdin)) = encoder.take() {
                        drop(stdin);
                        let _ = child.kill();
                        let _ = child.wait();
                        if let Some(p) = &args.clip {
                            let _ = std::fs::remove_file(p);
                        }
                    }
                    return Err(fail(3, format!("preset failed to load: {message}")));
                }
                projectm::Event::SwitchRequested { .. } => switch_requests += 1,
            }
        }
        if f == 0 {
            summary["init_s"] = json!(((t0.elapsed().as_secs_f64()) * 100.0).round() / 100.0);
        }

        if need_pixels {
            gpu.read_rgba(&mut pixels);
            if f >= warmup {
                luma.push(mean_luma(&pixels));
            }
            if let Some((child, stdin)) = &mut encoder {
                if let Err(e) = stdin.write_all(&pixels) {
                    // Usually ffmpeg exited early (e.g. can't create the output); its own error
                    // message is on stderr. Report its exit status rather than just the broken pipe.
                    let status = child.wait().map(|s| s.to_string()).unwrap_or_else(|_| "unknown".into());
                    return Err(fail(1, format!("ffmpeg stopped while encoding ({status}): {e}")));
                }
            }
            if f == thumb_frame
                && let Some(path) = &args.thumb
            {
                let mut out = json_out.try_clone().map_err(|e| fail(1, format!("stdout: {e}")))?;
                let (path, size, fps, pixels) = (path.clone(), args.size, args.fps, pixels.clone());
                // In the background, so the clip goes on meanwhile.
                *thumbnail = Some(thread::spawn(move || {
                    write_thumbnail(&path, size, fps, &pixels)?;
                    let _ = writeln!(out, "{}", json!({ "thumb_ready": path }));
                    Ok(())
                }));
            }
        }
    }
    drop(pm);

    if let Some((mut child, stdin)) = encoder.take() {
        drop(stdin);
        let status = child.wait().map_err(|e| fail(1, format!("ffmpeg: {e}")))?;
        if !status.success() {
            return Err(fail(1, format!("ffmpeg failed encoding the clip ({status})")));
        }
    }

    let r2 = |x: f64| (x * 100.0).round() / 100.0;
    let avg_frame = frame_ms.iter().sum::<f64>() / frame_ms.len().max(1) as f64;
    summary["frames"] = json!(total);
    summary["cpu_ms"] = stats(cpu_ms);
    summary["gpu_ms"] = stats(gpu_ms);
    summary["frame_ms"] = stats(frame_ms.clone());
    summary["est_fps"] = json!(r2(1000.0 / avg_frame));
    summary["render_s"] = json!(r2(render_s));
    summary["switch_requests"] = json!(switch_requests);
    if !luma.is_empty() {
        let avg = luma.iter().sum::<f64>() / luma.len() as f64;
        let max = luma.iter().cloned().fold(0.0, f64::max);
        summary["brightness"] = json!({ "avg": r2(avg), "max": r2(max) });
    }
    if let Some(p) = &args.clip {
        summary["clip"] = json!(p);
    }
    if let Some(p) = &args.thumb {
        summary["thumb"] = json!(p);
    }
    Ok(())
}

fn write_thumbnail(path: &Path, size: (usize, usize), fps: i32, rgba: &[u8]) -> Result<(), String> {
    let out = path.to_string_lossy();
    let mut child = spawn_ffmpeg(size, fps, &[], &["-vf", "vflip", "-frames:v", "1", "-q:v", "4", &out])
        .map_err(|e| format!("starting ffmpeg: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(rgba).map_err(|e| format!("writing thumbnail: {e}"))?;
    drop(stdin);
    match child.wait() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("ffmpeg failed writing the thumbnail ({s})")),
        Err(e) => Err(format!("ffmpeg: {e}")),
    }
}
