-- Queued and running build jobs, so that a restart does not lose them. `id` keeps the queue order.
CREATE TABLE IF NOT EXISTS recomp_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id TEXT UNIQUE NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    force INTEGER NOT NULL DEFAULT 0,
    -- Times the job was started without reaching its end
    starts INTEGER NOT NULL DEFAULT 0
);
