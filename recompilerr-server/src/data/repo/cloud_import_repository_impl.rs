use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::data::model::cloud_import::CloudImport;
use crate::data::model::cloud_import_status::CloudImportStatus;
use crate::data::model::cloud_import_step::CloudImportStep;
use crate::data::repo::cloud_import_repository::{CloudImportRepository, KEPT_IMPORTS};
use crate::data::repo::repo_error::RepoError;

pub struct CloudImportRepositoryImpl {
    pool: SqlitePool,
}

impl CloudImportRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

/// Always with the same length and time zone, because SQLite compares them as text.
fn to_column(date: DateTime<Utc>) -> String {
    date.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn invalid(column: &str, error: impl std::fmt::Display) -> RepoError {
    RepoError::Database(format!("invalid value in cloud_imports.{column}: {error}"))
}

fn from_column(column: &str, text: &str) -> Result<DateTime<Utc>, RepoError> {
    let date = DateTime::parse_from_rfc3339(text).map_err(|e| invalid(column, e))?;
    Ok(date.to_utc())
}

fn row_to_import(row: &SqliteRow) -> Result<CloudImport, RepoError> {
    let storage_id: String = row.get("storage_id");
    let started_at: String = row.get("started_at");
    let finished_at: Option<String> = row.get("finished_at");
    let error: Option<String> = row.get("error");
    Ok(CloudImport {
        id: row.get("id"),
        storage_id: Uuid::parse_str(&storage_id).map_err(|e| invalid("storage_id", e))?,
        file_id: row.get("file_id"),
        file_name: row.get("file_name"),
        size_bytes: row.get::<Option<i64>, _>("size_bytes").and_then(|size| u64::try_from(size).ok()),
        status: CloudImportStatus::from_storage_value(row.get("status")),
        step: CloudImportStep::from_storage_value(row.get("step")),
        game_id: row.get("game_id"),
        // Without it if another version of the server saved a code that this one does not have
        error: error.and_then(|error| serde_json::from_str(&error).ok()),
        cleanup_pending: false,
        rom_path: row.get("rom_path"),
        is_delivered: row.get::<i64, _>("is_delivered") != 0,
        started_at: from_column("started_at", &started_at)?,
        finished_at: finished_at.map(|date| from_column("finished_at", &date)).transpose()?,
    })
}

#[async_trait]
impl CloudImportRepository for CloudImportRepositoryImpl {
    async fn save(&self, import: &CloudImport) -> Result<(), RepoError> {
        let error = import.error.as_ref().map(serde_json::to_string).transpose();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO cloud_imports
                (id, storage_id, file_id, file_name, size_bytes, status, step, rom_path, game_id, error,
                 is_delivered, started_at, finished_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                size_bytes = excluded.size_bytes,
                status = excluded.status,
                step = excluded.step,
                rom_path = excluded.rom_path,
                game_id = excluded.game_id,
                error = excluded.error,
                is_delivered = excluded.is_delivered,
                finished_at = excluded.finished_at",
        )
        .bind(&import.id)
        .bind(import.storage_id.to_string())
        .bind(&import.file_id)
        .bind(&import.file_name)
        .bind(import.size_bytes.map(|size| i64::try_from(size).unwrap_or(i64::MAX)))
        .bind(import.status.as_str())
        .bind(import.step.as_str())
        .bind(&import.rom_path)
        .bind(&import.game_id)
        .bind(error.map_err(|e| invalid("error", e))?)
        .bind(i64::from(import.is_delivered))
        .bind(to_column(import.started_at))
        .bind(import.finished_at.map(to_column))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM cloud_imports WHERE status <> 'running' AND id NOT IN
                (SELECT id FROM cloud_imports ORDER BY started_at DESC, rowid DESC LIMIT ?)",
        )
        .bind(KEPT_IMPORTS as i64)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn list(&self) -> Result<Vec<CloudImport>, RepoError> {
        let rows = sqlx::query("SELECT * FROM cloud_imports ORDER BY started_at DESC, rowid DESC")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(row_to_import).collect()
    }
}
