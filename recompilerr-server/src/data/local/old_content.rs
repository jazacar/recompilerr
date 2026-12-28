//! What is removed or replaced in the database, above all secrets, must not stay in its files.
//! `init_database` turns `secure_delete` on, which zeroes it, but that is not enough:
//!
//! - The files keep the previous version of a page until the WAL is checkpointed and truncated.
//! - SQLite can leave a copy of a row that it moved to another page, which `secure_delete` does not
//!   zero. So the tables with secrets, which are small, are also written again: emptying a table
//!   zeroes all its pages.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sqlx::{AssertSqlSafe, ConnectOptions, Connection, Row, SqliteConnection, SqlitePool};

use crate::util::app_logger;

/// `PRAGMA user_version` of a database that `clean_once` has cleaned. Nothing else uses it.
const CLEANED_VERSION: i64 = 1;
/// Short, because a truncation that waits for a reader also holds back the writers.
const CHECKPOINT_WAIT: Duration = Duration::from_millis(100);
const FIRST_RETRY: Duration = Duration::from_millis(100);
const LAST_RETRY: Duration = Duration::from_secs(30);
/// Writes again every table with secrets that can be removed or replaced.
const REWRITE_SECRET_TABLES: &str = "
    CREATE TEMP TABLE kept AS SELECT * FROM users;
    DELETE FROM users;
    INSERT INTO users SELECT * FROM kept;
    DROP TABLE temp.kept;
    CREATE TEMP TABLE kept AS SELECT * FROM user_ai_settings;
    DELETE FROM user_ai_settings;
    INSERT INTO user_ai_settings SELECT * FROM kept;
    DROP TABLE temp.kept;
    CREATE TEMP TABLE kept AS SELECT * FROM settings;
    DELETE FROM settings;
    INSERT INTO settings SELECT * FROM kept;
    DROP TABLE temp.kept;
";

/// Held by a write that removes or replaces a secret. Call `finish` after it. If the write fails or
/// is cancelled halfway, dropping it erases what was already replaced.
#[must_use]
pub struct SecretChange {
    pool: Option<SqlitePool>,
}

impl SecretChange {
    pub fn begin(pool: &SqlitePool) -> Self {
        Self { pool: Some(pool.clone()) }
    }

    /// Erases the old content before it returns, unless something is using the database. Then it
    /// goes on trying in the background.
    pub async fn finish(mut self) {
        if let Some(pool) = &self.pool {
            erase(pool).await;
        }
        self.pool = None;
    }
}

impl Drop for SecretChange {
    fn drop(&mut self) {
        if let (Some(pool), Ok(runtime)) = (self.pool.take(), tokio::runtime::Handle::try_current())
        {
            runtime.spawn(async move { erase(&pool).await });
        }
    }
}

/// The retry that is waiting for each pool, by `pool_id`. There is at most one, which erases what
/// every change left meanwhile.
static RETRIES: LazyLock<Mutex<HashMap<usize, Retry>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Retry {
    /// A change came after the last attempt started, so that attempt may not have erased it
    has_new_change: bool,
    needs_rewrite: bool,
}

/// Removes the retry of a pool when its task ends, also if the runtime stops it.
struct RetryGuard(usize);

impl Drop for RetryGuard {
    fn drop(&mut self) {
        retries().remove(&self.0);
    }
}

fn retries() -> MutexGuard<'static, HashMap<usize, Retry>> {
    RETRIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The same for all the clones of a pool. No other pool has it while one of them exists.
fn pool_id(pool: &SqlitePool) -> usize {
    Arc::as_ptr(&pool.connect_options()) as usize
}

/// Erases what was removed or replaced, now or, if the database is in use, as soon as it is free.
pub async fn erase(pool: &SqlitePool) {
    let mut needs_rewrite = true;
    match try_erase(pool, &mut needs_rewrite).await {
        Ok(true) => return,
        Ok(false) => app_logger::info(
            "old_content::erase",
            "the database is in use: the old content is erased when it is free",
        ),
        Err(err) => app_logger::warn(
            "old_content::erase",
            &format!("could not erase the old content yet: {}", err),
        ),
    }
    retry_later(pool, needs_rewrite);
}

/// Joins the retry that is waiting, or starts one.
fn retry_later(pool: &SqlitePool, needs_rewrite: bool) {
    let id = pool_id(pool);
    let mut retries = retries();
    let is_waiting = retries.contains_key(&id);
    let retry = retries.entry(id).or_default();
    retry.has_new_change = true;
    retry.needs_rewrite |= needs_rewrite;
    if !is_waiting {
        tokio::spawn(retry_until_erased(pool.clone(), RetryGuard(id)));
    }
}

async fn retry_until_erased(pool: SqlitePool, guard: RetryGuard) {
    let mut wait = FIRST_RETRY;
    // A restart erases it too, so nothing is lost if this does not get to the end
    while !pool.is_closed() {
        tokio::time::sleep(wait).await;
        let mut needs_rewrite = {
            let mut retries = retries();
            let retry = retries.entry(guard.0).or_default();
            retry.has_new_change = false;
            std::mem::take(&mut retry.needs_rewrite)
        };
        let is_erased = matches!(try_erase(&pool, &mut needs_rewrite).await, Ok(true));
        let mut retries = retries();
        let retry = retries.entry(guard.0).or_default();
        retry.needs_rewrite |= needs_rewrite;
        if is_erased && !retry.has_new_change {
            // With the same lock, so that no change joins a retry that is ending
            retries.remove(&guard.0);
            drop(retries);
            std::mem::forget(guard); // another retry can already have its place
            return;
        }
        wait = (wait * 2).min(LAST_RETRY);
    }
}

/// Returns false if a reader did not let it end.
async fn try_erase(pool: &SqlitePool, needs_rewrite: &mut bool) -> Result<bool, sqlx::Error> {
    let mut connection = own_connection(pool).await?;
    let rewrite =
        if *needs_rewrite { rewrite_secret_tables(&mut connection).await } else { Ok(()) };
    *needs_rewrite = rewrite.is_err();
    // Also after a failure, because the WAL still has the previous versions
    let is_truncated = truncate_wal(&mut connection).await?;
    connection.close().await?;
    rewrite.map(|()| is_truncated)
}

/// A connection apart, not to change how those of the pool wait and check the foreign keys.
async fn own_connection(pool: &SqlitePool) -> Result<SqliteConnection, sqlx::Error> {
    (*pool.connect_options())
        .clone()
        .busy_timeout(CHECKPOINT_WAIT)
        // Or emptying `users` would delete everything that belongs to them
        .foreign_keys(false)
        // The copies of the tables with secrets never go to a file
        .pragma("temp_store", "MEMORY")
        .connect()
        .await
}

async fn rewrite_secret_tables(connection: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql(REWRITE_SECRET_TABLES).execute(&mut *transaction).await?;
    transaction.commit().await
}

/// Returns false if a reader or a writer did not let it end.
async fn truncate_wal(connection: &mut SqliteConnection) -> Result<bool, sqlx::Error> {
    let row = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").fetch_one(connection).await?;
    let is_busy: i64 = row.get(0);
    Ok(is_busy == 0)
}

/// Rewrites a database of a version without `secure_delete`, which can hold removed secrets, only
/// once. It needs free disk space, about twice the size of the database. If it fails, nothing
/// changes, the server starts and the next start tries again.
pub async fn clean_once(pool: &SqlitePool) {
    if let Err(err) = try_clean(pool).await {
        app_logger::warn(
            "old_content::clean_once",
            &format!(
                "could not clean the database, so old secrets can still be in its files. It is \
                 tried again at the next start; check that there is free disk space: {}",
                err
            ),
        );
        // What the failed attempt wrote uses disk space
        erase(pool).await;
    }
}

async fn try_clean(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let version: i64 = sqlx::query_scalar("PRAGMA user_version").fetch_one(pool).await?;
    if version >= CLEANED_VERSION {
        return Ok(());
    }
    app_logger::info(
        "old_content::try_clean",
        "cleaning old content from the database, only once. A large database takes a while",
    );
    let started = Instant::now();
    sqlx::query("VACUUM").execute(pool).await?;
    // Until the truncation, the files still have what was there before
    if !truncate_wal(&mut own_connection(pool).await?).await? {
        app_logger::warn(
            "old_content::try_clean",
            "another program is using the database: it is cleaned again at the next start",
        );
        erase(pool).await;
        return Ok(());
    }
    let record = format!("PRAGMA user_version = {CLEANED_VERSION}");
    sqlx::query(AssertSqlSafe(record)).execute(pool).await?;
    app_logger::info(
        "old_content::try_clean",
        &format!("database cleaned in {:.1} s", started.elapsed().as_secs_f32()),
    );
    Ok(())
}
