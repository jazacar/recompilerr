//! Removed and replaced secrets are not kept in the files of the database (#176). All the secrets
//! here are made up.

use std::path::Path;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;
use tempfile::TempDir;

use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::local::old_content::{clean_once, SecretChange};
use recompilerr_server::data::model::ai_config::AiConfig;
use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::user::User;
use recompilerr_server::data::model::user_role::UserRole;
use recompilerr_server::data::model::webdav_config::WebdavConfig;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_ai_settings_repository::UserAiSettingsRepository;
use recompilerr_server::data::repo::user_ai_settings_repository_impl::UserAiSettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository::UserRepository;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::util::secret::Secret;

/// Whether the database or its WAL have `text` anywhere.
fn files_have(dir: &Path, text: &str) -> bool {
    ["test.db", "test.db-wal"].iter().any(|name| {
        let bytes = std::fs::read(dir.join(name)).unwrap_or_default();
        bytes.windows(text.len()).any(|window| window == text.as_bytes())
    })
}

#[track_caller]
fn assert_erased(dir: &Path, secrets: &[String]) {
    for (i, secret) in secrets.iter().enumerate() {
        let start: String = secret.chars().take(40).collect();
        assert!(!files_have(dir, &start), "number {i} is still in the files");
    }
}

async fn database(dir: &Path) -> SqlitePool {
    init_database(&dir.join("test.db")).await.unwrap()
}

/// Every secret of the settings, each different from the ones of another `round`.
fn secrets(round: &str) -> Vec<String> {
    let kinds = ["opencode", "github", "client", "refresh", "zip", "webdav", "provider"];
    kinds.map(|kind| format!("secret-{kind}-{round}-0123456789")).to_vec()
}

fn set_secrets(settings: &mut AppSettings, values: Option<&[String]>) {
    let value = |i: usize| values.map(|values| values[i].clone());
    settings.opencode_token_raw = value(0);
    settings.github_token_raw = value(1);
    settings.cloud.client_secret_raw = value(2);
    settings.cloud.refresh_token_raw = value(3);
    settings.cloud.zip_password_raw = value(4);
    settings.cloud.webdav = Some(WebdavConfig {
        url: "https://cloud.example.invalid/dav".to_string(),
        username: "someone".to_string(),
        root_folder: "Recompilerr".to_string(),
        storage_id: Default::default(),
        ca_certificate: None,
        encrypt_files: false,
        password: value(5).map(Secret::new),
    });
    settings.ai.provider_keys_raw.clear();
    let other = AiProviderId::ALL.into_iter().find(|id| *id != AiProviderId::Opencode).unwrap();
    if let Some(key) = value(6) {
        settings.ai.provider_keys_raw.insert(other, key);
    }
}

async fn save(repo: &SettingsRepositoryImpl, values: Option<&[String]>) {
    repo.update_settings(&mut |settings| {
        set_secrets(settings, values);
        true
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn replaced_and_removed_secrets_of_the_settings_are_erased() {
    let tmp = TempDir::new().unwrap();
    let pool = database(tmp.path()).await;
    let repo = SettingsRepositoryImpl::new(pool);
    let (first, second) = (secrets("first"), secrets("second"));

    save(&repo, Some(&first)).await;
    // Or the next checks would prove nothing
    for (i, secret) in first.iter().enumerate() {
        assert!(files_have(tmp.path(), secret), "number {i} was not stored");
    }
    save(&repo, Some(&second)).await;
    assert_erased(tmp.path(), &first);
    save(&repo, None).await;
    assert_erased(tmp.path(), &second);
}

#[tokio::test]
async fn a_secret_longer_than_a_page_is_erased() {
    let tmp = TempDir::new().unwrap();
    let repo = SettingsRepositoryImpl::new(database(tmp.path()).await);
    let mut long = secrets("long");
    long[3] = "long-token-".repeat(2000);

    save(&repo, Some(&long)).await;
    save(&repo, None).await;

    assert!(!files_have(tmp.path(), "long-token-long-token-"));
}

fn user(id: &str, password_hash: &str) -> User {
    User {
        id: id.to_string(),
        username: id.to_string(),
        display_name: id.to_string(),
        initials: "U".to_string(),
        role: UserRole::User,
        active: true,
        password_hash: password_hash.to_string(),
        last_login_at: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        ai_configured: false,
    }
}

fn ai_with_key(key: &str) -> AiConfig {
    let mut ai = AiConfig::default();
    ai.provider_keys_raw.insert(AiProviderId::Opencode, key.to_string());
    ai
}

#[tokio::test]
async fn keys_and_password_hashes_of_users_are_erased() {
    let tmp = TempDir::new().unwrap();
    let pool = database(tmp.path()).await;
    let users = UserRepositoryImpl::new(pool.clone());
    let ai = UserAiSettingsRepositoryImpl::new(pool);
    let secrets: Vec<String> = ["hash-1", "hash-2", "key-1", "key-2", "key-3"]
        .map(|name| format!("secret-user-{name}-0123456789"))
        .to_vec();
    let mut someone = users.create(&user("someone", &secrets[0])).await.unwrap();
    // Logins rewrite the row, with the hash
    users.update_last_login("someone", "2026-01-02T00:00:00Z").await.unwrap();

    someone.password_hash = secrets[1].clone();
    users.update(&someone).await.unwrap();
    assert_erased(tmp.path(), &secrets[..1]);

    ai.save("someone", &ai_with_key(&secrets[2])).await.unwrap();
    ai.save("someone", &ai_with_key(&secrets[3])).await.unwrap();
    assert_erased(tmp.path(), &secrets[2..3]);
    ai.delete("someone").await.unwrap();
    assert_erased(tmp.path(), &secrets[3..4]);

    // Deleting the user deletes their keys with them
    ai.save("someone", &ai_with_key(&secrets[4])).await.unwrap();
    assert!(users.delete("someone").await.unwrap());
    assert_erased(tmp.path(), &secrets);
}

/// SQLite moves rows between pages as they grow, and can leave their old copies behind, which
/// `secure_delete` does not zero.
#[tokio::test]
async fn copies_of_rows_that_moved_between_pages_are_erased() {
    let tmp = TempDir::new().unwrap();
    let pool = database(tmp.path()).await;
    let run = |sql: &'static str, first: String, second: String| {
        let pool = pool.clone();
        async move { sqlx::query(sql).bind(first).bind(second).execute(&pool).await.unwrap() }
    };
    let key = |i: usize| format!("key-{i:03}");
    let value = |round: usize, i: usize| format!("Q{round}-{i}Z{}", "h".repeat(900));
    sqlx::query("DELETE FROM settings").execute(&pool).await.unwrap();
    // Rows that grow and are replaced, with another one after them. These sizes leave a copy behind
    for i in 0..24 {
        run("INSERT INTO settings VALUES (?, ?)", key(i), value(0, i)).await;
    }
    run("INSERT INTO settings VALUES (?, ?)", "z".to_string(), "1".to_string()).await;
    for round in 1..=3 {
        for i in 0..24 {
            let extra = "h".repeat((i * 701 + round * 101) % 2000);
            for new in [value(round - 1, i) + &extra, value(round, i)] {
                run("UPDATE settings SET value = ? WHERE key = ?", new, key(i)).await;
            }
        }
    }
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&pool).await.unwrap();
    let replaced: Vec<String> =
        (0..3).flat_map(|round| (0..24).map(move |i| format!("Q{round}-{i}Z"))).collect();
    // Or the test would prove nothing
    assert!(replaced.iter().any(|old| files_have(tmp.path(), old)), "no copy was left");

    // Any change of a secret
    save(&SettingsRepositoryImpl::new(pool.clone()), None).await;

    assert_erased(tmp.path(), &replaced);
}

#[tokio::test]
async fn writing_the_tables_again_keeps_what_belongs_to_the_users() {
    let tmp = TempDir::new().unwrap();
    let pool = database(tmp.path()).await;
    let users = UserRepositoryImpl::new(pool.clone());
    let ai = UserAiSettingsRepositoryImpl::new(pool.clone());
    let mut someone = users.create(&user("someone", "a-hash")).await.unwrap();
    users.create(&user("another", "another-hash")).await.unwrap();
    ai.save("someone", &ai_with_key("a-key")).await.unwrap();
    sqlx::query(
        "INSERT INTO api_tokens (id, user_id, name, token_prefix, token_hash, created_at)
         VALUES ('t', 'someone', 'a token', 'rcp_', 'a-token-hash', '')",
    )
    .execute(&pool)
    .await
    .unwrap();

    someone.password_hash = "a-new-hash".to_string();
    users.update(&someone).await.unwrap();

    assert_eq!(users.find_by_id("someone").await.unwrap().unwrap().password_hash, "a-new-hash");
    assert_eq!(users.find_by_id("another").await.unwrap().unwrap().password_hash, "another-hash");
    let kept = ai.get("someone").await.unwrap().unwrap();
    assert_eq!(kept.provider_keys_raw.get(&AiProviderId::Opencode).unwrap(), "a-key");
    let tokens: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM api_tokens").fetch_one(&pool).await.unwrap();
    assert_eq!(tokens, 1);
}

async fn wait_until_erased(dir: &Path, secret: &str) {
    for _ in 0..1000 {
        if !files_have(dir, secret) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it is still in the files");
}

#[tokio::test]
async fn a_secret_is_erased_once_the_reader_that_was_open_ends() {
    let tmp = TempDir::new().unwrap();
    let pool = database(tmp.path()).await;
    let repo = SettingsRepositoryImpl::new(pool.clone());
    let first = secrets("first");
    save(&repo, Some(&first)).await;

    let mut reader = pool.begin().await.unwrap();
    sqlx::query("SELECT COUNT(*) FROM settings").fetch_one(&mut *reader).await.unwrap();
    // The change does not wait for the reader, which can take any time
    tokio::time::timeout(Duration::from_secs(5), save(&repo, None))
        .await
        .expect("the change waited for the reader");
    assert!(files_have(tmp.path(), &first[1]), "the reader did not hold back the erasure");

    reader.commit().await.unwrap();
    for secret in &first {
        wait_until_erased(tmp.path(), secret).await;
    }
}

#[tokio::test]
async fn changes_during_a_long_reader_share_one_retry() {
    let tmp = TempDir::new().unwrap();
    let pool = database(tmp.path()).await;
    let repo = SettingsRepositoryImpl::new(pool.clone());
    let rounds: Vec<Vec<String>> = (0..6).map(|i| secrets(&format!("round-{i}"))).collect();
    save(&repo, Some(&rounds[0])).await;
    let mut reader = pool.begin().await.unwrap();
    sqlx::query("SELECT COUNT(*) FROM settings").fetch_one(&mut *reader).await.unwrap();

    save(&repo, Some(&rounds[1])).await;
    let tasks = || tokio::runtime::Handle::current().metrics().num_alive_tasks();
    let with_one_retry = tasks();
    for round in &rounds[2..] {
        save(&repo, Some(round)).await;
    }
    save(&repo, None).await;
    assert_eq!(tasks(), with_one_retry, "each change started its own retry");
    assert!(files_have(tmp.path(), &rounds[5][1]), "the reader did not hold back the erasure");

    // The shared retry erases what every change left
    reader.commit().await.unwrap();
    for secret in rounds.iter().flatten() {
        wait_until_erased(tmp.path(), secret).await;
    }
    // And the next change that has to wait gets another one
    let last = secrets("last");
    save(&repo, Some(&last)).await;
    let mut reader = pool.begin().await.unwrap();
    sqlx::query("SELECT COUNT(*) FROM settings").fetch_one(&mut *reader).await.unwrap();
    save(&repo, None).await;
    reader.commit().await.unwrap();
    for secret in &last {
        wait_until_erased(tmp.path(), secret).await;
    }
}

#[tokio::test]
async fn a_change_that_is_cancelled_halfway_still_erases() {
    let tmp = TempDir::new().unwrap();
    let pool = database(tmp.path()).await;
    let repo = SettingsRepositoryImpl::new(pool.clone());
    let first = secrets("first");
    save(&repo, Some(&first)).await;

    let change = SecretChange::begin(&pool);
    sqlx::query("DELETE FROM settings WHERE key = 'github_token'").execute(&pool).await.unwrap();
    drop(change);

    wait_until_erased(tmp.path(), &first[1]).await;
}

/// A pool as the versions before `secure_delete` had it.
async fn earlier_version(dir: &Path) -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .filename(dir.join("test.db"))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_millis(100));
    let pool = SqlitePoolOptions::new().connect_with(options).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

/// Stores a text and removes it, in a table that only `VACUUM` writes again.
async fn leave_behind(pool: &SqlitePool, secret: &str) {
    sqlx::query("INSERT INTO console_aux_files VALUES ('a-console', 'ok', ?, '')")
        .bind(secret)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM console_aux_files").execute(pool).await.unwrap();
}

#[tokio::test]
async fn an_existing_database_is_cleaned_only_once() {
    let tmp = TempDir::new().unwrap();
    let old = earlier_version(tmp.path()).await;
    leave_behind(&old, "secret-from-before-0123456789").await;
    old.close().await;
    assert!(files_have(tmp.path(), "secret-from-before-0123456789"));

    database(tmp.path()).await.close().await;

    assert!(!files_have(tmp.path(), "secret-from-before-0123456789"));
    // The next start does not rewrite the database again
    let old = earlier_version(tmp.path()).await;
    leave_behind(&old, "secret-from-later-0123456789").await;
    old.close().await;
    database(tmp.path()).await.close().await;
    assert!(files_have(tmp.path(), "secret-from-later-0123456789"));
}

#[tokio::test]
async fn a_cleaning_that_fails_is_tried_again() {
    let tmp = TempDir::new().unwrap();
    let pool = earlier_version(tmp.path()).await;
    leave_behind(&pool, "secret-from-before-0123456789").await;
    let mut writer = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("UPDATE settings SET value = value").execute(&mut *writer).await.unwrap();

    clean_once(&pool).await;

    assert!(files_have(tmp.path(), "secret-from-before-0123456789"));
    writer.commit().await.unwrap();
    clean_once(&pool).await;
    assert!(!files_have(tmp.path(), "secret-from-before-0123456789"));
}
