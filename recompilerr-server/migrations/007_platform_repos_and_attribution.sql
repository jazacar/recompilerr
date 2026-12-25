ALTER TABLE games ADD COLUMN platform_repos_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE build_artifacts ADD COLUMN repo_name TEXT;
ALTER TABLE build_artifacts ADD COLUMN repo_url TEXT;

CREATE TABLE IF NOT EXISTS upstream_repos (
    repo_url TEXT PRIMARY KEY,
    metadata_json TEXT NOT NULL,
    fetched_at TEXT NOT NULL
);
