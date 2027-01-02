//! Typed credentials of the cloud providers: connections stored by earlier versions, providers
//! without OAuth, and secrets that must not leave the server.

#[allow(dead_code)]
mod fakes;

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, Request, StatusCode, Uri};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_oauth_mode::CloudOAuthMode;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::cloud::cloud_oauth_provider::OAuthTokens;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::google_drive_provider::GoogleDriveProvider;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::secret::Secret;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tower::ServiceExt;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::sample_game::sample_game;

const PASSWORD: &str = "SamplePassword123!";
const CLIENT_ID: &str = "own-client.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "GOCSPX-own-secret";
const REFRESH_TOKEN: &str = "1//0g-stored-refresh-token";
const ZIP_PASSWORD: &str = "StoredZip99!";
const BUILD: &[u8] = b"synthetic build";

/// What Google and the broker received, as `path body`.
type Received = Arc<Mutex<Vec<String>>>;

/// Local stand-in for Google Drive and for the OAuth broker. The token endpoints under `/refuse`
/// reject every request, and their answer repeats it.
async fn spawn_google() -> (String, Received) {
    async fn token(State(received): State<Received>, body: String) -> Json<Value> {
        received.lock().unwrap().push(format!("token {body}"));
        Json(json!({ "access_token": "ya29.sample", "expires_in": 3600 }))
    }
    async fn refuse(body: String) -> (StatusCode, String) {
        (StatusCode::BAD_REQUEST, format!("invalid_grant: {body}"))
    }
    async fn start_upload(
        State(received): State<Received>,
        headers: HeaderMap,
        body: String,
    ) -> (HeaderMap, String) {
        received.lock().unwrap().push(format!("upload {body}"));
        let host = headers["host"].to_str().unwrap();
        let mut answer = HeaderMap::new();
        answer.insert("location", format!("http://{host}/session").parse().unwrap());
        (answer, String::new())
    }
    async fn file(Path(id): Path<String>, uri: Uri, headers: HeaderMap) -> (StatusCode, Vec<u8>) {
        let is_known = id == "build-1" && headers["authorization"] == "Bearer ya29.sample";
        if !is_known {
            return (StatusCode::NOT_FOUND, vec![]);
        }
        if uri.query().is_some_and(|query| query.contains("alt=media")) {
            return (StatusCode::OK, BUILD.to_vec());
        }
        let description = json!({ "size": BUILD.len().to_string(), "md5Checksum": "sample" });
        (StatusCode::OK, description.to_string().into_bytes())
    }
    async fn copy(State(received): State<Received>, body: String) -> Json<Value> {
        received.lock().unwrap().push(format!("copy {body}"));
        Json(json!({ "id": "copy-1", "name": "build.zip", "size": "15" }))
    }
    let received = Received::default();
    let about = json!({ "user": { "emailAddress": "gamer@example.com" } });
    let app = Router::new()
        .route("/token", post(token))
        .route("/broker/google/refresh", post(token))
        .route("/refuse/token", post(refuse))
        .route("/refuse/google/refresh", post(refuse))
        .route("/refuse/google/redeem", post(refuse))
        .route("/drive/about", get(|| async { Json(about) }))
        .route("/drive/files", post(|| async { Json(json!({ "id": "folder-new" })) }))
        .route("/drive/files/{id}", get(file))
        .route("/drive/files/{id}/copy", post(copy))
        .route("/upload/files", post(start_upload))
        .route("/session", put(|| async { Json(json!({ "id": "rom-1", "name": "rom.zip" })) }))
        .with_state(Arc::clone(&received));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, received)
}

fn google_drive(url: &str, token_path: &str) -> Arc<dyn CloudStorageProvider> {
    Arc::new(GoogleDriveProvider::with_endpoints(
        format!("{url}/auth"),
        format!("{url}{token_path}"),
        format!("{url}/drive"),
        format!("{url}/upload"),
    ))
}

struct Server {
    app: Router,
    state: AppState,
    pool: SqlitePool,
    admin: String,
    _tmp: TempDir,
}

impl Server {
    async fn new(
        rows: &[(&str, &str)],
        provider: Arc<dyn CloudStorageProvider>,
        broker_url: Option<String>,
    ) -> Self {
        let tmp = TempDir::new().unwrap();
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap());
        let pool = init_database(&config.db_path()).await.unwrap();
        for (key, value) in rows {
            sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?)")
                .bind(key)
                .bind(value)
                .execute(&pool)
                .await
                .unwrap();
        }
        let state = AppState::from_parts_with_cloud(
            config,
            Arc::new(UserRepositoryImpl::new(pool.clone())),
            Arc::new(GameRepositoryImpl::new(pool.clone())),
            Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
            Arc::new(SettingsRepositoryImpl::new(pool.clone())),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(CloudStorageRegistry::with_providers_and_broker(vec![provider], broker_url)),
            Arc::new(FakeAiProvider::not_found()),
            Arc::new(FakeBuildRunner::succeeding()),
        );
        let app = build_router(state.clone());
        let mut server = Self { app, state, pool, admin: String::new(), _tmp: tmp };
        let admin = json!({ "username": "admin", "password": PASSWORD });
        let (_, body) = server.send(Method::POST, "/api/v1/auth/setup", admin).await;
        server.admin = json_of(&body)["token"].as_str().unwrap().to_string();
        server
    }

    async fn send(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Vec<u8>) {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json");
        if !self.admin.is_empty() {
            request = request.header("authorization", format!("Bearer {}", self.admin));
        }
        let request = request.body(Body::from(body)).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        (status, response.into_body().collect().await.unwrap().to_bytes().to_vec())
    }

    async fn stored_settings(&self) -> Vec<(String, String)> {
        sqlx::query("SELECT key, value FROM settings ORDER BY key")
            .fetch_all(&self.pool)
            .await
            .unwrap()
            .iter()
            .map(|row| (row.get("key"), row.get("value")))
            .collect()
    }
}

fn json_of(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or(Value::Null)
}

/// The `cloud` object that the version before the typed credentials wrote in `app_settings`.
fn stored_cloud(oauth_mode: &str) -> Value {
    let is_custom = oauth_mode == "custom";
    json!({
        "storage_backend": "cloud", "active_provider": "google_drive", "oauth_mode": oauth_mode,
        "connected": true, "account_email": "gamer@example.com",
        "client_id": is_custom.then_some(CLIENT_ID),
        "client_secret_set": is_custom,
        "client_secret_masked": is_custom.then_some("GOCSPX-o••••cret"),
        "refresh_token_set": true, "zip_password_set": true,
        "zip_password_masked": "StoredZi••••p99!",
        "roms_folder_id": "folder-chosen-roms", "roms_folder_name": "My games/roms",
        "builds_folder_id": "folder-chosen-builds", "builds_folder_name": "Recompilerr/builds",
        "exports_folder_id": "folder-chosen-exports",
        "exports_folder_name": "Recompilerr/downloads"
    })
}

/// The same as this version shows and writes it.
fn current_cloud(oauth_mode: &str) -> Value {
    let mut cloud = stored_cloud(oauth_mode);
    for key in ["client_secret_masked", "zip_password_masked"] {
        if !cloud[key].is_null() {
            cloud[key] = json!("••••••••");
        }
    }
    cloud
}

fn stored_rows(oauth_mode: &str) -> Vec<(&'static str, String)> {
    let settings = json!({
        "opencode_connected": false, "opencode_model": "opencode/big-pickle",
        "opencode_fallback_model": "auto", "cpu_assigned": 1, "concurrency": 1,
        "check_frequency": "weekly", "auto_recompile": false, "retention": "last2",
        "quiet_enabled": false, "quiet_rules": [],
        "target_os": { "windows": true, "linux": false, "steamdeck": false, "macos": false },
        "ai_config_mode": "global", "cloud": stored_cloud(oauth_mode),
        "api_auth_required": true, "api_unauthenticated_admin_user_id": null
    });
    let mut rows = vec![("app_settings", settings.to_string())];
    if oauth_mode == "custom" {
        rows.push(("cloud_client_secret", CLIENT_SECRET.to_string()));
    }
    rows.push(("cloud_refresh_token", REFRESH_TOKEN.to_string()));
    rows.push(("cloud_zip_password", ZIP_PASSWORD.to_string()));
    rows
}

/// An upgrade keeps the connection, its folders and its files, and a downgrade finds what it wrote.
#[tokio::test]
async fn test_a_connection_of_an_earlier_version_keeps_working() {
    for mode in ["custom", "broker"] {
        let (url, received) = spawn_google().await;
        let rows = stored_rows(mode);
        let borrowed: Vec<_> = rows.iter().map(|(key, value)| (*key, value.as_str())).collect();
        let broker = Some(format!("{url}/broker"));
        let server = Server::new(&borrowed, google_drive(&url, "/token"), broker).await;

        let mut game = sample_game("old");
        game.rom_path = Some("cloud://google_drive/rom-1".to_string());
        server.state.game_repo.upsert(&game).await.unwrap();
        // `gdrive` is another name that the references accept
        for (id, uri, is_current) in [
            ("art-1", "cloud://google_drive/build-1", true),
            ("art-2", "cloud://gdrive/build-1", false),
        ] {
            let artifact = BuildArtifact {
                id: id.to_string(),
                game_id: "old".to_string(),
                version: "v1".to_string(),
                commit_hash: "abc1234".to_string(),
                target_os: TargetOs::Windows,
                gpu_vendor: None,
                file_name: "build.zip".to_string(),
                file_path: uri.to_string(),
                size_bytes: BUILD.len() as u64,
                sha256: "00".to_string(),
                is_current,
                created_at: game.created_at.clone(),
                encrypted: false,
                repo_name: None,
                repo_url: None,
            };
            server.state.artifact_repo.insert_raw(&artifact).await.unwrap();
        }

        for id in ["art-1", "art-2"] {
            let uri = format!("/api/v1/games/old/download?artifact_id={id}");
            let (status, body) = server.send(Method::GET, &uri, Value::Null).await;
            assert_eq!((status, body.as_slice()), (StatusCode::OK, BUILD), "{mode} {id}");
        }
        let (_, body) = server.send(Method::POST, "/api/v1/cloud/test", Value::Null).await;
        assert_eq!(json_of(&body)["ok"], true, "{mode}");
        let export = "/api/v1/games/old/export-cloud";
        let (status, _) = server.send(Method::POST, export, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{mode}");

        // One sign-in with what was stored, and the folder that was chosen
        let received = received.lock().unwrap().clone();
        assert_eq!(received.len(), 2, "{received:?}");
        let sign_in = if mode == "custom" {
            format!(
                "token client_id={CLIENT_ID}&client_secret={CLIENT_SECRET}\
                 &refresh_token=1%2F%2F0g-stored-refresh-token&grant_type=refresh_token"
            )
        } else {
            format!(r#"token {{"refresh_token":"{REFRESH_TOKEN}"}}"#)
        };
        assert_eq!(received[0], sign_in);
        assert!(received[1].starts_with("copy ") && received[1].contains("folder-chosen-exports"));

        // Every setting is written again
        let change = json!({ "concurrency": 2 });
        let (status, body) = server.send(Method::PUT, "/api/v1/settings", change).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&body)["cloud"], current_cloud(mode));
        let body = String::from_utf8(body).unwrap();
        for secret in [CLIENT_SECRET, REFRESH_TOKEN, ZIP_PASSWORD] {
            assert!(!body.contains(secret), "{mode}");
        }
        let stored = server.stored_settings().await;
        let settings: Value = serde_json::from_str(&stored[0].1).unwrap();
        assert_eq!(settings["cloud"], current_cloud(mode));
        let secrets: Vec<_> = stored[1..].iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        assert_eq!(secrets, rows[1..]);
    }
}

/// A client may send back everything that it was shown, also by an earlier version.
#[tokio::test]
async fn test_the_labels_of_saved_secrets_are_never_saved() {
    let (url, _) = spawn_google().await;
    let server = Server::new(&[], google_drive(&url, "/token"), None).await;
    let key = "sample_key_0123456789";
    let secrets = |value: &str| {
        json!({
            "opencode_token": value, "ai_api_key": value, "github_token": value,
            "cloud_client_secret": value, "cloud_zip_password": value
        })
    };
    let settings = "/api/v1/settings";
    let mut change = secrets(key);
    change["ai_config_mode"] = json!("per_user");
    let (status, body) = server.send(Method::PUT, settings, change).await;
    assert_eq!(status, StatusCode::OK);
    let shown = json_of(&body);
    assert_eq!(shown["cloud"]["zip_password_masked"], "••••••••");
    for text in [
        &shown["opencode_token_masked"],
        &shown["ai"]["api_key_masked"],
        &shown["github_token_masked"],
        &shown["cloud"]["client_secret_masked"],
    ] {
        assert_eq!(text, "••••••••6789");
    }
    let own_key = json!({ "api_key": key });
    let (status, _) = server.send(Method::PUT, "/api/v1/me/ai", own_key).await;
    assert_eq!(status, StatusCode::OK);

    for label in ["••••••••", "••••••••6789", "sample_k••••6789"] {
        for (method, uri, body) in [
            (Method::PUT, settings, secrets(label)),
            (Method::POST, "/api/v1/settings/test-opencode", json!({ "token": label })),
            (Method::POST, "/api/v1/settings/ai/test", json!({ "api_key": label, "persist": true })),
            (Method::PUT, "/api/v1/me/ai", json!({ "api_key": label })),
            (Method::POST, "/api/v1/me/ai/test", json!({ "api_key": label, "persist": true })),
            (
                Method::POST,
                "/api/v1/cloud/oauth/start",
                json!({ "client_id": CLIENT_ID, "client_secret": label }),
            ),
        ] {
            let (status, body) = server.send(method, uri, body).await;
            assert_eq!(status, StatusCode::OK, "{uri}: {}", json_of(&body));
        }
        let saved = server.state.settings_repo.get_settings().await.unwrap();
        for value in [
            saved.opencode_token_raw,
            saved.ai.api_key_raw,
            saved.github_token_raw,
            saved.cloud.client_secret_raw,
            saved.cloud.zip_password_raw,
        ] {
            assert_eq!(value.as_deref(), Some(key), "{label}");
        }
        let users = server.state.user_repo.list().await.unwrap();
        let own = server.state.user_ai_repo.get(&users[0].id).await.unwrap().unwrap();
        assert_eq!(own.api_key_raw.as_deref(), Some(key), "{label}");
    }

    // An empty value still removes the saved one
    let (_, body) = server.send(Method::PUT, settings, secrets("")).await;
    let shown = json_of(&body);
    assert_eq!(shown["github_token_set"], false);
    assert_eq!(shown["cloud"]["zip_password_set"], false);
}

/// `CloudFolder::publish` creates the folder once and then uses its ID.
#[tokio::test]
async fn test_publish_uploads_to_the_chosen_folder() {
    use recompilerr_server::engine::storage::cloud_folder::CloudFolder;

    let (url, received) = spawn_google().await;
    let rows = stored_rows("custom");
    let borrowed: Vec<_> = rows.iter().map(|(key, value)| (*key, value.as_str())).collect();
    let drive = google_drive(&url, "/token");
    let server = Server::new(&borrowed, Arc::clone(&drive), None).await;
    let repo = server.state.settings_repo.as_ref();
    let file = server.state.config.data_dir.join("rom.zip");
    std::fs::write(&file, b"synthetic rom").unwrap();

    for (renamed, folder) in [(false, "folder-chosen-roms"), (true, "folder-new")] {
        if renamed {
            repo.update_settings(&mut |settings| {
                settings.cloud.roms_folder_id = None;
                settings.cloud.roms_folder_name = "Other".to_string();
                true
            })
            .await
            .unwrap();
        }
        let cloud = repo.get_settings().await.unwrap().cloud;
        let creds = server.state.cloud_registry.credentials_for(&cloud).unwrap();
        let uploaded = CloudFolder::Roms
            .publish(drive.as_ref(), &creds, &cloud, repo, &file, "rom.zip")
            .await
            .unwrap();
        assert_eq!(uploaded.file_id, "rom-1");
        let last = received.lock().unwrap().last().unwrap().clone();
        assert!(last.starts_with("upload ") && last.contains(folder), "{last}");
        let stored = repo.get_settings().await.unwrap().cloud;
        assert_eq!(stored.roms_folder_id.as_deref(), Some(folder));
    }
    // The HTTP client cut an upload that did not move for 30 seconds, also with a server that is alive
    #[cfg(target_os = "linux")]
    {
        let limits = fakes::send_limits::send_limits_to(&url);
        assert!(!limits.is_empty() && limits.iter().all(|limit| limit.as_secs() == 300), "{limits:?}");
    }
}

#[tokio::test]
async fn test_a_provider_without_oauth_answers_with_a_clear_error() {
    let drive = Arc::new(FakeCloudStorageProvider::without_oauth());
    let broker = Some("https://broker.example.com".to_string());
    let server = Server::new(&[], drive, broker).await;
    let connected = AppSettings {
        cloud: CloudConfig {
            connected: true,
            refresh_token_raw: Some(REFRESH_TOKEN.to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    server.state.settings_repo.save_settings(&connected).await.unwrap();
    let before = server.stored_settings().await;

    let custom = json!({ "client_id": "new-client", "client_secret": "new-client-secret" });
    for (action, body, code) in [
        ("oauth/start", custom, "cloud_provider_error"),
        ("oauth/start", json!({ "mode": "broker" }), "cloud_provider_error"),
        ("oauth/exchange", json!({ "code": "4/sample" }), "cloud_provider_error"),
        ("oauth/exchange", json!({ "handoff_token": "rcb1.fake.x" }), "cloud_provider_error"),
        ("picker-session", json!({}), "cloud_picker_unavailable"),
    ] {
        let uri = format!("/api/v1/cloud/{action}");
        let (status, answer) = server.send(Method::POST, &uri, body).await;
        let answer = json_of(&answer);
        assert_eq!(status, StatusCode::BAD_REQUEST, "{action}: {answer}");
        assert_eq!(answer["code"], code, "{action}");
        assert!(answer["error"].as_str().unwrap().starts_with("Google Drive does not"), "{answer}");
    }
    let mut after = server.stored_settings().await;
    // The order of a map of `ai` changes each time
    let cloud_of = |rows: &[(String, String)]| {
        serde_json::from_str::<Value>(&rows[0].1).unwrap()["cloud"].clone()
    };
    assert_eq!(cloud_of(&after), cloud_of(&before));
    assert_eq!(after.split_off(1), before[1..]);
}

#[test]
fn test_a_provider_that_is_not_enabled_has_no_credentials() {
    let cloud = CloudConfig {
        active_provider: CloudProviderId::Dropbox,
        client_id: Some(CLIENT_ID.to_string()),
        client_secret_raw: Some(CLIENT_SECRET.to_string()),
        refresh_token_raw: Some(REFRESH_TOKEN.to_string()),
        ..Default::default()
    };
    let err = CloudStorageRegistry::new_default().credentials_for(&cloud).unwrap_err();
    assert_eq!(err.code, ErrorCode::CloudProviderNotEnabled);
    assert_eq!(err.message, "Dropbox is not enabled yet");
}

#[test]
fn test_debug_output_has_no_secrets() {
    let mut cloud = CloudConfig {
        client_id: Some(CLIENT_ID.to_string()),
        client_secret_raw: Some(CLIENT_SECRET.to_string()),
        refresh_token_raw: Some(REFRESH_TOKEN.to_string()),
        zip_password_raw: Some(ZIP_PASSWORD.to_string()),
        ..Default::default()
    };
    let settings = AppSettings { cloud: cloud.clone(), ..Default::default() };
    let registry = CloudStorageRegistry::with_providers_and_broker(
        vec![],
        Some("https://broker.example.com".to_string()),
    );
    let custom = registry.credentials_for(&cloud).unwrap();
    cloud.oauth_mode = CloudOAuthMode::Broker;
    let broker = registry.credentials_for(&cloud).unwrap();
    let tokens = OAuthTokens {
        access_token: Secret::new(CLIENT_SECRET),
        refresh_token: Some(Secret::new(REFRESH_TOKEN)),
        expires_in_secs: 3600,
    };
    let text = format!("{cloud:?} {settings:?} {custom:?} {broker:?} {tokens:?}");
    for secret in [CLIENT_SECRET, REFRESH_TOKEN, ZIP_PASSWORD] {
        assert!(!text.contains(secret), "{text}");
    }
    assert!(text.contains(CLIENT_ID) && text.contains("[REDACTED]"));
}

/// The text of these errors reaches the clients and the log of a job.
#[tokio::test]
async fn test_a_rejected_sign_in_does_not_repeat_the_secrets() {
    let (url, _) = spawn_google().await;
    let drive = google_drive(&url, "/refuse/token");
    let refusing_broker = format!("{url}/refuse");
    let registry = CloudStorageRegistry::with_providers_and_broker(
        vec![Arc::clone(&drive)],
        Some(refusing_broker.clone()),
    );
    let mut cloud = CloudConfig {
        client_id: Some(CLIENT_ID.to_string()),
        client_secret_raw: Some(CLIENT_SECRET.to_string()),
        // Without characters that the form encodes
        refresh_token_raw: Some("stored-refresh-token".to_string()),
        ..Default::default()
    };
    let mut errors = Vec::new();
    for mode in [CloudOAuthMode::Custom, CloudOAuthMode::Broker] {
        cloud.oauth_mode = mode;
        let creds = registry.credentials_for(&cloud).unwrap();
        errors.push(drive.test_connection(&creds).await.unwrap_err().message);
    }
    let oauth = drive.oauth().unwrap();
    let code = oauth.exchange_auth_code(CLIENT_ID, CLIENT_SECRET, "sample-code", "http://localhost");
    errors.push(code.await.unwrap_err());
    errors.push(oauth.redeem_broker_handoff(&refusing_broker, "rcb1.sample").await.unwrap_err());
    for error in errors {
        assert!(error.contains("invalid_grant") && error.contains("[REDACTED]"), "{error}");
        for secret in [CLIENT_SECRET, "stored-refresh-token", "sample-code", "rcb1.sample"] {
            assert!(!error.contains(secret), "{error}");
        }
    }
}

/// Whoever has the address of an upload session can write to it without signing in.
#[tokio::test]
async fn test_a_failed_chunk_does_not_show_the_address_of_the_upload_session() {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let session = format!("http://{}/session?upload_id=sample-session", closed.local_addr().unwrap());
    drop(closed);
    let app = Router::new()
        .route("/token", post(|| async { Json(json!({ "access_token": "ya29.sample" })) }))
        .route("/upload/files", post(|| async move { [("location", session)] }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });

    let cloud = CloudConfig {
        client_id: Some(CLIENT_ID.to_string()),
        client_secret_raw: Some(CLIENT_SECRET.to_string()),
        refresh_token_raw: Some(REFRESH_TOKEN.to_string()),
        ..Default::default()
    };
    let drive = google_drive(&url, "/token");
    let creds = CloudStorageRegistry::with_providers_and_broker(vec![Arc::clone(&drive)], None)
        .credentials_for(&cloud)
        .unwrap();
    let mut file = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut file, b"synthetic rom").unwrap();
    let error = drive.upload_file_streaming(&creds, file.path(), "rom.zip", "roms").await;
    let error = error.unwrap_err().message;
    assert!(error.contains("failed to upload chunk bytes 0-12/13"), "{error}");
    for part in ["http", "session", "upload_id"] {
        assert!(!error.contains(part), "{error}");
    }
}
