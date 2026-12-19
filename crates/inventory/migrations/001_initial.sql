-- Times are Unix milliseconds. Hashes are SHA-256 in lowercase hex.

-- One row per preset ever seen. Presets that disappear from the folder are kept with active = 0.
CREATE TABLE presets (
    id               INTEGER PRIMARY KEY,
    path             TEXT    NOT NULL UNIQUE,   -- relative to the presets folder
    name             TEXT    NOT NULL,          -- file name without its extension
    collection       TEXT    NOT NULL,          -- top-level subfolder; '' for the folder itself
    content_hash     TEXT    NOT NULL,          -- of the file as last scanned
    active           INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    favorite         INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    user_rating      INTEGER CHECK (user_rating BETWEEN 1 AND 5),  -- 1 mellow .. 5 intense
    last_launched_at INTEGER,
    added_at         INTEGER NOT NULL
) STRICT;

-- The latest preview render of a preset, with what it was rendered from. It is out of date when
-- content_hash, audio_hash or the size no longer match; it stays in use until replaced.
CREATE TABLE previews (
    preset_id        INTEGER PRIMARY KEY REFERENCES presets (id) ON DELETE CASCADE,
    content_hash     TEXT    NOT NULL,
    audio_hash       TEXT    NOT NULL,
    width            INTEGER NOT NULL,
    height           INTEGER NOT NULL,
    broken           TEXT CHECK (broken IN ('load_failed', 'crashed', 'timed_out', 'preset_error', 'black')),
    errors           TEXT    NOT NULL DEFAULT '[]',  -- JSON array of messages
    clip             TEXT,                           -- file names in the previews folder;
    thumb            TEXT,                           -- NULL if the render failed
    clip_bytes       INTEGER NOT NULL DEFAULT 0,
    thumb_bytes      INTEGER NOT NULL DEFAULT 0,
    brightness_avg   REAL,                           -- 0-255
    brightness_max   REAL,
    libprojectm      TEXT,
    took_seconds     REAL    NOT NULL,
    rendered_at      INTEGER NOT NULL,
    -- Intensity, scored from the clip in a later step. All NULL until then.
    color_change     REAL,
    motion           REAL,
    flashes_per_s    REAL,
    intensity        REAL CHECK (intensity BETWEEN 1 AND 5),
    scored_at        INTEGER,
    score_seconds    REAL,
    CHECK ((clip IS NULL) = (thumb IS NULL))
) STRICT;

-- The latest full-resolution cost profile of a preset. Separate from previews because it doesn't
-- depend on the preview size and can be measured again on its own.
CREATE TABLE profiles (
    preset_id        INTEGER PRIMARY KEY REFERENCES presets (id) ON DELETE CASCADE,
    content_hash     TEXT    NOT NULL,
    width            INTEGER NOT NULL,
    height           INTEGER NOT NULL,
    broken           TEXT CHECK (broken IN ('load_failed', 'crashed', 'timed_out', 'preset_error')),
    errors           TEXT    NOT NULL DEFAULT '[]',
    cpu_ms_avg       REAL,
    cpu_ms_p95       REAL,
    gpu_ms_avg       REAL,                           -- NULL if the GPU timer gave no usable readings
    gpu_ms_p95       REAL,
    frame_ms_avg     REAL,
    frame_ms_p95     REAL,
    est_fps          REAL,
    power_source     TEXT    NOT NULL CHECK (power_source IN ('ac', 'battery')),
    cpu_mhz          INTEGER,                        -- clocks, to spot runs under a power cap
    gpu_mhz          INTEGER,
    took_seconds     REAL    NOT NULL,
    profiled_at      INTEGER NOT NULL
) STRICT;

-- Inventory runs. An unfinished run is resumed at the next start; no finished run means
-- onboarding isn't complete.
CREATE TABLE runs (
    id               INTEGER PRIMARY KEY,
    started_at       INTEGER NOT NULL,
    finished_at      INTEGER
) STRICT;
CREATE UNIQUE INDEX one_unfinished_run ON runs ((1)) WHERE finished_at IS NULL;

CREATE INDEX presets_by_launch ON presets (last_launched_at) WHERE last_launched_at IS NOT NULL;

-- The user's settings: always exactly one row.
CREATE TABLE settings (
    id               INTEGER PRIMARY KEY CHECK (id = 1),
    presets_folder   TEXT    NOT NULL DEFAULT '/usr/share/projectM/presets',
    audio_source     TEXT    NOT NULL DEFAULT 'system' CHECK (audio_source IN ('system', 'microphone')),
    microphone       TEXT,                           -- PulseAudio source; NULL for the default input
    preview_audio    TEXT,                           -- name of the user's clip; NULL for the bundled track
    preview_width    INTEGER NOT NULL DEFAULT 600 CHECK (preview_width BETWEEN 50 AND 3600 AND preview_width % 2 = 0),
    preview_height   INTEGER NOT NULL DEFAULT 400 CHECK (preview_height BETWEEN 50 AND 3600 AND preview_height % 2 = 0),
    fps              INTEGER NOT NULL DEFAULT 30 CHECK (fps > 0),
    mesh_width       INTEGER NOT NULL DEFAULT 48 CHECK (mesh_width > 0),
    mesh_height      INTEGER NOT NULL DEFAULT 36 CHECK (mesh_height > 0),
    render_scale     REAL    NOT NULL DEFAULT 1.0 CHECK (render_scale > 0 AND render_scale <= 1)
) STRICT;
INSERT INTO settings (id) VALUES (1);

-- Gain per microphone, so each keeps its own.
CREATE TABLE microphone_gains (
    source           TEXT PRIMARY KEY,               -- PulseAudio source name
    gain_db          REAL NOT NULL CHECK (gain_db BETWEEN -20 AND 20)
) STRICT;
