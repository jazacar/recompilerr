use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteExecutor, SqlitePool};

use crate::data::model::cloud_package::CloudPackage;
use crate::data::model::pending_upload::PendingUpload;
use crate::data::repo::cloud_package_repository::CloudPackageRepository;
use crate::data::repo::repo_error::RepoError;

pub struct CloudPackageRepositoryImpl {
    pool: SqlitePool,
}

impl CloudPackageRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// What a game shows of its packages.
    pub async fn pending_of_game(
        executor: impl SqliteExecutor<'_>,
        game_id: &str,
    ) -> Result<Vec<PendingUpload>, RepoError> {
        let rows = sqlx::query("SELECT * FROM cloud_packages WHERE game_id = ? ORDER BY next_attempt_at, id")
            .bind(game_id)
            .fetch_all(executor)
            .await?;
        rows.iter().map(|row| row_to_package(row).map(PendingUpload::from)).collect()
    }
}

/// Always with the same length and time zone, because SQLite compares them as text.
fn to_column(date: DateTime<Utc>) -> String {
    date.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn invalid(column: &str, error: impl std::fmt::Display) -> RepoError {
    RepoError::Database(format!("invalid value in cloud_packages.{column}: {error}"))
}

fn row_to_package(row: &SqliteRow) -> Result<CloudPackage, RepoError> {
    let next_attempt_at: String = row.get("next_attempt_at");
    Ok(CloudPackage {
        build: serde_json::from_str(row.get("build_json")).map_err(|e| invalid("build_json", e))?,
        uri_prefix: row.get("uri_prefix"),
        attempts: u32::try_from(row.get::<i64, _>("attempts")).unwrap_or(0),
        next_attempt_at: DateTime::parse_from_rfc3339(&next_attempt_at)
            .map_err(|e| invalid("next_attempt_at", e))?
            .to_utc(),
        last_error: row.get("last_error"),
    })
}

#[async_trait]
impl CloudPackageRepository for CloudPackageRepositoryImpl {
    async fn add(&self, package: &CloudPackage) -> Result<(), RepoError> {
        let build = serde_json::to_string(&package.build).map_err(|e| invalid("build_json", e))?;
        sqlx::query(
            "INSERT INTO cloud_packages
                (id, game_id, uri_prefix, build_json, attempts, next_attempt_at, last_error)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&package.build.id)
        .bind(&package.build.game_id)
        .bind(&package.uri_prefix)
        .bind(build)
        .bind(i64::from(package.attempts))
        .bind(to_column(package.next_attempt_at))
        .bind(&package.last_error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn save_attempt(&self, package: &CloudPackage) -> Result<(), RepoError> {
        sqlx::query(
            "UPDATE cloud_packages SET attempts = ?, next_attempt_at = ?, last_error = ? WHERE id = ?",
        )
        .bind(i64::from(package.attempts))
        .bind(to_column(package.next_attempt_at))
        .bind(&package.last_error)
        .bind(&package.build.id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn remove(&self, id: &str) -> Result<(), RepoError> {
        sqlx::query("DELETE FROM cloud_packages WHERE id = ?").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    async fn list(&self) -> Result<Vec<CloudPackage>, RepoError> {
        let rows = sqlx::query("SELECT * FROM cloud_packages ORDER BY next_attempt_at, id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(row_to_package).collect()
    }
}

#[cfg(test)]
mod tests {
    use chrono::{SubsecRound, TimeDelta};
    use serde_json::json;
    use tempfile::TempDir;

    use super::*;
    use crate::data::local::database::init_database;
    use crate::data::model::console_id::ConsoleId;
    use crate::data::model::game::Game;
    use crate::data::repo::game_repository::GameRepository;
    use crate::data::repo::game_repository_impl::GameRepositoryImpl;

    fn package(id: &str, minutes: i64) -> CloudPackage {
        let build = json!({
            "id": id, "game_id": "sample", "version": "v1.0.0", "commit_hash": "abc1234",
            "target_os": "windows", "file_name": "sample.zip", "size_bytes": 5_000_000_000_u64,
            "sha256": "00ff", "is_current": true, "created_at": "2026-01-01T00:00:00Z",
            "encrypted": true, "repo_name": "sample/repo",
        });
        CloudPackage {
            build: serde_json::from_value(build).unwrap(),
            uri_prefix: "cloud://gdrive/".to_string(),
            attempts: 0,
            next_attempt_at: Utc::now().trunc_subsecs(3) + TimeDelta::minutes(minutes),
            last_error: None,
        }
    }

    #[tokio::test]
    async fn test_packages_wait_until_they_are_removed_or_their_game_is_deleted() {
        let tmp = TempDir::new().unwrap();
        let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
        let games = GameRepositoryImpl::new(pool.clone());
        let game = Game::new("sample".to_string(), ConsoleId::Switch, "Sample".to_string());
        games.upsert(&game).await.unwrap();
        let repo = CloudPackageRepositoryImpl::new(pool);
        let ids = async || -> Vec<String> {
            repo.list().await.unwrap().into_iter().map(|package| package.build.id).collect()
        };

        for package in [package("late", 9), package("soon", 1), package("other", 5)] {
            repo.add(&package).await.unwrap();
        }
        assert_eq!(ids().await, ["soon", "other", "late"]);

        let last_error = Some("the server is off".to_string());
        let failed = CloudPackage { attempts: 2, last_error, ..package("soon", 30) };
        repo.save_attempt(&failed).await.unwrap();
        let stored = repo.list().await.unwrap().pop().unwrap();
        assert_eq!((stored.attempts, &stored.last_error), (2, &failed.last_error));
        assert_eq!(stored.next_attempt_at, failed.next_attempt_at);
        assert_eq!(stored.uri_prefix, failed.uri_prefix);
        let (stored, build) = (json!(stored.build), json!(failed.build));
        assert_eq!(stored, build);

        // An attempt that ends late does not bring it back
        repo.remove("soon").await.unwrap();
        repo.save_attempt(&failed).await.unwrap();
        assert_eq!(ids().await, ["other", "late"]);

        games.delete("sample").await.unwrap();
        assert_eq!(ids().await, [""; 0]);
    }
}
