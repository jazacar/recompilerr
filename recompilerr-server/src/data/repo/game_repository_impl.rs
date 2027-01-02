use async_trait::async_trait;
use chrono::Utc;
use sqlx::{Row, Sqlite, SqliteConnection, SqliteExecutor, SqlitePool, Transaction};

use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::build_progress_update::BuildProgressUpdate;
use crate::data::model::build_strategy::BuildStrategy;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::Game;
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::game_status::GameStatus;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::job_log::JobLog;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::project_candidate::ProjectCandidate;
use crate::data::model::recomp_job::RecompJob;
use crate::data::model::target_os::TargetOs;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::pending_upload::PendingUpload;
use crate::data::repo::cloud_package_repository_impl::CloudPackageRepositoryImpl;
use crate::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use crate::data::repo::game_repository::{GameChange, GameRepository};
use crate::data::repo::repo_error::RepoError;
use crate::util::app_logger;

pub struct GameRepositoryImpl {
    pool: SqlitePool,
}

impl GameRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    fn row_to_game(
        row: &sqlx::sqlite::SqliteRow,
        builds: Vec<BuildArtifact>,
        pending_uploads: Vec<PendingUpload>,
    ) -> Game {
        let id: String = row.get("id");
        let console_raw: String = row.get("console_id");
        let cover_path: Option<String> = row.get("cover_path");
        let cover_url = Self::cover_url(&id, cover_path.as_deref());
        let status_raw: String = row.get("status");
        let rom_size_i64: i64 = row.get("rom_size_bytes");
        let progress_i64: i64 = row.get("progress");
        let phase_i64: i64 = row.get("phase_index");
        let queue_pos_opt: Option<i64> = row.get("queue_position");
        let has_build_i64: i64 = row.get("has_build");
        let latest_size_i64: i64 = row.get("latest_build_size_bytes");
        let os_ready_json: String = row.get("os_ready_json");
        let repo_json: Option<String> = row.get("repo_json");
        let platform_repos_json: String = row
            .try_get("platform_repos_json")
            .unwrap_or_else(|_| "[]".to_string());
        let improvements_json: String = row.get("improvements_json");
        let strategy_json: Option<String> = row.get("strategy_json");
        let candidates_json: String = row
            .try_get("candidates_json")
            .unwrap_or_else(|_| "[]".to_string());
        let logs_json: String = row.get("logs_json");
        let deleted_builds_json: String = row.get("deleted_builds_json");

        let os_ready =
            serde_json::from_str::<TargetOsFlags>(&os_ready_json).unwrap_or_else(|_| TargetOsFlags::empty());
        let repo = repo_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<GameRepoInfo>(s).ok());
        let platform_repos =
            serde_json::from_str::<Vec<PlatformRepoAssignment>>(&platform_repos_json)
                .unwrap_or_default();
        let improvements =
            serde_json::from_str::<Vec<String>>(&improvements_json).unwrap_or_default();
        let strategy = strategy_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<BuildStrategy>(s).ok());
        let candidates =
            serde_json::from_str::<Vec<ProjectCandidate>>(&candidates_json).unwrap_or_default();
        let logs = serde_json::from_str::<Vec<JobLog>>(&logs_json).unwrap_or_default();

        let status = GameStatus::from_storage_value(&status_raw);
        let stalled_since: Option<String> = row.get("stalled_since");
        let activity_json: Option<String> = row.get("build_activity_json");
        let is_building = status == GameStatus::Recompiling;

        Game {
            id,
            console_id: ConsoleId::from_storage_value(&console_raw).unwrap_or(ConsoleId::Switch),
            title: row.get("title"),
            initials: row.get("initials"),
            title_id: row.get("title_id"),
            cover_url,
            cover_path,
            rom_path: row.get("rom_path"),
            rom_file_name: row.get("rom_file_name"),
            rom_size_bytes: rom_size_i64.max(0) as u64,
            rom_encrypted: row.get("rom_encrypted"),
            status,
            progress: progress_i64.clamp(0, 100) as u8,
            progress_label: row.get("progress_label"),
            phase_index: phase_i64.clamp(0, 5) as u8,
            queue_position: queue_pos_opt.map(|q| q.max(0) as u32),
            stalled_since: stalled_since.filter(|_| is_building),
            build_activity: activity_json
                .filter(|_| is_building)
                .and_then(|s| serde_json::from_str(&s).ok()),
            has_build: has_build_i64 != 0,
            latest_build_size_bytes: latest_size_i64.max(0) as u64,
            latest_build_at: row.get("latest_build_at"),
            os_ready,
            repo,
            platform_repos,
            last_search_at: row.get("last_search_at"),
            update_summary: row.get("update_summary"),
            error_diagnosis: row.get("error_diagnosis"),
            improvements,
            strategy,
            candidates,
            builds,
            pending_uploads,
            deleted_builds: serde_json::from_str(&deleted_builds_json).unwrap_or_default(),
            logs,
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        }
    }

    fn activity_json(game: &Game) -> Result<Option<String>, RepoError> {
        game.build_activity
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| RepoError::Database(e.to_string()))
    }

    fn cover_url(id: &str, cover_path: Option<&str>) -> Option<String> {
        cover_path
            .filter(|p| !p.trim().is_empty())
            .map(|_| format!("/api/v1/games/{}/cover", id))
    }

    async fn write_game(conn: &mut SqliteConnection, game: &Game) -> Result<(), RepoError> {
        let os_ready_json = serde_json::to_string(&game.os_ready)
            .map_err(|e| RepoError::Database(e.to_string()))?;
        let repo_json = match &game.repo {
            Some(r) => Some(
                serde_json::to_string(r).map_err(|e| RepoError::Database(e.to_string()))?,
            ),
            None => None,
        };
        let platform_repos_json = serde_json::to_string(&game.platform_repos)
            .map_err(|e| RepoError::Database(e.to_string()))?;
        let improvements_json = serde_json::to_string(&game.improvements)
            .map_err(|e| RepoError::Database(e.to_string()))?;
        let strategy_json = match &game.strategy {
            Some(s) => Some(
                serde_json::to_string(s).map_err(|e| RepoError::Database(e.to_string()))?,
            ),
            None => None,
        };
        let candidates_json = serde_json::to_string(&game.candidates)
            .map_err(|e| RepoError::Database(e.to_string()))?;
        let logs_json = serde_json::to_string(&game.logs)
            .map_err(|e| RepoError::Database(e.to_string()))?;

        let deleted_builds_json = serde_json::to_string(&game.deleted_builds)
            .map_err(|e| RepoError::Database(e.to_string()))?;

        sqlx::query(
            "INSERT INTO games (
                id, console_id, title, initials, title_id, cover_path, rom_path, rom_file_name,
                rom_size_bytes, status, progress, progress_label, phase_index, queue_position,
                has_build, latest_build_size_bytes, latest_build_at, os_ready_json, repo_json,
                platform_repos_json, update_summary, error_diagnosis, improvements_json, strategy_json,
                candidates_json, logs_json, last_search_at, created_at, updated_at, stalled_since,
                build_activity_json, rom_encrypted, deleted_builds_json
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                console_id = excluded.console_id,
                title = excluded.title,
                initials = excluded.initials,
                title_id = excluded.title_id,
                cover_path = excluded.cover_path,
                rom_path = excluded.rom_path,
                rom_file_name = excluded.rom_file_name,
                rom_size_bytes = excluded.rom_size_bytes,
                status = excluded.status,
                progress = excluded.progress,
                progress_label = excluded.progress_label,
                phase_index = excluded.phase_index,
                queue_position = excluded.queue_position,
                has_build = excluded.has_build,
                latest_build_size_bytes = excluded.latest_build_size_bytes,
                latest_build_at = excluded.latest_build_at,
                os_ready_json = excluded.os_ready_json,
                repo_json = excluded.repo_json,
                platform_repos_json = excluded.platform_repos_json,
                update_summary = excluded.update_summary,
                error_diagnosis = excluded.error_diagnosis,
                improvements_json = excluded.improvements_json,
                strategy_json = excluded.strategy_json,
                candidates_json = excluded.candidates_json,
                logs_json = excluded.logs_json,
                last_search_at = excluded.last_search_at,
                updated_at = excluded.updated_at,
                stalled_since = excluded.stalled_since,
                build_activity_json = excluded.build_activity_json,
                rom_encrypted = excluded.rom_encrypted,
                deleted_builds_json = excluded.deleted_builds_json",
        )
        .bind(&game.id)
        .bind(game.console_id.as_str())
        .bind(&game.title)
        .bind(&game.initials)
        .bind(&game.title_id)
        .bind(&game.cover_path)
        .bind(&game.rom_path)
        .bind(&game.rom_file_name)
        .bind(game.rom_size_bytes as i64)
        .bind(game.status.as_str())
        .bind(game.progress as i64)
        .bind(&game.progress_label)
        .bind(game.phase_index as i64)
        .bind(game.queue_position.map(|q| q as i64))
        .bind(if game.has_build { 1i64 } else { 0i64 })
        .bind(game.latest_build_size_bytes as i64)
        .bind(&game.latest_build_at)
        .bind(&os_ready_json)
        .bind(&repo_json)
        .bind(&platform_repos_json)
        .bind(&game.update_summary)
        .bind(&game.error_diagnosis)
        .bind(&improvements_json)
        .bind(&strategy_json)
        .bind(&candidates_json)
        .bind(&logs_json)
        .bind(&game.last_search_at)
        .bind(&game.created_at)
        .bind(&game.updated_at)
        .bind(&game.stalled_since)
        .bind(Self::activity_json(game)?)
        .bind(game.rom_encrypted)
        .bind(&deleted_builds_json)
        .execute(conn)
        .await?;
        Ok(())
    }

    async fn fetch_builds_for_game(
        executor: impl SqliteExecutor<'_>,
        game_id: &str,
    ) -> Result<Vec<BuildArtifact>, RepoError> {
        let rows = sqlx::query(
            "SELECT id, game_id, version, commit_hash, target_os, gpu_vendor, file_name, file_path, size_bytes, sha256, is_current, created_at, is_encrypted, repo_name, repo_url
             FROM build_artifacts
             WHERE game_id = ?
             ORDER BY is_current DESC, created_at DESC",
        )
        .bind(game_id)
        .fetch_all(executor)
        .await?;
        Ok(rows
            .iter()
            .map(ArtifactRepositoryImpl::row_to_artifact)
            .collect())
    }

    /// `GameRepository::update` in a transaction that has the write lock.
    async fn change_game(
        mut tx: Transaction<'_, Sqlite>,
        id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError> {
        let Some(row) = sqlx::query("SELECT * FROM games WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(None);
        };
        let builds = Self::fetch_builds_for_game(&mut *tx, id).await?;
        let pending = CloudPackageRepositoryImpl::pending_of_game(&mut *tx, id).await?;
        let mut game = Self::row_to_game(&row, builds, pending);
        if change(&mut game) {
            game.updated_at = Utc::now().to_rfc3339();
            game.cover_url = Self::cover_url(id, game.cover_path.as_deref());
            Self::write_game(&mut tx, &game).await?;
            tx.commit().await?;
        }
        Ok(Some(game))
    }
}

#[async_trait]
impl GameRepository for GameRepositoryImpl {
    async fn list(
        &self,
        console: Option<ConsoleId>,
        status_filter: Option<&str>,
        query: Option<&str>,
        sort: Option<&str>,
    ) -> Result<Vec<Game>, RepoError> {
        let rows = if let Some(cid) = console {
            sqlx::query(
                "SELECT * FROM games WHERE console_id = ? ORDER BY updated_at DESC",
            )
            .bind(cid.as_str())
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query("SELECT * FROM games ORDER BY updated_at DESC")
                .fetch_all(&self.pool)
                .await?
        };

        let mut games = Vec::with_capacity(rows.len());
        for row in &rows {
            let gid: String = row.get("id");
            let builds = Self::fetch_builds_for_game(&self.pool, &gid).await?;
            let pending = CloudPackageRepositoryImpl::pending_of_game(&self.pool, &gid).await?;
            games.push(Self::row_to_game(row, builds, pending));
        }

        if let Some(status_raw) = status_filter.map(str::trim).filter(|s| !s.is_empty() && *s != "all") {
            let lower = status_raw.to_lowercase();
            games.retain(|g| match lower.as_str() {
                "working" | "in_progress" => g.status.is_working(),
                "error" => g.status == GameStatus::Failed,
                "update" => g.status == GameStatus::UpdateAvailable,
                _ => GameStatus::from_filter_value(&lower)
                    .map(|target| g.status == target)
                    .unwrap_or(true),
            });
        }

        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let q_lower = q.to_lowercase();
            games.retain(|g| {
                g.title.to_lowercase().contains(&q_lower)
                    || g.title_id.to_lowercase().contains(&q_lower)
                    || g.id.to_lowercase().contains(&q_lower)
            });
        }

        match sort.unwrap_or("updated").trim().to_lowercase().as_str() {
            "alpha" | "name" | "title" => {
                games.sort_by_key(|a| a.title.to_lowercase());
            }
            "status" => {
                games.sort_by(|a, b| {
                    a.status
                        .sort_rank()
                        .cmp(&b.status.sort_rank())
                        .then_with(|| b.updated_at.cmp(&a.updated_at))
                });
            }
            _ => {
                games.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            }
        }

        Ok(games)
    }

    async fn find_by_id(&self, id: &str) -> Result<Option<Game>, RepoError> {
        let row = sqlx::query("SELECT * FROM games WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(r) => {
                let builds = Self::fetch_builds_for_game(&self.pool, id).await?;
                let pending = CloudPackageRepositoryImpl::pending_of_game(&self.pool, id).await?;
                Ok(Some(Self::row_to_game(&r, builds, pending)))
            }
            None => Ok(None),
        }
    }

    async fn create(&self, game: &Game) -> Result<Option<Game>, RepoError> {
        // Take the write lock before reading, so that nothing takes the ID in between
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let taken = sqlx::query("SELECT 1 FROM games WHERE id = ?").bind(&game.id);
        if taken.fetch_optional(&mut *tx).await?.is_some() {
            return Ok(None);
        }
        Self::write_game(&mut tx, game).await?;
        tx.commit().await?;
        let cover_url = Self::cover_url(&game.id, game.cover_path.as_deref());
        Ok(Some(Game { cover_url, ..game.clone() }))
    }

    async fn upsert(&self, game: &Game) -> Result<Game, RepoError> {
        app_logger::debug(
            "GameRepositoryImpl::upsert",
            &format!("saving game id={} status={}", game.id, game.status.as_str()),
        );
        Self::write_game(&mut *self.pool.acquire().await?, game).await?;

        let builds = Self::fetch_builds_for_game(&self.pool, &game.id).await?;
        let mut out = game.clone();
        out.cover_url = Self::cover_url(&out.id, out.cover_path.as_deref());
        out.builds = builds;
        out.pending_uploads = CloudPackageRepositoryImpl::pending_of_game(&self.pool, &game.id).await?;
        Ok(out)
    }

    async fn update(
        &self,
        id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError> {
        // Take the write lock before reading, so that nothing changes the game in between
        let tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::change_game(tx, id, change).await
    }

    async fn delete_build(
        &self,
        id: &str,
        build_id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let deleted: Option<(String, Option<String>)> = sqlx::query_as(
            "DELETE FROM build_artifacts WHERE id = ? AND game_id = ? RETURNING target_os, gpu_vendor",
        )
        .bind(build_id)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((target_os, gpu_vendor)) = deleted else {
            return Ok(None);
        };
        sqlx::query(
            "UPDATE build_artifacts SET is_current = 1
             WHERE id = (
                 SELECT id FROM build_artifacts
                 WHERE game_id = ?1 AND target_os = ?2 AND gpu_vendor IS ?3
                 ORDER BY is_current DESC, created_at DESC LIMIT 1
             )",
        )
        .bind(id)
        .bind(&target_os)
        .bind(&gpu_vendor)
        .execute(&mut *tx)
        .await?;
        Self::change_game(tx, id, change).await
    }

    async fn append_build_progress(
        &self,
        id: &str,
        update: &BuildProgressUpdate,
    ) -> Result<bool, RepoError> {
        // Take the write lock before reading, so that nothing changes the game in between
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let Some(row) = sqlx::query("SELECT * FROM games WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(false);
        };
        let mut game = Self::row_to_game(&row, Vec::new(), Vec::new());
        game.apply_build_progress(update);
        let logs_json = serde_json::to_string(&game.logs)
            .map_err(|e| RepoError::Database(e.to_string()))?;

        sqlx::query(
            "UPDATE games
             SET progress = ?, progress_label = ?, phase_index = ?, logs_json = ?, updated_at = ?,
                 stalled_since = ?, build_activity_json = ?
             WHERE id = ?",
        )
        .bind(game.progress as i64)
        .bind(&game.progress_label)
        .bind(game.phase_index as i64)
        .bind(&logs_json)
        .bind(&game.updated_at)
        .bind(&game.stalled_since)
        .bind(Self::activity_json(&game)?)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn delete(&self, id: &str) -> Result<Option<Game>, RepoError> {
        app_logger::debug("GameRepositoryImpl::delete", &format!("deleting game id={}", id));
        // `fetch_all` runs the statement to its end, so an error of the commit is not missed
        let rows = sqlx::query("DELETE FROM games WHERE id = ? RETURNING *")
            .bind(id)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.first().map(|row| Self::row_to_game(row, vec![], vec![])))
    }

    async fn uses_rom(&self, rom_path: &str) -> Result<bool, RepoError> {
        let is_used = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM games WHERE rom_path = ?)")
            .bind(rom_path)
            .fetch_one(&self.pool)
            .await?;
        Ok(is_used)
    }

    async fn count_encrypted_games(&self, uri_prefix: &str) -> Result<u64, RepoError> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM games
             WHERE (rom_encrypted = 1 AND substr(rom_path, 1, length(?1)) = ?1)
                OR EXISTS (
                    SELECT 1 FROM build_artifacts
                    WHERE game_id = games.id AND is_encrypted = 1
                      AND substr(file_path, 1, length(?1)) = ?1
                )
                OR EXISTS (
                    SELECT 1 FROM cloud_packages
                    WHERE game_id = games.id AND json_extract(build_json, '$.encrypted') = 1
                      AND substr(uri_prefix, 1, length(?1)) = ?1
                )",
        )
        .bind(uri_prefix)
        .fetch_one(&self.pool)
        .await?;
        Ok(count.max(0) as u64)
    }

    async fn list_jobs(&self) -> Result<Vec<RecompJob>, RepoError> {
        let rows = sqlx::query(
            "SELECT game_id, force, targets, gpu_vendor, starts, requested_by_user_id FROM recomp_jobs ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| {
                let force: i64 = row.get("force");
                let targets: Option<String> = row.get("targets");
                let gpu_vendor_raw: Option<String> = row.get("gpu_vendor");
                let starts: i64 = row.get("starts");
                RecompJob {
                    game_id: row.get("game_id"),
                    force: force != 0,
                    targets: targets.and_then(|t| serde_json::from_str(&t).ok()),
                    gpu_vendor: gpu_vendor_raw.as_deref().and_then(GpuVendor::from_storage_value),
                    starts: starts.max(0) as u32,
                    requested_by_user_id: row.get("requested_by_user_id"),
                }
            })
            .collect())
    }

    async fn save_job(
        &self,
        game_id: &str,
        force: bool,
        targets: Option<&[TargetOs]>,
        gpu_vendor: Option<GpuVendor>,
        requested_by_user_id: Option<&str>,
    ) -> Result<(), RepoError> {
        let targets_json = targets.and_then(|t| serde_json::to_string(t).ok());
        sqlx::query(
            "INSERT INTO recomp_jobs (game_id, force, targets, gpu_vendor, requested_by_user_id) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(game_id) DO UPDATE SET
                force = excluded.force,
                targets = excluded.targets,
                gpu_vendor = excluded.gpu_vendor,
                requested_by_user_id = COALESCE(recomp_jobs.requested_by_user_id, excluded.requested_by_user_id),
                starts = 0",
        )
        .bind(game_id)
        .bind(if force { 1i64 } else { 0i64 })
        .bind(targets_json)
        .bind(gpu_vendor.map(GpuVendor::as_str))
        .bind(requested_by_user_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn mark_job_started(&self, game_id: &str) -> Result<(), RepoError> {
        sqlx::query("UPDATE recomp_jobs SET starts = starts + 1 WHERE game_id = ?")
            .bind(game_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn delete_job(&self, game_id: &str) -> Result<(), RepoError> {
        sqlx::query("DELETE FROM recomp_jobs WHERE game_id = ?")
            .bind(game_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
