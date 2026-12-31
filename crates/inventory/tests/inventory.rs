use projectm_inventory::*;
use std::fs;
use std::time::Duration;
use tempfile::TempDir;

const TOOK: Duration = Duration::from_secs(2);
const CALM: IntensityMeasures = IntensityMeasures { color_change: 1.462, motion: 2.38, flashes_per_s: 0.0 };

/// A presets folder and an inventory of it.
struct Fixture {
    dir: TempDir,
    inventory: Inventory,
}

impl Fixture {
    fn new(presets: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let inventory = Inventory::open(&dir.path().join("data")).unwrap();
        let mut fixture = Self { dir, inventory };
        for path in presets {
            fixture.write(path, path);
        }
        fixture.rescan();
        fixture
    }

    fn file(&self, path: &str) -> std::path::PathBuf {
        self.dir.path().join("presets").join(path)
    }

    fn write(&self, path: &str, contents: &str) {
        fs::create_dir_all(self.file(path).parent().unwrap()).unwrap();
        fs::write(self.file(path), contents).unwrap();
    }

    fn rescan(&mut self) -> ScanChanges {
        self.inventory.apply_scan(&scan(&self.dir.path().join("presets"))).unwrap()
    }

    fn job(&self) -> Option<Job> {
        self.inventory.next_job(&settings(), None).unwrap()
    }

    fn preview(&mut self, job: &Job, result: &RunResult) -> Result<()> {
        let staged = self.inventory.staged_files(job);
        fs::write(staged.clip, "clip").unwrap();
        fs::write(staged.thumb, "jpg").unwrap();
        self.inventory.record_preview(job, &settings(), result, TOOK)
    }

    fn profile(&mut self, job: &Job) {
        self.inventory.record_profile(job, &conditions(), &ok("[]", 80.0), TOOK).unwrap();
    }

    /// Does every step of the next job.
    fn complete_next(&mut self) -> Job {
        let job = self.job().unwrap();
        self.preview(&job, &ok("[]", 80.0)).unwrap();
        self.profile(&job);
        self.inventory.record_intensity(job.preset_id, &CALM, TOOK).unwrap();
        job
    }

    fn preview_files(&self) -> usize {
        fs::read_dir(self.dir.path().join("data/previews")).unwrap().count()
    }
}

fn settings() -> PreviewSettings {
    PreviewSettings { audio_hash: "audio".into(), width: 600, height: 400 }
}

fn conditions() -> ProfileConditions {
    ProfileConditions { size: (2160, 1440), power_source: PowerSource::Ac, cpu_mhz: Some(1897), gpu_mhz: None }
}

/// A summary as projectm-renderer prints it.
fn ok(errors: &str, peak: f64) -> RunResult {
    let json = format!(
        r#"{{"audio":{{"file":"a.wav","sample_rate":44100,"seconds":10.0}},"brightness":{{"avg":0.5,"max":{peak}}},
        "clip":"x.mp4","cpu_ms":{{"avg":1.01,"max":2.68,"p95":1.68}},"errors":{errors},"est_fps":45.32,"fps":30,
        "frame_ms":{{"avg":22.07,"max":33.86,"p95":33.17}},"frames":300,"gl":"Mesa","gpu_ms":null,"init_s":0.46,
        "libprojectm":"4.2.0","preset":"p.milk","render_s":3.06,"seconds":10.0,"size":[600,400],"status":"ok",
        "switch_requests":0,"thumb":"x.jpg","total_s":5.05}}"#
    );
    RunResult::Finished(Summary::parse(&json).unwrap())
}

fn not_ok(status: &str) -> RunResult {
    let json = format!(
        r#"{{"preset":"p.milk","libprojectm":"4.2.0","size":[600,400],"fps":30,"seconds":10.0,"errors":[],
        "total_s":0.1,"status":"{status}","message":"it went wrong"}}"#
    );
    RunResult::Finished(Summary::parse(&json).unwrap())
}

#[test]
fn scan_finds_presets_in_any_case_and_names_them() {
    let f = Fixture::new(&["top.milk", "yin/a.b.milk", "yin/deep/C~1.MILk", "yin/readme.md"]);
    let found: Vec<_> =
        f.inventory.presets().unwrap().into_iter().map(|p| (p.path, p.name, p.collection)).collect();
    let expected = [("top.milk", "top", ""), ("yin/a.b.milk", "a.b", "yin"), ("yin/deep/C~1.MILk", "C~1", "yin")];
    assert_eq!(found, expected.map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())));
}

#[test]
fn records_which_presets_use_shaders() {
    let mut f = Fixture::new(&[]);
    f.write("basic.milk", "[preset00]\nzoom=1.01\n");
    f.write("shaded.milk", "[preset00]\nwarp_1=`shader_body\n");
    f.rescan();
    let shaders = |f: &Fixture| -> Vec<Option<bool>> { f.inventory.presets().unwrap().iter().map(|p| p.shaders).collect() };
    assert_eq!(shaders(&f), [Some(false), Some(true)]);

    // An edit that adds shaders is noticed.
    f.write("basic.milk", "[preset00]\ncomp_1=`shader_body\n");
    f.rescan();
    assert_eq!(shaders(&f), [Some(true), Some(true)]);

    // An inventory from before this was recorded gets it filled in.
    let db = rusqlite::Connection::open(f.dir.path().join("data/inventory.db")).unwrap();
    db.execute("UPDATE presets SET shaders = NULL", []).unwrap();
    f.write("basic.milk", "[preset00]\nzoom=1.01\n");
    assert_eq!(shaders(&f), [None, None]);
    f.inventory.fill_in_shaders(&f.dir.path().join("presets")).unwrap();
    assert_eq!(shaders(&f), [Some(false), Some(true)]);
}

#[test]
fn removed_presets_come_back_as_they_were() {
    let mut f = Fixture::new(&["c/a.milk", "c/b.milk"]);
    let job = f.complete_next();
    f.inventory.set_favorite(job.preset_id, true).unwrap();
    f.inventory.record_launch(job.preset_id).unwrap();
    assert_eq!(f.rescan(), ScanChanges::default());

    // The whole folder moves away.
    let (here, away) = (f.dir.path().join("presets"), f.dir.path().join("moved"));
    fs::rename(&here, &away).unwrap();
    let scan = scan(&here);
    assert!(scan.folder_missing);
    assert_eq!(f.inventory.apply_scan(&scan).unwrap(), ScanChanges { deactivated: 2, ..Default::default() });
    assert!(f.inventory.presets().unwrap().is_empty());
    assert!(f.inventory.recently_launched(50).unwrap().is_empty());
    assert!(f.job().is_none());

    let back = f.inventory.apply_scan(&projectm_inventory::scan(&away)).unwrap();
    assert_eq!(back, ScanChanges { reactivated: 2, ..Default::default() });
    let launched = f.inventory.recently_launched(50).unwrap();
    assert!(launched.len() == 1 && launched[0].favorite && launched[0].preview.is_some());
    assert_eq!(f.job().unwrap().path, "c/b.milk");
}

#[test]
fn changed_contents_are_rendered_again_and_old_files_replaced() {
    let mut f = Fixture::new(&["a.milk"]);
    f.complete_next();
    f.write("a.milk", "edited");
    assert_eq!(f.rescan(), ScanChanges { changed: 1, ..Default::default() });
    let job = f.job().unwrap();
    assert!(job.preview && job.profile && job.intensity);
    let old = f.inventory.preset(job.preset_id).unwrap().unwrap().preview.unwrap().files.unwrap();
    assert!(old.clip.exists(), "the old preview stays until replaced");

    f.complete_next();
    assert!(f.job().is_none());
    assert!(!old.clip.exists() && !old.thumb.exists());
    assert_eq!(f.preview_files(), 2);
}

#[test]
fn a_preset_edited_during_its_render_stays_due() {
    let mut f = Fixture::new(&["a.milk"]);
    let job = f.job().unwrap();
    f.write("a.milk", "edited");
    f.rescan();
    f.preview(&job, &ok("[]", 80.0)).unwrap();
    assert!(f.job().unwrap().preview);
}

#[test]
fn new_preview_settings_redo_previews_but_not_profiles() {
    let mut f = Fixture::new(&["a.milk"]);
    f.complete_next();
    for changed in [
        PreviewSettings { audio_hash: "other".into(), ..settings() },
        PreviewSettings { width: 320, ..settings() },
        PreviewSettings { height: 320, ..settings() },
    ] {
        let job = f.inventory.next_job(&changed, None).unwrap().unwrap();
        assert_eq!((job.preview, job.profile, job.intensity), (true, false, true));
    }
}

#[test]
fn an_interrupted_preset_resumes_at_the_missing_step() {
    let mut f = Fixture::new(&["a.milk"]);
    let job = f.job().unwrap();
    f.preview(&job, &ok("[]", 80.0)).unwrap();

    f.inventory = Inventory::open(&f.dir.path().join("data")).unwrap();
    let job = f.job().unwrap();
    assert_eq!((job.preview, job.profile, job.intensity), (false, true, true));
    f.profile(&job);
    let job = f.job().unwrap();
    assert_eq!((job.preview, job.profile, job.intensity), (false, false, true));
}

#[test]
fn broken_presets() {
    let cases = [
        (ok("[]", 2.8), None, true),
        (ok("[]", 0.0), Some(Broken::Black), true),
        (ok(r#"["shader error"]"#, 80.0), Some(Broken::PresetError), true),
        (not_ok("failed"), Some(Broken::LoadFailed), false),
        (RunResult::Crashed, Some(Broken::Crashed), false),
        (RunResult::TimedOut, Some(Broken::TimedOut), false),
    ];
    for (result, broken, has_files) in cases {
        let mut f = Fixture::new(&["a.milk"]);
        let job = f.job().unwrap();
        f.preview(&job, &result).unwrap();
        let preset = f.inventory.preset(job.preset_id).unwrap().unwrap();
        assert_eq!(preset.broken(), broken);
        assert_eq!(preset.preview.unwrap().files.is_some(), has_files);
        // Without a clip there is nothing left to do, and nothing left behind.
        assert_eq!(f.job().is_some(), has_files);
        assert_eq!(f.preview_files(), if has_files { 2 } else { 0 });
        assert_eq!(f.inventory.recently_completed(30).unwrap().len(), usize::from(!has_files));
    }
}

#[test]
fn a_failure_while_profiling_also_breaks_the_preset() {
    let mut f = Fixture::new(&["a.milk"]);
    let job = f.job().unwrap();
    f.preview(&job, &ok("[]", 80.0)).unwrap();
    f.inventory.record_profile(&job, &conditions(), &RunResult::TimedOut, TOOK).unwrap();
    let preset = f.inventory.preset(job.preset_id).unwrap().unwrap();
    assert_eq!(preset.broken(), Some(Broken::TimedOut));
    assert_eq!(preset.profile.unwrap().width, 2160);
}

#[test]
fn a_renderer_error_is_not_held_against_the_preset() {
    let mut f = Fixture::new(&["a.milk", "b.milk"]);
    let job = f.job().unwrap();
    assert!(matches!(f.preview(&job, &not_ok("error")), Err(Error::Renderer(m)) if m == "it went wrong"));
    assert_eq!(f.job().unwrap(), job);
    assert_eq!(f.inventory.next_job(&settings(), Some(&job.path)).unwrap().unwrap().path, "b.milk");
}

#[test]
fn runs_and_progress() {
    let names: Vec<String> = (0..51).map(|i| format!("{i:02}.milk")).collect();
    let mut f = Fixture::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let run = f.inventory.start_run().unwrap();
    for _ in 0..4 {
        f.complete_next();
    }
    let progress = f.inventory.progress(run, &settings()).unwrap();
    assert_eq!(progress, Progress { total: 51, done: 4, bytes_written: 4 * 7, seconds_per_preset: None });
    assert_eq!(f.inventory.start_run().unwrap(), run, "an unfinished run is resumed");

    f.complete_next();
    assert_eq!(f.inventory.progress(run, &settings()).unwrap().seconds_per_preset, Some(6.0));
    assert!(!f.inventory.has_finished_run().unwrap());
    f.inventory.finish_run(run).unwrap();
    assert!(f.inventory.has_finished_run().unwrap() && f.inventory.current_run().unwrap().is_none());
    assert_ne!(f.inventory.start_run().unwrap().id, run.id);
}

#[test]
fn cleanup_removes_only_inactive_presets() {
    let mut f = Fixture::new(&["a.milk", "b.milk"]);
    f.complete_next();
    f.complete_next();
    fs::remove_file(f.file("a.milk")).unwrap();
    f.rescan();
    assert_eq!(f.inventory.inactive_totals().unwrap(), InactiveTotals { presets: 1, bytes: 7 });
    f.inventory.remove_inactive().unwrap();
    assert_eq!(f.inventory.inactive_totals().unwrap(), InactiveTotals::default());
    assert_eq!(f.preview_files(), 2);
    let left = f.inventory.presets().unwrap();
    assert!(left.len() == 1 && left[0].preview.as_ref().unwrap().files.as_ref().unwrap().clip.exists());
}

#[test]
fn user_data() {
    let mut f = Fixture::new(&["a.milk"]);
    let id = f.job().unwrap().preset_id;
    f.inventory.set_user_rating(id, Some(4)).unwrap();
    assert_eq!(f.inventory.preset(id).unwrap().unwrap().user_rating, Some(4));
    assert!(f.inventory.set_user_rating(id, Some(6)).is_err());
    assert!(matches!(f.inventory.set_favorite(99, true), Err(Error::NoSuchPreset(99))));
}

#[test]
fn intensity_score_matches_the_calibration() {
    // raw = 0.5*(ln 2.462 - 1.687)/0.991 + 0.5*(ln 3.38 - 2.228)/0.899, then 1.15*raw + 2.54
    assert!((CALM.score() - 1.4379).abs() < 0.001, "{}", CALM.score());
    let wild = IntensityMeasures { color_change: 200.0, motion: 200.0, flashes_per_s: 2.0 };
    assert_eq!(wild.score(), 5.0);
    assert!(Intensity { score: 5.0, measures: wild }.flashing_warning());
}

#[test]
fn a_newer_database_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    drop(Inventory::open(dir.path()).unwrap());
    let db = rusqlite::Connection::open(dir.path().join("inventory.db")).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    assert!(matches!(Inventory::open(dir.path()), Err(Error::TooNew { found: 99, .. })));
}

#[test]
fn settings_start_at_the_defaults_and_are_kept() {
    let mut f = Fixture::new(&[]);
    let defaults = f.inventory.settings().unwrap();
    assert_eq!(
        defaults,
        Settings {
            presets_folder: "/usr/share/projectM/presets".into(),
            audio_source: AudioSource::System,
            microphone: None,
            preview_audio: None,
            preview_size: (600, 400),
            fps: 30,
            mesh: (48, 36),
            render_scale: 1.0,
            eco_mode: false,
            eco: Performance { fps: 20, mesh: (32, 24), render_scale: 0.5 },
        }
    );
    assert_eq!(defaults.performance(), Performance { fps: 30, mesh: (48, 36), render_scale: 1.0 });
    let changed = Settings {
        presets_folder: "/media/presets".into(),
        audio_source: AudioSource::Microphone,
        microphone: Some("alsa_input.usb".into()),
        preview_audio: Some("song.flac".into()),
        preview_size: (50, 3600),
        fps: 60,
        mesh: (64, 48),
        render_scale: 0.5,
        eco_mode: true,
        eco: Performance { fps: 15, mesh: (24, 18), render_scale: 0.25 },
    };
    assert_eq!(changed.performance(), changed.eco);
    f.inventory.save_settings(&changed).unwrap();
    for bad in [
        Settings { preview_size: (48, 400), ..defaults.clone() },
        Settings { preview_size: (600, 3602), ..defaults.clone() },
        Settings { preview_size: (601, 400), ..defaults.clone() },
        Settings { render_scale: 0.0, ..defaults.clone() },
        Settings { eco: Performance { render_scale: 0.0, ..defaults.eco }, ..defaults.clone() },
        Settings { eco: Performance { fps: 0, ..defaults.eco }, ..defaults.clone() },
        Settings { fps: 0, ..defaults },
    ] {
        assert!(f.inventory.save_settings(&bad).is_err(), "{bad:?}");
    }
    f.inventory = Inventory::open(&f.dir.path().join("data")).unwrap();
    assert_eq!(f.inventory.settings().unwrap(), changed);
    // The player's leaf changes only Eco mode.
    f.inventory.set_eco_mode(false).unwrap();
    assert_eq!(f.inventory.settings().unwrap(), Settings { eco_mode: false, ..changed });
}

#[test]
fn each_microphone_keeps_its_background_noise() {
    let mut f = Fixture::new(&[]);
    assert_eq!(f.inventory.microphone_noise("built-in").unwrap(), None);
    f.inventory.set_microphone_noise("built-in", &[1, 2, 3], 1000).unwrap();
    f.inventory.set_microphone_noise("built-in", &[4, 5], 2000).unwrap();
    f.inventory.set_microphone_noise("usb", &[6], 3000).unwrap();
    assert_eq!(f.inventory.microphone_noise("built-in").unwrap(), Some((vec![4, 5], 2000)));
    assert_eq!(f.inventory.microphone_noise("usb").unwrap(), Some((vec![6], 3000)));
    f.inventory.clear_microphone_noise("built-in").unwrap();
    f.inventory.clear_microphone_noise("never-learned").unwrap();
    assert_eq!(f.inventory.microphone_noise("built-in").unwrap(), None);
    assert_eq!(f.inventory.microphone_noise("usb").unwrap(), Some((vec![6], 3000)));
}

#[test]
fn each_microphone_keeps_its_gain() {
    let mut f = Fixture::new(&[]);
    f.inventory.set_microphone_gain("built-in", -5.0).unwrap();
    f.inventory.set_microphone_gain("built-in", -12.5).unwrap();
    f.inventory.set_microphone_gain("usb", 3.0).unwrap();
    let gains = ["built-in", "usb", "new"].map(|m| f.inventory.microphone_gain(m).unwrap());
    assert_eq!(gains, [-12.5, 3.0, 0.0]);
    assert!(f.inventory.set_microphone_gain("usb", 20.5).is_err());
}

#[test]
fn cost_cutoffs() {
    let costs = [30.0, 29.99, 20.0, 19.99, 10.0, 9.99].map(|fps| Cost::new(fps, Some(10.0), 30));
    assert_eq!(costs, [Cost::Light, Cost::Medium, Cost::Medium, Cost::Heavy, Cost::Heavy, Cost::Extreme]);
    assert_eq!(Cost::new(30.0, Some(10.0), 60), Cost::Heavy);
    assert_eq!(Cost::new(15.0, Some(10.0), 60), Cost::Extreme);
    // Light also needs the GPU under 60% of each frame's time: 20 ms at 30 fps, 10 ms at 60.
    assert_eq!(Cost::new(45.0, Some(19.9), 30), Cost::Light);
    assert_eq!(Cost::new(45.0, Some(20.0), 30), Cost::Medium);
    assert_eq!(Cost::new(45.0, None, 30), Cost::Medium);
    assert_eq!(Cost::new(70.0, Some(9.9), 60), Cost::Light);
    assert_eq!(Cost::new(70.0, Some(10.0), 60), Cost::Medium);
    // The GPU only matters for Light.
    assert_eq!(Cost::new(15.0, Some(60.0), 30), Cost::Heavy);
}

#[test]
fn counts_presets_and_collections() {
    let dir = tempfile::tempdir().unwrap();
    let file = |path: &str| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    };
    file("loose.milk");
    file("one/a.milk");
    file("one/deeper/b.MILK");
    file("two/c.milk");
    file("textures/image.png");
    let count = projectm_inventory::count(dir.path()).unwrap();
    assert_eq!((count.presets, count.collections), (4, 2));
    assert_eq!(count.presets, projectm_inventory::scan(dir.path()).presets.len() as u64);
    assert!(projectm_inventory::count(&dir.path().join("missing")).is_err());
}

#[test]
fn a_canceled_run_leaves_nothing_behind() {
    let mut f = Fixture::new(&["a/1.milk", "a/2.milk", "a/3.milk"]);
    let run = f.inventory.start_run().unwrap();
    f.complete_next();
    f.complete_next();
    let job = f.job().unwrap();
    fs::write(f.inventory.staged_files(&job).clip, "half a clip").unwrap();
    assert_eq!(f.preview_files(), 5);

    f.inventory.cancel_run(run).unwrap();
    assert_eq!(f.preview_files(), 0);
    assert_eq!(f.inventory.current_run().unwrap(), None);
    assert!(!f.inventory.has_finished_run().unwrap());
    assert!(f.inventory.recently_completed(10).unwrap().is_empty());
    let run = f.inventory.start_run().unwrap();
    let progress = f.inventory.progress(run, &settings()).unwrap();
    assert_eq!((progress.total, progress.done, progress.bytes_written), (3, 0, 0));
}

#[test]
fn canceling_a_later_run_keeps_what_earlier_ones_made() {
    let mut f = Fixture::new(&["a/1.milk"]);
    let run = f.inventory.start_run().unwrap();
    f.complete_next();
    f.inventory.finish_run(run).unwrap();
    assert_eq!(f.inventory.preview_totals().unwrap(), (1, 7));
    std::thread::sleep(std::time::Duration::from_millis(5));
    f.write("a/2.milk", "new");
    f.rescan();
    let run = f.inventory.start_run().unwrap();
    f.complete_next();
    f.inventory.cancel_run(run).unwrap();
    let left: Vec<_> = f.inventory.recently_completed(10).unwrap().into_iter().map(|p| p.path).collect();
    assert_eq!(left, ["a/1.milk"]);
    assert_eq!(f.preview_files(), 2);
}

#[test]
fn the_browser_gets_only_finished_working_presets() {
    let mut f = Fixture::new(&["b/Zed.milk", "a/alpha.milk", "Beta.milk", "half.milk", "black.milk", "edited.milk", "gone.milk"]);
    // In path order: Beta, a/alpha, b/Zed, black, edited, gone, half.
    for _ in 0..3 {
        f.complete_next();
    }
    let job = f.job().unwrap();
    f.preview(&job, &ok("[]", 0.0)).unwrap();
    f.profile(&job);
    f.inventory.record_intensity(job.preset_id, &CALM, TOOK).unwrap();
    f.complete_next();
    f.complete_next();
    let job = f.job().unwrap();
    f.preview(&job, &ok("[]", 80.0)).unwrap();
    assert_eq!(job.path, "half.milk");

    f.write("edited.milk", "new contents");
    fs::remove_file(f.file("gone.milk")).unwrap();
    f.rescan();
    let names: Vec<_> = f.inventory.browsable().unwrap().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["alpha", "Beta", "Zed"]);
}
