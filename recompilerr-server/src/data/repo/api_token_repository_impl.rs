use async_trait::async_trait;
use sqlx::{Row, SqlitePool};

use crate::data::model::api_token::ApiToken;
use crate::data::repo::api_token_repository::ApiTokenRepository;
use crate::data::repo::repo_error::RepoError;

pub struct ApiTokenRepositoryImpl {
    pool: SqlitePool,
}

impl ApiTokenRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    fn row_to_token(row: &sqlx::sqlite::SqliteRow) -> ApiToken {
        ApiToken {
            id: row.get("id"),
            user_id: row.get("user_id"),
            owner_username: row.try_get("owner_username").ok(),
            name: row.get("name"),
            token_prefix: row.get("token_prefix"),
            token_hash: row.get("token_hash"),
            created_at: row.get("created_at"),
            last_used_at: row.get("last_used_at"),
            expires_at: row.get("expires_at"),
            revoked_at: row.get("revoked_at"),
        }
    }
}

#[async_trait]
impl ApiTokenRepository for ApiTokenRepositoryImpl {
    async fn list_active(&self) -> Result<Vec<ApiToken>, RepoError> {
        let rows = sqlx::query(
            "SELECT t.id, t.user_id, u.username AS owner_username, t.name, t.token_prefix,
                    t.token_hash, t.created_at, t.last_used_at, t.expires_at, t.revoked_at
             FROM api_tokens t
             LEFT JOIN users u ON u.id = t.user_id
             WHERE t.revoked_at IS NULL
             ORDER BY t.created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(Self::row_to_token).collect())
    }

    async fn find_active_by_hash(&self, token_hash: &str) -> Result<Option<ApiToken>, RepoError> {
        let row = sqlx::query(
            "SELECT t.id, t.user_id, u.username AS owner_username, t.name, t.token_prefix,
                    t.token_hash, t.created_at, t.last_used_at, t.expires_at, t.revoked_at
             FROM api_tokens t
             LEFT JOIN users u ON u.id = t.user_id
             WHERE t.token_hash = ? AND t.revoked_at IS NULL",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(Self::row_to_token))
    }

    async fn create(&self, token: &ApiToken) -> Result<ApiToken, RepoError> {
        sqlx::query(
            "INSERT INTO api_tokens (
                id, user_id, name, token_prefix, token_hash, created_at, last_used_at, expires_at, revoked_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&token.id)
        .bind(&token.user_id)
        .bind(&token.name)
        .bind(&token.token_prefix)
        .bind(&token.token_hash)
        .bind(&token.created_at)
        .bind(&token.last_used_at)
        .bind(&token.expires_at)
        .bind(&token.revoked_at)
        .execute(&self.pool)
        .await?;
        Ok(token.clone())
    }

    async fn touch_last_used(&self, id: &str, timestamp: &str) -> Result<(), RepoError> {
        sqlx::query("UPDATE api_tokens SET last_used_at = ? WHERE id = ? AND revoked_at IS NULL")
            .bind(timestamp)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn revoke(&self, id: &str, revoked_at: &str) -> Result<bool, RepoError> {
        let res = sqlx::query(
            "UPDATE api_tokens SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(revoked_at)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    async fn revoke_by_user(&self, user_id: &str, revoked_at: &str) -> Result<u64, RepoError> {
        let res = sqlx::query(
            "UPDATE api_tokens SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL",
        )
        .bind(revoked_at)
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected())
    }
}
