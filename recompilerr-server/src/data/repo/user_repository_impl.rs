use async_trait::async_trait;
use sqlx::{Row, SqlitePool};

use crate::data::local::old_content::SecretChange;
use crate::data::model::user::User;
use crate::data::model::user_role::UserRole;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::user_repository::UserRepository;
use crate::util::app_logger;

pub struct UserRepositoryImpl {
    pool: SqlitePool,
}

impl UserRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    fn row_to_user(row: &sqlx::sqlite::SqliteRow) -> User {
        let role_raw: String = row.get("role");
        let active_int: i64 = row.get("active");
        User {
            id: row.get("id"),
            username: row.get("username"),
            display_name: row.get("display_name"),
            initials: row.get("initials"),
            role: UserRole::from_storage_value(&role_raw),
            active: active_int != 0,
            password_hash: row.get("password_hash"),
            last_login_at: row.get("last_login_at"),
            created_at: row.get("created_at"),
            ai_configured: false,
        }
    }
}

#[async_trait]
impl UserRepository for UserRepositoryImpl {
    async fn count(&self) -> Result<i64, RepoError> {
        let row = sqlx::query("SELECT COUNT(*) as cnt FROM users")
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get("cnt"))
    }

    async fn list(&self) -> Result<Vec<User>, RepoError> {
        let rows = sqlx::query(
            "SELECT id, username, display_name, initials, role, active, password_hash, last_login_at, created_at
             FROM users
             ORDER BY CASE role WHEN 'ADMIN' THEN 0 ELSE 1 END, created_at ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(Self::row_to_user).collect())
    }

    async fn find_by_id(&self, id: &str) -> Result<Option<User>, RepoError> {
        let row = sqlx::query(
            "SELECT id, username, display_name, initials, role, active, password_hash, last_login_at, created_at
             FROM users WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(Self::row_to_user))
    }

    async fn find_by_username(&self, username: &str) -> Result<Option<User>, RepoError> {
        let row = sqlx::query(
            "SELECT id, username, display_name, initials, role, active, password_hash, last_login_at, created_at
             FROM users WHERE LOWER(username) = LOWER(?)",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(Self::row_to_user))
    }

    async fn create(&self, user: &User) -> Result<User, RepoError> {
        app_logger::debug(
            "UserRepositoryImpl::create",
            &format!("creating user username={}", user.username),
        );
        sqlx::query(
            "INSERT INTO users (id, username, display_name, initials, role, active, password_hash, last_login_at, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&user.id)
        .bind(&user.username)
        .bind(&user.display_name)
        .bind(&user.initials)
        .bind(user.role.as_str())
        .bind(if user.active { 1i64 } else { 0i64 })
        .bind(&user.password_hash)
        .bind(&user.last_login_at)
        .bind(&user.created_at)
        .execute(&self.pool)
        .await?;
        Ok(user.clone())
    }

    async fn update(&self, user: &User) -> Result<User, RepoError> {
        app_logger::debug(
            "UserRepositoryImpl::update",
            &format!("updating user id={}", user.id),
        );
        let change = SecretChange::begin(&self.pool); // the password hash
        let result = sqlx::query(
            "UPDATE users
             SET display_name = ?, initials = ?, role = ?, active = ?, password_hash = ?, last_login_at = ?
             WHERE id = ?",
        )
        .bind(&user.display_name)
        .bind(&user.initials)
        .bind(user.role.as_str())
        .bind(if user.active { 1i64 } else { 0i64 })
        .bind(&user.password_hash)
        .bind(&user.last_login_at)
        .bind(&user.id)
        .execute(&self.pool)
        .await?;
        change.finish().await;

        if result.rows_affected() == 0 {
            return Err(RepoError::NotFound(format!("user {}", user.id)));
        }
        Ok(user.clone())
    }

    async fn update_last_login(&self, id: &str, timestamp: &str) -> Result<(), RepoError> {
        sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?")
            .bind(timestamp)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<bool, RepoError> {
        app_logger::debug("UserRepositoryImpl::delete", &format!("deleting user id={}", id));
        // Their API keys and tokens go with them
        let change = SecretChange::begin(&self.pool);
        let result = sqlx::query("DELETE FROM users WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        change.finish().await;
        Ok(result.rows_affected() > 0)
    }
}
