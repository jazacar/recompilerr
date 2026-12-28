use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

use crate::data::model::cloud_deletion::CloudDeletion;
use crate::data::model::trash_use::TrashUse;
use crate::data::repo::cloud_deletion_repository::CloudDeletionRepository;
use crate::data::repo::repo_error::RepoError;

pub struct CloudDeletionRepositoryImpl {
    pool: SqlitePool,
}

impl CloudDeletionRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

/// Always with the same length and time zone, because SQLite compares them as text.
fn to_column(date: DateTime<Utc>) -> String {
    date.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn from_column(row: &SqliteRow, column: &str) -> Result<DateTime<Utc>, RepoError> {
    let text: String = row.get(column);
    DateTime::parse_from_rfc3339(&text)
        .map(|date| date.to_utc())
        .map_err(|e| RepoError::Database(format!("invalid date in cloud_deletions.{column}: {e}")))
}

fn row_to_deletion(row: &SqliteRow) -> Result<CloudDeletion, RepoError> {
    let skips_trash = row.get::<i64, _>("skips_trash") != 0;
    Ok(CloudDeletion {
        uri: row.get("uri"),
        trash: if skips_trash { TrashUse::Skip } else { TrashUse::Keep },
        attempts: u32::try_from(row.get::<i64, _>("attempts")).unwrap_or(0),
        next_attempt_at: from_column(row, "next_attempt_at")?,
        last_error: row.get("last_error"),
        created_at: from_column(row, "created_at")?,
    })
}

#[async_trait]
impl CloudDeletionRepository for CloudDeletionRepositoryImpl {
    async fn save(&self, deletion: &CloudDeletion) -> Result<(), RepoError> {
        sqlx::query(
            "INSERT INTO cloud_deletions
                (uri, skips_trash, attempts, next_attempt_at, last_error, created_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(uri) DO UPDATE SET
                skips_trash = excluded.skips_trash,
                attempts = excluded.attempts,
                next_attempt_at = excluded.next_attempt_at,
                last_error = excluded.last_error,
                created_at = excluded.created_at",
        )
        .bind(&deletion.uri)
        .bind(i64::from(deletion.trash == TrashUse::Skip))
        .bind(i64::from(deletion.attempts))
        .bind(to_column(deletion.next_attempt_at))
        .bind(&deletion.last_error)
        .bind(to_column(deletion.created_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn take_due(
        &self,
        uri_prefix: &str,
        now: DateTime<Utc>,
        busy_until: DateTime<Utc>,
    ) -> Result<Option<CloudDeletion>, RepoError> {
        // `fetch_all` runs the statement to its end, so an error of the commit is not missed
        let rows = sqlx::query(
            "UPDATE cloud_deletions SET next_attempt_at = ?
             WHERE uri = (
                SELECT uri FROM cloud_deletions
                WHERE next_attempt_at <= ? AND substr(uri, 1, length(?)) = ?
                ORDER BY next_attempt_at, uri LIMIT 1
             )
             RETURNING *",
        )
        .bind(to_column(busy_until))
        .bind(to_column(now))
        .bind(uri_prefix)
        .bind(uri_prefix)
        .fetch_all(&self.pool)
        .await?;
        rows.first().map(row_to_deletion).transpose()
    }

    async fn make_all_due(&self, now: DateTime<Utc>) -> Result<(), RepoError> {
        sqlx::query("UPDATE cloud_deletions SET next_attempt_at = ?1 WHERE next_attempt_at > ?1")
            .bind(to_column(now))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn remove(&self, uri: &str) -> Result<(), RepoError> {
        sqlx::query("DELETE FROM cloud_deletions WHERE uri = ?").bind(uri).execute(&self.pool).await?;
        Ok(())
    }

    async fn list(&self) -> Result<Vec<CloudDeletion>, RepoError> {
        let rows = sqlx::query("SELECT * FROM cloud_deletions ORDER BY next_attempt_at, uri")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(row_to_deletion).collect()
    }
}
