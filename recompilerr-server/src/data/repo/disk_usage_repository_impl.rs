use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

use crate::data::model::game_disk_usage::GameDiskUsage;
use crate::data::repo::disk_usage_repository::DiskUsageRepository;
use crate::data::repo::repo_error::RepoError;

pub struct DiskUsageRepositoryImpl {
    pool: SqlitePool,
}

impl DiskUsageRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn row_to_usage(row: &SqliteRow) -> GameDiskUsage {
    let clean_peak: Option<i64> = row.get("clean_peak_bytes");
    GameDiskUsage {
        game_id: row.get("game_id"),
        peak_bytes: row.get::<i64, _>("peak_bytes").max(0) as u64,
        clean_peak_bytes: clean_peak.map(|bytes| bytes.max(0) as u64),
        is_complete: row.get::<i64, _>("is_complete") != 0,
        last_used_at: row.get("last_used_at"),
    }
}

fn to_column(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

#[async_trait]
impl DiskUsageRepository for DiskUsageRepositoryImpl {
    async fn find(&self, game_id: &str) -> Result<Option<GameDiskUsage>, RepoError> {
        let row = sqlx::query("SELECT * FROM game_disk_usage WHERE game_id = ?")
            .bind(game_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.as_ref().map(row_to_usage))
    }

    async fn list(&self) -> Result<Vec<GameDiskUsage>, RepoError> {
        let rows = sqlx::query("SELECT * FROM game_disk_usage").fetch_all(&self.pool).await?;
        Ok(rows.iter().map(row_to_usage).collect())
    }

    async fn save(&self, usage: &GameDiskUsage) -> Result<(), RepoError> {
        sqlx::query(
            "INSERT INTO game_disk_usage
                (game_id, peak_bytes, clean_peak_bytes, is_complete, last_used_at)
             SELECT id, ?, ?, ?, ? FROM games WHERE id = ?
             ON CONFLICT(game_id) DO UPDATE SET
                peak_bytes = excluded.peak_bytes,
                clean_peak_bytes = excluded.clean_peak_bytes,
                is_complete = excluded.is_complete,
                last_used_at = excluded.last_used_at",
        )
        .bind(to_column(usage.peak_bytes))
        .bind(usage.clean_peak_bytes.map(to_column))
        .bind(i64::from(usage.is_complete))
        .bind(&usage.last_used_at)
        .bind(&usage.game_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
