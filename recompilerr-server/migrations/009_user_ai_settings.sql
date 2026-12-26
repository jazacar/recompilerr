-- Per-user AI agent configuration (provider, transport, model, write-only API keys)
-- and job requester tracking for per-user quota attribution.

CREATE TABLE IF NOT EXISTS user_ai_settings (
    user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    provider TEXT NOT NULL DEFAULT 'opencode',
    transport TEXT NOT NULL DEFAULT 'cli',
    model TEXT NOT NULL DEFAULT 'opencode/big-pickle',
    connected INTEGER NOT NULL DEFAULT 0,
    provider_models_json TEXT NOT NULL DEFAULT '{}',
    provider_keys_json TEXT NOT NULL DEFAULT '{}',
    updated_at TEXT NOT NULL
);

ALTER TABLE recomp_jobs ADD COLUMN requested_by_user_id TEXT;
