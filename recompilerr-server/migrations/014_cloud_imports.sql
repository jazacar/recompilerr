-- The last imports of games from the WebDAV account. One that is `running` when the server starts was
-- interrupted, and its files are in `cloud_deletions`.
CREATE TABLE IF NOT EXISTS cloud_imports (
    id TEXT PRIMARY KEY NOT NULL,
    -- The `storage-id` of the WebDAV storage
    storage_id TEXT NOT NULL,
    -- Path of the source file in the account
    file_id TEXT NOT NULL,
    file_name TEXT NOT NULL,
    size_bytes INTEGER,
    -- running, completed, failed or interrupted
    status TEXT NOT NULL,
    -- inspecting, copying, downloading, encrypting or uploading: the last one that it reached
    step TEXT NOT NULL,
    -- As in `games.rom_path`, since the file starts to exist
    rom_path TEXT,
    game_id TEXT,
    -- JSON, with the body of an API error
    error TEXT,
    -- 1 if a client got the game as the answer of its request
    is_delivered INTEGER NOT NULL DEFAULT 0,
    -- UTC
    started_at TEXT NOT NULL,
    finished_at TEXT
);
