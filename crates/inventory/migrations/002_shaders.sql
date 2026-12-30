-- Whether a preset has its own warp or composite shader code, from its file as last scanned. NULL
-- until the file has been read for it.
ALTER TABLE presets ADD COLUMN shaders INTEGER CHECK (shaders IN (0, 1));
