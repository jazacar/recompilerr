-- Disk use of the builds of each game, to know how much space the next one needs
CREATE TABLE IF NOT EXISTS game_disk_usage (
    game_id TEXT PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
    -- Most that the folder of the game has used, without ROM copies
    peak_bytes INTEGER NOT NULL,
    -- The same for a build that started without caches. NULL if there was none
    clean_peak_bytes INTEGER,
    -- 0 if no build of every platform has reached its end, so the next one can need more
    is_complete INTEGER NOT NULL DEFAULT 0,
    last_used_at TEXT NOT NULL
);
