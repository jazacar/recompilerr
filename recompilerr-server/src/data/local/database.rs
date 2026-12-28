use std::path::Path;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;

use crate::data::local::old_content::{clean_once, erase};
use crate::util::app_logger;

pub async fn init_database(db_path: &Path) -> Result<SqlitePool, String> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create db parent dir {:?}: {}", parent, e))?;
    }

    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        // With WAL this cannot corrupt the database, and commits do not wait for a busy disk while
        // they hold the only write lock. A power cut can lose the last commits.
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        // Zeroes what is deleted or replaced, so that no secret stays (see `old_content`)
        .pragma("secure_delete", "ON")
        .busy_timeout(Duration::from_secs(10));

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await
        .map_err(|e| format!("failed to connect sqlite {:?}: {}", db_path, e))?;

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .map_err(|e| format!("database migration failed: {}", e))?;

    // What a stop left behind, and what earlier versions left in the database
    erase(&pool).await;
    clean_once(&pool).await;

    app_logger::info(
        "init_database",
        &format!("SQLite ready with WAL mode at {}", db_path.display()),
    );
    Ok(pool)
}
