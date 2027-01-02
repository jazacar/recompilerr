use std::collections::HashMap;

use async_trait::async_trait;
use sqlx::{Row, SqlitePool};

use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::target_os::TargetOs;
use crate::data::repo::artifact_repository::ArtifactRepository;
use crate::data::repo::repo_error::RepoError;

pub struct ArtifactRepositoryImpl {
    pool: SqlitePool,
}

impl ArtifactRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) fn row_to_artifact(row: &sqlx::sqlite::SqliteRow) -> BuildArtifact {
        let os_raw: String = row.get("target_os");
        let gpu_raw: Option<String> = row.try_get("gpu_vendor").ok().flatten();
        let size_i64: i64 = row.get("size_bytes");
        let is_cur_i64: i64 = row.get("is_current");
        BuildArtifact {
            id: row.get("id"),
            game_id: row.get("game_id"),
            version: row.get("version"),
            commit_hash: row.get("commit_hash"),
            target_os: TargetOs::from_storage_value(&os_raw),
            gpu_vendor: gpu_raw.as_deref().and_then(GpuVendor::from_storage_value),
            file_name: row.get("file_name"),
            file_path: row.get("file_path"),
            size_bytes: size_i64.max(0) as u64,
            sha256: row.get("sha256"),
            is_current: is_cur_i64 != 0,
            created_at: row.get("created_at"),
            encrypted: row.get("is_encrypted"),
            repo_name: row.try_get("repo_name").ok().flatten(),
            repo_url: row.try_get("repo_url").ok().flatten(),
        }
    }
}

#[async_trait]
impl ArtifactRepository for ArtifactRepositoryImpl {
    async fn list_by_game(&self, game_id: &str) -> Result<Vec<BuildArtifact>, RepoError> {
        let rows = sqlx::query(
            "SELECT id, game_id, version, commit_hash, target_os, gpu_vendor, file_name, file_path, size_bytes, sha256, is_current, created_at, is_encrypted, repo_name, repo_url
             FROM build_artifacts
             WHERE game_id = ?
             ORDER BY is_current DESC, created_at DESC",
        )
        .bind(game_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(Self::row_to_artifact).collect())
    }

    async fn find_by_id(&self, id: &str) -> Result<Option<BuildArtifact>, RepoError> {
        let row = sqlx::query(
            "SELECT id, game_id, version, commit_hash, target_os, gpu_vendor, file_name, file_path, size_bytes, sha256, is_current, created_at, is_encrypted, repo_name, repo_url
             FROM build_artifacts WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(Self::row_to_artifact))
    }

    async fn find_current_for_game_os(
        &self,
        game_id: &str,
        target_os: TargetOs,
    ) -> Result<Option<BuildArtifact>, RepoError> {
        let row = sqlx::query(
            "SELECT id, game_id, version, commit_hash, target_os, gpu_vendor, file_name, file_path, size_bytes, sha256, is_current, created_at, is_encrypted, repo_name, repo_url
             FROM build_artifacts
             WHERE game_id = ? AND target_os = ?
             ORDER BY is_current DESC, created_at DESC
             LIMIT 1",
        )
        .bind(game_id)
        .bind(target_os.as_str())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(Self::row_to_artifact))
    }

    async fn find_current_for_game_os_gpu(
        &self,
        game_id: &str,
        target_os: TargetOs,
        gpu_vendor: Option<GpuVendor>,
    ) -> Result<Option<BuildArtifact>, RepoError> {
        let Some(vendor) = gpu_vendor else {
            return self.find_current_for_game_os(game_id, target_os).await;
        };
        let row = sqlx::query(
            "SELECT id, game_id, version, commit_hash, target_os, gpu_vendor, file_name, file_path, size_bytes, sha256, is_current, created_at, is_encrypted, repo_name, repo_url
             FROM build_artifacts
             WHERE game_id = ? AND target_os = ? AND gpu_vendor = ?
             ORDER BY is_current DESC, created_at DESC
             LIMIT 1",
        )
        .bind(game_id)
        .bind(target_os.as_str())
        .bind(vendor.as_str())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(Self::row_to_artifact))
    }

    async fn insert_and_mark_current(
        &self,
        artifact: &BuildArtifact,
    ) -> Result<BuildArtifact, RepoError> {
        let mut tx = self.pool.begin().await?;
        let gpu_str = artifact.gpu_vendor.map(GpuVendor::as_str);
        sqlx::query(
            "UPDATE build_artifacts SET is_current = 0 WHERE game_id = ? AND target_os = ? AND gpu_vendor IS ?",
        )
        .bind(&artifact.game_id)
        .bind(artifact.target_os.as_str())
        .bind(gpu_str)
        .execute(&mut *tx)
        .await?;

        let mut inserted = artifact.clone();
        inserted.is_current = true;

        sqlx::query(
            "INSERT INTO build_artifacts (id, game_id, version, commit_hash, target_os, gpu_vendor, file_name, file_path, size_bytes, sha256, is_current, created_at, is_encrypted, repo_name, repo_url)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?, ?)",
        )
        .bind(&inserted.id)
        .bind(&inserted.game_id)
        .bind(&inserted.version)
        .bind(&inserted.commit_hash)
        .bind(inserted.target_os.as_str())
        .bind(inserted.gpu_vendor.map(GpuVendor::as_str))
        .bind(&inserted.file_name)
        .bind(&inserted.file_path)
        .bind(inserted.size_bytes as i64)
        .bind(&inserted.sha256)
        .bind(&inserted.created_at)
        .bind(inserted.encrypted)
        .bind(&inserted.repo_name)
        .bind(&inserted.repo_url)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(inserted)
    }

    async fn insert_raw(&self, artifact: &BuildArtifact) -> Result<BuildArtifact, RepoError> {
        sqlx::query(
            "INSERT INTO build_artifacts (id, game_id, version, commit_hash, target_os, gpu_vendor, file_name, file_path, size_bytes, sha256, is_current, created_at, is_encrypted, repo_name, repo_url)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&artifact.id)
        .bind(&artifact.game_id)
        .bind(&artifact.version)
        .bind(&artifact.commit_hash)
        .bind(artifact.target_os.as_str())
        .bind(artifact.gpu_vendor.map(GpuVendor::as_str))
        .bind(&artifact.file_name)
        .bind(&artifact.file_path)
        .bind(artifact.size_bytes as i64)
        .bind(&artifact.sha256)
        .bind(if artifact.is_current { 1i64 } else { 0i64 })
        .bind(&artifact.created_at)
        .bind(artifact.encrypted)
        .bind(&artifact.repo_name)
        .bind(&artifact.repo_url)
        .execute(&self.pool)
        .await?;
        Ok(artifact.clone())
    }

    async fn enforce_retention(
        &self,
        game_id: &str,
        retention: &str,
    ) -> Result<Vec<BuildArtifact>, RepoError> {
        let keep_count: usize = match retention.trim().to_lowercase().as_str() {
            "last1" | "1" => 1,
            "last2" | "2" => 2,
            "last3" | "3" => 3,
            "all" => return Ok(Vec::new()),
            _ => 2,
        };

        let all = self.list_by_game(game_id).await?;
        let mut per_slot_counts: HashMap<(TargetOs, Option<GpuVendor>), usize> = HashMap::new();
        let mut to_prune = Vec::new();

        for art in all {
            let count = per_slot_counts
                .entry((art.target_os, art.gpu_vendor))
                .or_insert(0);
            *count += 1;
            if *count > keep_count {
                to_prune.push(art);
            }
        }

        for art in &to_prune {
            sqlx::query("DELETE FROM build_artifacts WHERE id = ?")
                .bind(&art.id)
                .execute(&self.pool)
                .await?;
        }
        Ok(to_prune)
    }

    async fn delete_by_game(&self, game_id: &str) -> Result<Vec<BuildArtifact>, RepoError> {
        let existing = self.list_by_game(game_id).await?;
        sqlx::query("DELETE FROM build_artifacts WHERE game_id = ?")
            .bind(game_id)
            .execute(&self.pool)
            .await?;
        Ok(existing)
    }

    async fn uses_file(&self, file_path: &str) -> Result<bool, RepoError> {
        let is_used = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM build_artifacts WHERE file_path = ?)")
            .bind(file_path)
            .fetch_one(&self.pool)
            .await?;
        Ok(is_used)
    }
}
