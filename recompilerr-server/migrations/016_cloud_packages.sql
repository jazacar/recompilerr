-- Finished builds whose package is on the disk of the server until it is in the cloud
CREATE TABLE IF NOT EXISTS cloud_packages (
    -- Also the ID of the build, once it is stored
    id TEXT PRIMARY KEY NOT NULL,
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    -- How the URI of all the files of its storage starts
    uri_prefix TEXT NOT NULL,
    -- The build, as JSON. Its path is empty until it is stored
    build_json TEXT NOT NULL,
    -- Times that the upload failed
    attempts INTEGER NOT NULL DEFAULT 0,
    -- UTC
    next_attempt_at TEXT NOT NULL,
    last_error TEXT
);

CREATE INDEX IF NOT EXISTS idx_cloud_packages_game ON cloud_packages(game_id);
