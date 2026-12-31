-- Eco mode: lighter performance values the player switches to with the leaf in its controls,
-- and whether it was last on.
ALTER TABLE settings ADD COLUMN eco_mode INTEGER NOT NULL DEFAULT 0 CHECK (eco_mode IN (0, 1));
ALTER TABLE settings ADD COLUMN eco_fps INTEGER NOT NULL DEFAULT 20 CHECK (eco_fps > 0);
ALTER TABLE settings ADD COLUMN eco_mesh_width INTEGER NOT NULL DEFAULT 32 CHECK (eco_mesh_width > 0);
ALTER TABLE settings ADD COLUMN eco_mesh_height INTEGER NOT NULL DEFAULT 24 CHECK (eco_mesh_height > 0);
ALTER TABLE settings ADD COLUMN eco_render_scale REAL NOT NULL DEFAULT 0.5 CHECK (eco_render_scale > 0 AND eco_render_scale <= 1);
