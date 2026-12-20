//! Runs the inventory in the background: renders, profiles and scores one preset after another and
//! records the results, until everything is done or it is stopped.

use crate::estimate::Estimate;
use crate::{audio, intensity, storage};
use gtk::gdk;
use projectm_inventory::{
    Error, Inventory, Job, PowerSource, Preset, PreviewSettings, ProfileConditions, Progress, Run, RunResult, Settings,
    Status, Summary, hash_file, scan,
};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Rendering pauses when there is less free space than this.
const MIN_FREE_BYTES: f64 = 1e9;
/// How often to look whether the reason for a pause is gone.
const RETRY: Duration = Duration::from_secs(10);
/// After this many failures in a row that aren't the preset's fault, something is wrong.
const MAX_FAILURES: u32 = 3;
/// How the line starts that the renderer prints when the thumbnail is written.
const THUMB_READY: &str = "{\"thumb_ready\":";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Thumbnail,
    Clip,
    Profile,
    Intensity,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StepState {
    ToDo,
    /// With a note, which a count of the seconds so far is added to.
    Running(String),
    Done(String),
    Failed(String),
}

#[derive(Debug)]
pub enum Event {
    /// Reading the presets folder.
    Scanning,
    /// Not rendering, and why. Rendering goes on by itself when the next other event arrives.
    Paused(String),
    Progress(Progress),
    /// Work on this preset begins.
    Preset(Box<Preset>),
    Step(Step, StepState),
    /// The current preset's thumbnail, ready while its clip may still be rendering.
    Thumbnail(gdk::Texture),
    /// The preset has everything, or is known to be broken.
    Completed(Box<Preset>),
    Finished,
    /// The inventory can't go on at all.
    Failed(String),
}

/// The background thread. Dropping it stops the inventory, which can be resumed later.
pub struct Runner {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Runner {
    /// Starts or resumes the inventory with the saved settings. `display` is the size that
    /// performance is measured at.
    pub fn start(data_dir: PathBuf, display: (u32, u32), events: async_channel::Sender<Event>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let thread = thread::spawn(move || {
            let result = Worker::new(&data_dir, display, events.clone(), worker_stop).and_then(|mut w| w.run());
            if let Err(Halt::Failed(message)) = result {
                let _ = events.send_blocking(Event::Failed(message));
            }
        });
        Self { stop, thread: Some(thread) }
    }

    /// Ends the current render and waits until nothing more is recorded. That is quick, except
    /// while the presets folder is being read.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        // Doesn't wait: the thread ends the render and itself within moments.
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Why the inventory ended early.
enum Halt {
    Stopped,
    Failed(String),
}

impl From<Error> for Halt {
    fn from(e: Error) -> Self {
        Self::Failed(e.to_string())
    }
}

/// Why a preset wasn't completed.
enum JobError {
    Halt(Halt),
    /// Nothing to do with the preset; it stays due.
    Environment(String),
    /// The preset file has gone since the folder was read.
    Missing,
}

impl From<Error> for JobError {
    fn from(e: Error) -> Self {
        match e {
            Error::Renderer(message) => Self::Environment(message),
            Error::Io(..) => Self::Environment(e.to_string()),
            e => Self::Halt(e.into()),
        }
    }
}

struct Worker {
    inventory: Inventory,
    settings: Settings,
    display: (u32, u32),
    audio: PathBuf,
    renderer: PathBuf,
    previews_dir: PathBuf,
    events: async_channel::Sender<Event>,
    stop: Arc<AtomicBool>,
}

impl Worker {
    fn new(
        data_dir: &Path,
        display: (u32, u32),
        events: async_channel::Sender<Event>,
        stop: Arc<AtomicBool>,
    ) -> Result<Self, Halt> {
        let inventory = Inventory::open(data_dir)?;
        let settings = inventory.settings()?;
        let audio = if settings.preview_audio.is_some() { inventory.custom_audio_file() } else { audio::default_track() };
        let previews_dir = data_dir.join("previews");
        Ok(Self { inventory, settings, display, audio, renderer: renderer_program(), previews_dir, events, stop })
    }

    fn run(&mut self) -> Result<(), Halt> {
        let run = self.inventory.start_run()?;
        let audio_hash = loop {
            match hash_file(&self.audio) {
                Ok(hash) => break hash,
                Err(e) => self.pause(format!("The preview audio can’t be read ({e})."), RETRY)?,
            }
        };
        let (width, height) = self.settings.preview_size;
        let previews = PreviewSettings { audio_hash, width, height };

        self.scan()?;
        self.report(run, &previews)?;
        let mut after: Option<String> = None;
        let mut failures = 0;
        let mut any_completed = false;
        let mut attempts: HashMap<i64, u32> = HashMap::new();
        loop {
            self.check_stop()?;
            self.wait_for_space()?;
            let Some(job) = self.inventory.next_job(&previews, after.as_deref())? else {
                // Go back for presets that were skipped.
                if after.take().is_some() {
                    continue;
                }
                self.inventory.finish_run(run)?;
                self.report(run, &previews)?;
                self.send(Event::Finished);
                return Ok(());
            };
            match self.process(&job, &previews) {
                Ok(()) => {
                    failures = 0;
                    any_completed = true;
                    if let Some(preset) = self.inventory.preset(job.preset_id)? {
                        self.send(Event::Completed(Box::new(preset)));
                    }
                    self.report(run, &previews)?;
                }
                Err(JobError::Halt(halt)) => return Err(halt),
                Err(JobError::Missing) => {
                    self.scan()?;
                    self.report(run, &previews)?;
                }
                Err(JobError::Environment(message)) => {
                    failures += 1;
                    let attempts = attempts.entry(job.preset_id).or_default();
                    *attempts += 1;
                    if any_completed && *attempts >= MAX_FAILURES && job.preview {
                        // Others work, so it is this preset after all. Don't let it hold up the rest.
                        self.inventory.record_preview(&job, &previews, &RunResult::Crashed, Duration::ZERO)?;
                    } else if failures >= MAX_FAILURES {
                        self.pause(format!("Rendering doesn’t work: {message}"), RETRY)?;
                    }
                }
            }
            after = Some(job.path);
        }
    }

    /// Brings the preset list up to date. Waits as long as the folder is missing or empty:
    /// otherwise the run would be over with nothing done.
    fn scan(&mut self) -> Result<(), Halt> {
        loop {
            self.check_stop()?;
            self.send(Event::Scanning);
            let found = scan(&self.settings.presets_folder);
            self.check_stop()?;
            if !found.presets.is_empty() {
                self.inventory.apply_scan(&found)?;
                return Ok(());
            }
            let problem = if found.folder_missing { "wasn’t found" } else { "has no presets" };
            self.pause(format!("The presets folder {problem}: {}", self.settings.presets_folder.display()), RETRY)?;
        }
    }

    /// Takes one preset through the steps it still needs.
    fn process(&mut self, job: &Job, previews: &PreviewSettings) -> Result<(), JobError> {
        let preset = self.inventory.preset(job.preset_id)?.ok_or(Error::NoSuchPreset(job.preset_id))?;
        let earlier = preset.preview.as_ref().and_then(|p| p.files.clone());
        self.send(Event::Preset(Box::new(preset)));
        let file = self.settings.presets_folder.join(&job.path);

        if job.preview {
            self.step(Step::Thumbnail, StepState::Running(String::new()));
            self.step(Step::Clip, StepState::Running(String::new()));
            let staged = self.inventory.staged_files(job);
            let size = (previews.width, previews.height);
            let mut command = self.renderer(&file, size);
            command.arg("--clip").arg(&staged.clip).arg("--thumb").arg(&staged.thumb);
            let render = self.render(command, time_limit(size), || self.show_thumbnail(&staged.thumb))?;
            self.require(&file, &render)?;
            self.inventory.record_preview(job, previews, &render.result, render.took)?;
            let recorded = self.inventory.preset(job.preset_id)?.and_then(|p| p.preview);
            if recorded.and_then(|p| p.files).is_none() {
                // Its thumbnail is gone too, even if it was shown.
                self.step(Step::Thumbnail, StepState::ToDo);
                self.step(Step::Clip, StepState::Failed(failure(&render.result).into()));
                return Ok(());
            }
            self.step(Step::Clip, StepState::Done(format!("10 s · {:.1} s", render.took.as_secs_f64())));
        } else {
            if let Some(files) = earlier {
                self.show_thumbnail(&files.thumb);
            }
            self.step(Step::Clip, StepState::Done("10 s".into()));
        }

        let at_size = format!("at {} × {}", self.display.0, self.display.1);
        if job.profile {
            self.step(Step::Profile, StepState::Running(at_size.clone()));
            let mut command = self.renderer(&file, self.display);
            command.args(["--mesh", &format!("{}x{}", self.settings.mesh.0, self.settings.mesh.1)]);
            let render = self.render(command, time_limit(self.display), || ())?;
            self.require(&file, &render)?;
            let conditions = ProfileConditions {
                size: self.display,
                power_source: power_source(),
                cpu_mhz: render.cpu_mhz,
                gpu_mhz: render.gpu_mhz,
            };
            self.inventory.record_profile(job, &conditions, &render.result, render.took)?;
            self.step(
                Step::Profile,
                match &render.result {
                    RunResult::Finished(Summary { status: Status::Ok, .. }) => StepState::Done(at_size),
                    result => StepState::Failed(failure(result).into()),
                },
            );
        } else {
            self.step(Step::Profile, StepState::Done(at_size));
        }

        if job.intensity {
            self.step(Step::Intensity, StepState::Running(String::new()));
            let preview = self.inventory.preset(job.preset_id)?.and_then(|p| p.preview);
            if let Some(files) = preview.and_then(|p| p.files) {
                let started = Instant::now();
                let measures = intensity::measure(&files.clip, (previews.width, previews.height))
                    .map_err(|e| JobError::Environment(e.to_string()))?;
                self.inventory.record_intensity(job.preset_id, &measures, started.elapsed())?;
                self.step(Step::Intensity, StepState::Done(format!("{:.1} of 5", measures.score())));
            }
        } else {
            self.step(Step::Intensity, StepState::Done(String::new()));
        }
        Ok(())
    }

    fn renderer(&self, preset: &Path, (width, height): (u32, u32)) -> Command {
        let mut command = Command::new(&self.renderer);
        command.arg("--preset").arg(preset).arg("--audio").arg(&self.audio);
        command.arg("--textures").arg(&self.settings.presets_folder);
        command.args(["--size", &format!("{width}x{height}")]);
        command
    }

    /// A preset that failed to load may just be gone, along with its folder.
    fn require(&self, file: &Path, render: &Render) -> Result<(), JobError> {
        let loaded = matches!(render.result, RunResult::Finished(Summary { status: Status::Ok, .. }));
        if loaded || file.is_file() { Ok(()) } else { Err(JobError::Missing) }
    }

    /// Reads the file right away: it is moved once its clip is done.
    fn show_thumbnail(&self, file: &Path) {
        self.step(Step::Thumbnail, StepState::Done(String::new()));
        if let Ok(texture) = gdk::Texture::from_filename(file) {
            self.send(Event::Thumbnail(texture));
        }
    }

    /// Runs the renderer to its end, unless it takes too long or the inventory is stopped.
    /// `thumb_ready` is called once the thumbnail is written, usually well before the end.
    fn render(&self, mut command: Command, limit: Duration, thumb_ready: impl Fn()) -> Result<Render, JobError> {
        let started = Instant::now();
        // However the launcher ends, its render ends with it. A new launcher would write the same files.
        // SAFETY: prctl may be called between fork and exec, and nothing else happens there.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| JobError::Environment(format!("{} can’t be started ({e}).", self.renderer.display())))?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let (thumb_sender, thumb) = mpsc::channel();
        // Returns the last line, which is the summary.
        let reader = thread::spawn(move || {
            let mut last = String::new();
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if line.starts_with(THUMB_READY) {
                    let _ = thumb_sender.send(());
                } else {
                    last = line;
                }
            }
            last
        });

        let (mut cpu, mut gpu) = (Clock::default(), Clock::default());
        let mut next_sample = started + Duration::from_secs(1);
        let status = loop {
            if thumb.try_recv().is_ok() {
                thumb_ready();
            }
            if let Some(status) = child.try_wait().map_err(|e| JobError::Environment(e.to_string()))? {
                break Some(status);
            }
            let stopped = self.check_stop();
            if stopped.is_err() || started.elapsed() > limit {
                let _ = child.kill();
                let _ = child.wait();
                stopped.map_err(JobError::Halt)?;
                break None;
            }
            if Instant::now() >= next_sample {
                cpu.add(cpu_mhz());
                gpu.add(gpu_mhz());
                next_sample += Duration::from_millis(500);
            }
            thread::sleep(Duration::from_millis(20));
        };
        let took = started.elapsed();
        let result = match status {
            None => RunResult::TimedOut,
            Some(status) if status.signal().is_some() => RunResult::Crashed,
            Some(status) => {
                let output = reader.join().unwrap_or_default();
                if thumb.try_recv().is_ok() {
                    thumb_ready();
                }
                match Summary::parse(&output) {
                    Ok(summary) => RunResult::Finished(summary),
                    Err(_) => return Err(JobError::Environment(format!("the renderer ended with {status}."))),
                }
            }
        };
        Ok(Render { result, took, cpu_mhz: cpu.average(), gpu_mhz: gpu.average() })
    }

    fn wait_for_space(&self) -> Result<(), Halt> {
        while storage::free_space(&self.previews_dir).is_some_and(|free| free < MIN_FREE_BYTES) {
            self.pause("Less than 1 GB of disk space is free. Rendering goes on when there is more.".into(), RETRY)?;
        }
        Ok(())
    }

    fn pause(&self, reason: String, time: Duration) -> Result<(), Halt> {
        self.send(Event::Paused(reason));
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.check_stop()?;
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn check_stop(&self) -> Result<(), Halt> {
        if self.stop.load(Ordering::Relaxed) { Err(Halt::Stopped) } else { Ok(()) }
    }

    fn report(&self, run: Run, previews: &PreviewSettings) -> Result<(), Halt> {
        self.send(Event::Progress(self.inventory.progress(run, previews)?));
        Ok(())
    }

    fn step(&self, step: Step, state: StepState) {
        self.send(Event::Step(step, state));
    }

    fn send(&self, event: Event) {
        // Nobody listening means the screen is gone, and the stop flag follows.
        let _ = self.events.send_blocking(event);
    }
}

struct Render {
    result: RunResult,
    took: Duration,
    cpu_mhz: Option<u32>,
    gpu_mhz: Option<u32>,
}

fn failure(result: &RunResult) -> &'static str {
    match result {
        RunResult::Crashed => "crashed",
        RunResult::TimedOut => "took too long",
        RunResult::Finished(_) => "failed to load",
    }
}

/// Ten times what a render of this size should take, and at least a minute.
fn time_limit(size: (u32, u32)) -> Duration {
    Duration::from_secs_f64((Estimate::new(1, size).seconds * 10.0).max(60.0))
}

/// The renderer next to this program, or wherever it is installed.
fn renderer_program() -> PathBuf {
    const NAME: &str = "projectm-renderer";
    let sibling = std::env::current_exe().ok().map(|exe| exe.with_file_name(NAME));
    sibling.filter(|path| path.exists()).unwrap_or_else(|| NAME.into())
}

/// An average clock speed over a render.
#[derive(Default)]
struct Clock {
    sum: u64,
    samples: u64,
}

impl Clock {
    fn add(&mut self, mhz: Option<u32>) {
        if let Some(mhz) = mhz {
            self.sum += u64::from(mhz);
            self.samples += 1;
        }
    }

    fn average(&self) -> Option<u32> {
        self.sum.checked_div(self.samples).map(|mhz| mhz as u32)
    }
}

fn read_number(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn cpu_mhz() -> Option<u32> {
    let mut clock = Clock::default();
    for cpu in fs::read_dir("/sys/devices/system/cpu").ok()?.flatten() {
        clock.add(read_number(&cpu.path().join("cpufreq/scaling_cur_freq")).map(|khz| khz / 1000));
    }
    clock.average()
}

/// Intel graphics only; unknown for others.
fn gpu_mhz() -> Option<u32> {
    let cards = fs::read_dir("/sys/class/drm").ok()?.flatten();
    cards.into_iter().find_map(|card| read_number(&card.path().join("gt_act_freq_mhz")))
}

fn power_source() -> PowerSource {
    let supplies: Vec<PathBuf> =
        fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten().map(|e| e.path()).collect();
    let is = |path: &Path, file: &str, value: &str| {
        fs::read_to_string(path.join(file)).is_ok_and(|text| text.trim() == value)
    };
    let plugged_in = supplies.iter().any(|s| is(s, "type", "Mains") && is(s, "online", "1"));
    let discharging = supplies.iter().any(|s| is(s, "type", "Battery") && is(s, "status", "Discharging"));
    if discharging && !plugged_in { PowerSource::Battery } else { PowerSource::Ac }
}
