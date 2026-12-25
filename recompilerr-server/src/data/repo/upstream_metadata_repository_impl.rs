use std::collections::HashMap;
use std::sync::RwLock;

use async_trait::async_trait;
use sqlx::{Row, SqlitePool};

use crate::data::model::upstream_project_metadata::UpstreamProjectMetadata;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::upstream_metadata_repository::UpstreamMetadataRepository;

pub struct UpstreamMetadataRepositoryImpl {
    pool: SqlitePool,
}

impl UpstreamMetadataRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl UpstreamMetadataRepository for UpstreamMetadataRepositoryImpl {
    async fn get(
        &self,
        normalized_repo_url: &str,
    ) -> Result<Option<UpstreamProjectMetadata>, RepoError> {
        let row = sqlx::query("SELECT metadata_json FROM upstream_repos WHERE repo_url = ?")
            .bind(normalized_repo_url)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let raw: String = row.get("metadata_json");
        Ok(serde_json::from_str::<UpstreamProjectMetadata>(&raw).ok())
    }

    async fn upsert(
        &self,
        normalized_repo_url: &str,
        metadata: &UpstreamProjectMetadata,
    ) -> Result<(), RepoError> {
        let json =
            serde_json::to_string(metadata).map_err(|e| RepoError::Database(e.to_string()))?;
        sqlx::query(
            "INSERT INTO upstream_repos (repo_url, metadata_json, fetched_at)
             VALUES (?, ?, ?)
             ON CONFLICT(repo_url) DO UPDATE SET
                metadata_json = excluded.metadata_json,
                fetched_at = excluded.fetched_at",
        )
        .bind(normalized_repo_url)
        .bind(&json)
        .bind(&metadata.fetched_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[derive(Default)]
pub struct InMemoryUpstreamMetadataRepository {
    entries: RwLock<HashMap<String, UpstreamProjectMetadata>>,
}

#[async_trait]
impl UpstreamMetadataRepository for InMemoryUpstreamMetadataRepository {
    async fn get(
        &self,
        normalized_repo_url: &str,
    ) -> Result<Option<UpstreamProjectMetadata>, RepoError> {
        let guard = self.entries.read().unwrap();
        Ok(guard.get(normalized_repo_url).cloned())
    }

    async fn upsert(
        &self,
        normalized_repo_url: &str,
        metadata: &UpstreamProjectMetadata,
    ) -> Result<(), RepoError> {
        let mut guard = self.entries.write().unwrap();
        guard.insert(normalized_repo_url.to_string(), metadata.clone());
        Ok(())
    }
}
