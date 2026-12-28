-- Files of the cloud that the server has to delete, and could not delete yet
CREATE TABLE IF NOT EXISTS cloud_deletions (
    -- As in `games.rom_path` and `build_artifacts.file_path`
    uri TEXT PRIMARY KEY NOT NULL,
    -- 1 for a file that never was in the library, which does not need to stay in the trash of the server
    skips_trash INTEGER NOT NULL DEFAULT 0,
    -- Times that it failed
    attempts INTEGER NOT NULL DEFAULT 0,
    -- UTC. Also in the future while something deletes the file now
    next_attempt_at TEXT NOT NULL,
    last_error TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_cloud_deletions_next ON cloud_deletions(next_attempt_at);
