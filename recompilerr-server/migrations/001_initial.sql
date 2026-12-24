CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT UNIQUE NOT NULL,
    display_name TEXT NOT NULL,
    initials TEXT NOT NULL,
    role TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1,
    password_hash TEXT NOT NULL,
    last_login_at TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS games (
    id TEXT PRIMARY KEY NOT NULL,
    console_id TEXT NOT NULL,
    title TEXT NOT NULL,
    initials TEXT NOT NULL,
    title_id TEXT NOT NULL,
    cover_path TEXT,
    rom_path TEXT,
    rom_file_name TEXT,
    rom_size_bytes INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    progress INTEGER NOT NULL DEFAULT 0,
    progress_label TEXT,
    phase_index INTEGER NOT NULL DEFAULT 0,
    queue_position INTEGER,
    has_build INTEGER NOT NULL DEFAULT 0,
    latest_build_size_bytes INTEGER NOT NULL DEFAULT 0,
    latest_build_at TEXT,
    os_ready_json TEXT NOT NULL,
    repo_json TEXT,
    update_summary TEXT,
    error_diagnosis TEXT,
    improvements_json TEXT NOT NULL,
    strategy_json TEXT,
    logs_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_games_console ON games(console_id);
CREATE INDEX IF NOT EXISTS idx_games_status ON games(status);

CREATE TABLE IF NOT EXISTS build_artifacts (
    id TEXT PRIMARY KEY NOT NULL,
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    commit_hash TEXT NOT NULL,
    target_os TEXT NOT NULL,
    file_name TEXT NOT NULL,
    file_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    sha256 TEXT NOT NULL,
    is_current INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_artifacts_game ON build_artifacts(game_id);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS console_aux_files (
    console_id TEXT PRIMARY KEY NOT NULL,
    aux_status TEXT NOT NULL,
    aux_file_summary TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
