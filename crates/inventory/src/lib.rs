//! The launcher's inventory: a SQLite database of every preset, with its preview, cost profile,
//! intensity score, favorite flag and launch history, plus the user's settings and the folder of
//! preview files.
//!
//! A typical inventory run:
//!
//! 1. [`scan`] the presets folder and [`Inventory::apply_scan`] the result.
//! 2. [`Inventory::start_run`], then loop over [`Inventory::next_job`]: run the renderer for the
//!    steps the job asks for and record each result as it comes in.
//! 3. [`Inventory::finish_run`].
//!
//! What is left to do is always worked out from what is recorded, so an interrupted run needs no
//! special handling. Open one [`Inventory`] per thread; they can be used at the same time.

mod scan;
mod types;

pub use scan::{Count, FoundPreset, Scan, count, hash_file, scan, uses_shaders};
pub use types::*;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, named_params, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fmt, fs, io};

/// Schema changes, oldest first. Never edit one that has shipped; add another.
const MIGRATIONS: &[&str] = &[include_str!("../migrations/001_initial.sql"), include_str!("../migrations/002_shaders.sql"),
    include_str!("../migrations/003_eco.sql"),
    include_str!("../migrations/004_noise.sql"),
];

#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(PathBuf, io::Error),
    Json(serde_json::Error),
    /// The database was written by a newer version of the launcher.
    TooNew { found: usize, supported: usize },
    /// The renderer failed for a reason other than the preset. Nothing was recorded.
    Renderer(String),
    NoSuchPreset(i64),
    /// The presets folder can't be stored because its path is not UTF-8.
    PathNotUtf8(PathBuf),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(e) => write!(f, "database: {e}"),
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Json(e) => write!(f, "JSON: {e}"),
            Self::TooNew { found, supported } => {
                write!(f, "database version {found} is newer than this program supports ({supported})")
            }
            Self::Renderer(message) => write!(f, "renderer: {message}"),
            Self::NoSuchPreset(id) => write!(f, "no preset with ID {id}"),
            Self::PathNotUtf8(path) => write!(f, "{}: path is not UTF-8", path.display()),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> Error {
    let path = path.to_owned();
    move |e| Error::Io(path, e)
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}

/// Active presets with the steps each still needs, for :audio, :width and :height.
/// A preset whose preview render failed needs nothing more.
const STEPS: &str = "
    WITH state AS (
        SELECT p.id, p.path, p.content_hash,
               v.preset_id IS NOT NULL AND v.content_hash = p.content_hash AND v.audio_hash = :audio
                   AND v.width = :width AND v.height = :height AS previewed,
               v.clip IS NULL AS no_clip,
               v.intensity IS NOT NULL AS scored,
               r.preset_id IS NOT NULL AND r.content_hash = p.content_hash AS profiled
        FROM presets p
        LEFT JOIN previews v ON v.preset_id = p.id
        LEFT JOIN profiles r ON r.preset_id = p.id
        WHERE p.active
    ), steps AS (
        SELECT id, path, content_hash,
               NOT previewed AS preview,
               NOT profiled AND NOT (previewed AND no_clip) AS profile,
               NOT previewed OR NOT (no_clip OR scored) AS intensity
        FROM state
    )";

const PRESET_COLUMNS: &str = "
    SELECT p.id, p.path, p.name, p.collection, p.content_hash, p.active, p.favorite, p.user_rating,
           p.last_launched_at, p.shaders,
           v.preset_id AS v_id, v.broken AS v_broken, v.errors AS v_errors, v.clip, v.thumb,
           v.width AS v_width, v.height AS v_height, v.brightness_avg, v.brightness_max, v.rendered_at,
           v.color_change, v.motion, v.flashes_per_s, v.intensity,
           r.preset_id AS r_id, r.broken AS r_broken, r.errors AS r_errors, r.width AS r_width,
           r.height AS r_height, r.cpu_ms_avg, r.cpu_ms_p95, r.gpu_ms_avg, r.gpu_ms_p95,
           r.frame_ms_avg, r.frame_ms_p95, r.est_fps, r.power_source, r.cpu_mhz, r.gpu_mhz, r.profiled_at
    FROM presets p
    LEFT JOIN previews v ON v.preset_id = p.id
    LEFT JOIN profiles r ON r.preset_id = p.id";

/// Presets to time before their average says more than an estimate made in advance.
const MIN_TIMED: i64 = 5;

pub struct Inventory {
    db: Connection,
    data_dir: PathBuf,
    previews_dir: PathBuf,
}

impl Inventory {
    /// Opens the inventory in the app's data folder (`~/.local/share/projectm-launcher`), creating
    /// or upgrading it as needed: `inventory.db` and the `previews` folder.
    pub fn open(data_dir: &Path) -> Result<Self> {
        let previews_dir = data_dir.join("previews");
        fs::create_dir_all(&previews_dir).map_err(io_error(&previews_dir))?;
        let mut db = Connection::open(data_dir.join("inventory.db"))?;
        db.busy_timeout(Duration::from_secs(10))?;
        // WAL lets the browser read while an inventory run writes.
        db.pragma_update_and_check(None, "journal_mode", "wal", |_| Ok(()))?;
        db.pragma_update(None, "synchronous", "normal")?;
        db.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut db)?;
        Ok(Self { db, data_dir: data_dir.to_owned(), previews_dir })
    }

    fn write(&mut self) -> Result<Transaction<'_>> {
        Ok(self.db.transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    // ---- Settings ----

    /// The saved settings, or the defaults if none have been saved.
    pub fn settings(&self) -> Result<Settings> {
        Ok(self.db.query_row(
            "SELECT presets_folder, audio_source, microphone, preview_audio, preview_width, preview_height,
                 fps, mesh_width, mesh_height, render_scale,
                 eco_mode, eco_fps, eco_mesh_width, eco_mesh_height, eco_render_scale FROM settings",
            [],
            |r| {
                Ok(Settings {
                    presets_folder: r.get::<_, String>(0)?.into(),
                    audio_source: r.get(1)?,
                    microphone: r.get(2)?,
                    preview_audio: r.get(3)?,
                    preview_size: (r.get(4)?, r.get(5)?),
                    fps: r.get(6)?,
                    mesh: (r.get(7)?, r.get(8)?),
                    render_scale: r.get(9)?,
                    eco_mode: r.get(10)?,
                    eco: Performance { fps: r.get(11)?, mesh: (r.get(12)?, r.get(13)?), render_scale: r.get(14)? },
                })
            },
        )?)
    }

    /// Saves all settings. Values out of range are refused and nothing is saved.
    pub fn save_settings(&mut self, s: &Settings) -> Result<()> {
        let folder = s.presets_folder.to_str().ok_or_else(|| Error::PathNotUtf8(s.presets_folder.clone()))?;
        self.db.execute(
            "UPDATE settings SET presets_folder = ?, audio_source = ?, microphone = ?, preview_audio = ?,
                 preview_width = ?, preview_height = ?, fps = ?, mesh_width = ?, mesh_height = ?, render_scale = ?,
                 eco_mode = ?, eco_fps = ?, eco_mesh_width = ?, eco_mesh_height = ?, eco_render_scale = ?",
            params![
                folder,
                s.audio_source,
                s.microphone,
                s.preview_audio,
                s.preview_size.0,
                s.preview_size.1,
                s.fps,
                s.mesh.0,
                s.mesh.1,
                s.render_scale,
                s.eco_mode,
                s.eco.fps,
                s.eco.mesh.0,
                s.eco.mesh.1,
                s.eco.render_scale,
            ],
        )?;
        Ok(())
    }

    /// Saves only whether Eco mode is on, as the player's leaf changes it.
    pub fn set_eco_mode(&mut self, on: bool) -> Result<()> {
        self.db.execute("UPDATE settings SET eco_mode = ?", [on])?;
        Ok(())
    }

    /// Where the launcher puts the WAV converted from the user's own preview audio.
    pub fn custom_audio_file(&self) -> PathBuf {
        self.data_dir.join("preview-audio.wav")
    }

    /// Gain in dB for a microphone, by PulseAudio source name; 0 until set.
    pub fn microphone_gain(&self, source: &str) -> Result<f64> {
        let gain = self.db.query_row("SELECT gain_db FROM microphone_gains WHERE source = ?", [source], |r| r.get(0));
        Ok(gain.optional()?.unwrap_or(0.0))
    }

    /// Saves a microphone's gain, from -20 to +20 dB.
    pub fn set_microphone_gain(&mut self, source: &str, gain_db: f64) -> Result<()> {
        self.db.execute(
            "INSERT INTO microphone_gains (source, gain_db) VALUES (?, ?)
             ON CONFLICT (source) DO UPDATE SET gain_db = excluded.gain_db",
            params![source, gain_db],
        )?;
        Ok(())
    }

    /// The background noise learned for a microphone, by PulseAudio source name: its profile
    /// (opaque bytes, see projectm-noise) and when it was learned, in milliseconds since the epoch.
    pub fn microphone_noise(&self, source: &str) -> Result<Option<(Vec<u8>, i64)>> {
        let noise = self.db.query_row(
            "SELECT profile, learned_at FROM microphone_noise WHERE source = ?",
            [source],
            |r| Ok((r.get(0)?, r.get(1)?)),
        );
        Ok(noise.optional()?)
    }

    /// Saves the background noise learned for a microphone, replacing any earlier one.
    pub fn set_microphone_noise(&mut self, source: &str, profile: &[u8], learned_at: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO microphone_noise (source, profile, learned_at) VALUES (?, ?, ?)
             ON CONFLICT (source) DO UPDATE SET profile = excluded.profile, learned_at = excluded.learned_at",
            params![source, profile, learned_at],
        )?;
        Ok(())
    }

    /// Forgets the background noise learned for a microphone.
    pub fn clear_microphone_noise(&mut self, source: &str) -> Result<()> {
        self.db.execute("DELETE FROM microphone_noise WHERE source = ?", [source])?;
        Ok(())
    }

    // ---- Presets folder ----

    /// Updates the preset list to match the folder. Presets that are gone become inactive and keep
    /// everything; presets that are back become active again.
    pub fn apply_scan(&mut self, scan: &Scan) -> Result<ScanChanges> {
        let now = now_ms();
        let mut changes = ScanChanges::default();
        let tx = self.write()?;
        {
            let mut known: HashMap<String, (i64, String, bool, Option<bool>)> = tx
                .prepare("SELECT path, id, content_hash, active, shaders FROM presets")?
                .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))))?
                .collect::<rusqlite::Result<_>>()?;
            let mut insert = tx.prepare(
                "INSERT INTO presets (path, name, collection, content_hash, shaders, added_at) VALUES (?, ?, ?, ?, ?, ?)",
            )?;
            let mut update = tx.prepare("UPDATE presets SET content_hash = ?, shaders = ?, active = 1 WHERE id = ?")?;
            for found in &scan.presets {
                let Some((id, hash, active, shaders)) = known.remove(&found.path) else {
                    let name = Path::new(&found.path).file_stem().unwrap_or_default().to_string_lossy();
                    let collection = found.path.split_once('/').map_or("", |(top, _)| top);
                    insert.execute(params![found.path, name, collection, found.content_hash, found.shaders, now])?;
                    changes.added += 1;
                    continue;
                };
                let changed = hash != found.content_hash;
                if changed || !active || shaders != Some(found.shaders) {
                    update.execute(params![found.content_hash, found.shaders, id])?;
                    changes.changed += usize::from(changed);
                    changes.reactivated += usize::from(!active);
                }
            }
            let mut deactivate = tx.prepare("UPDATE presets SET active = 0 WHERE id = ?")?;
            for (id, _, active, _) in known.into_values() {
                if active {
                    deactivate.execute([id])?;
                    changes.deactivated += 1;
                }
            }
        }
        tx.commit()?;
        Ok(changes)
    }

    /// Reads whether presets use shaders where the database doesn't know yet, as for presets
    /// scanned before it was recorded. Files that can't be read are left for later.
    pub fn fill_in_shaders(&mut self, folder: &Path) -> Result<()> {
        let unknown: Vec<(i64, String)> = self
            .db
            .prepare("SELECT id, path FROM presets WHERE active AND shaders IS NULL")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if unknown.is_empty() {
            return Ok(());
        }
        let found: Vec<(i64, bool)> = unknown
            .into_iter()
            .filter_map(|(id, path)| fs::read(folder.join(path)).ok().map(|c| (id, scan::uses_shaders(&c))))
            .collect();
        let tx = self.write()?;
        {
            let mut update = tx.prepare("UPDATE presets SET shaders = ? WHERE id = ?")?;
            for (id, shaders) in found {
                update.execute(params![shaders, id])?;
            }
        }
        Ok(tx.commit()?)
    }

    // ---- Inventory runs ----

    /// The unfinished run, if there is one.
    pub fn current_run(&self) -> Result<Option<Run>> {
        Ok(self
            .db
            .query_row("SELECT id, started_at FROM runs WHERE finished_at IS NULL", [], |r| {
                Ok(Run { id: r.get(0)?, started_at: r.get(1)? })
            })
            .optional()?)
    }

    /// Starts a run, or resumes the unfinished one.
    pub fn start_run(&mut self) -> Result<Run> {
        self.db.execute("INSERT OR IGNORE INTO runs (started_at) VALUES (?)", [now_ms()])?;
        self.current_run()?.ok_or(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))
    }

    pub fn finish_run(&mut self, run: Run) -> Result<()> {
        self.db.execute("UPDATE runs SET finished_at = ? WHERE id = ? AND finished_at IS NULL", [now_ms(), run.id])?;
        Ok(())
    }

    /// Throws a run away: deletes the previews, profiles and scores it made, and the run itself, so
    /// that the next run starts from scratch. Until a run has finished, that is all of them. The
    /// presets and settings stay. If a file can't be deleted, all records are kept so that it can be
    /// tried again.
    ///
    /// Nothing may be rendering or recording for this run any more.
    pub fn cancel_run(&mut self, run: Run) -> Result<()> {
        let since = if self.has_finished_run()? { run.started_at } else { i64::MIN };
        let previews_dir = self.previews_dir.clone();
        let tx = self.write()?;
        let files: Vec<(String, String)> = tx
            .prepare("SELECT clip, thumb FROM previews WHERE clip IS NOT NULL AND rendered_at >= ?")?
            .query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        remove_files(files.iter().flat_map(|(clip, thumb)| [previews_dir.join(clip), previews_dir.join(thumb)]))?;
        // What an interrupted render left behind.
        let entries = fs::read_dir(&previews_dir).map_err(io_error(&previews_dir))?.flatten().map(|e| e.path());
        remove_files(entries.filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.ends_with(".new.mp4") || name.ends_with(".new.jpg")
        }))?;
        tx.execute("DELETE FROM previews WHERE rendered_at >= ?", [since])?;
        tx.execute("DELETE FROM profiles WHERE profiled_at >= ?", [since])?;
        tx.execute("DELETE FROM runs WHERE id = ?", [run.id])?;
        Ok(tx.commit()?)
    }

    /// Whether the initial inventory has ever finished, i.e. onboarding is complete.
    pub fn has_finished_run(&self) -> Result<bool> {
        Ok(self.db.query_row("SELECT EXISTS (SELECT 1 FROM runs WHERE finished_at IS NOT NULL)", [], |r| r.get(0))?)
    }

    /// The next preset that needs work, in path order. `after` is the path of the previous job:
    /// passing it moves past a preset that couldn't be recorded instead of returning it again.
    pub fn next_job(&self, settings: &PreviewSettings, after: Option<&str>) -> Result<Option<Job>> {
        let sql = format!(
            "{STEPS} SELECT id, path, content_hash, preview, profile, intensity FROM steps
             WHERE (preview OR profile OR intensity) AND (:after IS NULL OR path > :after)
             ORDER BY path LIMIT 1"
        );
        let params = named_params! {
            ":audio": settings.audio_hash, ":width": settings.width, ":height": settings.height, ":after": after,
        };
        Ok(self
            .db
            .prepare_cached(&sql)?
            .query_row(params, |r| {
                Ok(Job {
                    preset_id: r.get(0)?,
                    path: r.get(1)?,
                    content_hash: r.get(2)?,
                    preview: r.get(3)?,
                    profile: r.get(4)?,
                    intensity: r.get(5)?,
                })
            })
            .optional()?)
    }

    pub fn progress(&self, run: Run, settings: &PreviewSettings) -> Result<Progress> {
        let sql = format!("{STEPS} SELECT count(*), count(*) FILTER (WHERE NOT (preview OR profile OR intensity)) FROM steps");
        let params = named_params! { ":audio": settings.audio_hash, ":width": settings.width, ":height": settings.height };
        let (total, done): (i64, i64) =
            self.db.prepare_cached(&sql)?.query_row(params, |r| Ok((r.get(0)?, r.get(1)?)))?;
        let bytes: i64 = self.db.query_row(
            "SELECT coalesce(sum(clip_bytes + thumb_bytes), 0) FROM previews WHERE rendered_at >= ?",
            [run.started_at],
            |r| r.get(0),
        )?;
        // A profile from an earlier run took no time in this one.
        let (timed, average): (i64, Option<f64>) = self.db.query_row(
            "SELECT count(*), avg(seconds) FROM (
                 SELECT v.took_seconds + coalesce(v.score_seconds, 0) + coalesce(r.took_seconds, 0) AS seconds
                 FROM previews v
                 LEFT JOIN profiles r ON r.preset_id = v.preset_id AND r.profiled_at >= ?1
                 WHERE v.rendered_at >= ?1 AND (v.clip IS NULL OR v.scored_at IS NOT NULL)
                 ORDER BY v.rendered_at DESC LIMIT 50)",
            [run.started_at],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Progress {
            total: total as u64,
            done: done as u64,
            bytes_written: bytes as u64,
            seconds_per_preset: average.filter(|_| timed >= MIN_TIMED),
        })
    }

    /// Where the renderer should write this job's clip and thumbnail.
    pub fn staged_files(&self, job: &Job) -> StagedFiles {
        let stem = scan::preview_stem(&job.path, &job.content_hash);
        StagedFiles {
            clip: self.previews_dir.join(format!("{stem}.new.mp4")),
            thumb: self.previews_dir.join(format!("{stem}.new.jpg")),
        }
    }

    /// Records a preview render and puts its files in place of the previous ones. Clears the
    /// intensity score, which belongs to the previous clip.
    ///
    /// A run that failed for reasons other than the preset returns [`Error::Renderer`] and changes
    /// nothing, so the preset stays due.
    pub fn record_preview(&mut self, job: &Job, settings: &PreviewSettings, result: &RunResult, took: Duration) -> Result<()> {
        let staged = self.staged_files(job);
        let verdict = match result.verdict() {
            Ok(verdict) => verdict,
            Err(e) => {
                remove_files([&staged.clip, &staged.thumb])?;
                return Err(e);
            }
        };
        let stem = scan::preview_stem(&job.path, &job.content_hash);
        let previews_dir = self.previews_dir.clone();
        let tx = self.write()?;
        let old: Option<(Option<String>, Option<String>)> = tx
            .query_row("SELECT v.clip, v.thumb FROM presets p LEFT JOIN previews v ON v.preset_id = p.id WHERE p.id = ?",
                [job.preset_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some(old) = old else {
            remove_files([&staged.clip, &staged.thumb])?;
            return Err(Error::NoSuchPreset(job.preset_id));
        };

        let (mut clip, mut thumb, mut clip_bytes, mut thumb_bytes) = (None, None, 0, 0);
        if verdict.rendered.is_some() {
            // Check both before moving either.
            clip_bytes = file_size(&staged.clip)?;
            thumb_bytes = file_size(&staged.thumb)?;
            let (c, t) = (format!("{stem}.mp4"), format!("{stem}.jpg"));
            fs::rename(&staged.clip, previews_dir.join(&c)).map_err(io_error(&staged.clip))?;
            fs::rename(&staged.thumb, previews_dir.join(&t)).map_err(io_error(&staged.thumb))?;
            (clip, thumb) = (Some(c), Some(t));
        }
        let brightness = verdict.rendered.and_then(|s| s.brightness);
        tx.execute(
            "INSERT OR REPLACE INTO previews (preset_id, content_hash, audio_hash, width, height, broken, errors,
                 clip, thumb, clip_bytes, thumb_bytes, brightness_avg, brightness_max, libprojectm,
                 took_seconds, rendered_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                job.preset_id,
                job.content_hash,
                settings.audio_hash,
                settings.width,
                settings.height,
                verdict.broken,
                serde_json::to_string(&verdict.errors)?,
                clip,
                thumb,
                clip_bytes,
                thumb_bytes,
                brightness.map(|b| b.avg),
                brightness.map(|b| b.max),
                verdict.rendered.and_then(|s| s.libprojectm.as_deref()),
                took.as_secs_f64(),
                now_ms(),
            ],
        )?;
        tx.commit()?;

        // Only once nothing refers to them.
        let obsolete = [(old.0, clip), (old.1, thumb)].into_iter().filter(|(old, new)| old != new);
        remove_files(obsolete.filter_map(|(old, _)| old).map(|name| previews_dir.join(name)))?;
        remove_files([&staged.clip, &staged.thumb])
    }

    /// Records a cost profile. Errors as for [`Self::record_preview`].
    pub fn record_profile(&mut self, job: &Job, conditions: &ProfileConditions, result: &RunResult, took: Duration) -> Result<()> {
        let verdict = result.verdict()?;
        let summary = verdict.rendered;
        let size = summary.map_or(conditions.size, |s| s.size);
        let (cpu, gpu, frame) =
            (summary.and_then(|s| s.cpu_ms), summary.and_then(|s| s.gpu_ms), summary.and_then(|s| s.frame_ms));
        let tx = self.write()?;
        require_preset(&tx, job.preset_id)?;
        tx.execute(
            "INSERT OR REPLACE INTO profiles (preset_id, content_hash, width, height, broken, errors, cpu_ms_avg,
                 cpu_ms_p95, gpu_ms_avg, gpu_ms_p95, frame_ms_avg, frame_ms_p95, est_fps, power_source,
                 cpu_mhz, gpu_mhz, took_seconds, profiled_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                job.preset_id,
                job.content_hash,
                size.0,
                size.1,
                verdict.broken,
                serde_json::to_string(&verdict.errors)?,
                cpu.map(|m| m.avg),
                cpu.map(|m| m.p95),
                gpu.map(|m| m.avg),
                gpu.map(|m| m.p95),
                frame.map(|m| m.avg),
                frame.map(|m| m.p95),
                summary.and_then(|s| s.est_fps),
                conditions.power_source,
                conditions.cpu_mhz,
                conditions.gpu_mhz,
                took.as_secs_f64(),
                now_ms(),
            ],
        )?;
        Ok(tx.commit()?)
    }

    /// Records the measures taken from the preset's current clip, and its score.
    pub fn record_intensity(&mut self, preset_id: i64, measures: &IntensityMeasures, took: Duration) -> Result<()> {
        let updated = self.db.execute(
            "UPDATE previews SET color_change = ?, motion = ?, flashes_per_s = ?, intensity = ?, scored_at = ?,
                 score_seconds = ?
             WHERE preset_id = ? AND clip IS NOT NULL",
            params![
                measures.color_change,
                measures.motion,
                measures.flashes_per_s,
                measures.score(),
                now_ms(),
                took.as_secs_f64(),
                preset_id,
            ],
        )?;
        if updated == 0 { Err(Error::NoSuchPreset(preset_id)) } else { Ok(()) }
    }

    // ---- Browser ----

    /// Every active preset, in path order.
    pub fn presets(&self) -> Result<Vec<Preset>> {
        self.query_presets("WHERE p.active ORDER BY p.path", [])
    }

    /// The presets the browser shows, by name: active, through every inventory step for their
    /// current contents, and not broken. A preset that is still being rendered, or has changed
    /// since, is never included. A preview made with other preview audio or another size still
    /// counts, as it stays in use until it is replaced.
    pub fn browsable(&self) -> Result<Vec<Preset>> {
        self.query_presets(
            "WHERE p.active
                 AND v.clip IS NOT NULL AND v.broken IS NULL AND v.content_hash = p.content_hash
                 AND v.scored_at IS NOT NULL
                 AND r.preset_id IS NOT NULL AND r.broken IS NULL AND r.content_hash = p.content_hash
             ORDER BY p.name COLLATE NOCASE, p.path",
            [],
        )
    }

    pub fn preset(&self, id: i64) -> Result<Option<Preset>> {
        Ok(self.query_presets("WHERE p.id = ?", [id])?.pop())
    }

    /// Active presets that have been launched, most recent first.
    pub fn recently_launched(&self, limit: u32) -> Result<Vec<Preset>> {
        self.query_presets(
            "WHERE p.active AND p.last_launched_at IS NOT NULL ORDER BY p.last_launched_at DESC, p.id LIMIT ?",
            [limit],
        )
    }

    /// How many active presets have been through the inventory, and the size of their clips and
    /// thumbnails.
    pub fn preview_totals(&self) -> Result<(u64, u64)> {
        Ok(self.db.query_row(
            "SELECT count(*), coalesce(sum(v.clip_bytes + v.thumb_bytes), 0)
             FROM presets p JOIN previews v ON v.preset_id = p.id WHERE p.active",
            [],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )?)
    }

    /// Active presets whose inventory steps are all recorded, most recent first.
    pub fn recently_completed(&self, limit: u32) -> Result<Vec<Preset>> {
        self.query_presets(
            "WHERE p.active AND v.preset_id IS NOT NULL
                 AND (v.clip IS NULL OR (v.scored_at IS NOT NULL AND r.preset_id IS NOT NULL))
             ORDER BY max(v.rendered_at, coalesce(v.scored_at, 0), coalesce(r.profiled_at, 0)) DESC, p.path DESC
             LIMIT ?",
            [limit],
        )
    }

    fn query_presets(&self, rest: &str, params: impl rusqlite::Params) -> Result<Vec<Preset>> {
        let mut statement = self.db.prepare_cached(&format!("{PRESET_COLUMNS} {rest}"))?;
        let rows = statement.query_map(params, |r| read_preset(r, &self.previews_dir))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_favorite(&mut self, preset_id: i64, favorite: bool) -> Result<()> {
        self.update_preset("UPDATE presets SET favorite = ?2 WHERE id = ?1", preset_id, favorite)
    }

    /// The user's own intensity rating, 1 (mellow) to 5 (intense), or `None` to clear it.
    pub fn set_user_rating(&mut self, preset_id: i64, rating: Option<u8>) -> Result<()> {
        self.update_preset("UPDATE presets SET user_rating = ?2 WHERE id = ?1", preset_id, rating)
    }

    /// Notes that the preset was launched just now.
    pub fn record_launch(&mut self, preset_id: i64) -> Result<()> {
        self.update_preset("UPDATE presets SET last_launched_at = ?2 WHERE id = ?1", preset_id, now_ms())
    }

    fn update_preset(&mut self, sql: &str, preset_id: i64, value: impl rusqlite::ToSql) -> Result<()> {
        match self.db.execute(sql, params![preset_id, value])? {
            0 => Err(Error::NoSuchPreset(preset_id)),
            _ => Ok(()),
        }
    }

    // ---- Cleanup ----

    pub fn inactive_totals(&self) -> Result<InactiveTotals> {
        Ok(self.db.query_row(
            "SELECT count(*), coalesce(sum(v.clip_bytes + v.thumb_bytes), 0)
             FROM presets p LEFT JOIN previews v ON v.preset_id = p.id WHERE NOT p.active",
            [],
            |r| Ok(InactiveTotals { presets: r.get::<_, i64>(0)? as u64, bytes: r.get::<_, i64>(1)? as u64 }),
        )?)
    }

    /// Deletes inactive presets for good: clips, thumbnails and records, including favorites and
    /// history. If a file can't be deleted, all records are kept so that it can be tried again.
    pub fn remove_inactive(&mut self) -> Result<()> {
        let previews_dir = self.previews_dir.clone();
        let tx = self.write()?;
        let files: Vec<(String, String)> = tx
            .prepare(
                "SELECT v.clip, v.thumb FROM presets p JOIN previews v ON v.preset_id = p.id
                 WHERE NOT p.active AND v.clip IS NOT NULL",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        remove_files(files.iter().flat_map(|(clip, thumb)| [previews_dir.join(clip), previews_dir.join(thumb)]))?;
        tx.execute("DELETE FROM presets WHERE NOT active", [])?;
        Ok(tx.commit()?)
    }
}

fn migrate(db: &mut Connection) -> Result<()> {
    // Inside a transaction, so two programs opening a new database don't both create it.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let version = version as usize;
    if version > MIGRATIONS.len() {
        return Err(Error::TooNew { found: version, supported: MIGRATIONS.len() });
    }
    for migration in &MIGRATIONS[version..] {
        tx.execute_batch(migration)?;
    }
    tx.pragma_update(None, "user_version", MIGRATIONS.len() as i64)?;
    Ok(tx.commit()?)
}

fn require_preset(db: &Connection, id: i64) -> Result<()> {
    let exists: bool = db.query_row("SELECT EXISTS (SELECT 1 FROM presets WHERE id = ?)", [id], |r| r.get(0))?;
    if exists { Ok(()) } else { Err(Error::NoSuchPreset(id)) }
}

fn file_size(path: &Path) -> Result<i64> {
    Ok(fs::metadata(path).map_err(io_error(path))?.len() as i64)
}

/// Deletes files; ones that don't exist are fine.
fn remove_files(paths: impl IntoIterator<Item = impl AsRef<Path>>) -> Result<()> {
    for path in paths {
        let path = path.as_ref();
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(Error::Io(path.to_owned(), e)),
            _ => {}
        }
    }
    Ok(())
}

fn read_preset(r: &Row<'_>, previews_dir: &Path) -> rusqlite::Result<Preset> {
    let errors = |column: &str| -> rusqlite::Result<Vec<String>> {
        Ok(serde_json::from_str(&r.get::<_, String>(column)?).unwrap_or_default())
    };
    let millis = |avg: &str, p95: &str| -> rusqlite::Result<Option<Millis>> {
        Ok(r.get::<_, Option<f64>>(avg)?.zip(r.get(p95)?).map(|(avg, p95)| Millis { avg, p95 }))
    };
    let preview = match r.get::<_, Option<i64>>("v_id")? {
        None => None,
        Some(_) => Some(Preview {
            broken: r.get("v_broken")?,
            errors: errors("v_errors")?,
            files: r
                .get::<_, Option<String>>("clip")?
                .zip(r.get::<_, Option<String>>("thumb")?)
                .map(|(clip, thumb)| PreviewFiles { clip: previews_dir.join(clip), thumb: previews_dir.join(thumb) }),
            width: r.get("v_width")?,
            height: r.get("v_height")?,
            brightness: r
                .get::<_, Option<f64>>("brightness_avg")?
                .zip(r.get("brightness_max")?)
                .map(|(avg, max)| Brightness { avg, max }),
            rendered_at: r.get("rendered_at")?,
            intensity: match r.get("intensity")? {
                None => None,
                Some(score) => Some(Intensity {
                    score,
                    measures: IntensityMeasures {
                        color_change: r.get("color_change")?,
                        motion: r.get("motion")?,
                        flashes_per_s: r.get("flashes_per_s")?,
                    },
                }),
            },
        }),
    };
    let profile = match r.get::<_, Option<i64>>("r_id")? {
        None => None,
        Some(_) => Some(Profile {
            broken: r.get("r_broken")?,
            errors: errors("r_errors")?,
            width: r.get("r_width")?,
            height: r.get("r_height")?,
            cpu_ms: millis("cpu_ms_avg", "cpu_ms_p95")?,
            gpu_ms: millis("gpu_ms_avg", "gpu_ms_p95")?,
            frame_ms: millis("frame_ms_avg", "frame_ms_p95")?,
            est_fps: r.get("est_fps")?,
            power_source: r.get("power_source")?,
            cpu_mhz: r.get("cpu_mhz")?,
            gpu_mhz: r.get("gpu_mhz")?,
            profiled_at: r.get("profiled_at")?,
        }),
    };
    Ok(Preset {
        id: r.get("id")?,
        path: r.get("path")?,
        name: r.get("name")?,
        collection: r.get("collection")?,
        content_hash: r.get("content_hash")?,
        active: r.get("active")?,
        favorite: r.get("favorite")?,
        user_rating: r.get("user_rating")?,
        last_launched_at: r.get("last_launched_at")?,
        shaders: r.get("shaders")?,
        preview,
        profile,
    })
}
