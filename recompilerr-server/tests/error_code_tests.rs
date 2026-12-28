//! Every error has the code that clients translate, its values, and an English text.

#[allow(dead_code)]
mod fakes;

use std::collections::HashSet;
use std::io::{Cursor, Write};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::response::IntoResponse;
use axum::Router;
use http_body_util::BodyExt;
use recompilerr_server::api::error::ApiError;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::coded_error::CodedError;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::repo_error::RepoError;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::{AesMode, ZipWriter};

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::sample_game::sample_game;

const PASSWORD: &str = "SamplePassword123!";
const ZIP_PASSWORD: &str = "SampleZip99!";
const BOUNDARY: &str = "sample-boundary";

struct Server {
    app: Router,
    state: AppState,
    drive: Arc<FakeCloudStorageProvider>,
    admin: String,
    /// Description of `ErrorCode` in the OpenAPI schema
    documented: String,
    codes: HashSet<String>,
    tmp: TempDir,
}

impl Server {
    /// With an administrator, a local game called `game` and a cloud provider that is not connected.
    async fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap());
        let pool = init_database(&config.db_path()).await.unwrap();
        let drive = Arc::new(FakeCloudStorageProvider::new());
        let state = AppState::from_parts_with_cloud(
            config,
            Arc::new(UserRepositoryImpl::new(pool.clone())),
            Arc::new(GameRepositoryImpl::new(pool.clone())),
            Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
            Arc::new(SettingsRepositoryImpl::new(pool)),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(CloudStorageRegistry::with_providers(vec![
                Arc::clone(&drive) as Arc<dyn CloudStorageProvider>
            ])),
            Arc::new(FakeAiProvider::not_found()),
            Arc::new(FakeBuildRunner::succeeding()),
        );
        state.game_repo.upsert(&sample_game("game")).await.unwrap();
        let mut server = Self {
            app: build_router(state.clone()),
            state,
            drive,
            admin: String::new(),
            documented: String::new(),
            codes: HashSet::new(),
            tmp,
        };
        let setup = json!({ "username": "admin", "password": PASSWORD });
        let (_, body) = server.send(Method::POST, "/api/v1/auth/setup", setup).await;
        server.admin = body["token"].as_str().unwrap().to_string();
        let (_, openapi) = server.send(Method::GET, "/api/v1/openapi.json", Value::Null).await;
        let schema = &openapi["components"]["schemas"]["ErrorCode"];
        server.documented = schema["description"].as_str().unwrap().to_string();
        let codes = schema["enum"].as_array().unwrap();
        server.codes = codes.iter().map(|c| c.as_str().unwrap().to_string()).collect();
        server
    }

    async fn cloud_mode(&self, zip_password: Option<&str>) {
        let cloud = CloudConfig {
            storage_backend: StorageBackendMode::Cloud,
            connected: true,
            client_id: Some("fake-client-id".to_string()),
            client_secret_raw: Some("fake-secret".to_string()),
            refresh_token_raw: Some("fake-refresh".to_string()),
            zip_password_raw: zip_password.map(String::from),
            ..Default::default()
        };
        let settings = AppSettings { cloud, ..Default::default() };
        self.state.settings_repo.save_settings(&settings).await.unwrap();
    }

    async fn raw(&self, token: &str, method: Method, uri: &str, content_type: &str, body: Vec<u8>) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", content_type);
        if !token.is_empty() {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let request = request.body(Body::from(body)).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn send(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let bytes = if body.is_null() { vec![] } else { body.to_string().into_bytes() };
        self.raw(&self.admin, method, uri, "application/json", bytes).await
    }

    async fn send_file(&self, uri: &str, name: &str, data: &[u8]) -> (StatusCode, Value) {
        let mut body = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
        self.raw(&self.admin, Method::POST, uri, &content_type, body).await
    }

    /// Sends a whole ROM and completes the upload.
    async fn upload(&self, rom: Vec<u8>) -> (StatusCode, Value) {
        self.upload_for("switch", rom).await
    }

    async fn upload_for(&self, console: &str, rom: Vec<u8>) -> (StatusCode, Value) {
        let body = json!({
            "file_name": "sample.zip", "total_bytes": rom.len(), "console_id": console,
            "game_name": "Sample", "auto_recompile": false,
        });
        let (_, session) = self.send(Method::POST, "/api/v1/uploads", body).await;
        let uri = format!("/api/v1/uploads/{}", session["id"].as_str().unwrap());
        let binary = "application/octet-stream";
        let (status, _) = self.raw(&self.admin, Method::PATCH, &uri, binary, rom).await;
        assert_eq!(status, StatusCode::OK);
        self.send(Method::POST, &format!("{uri}/complete"), Value::Null).await
    }

    /// Checks an error, and that the OpenAPI schema documents its code and the values it carries.
    fn check(&self, reply: (StatusCode, Value), status: u16, code: &str, params: Value) {
        let (got, body) = reply;
        assert_eq!((got.as_u16(), body["code"].as_str()), (status, Some(code)), "{body}");
        assert_eq!(body["params"], params, "{body}");
        assert!(!body["error"].as_str().unwrap().is_empty(), "{code}");
        assert!(self.codes.contains(code), "{code} is not in the schema");
        let quoted = format!("`{code}`");
        let documented = self.documented.lines().find(|line| line.contains(&quoted)).unwrap_or("");
        for name in params.as_object().into_iter().flat_map(|p| p.keys()) {
            assert!(documented.contains(&format!("`{name}`")), "{code}: {name} is not documented");
        }
    }
}

fn sample_zip(password: Option<&str>) -> Vec<u8> {
    zip_with("0100000000010000/exefs/main.nso", password)
}

fn zip_with(name: &str, password: Option<&str>) -> Vec<u8> {
    let mut options = SimpleFileOptions::default();
    if let Some(password) = password {
        options = options.with_aes_encryption(AesMode::Aes256, password);
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(name, options).unwrap();
    zip.write_all(b"synthetic test data").unwrap();
    zip.finish().unwrap().into_inner()
}

#[tokio::test]
async fn test_accounts_and_session() {
    use Method as M;
    let server = Server::new().await;
    let user = |name: &str, password: &str| json!({
        "username": name, "display_name": "", "password": password, "role": "USER",
    });
    let (status, player) =
        server.send(M::POST, "/api/v1/users", user("player", PASSWORD)).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, me) = server.send(M::GET, "/api/v1/auth/me", Value::Null).await;
    let own = format!("/api/v1/users/{}", me["id"].as_str().unwrap());
    let min = |n: u64| json!({ "min": n });
    let none = Value::Null;

    for (method, uri, body, status, code, params) in [
        (M::POST, "/api/v1/auth/setup", json!({ "username": "x", "password": "" }), 409, "setup_already_done", none.clone()),
        (M::POST, "/api/v1/users", user("ab", PASSWORD), 400, "username_too_short", min(3)),
        (M::POST, "/api/v1/users", user("other", "short"), 400, "password_too_short", min(8)),
        (M::POST, "/api/v1/users", user("player", PASSWORD), 409, "username_taken", json!({ "username": "player" })),
        (M::PATCH, "/api/v1/users/unknown", json!({}), 404, "user_not_found", none.clone()),
        (M::PATCH, &own, json!({ "role": "USER" }), 400, "cannot_demote_self", none.clone()),
        (M::PATCH, &own, json!({ "active": false }), 400, "cannot_disable_self", none.clone()),
        (M::DELETE, &own, Value::Null, 400, "cannot_delete_self", none.clone()),
        (
            M::POST,
            "/api/v1/auth/change-password",
            json!({ "current_password": "wrong", "new_password": PASSWORD }),
            401,
            "current_password_incorrect",
            none.clone(),
        ),
    ] {
        server.check(server.send(method, uri, body).await, status, code, params);
    }

    let as_token = |token: String, uri: &'static str| {
        let server = &server;
        async move { server.raw(&token, M::GET, uri, "application/json", vec![]).await }
    };
    server.check(as_token(String::new(), "/api/v1/games").await, 401, "session_missing", none.clone());
    server.check(as_token("bad".into(), "/api/v1/games").await, 401, "session_invalid", none.clone());

    let login = |password: &str| json!({ "username": "player", "password": password });
    let uri = "/api/v1/auth/login";
    server.check(server.send(M::POST, uri, login("wrong")).await, 401, "invalid_credentials", none.clone());
    let (_, session) = server.send(M::POST, uri, login(PASSWORD)).await;
    let player_token = session["token"].as_str().unwrap().to_string();
    server.check(as_token(player_token.clone(), "/api/v1/users").await, 403, "admin_required", none.clone());

    let player_uri = format!("/api/v1/users/{}", player["id"].as_str().unwrap());
    server.send(M::PATCH, &player_uri, json!({ "active": false })).await;
    server.check(server.send(M::POST, uri, login(PASSWORD)).await, 401, "account_disabled", none.clone());
    server.check(as_token(player_token, "/api/v1/games").await, 401, "account_disabled", none);

    for _ in 0..5 {
        server.send(M::POST, uri, login("wrong")).await;
    }
    let (status, body) = server.send(M::POST, uri, login("wrong")).await;
    let wait = json!({ "retry_after_secs": body["params"]["retry_after_secs"].as_u64().unwrap() });
    server.check((status, body), 429, "too_many_login_attempts", wait);
}

#[tokio::test]
async fn test_games_consoles_and_settings() {
    use Method as M;
    let server = Server::new().await;
    let none = Value::Null;
    let settings = "/api/v1/settings";
    let upload = |name: &str, console: &str| json!({
        "file_name": name, "total_bytes": 10, "console_id": console, "auto_recompile": false,
    });
    for (method, uri, body, status, code, params) in [
        (M::GET, "/api/v1/games/unknown", Value::Null, 404, "game_not_found", none.clone()),
        (M::POST, "/api/v1/games/unknown/search", Value::Null, 404, "game_not_found", none.clone()),
        (M::POST, "/api/v1/games/unknown/recompile", Value::Null, 404, "game_not_found", none.clone()),
        (M::PATCH, "/api/v1/games/game", json!({ "title": " " }), 400, "game_title_empty", none.clone()),
        (M::GET, "/api/v1/games/game/cover", Value::Null, 404, "cover_not_found", none.clone()),
        (M::GET, "/api/v1/games/game/download", Value::Null, 404, "build_not_found", none.clone()),
        (M::GET, "/api/v1/games/game/build-logs/unknown", Value::Null, 404, "build_log_not_found", none.clone()),
        (M::POST, "/api/v1/games/game/cancel", Value::Null, 409, "no_active_build", none.clone()),
        (M::POST, "/api/v1/games/game/recompile", json!({ "force": "x" }), 400, "invalid_request", none.clone()),
        (M::POST, "/api/v1/games/game/recompile", json!({ "targets": [] }), 400, "targets_empty", none.clone()),
        (M::POST, "/api/v1/games/game/recompile", json!({ "targets": ["macos"] }), 400, "target_not_enabled", json!({ "target": "macOS" })),
        (M::POST, "/api/v1/games/game/export-cloud", Value::Null, 409, "cloud_storage_inactive", none.clone()),
        (M::POST, "/api/v1/consoles/unknown/keys", Value::Null, 404, "console_not_found", none.clone()),
        (M::POST, "/api/v1/consoles/n64/keys", Value::Null, 400, "console_not_enabled", json!({ "console": "Nintendo 64" })),
        (M::DELETE, "/api/v1/consoles/unknown/firmware", Value::Null, 404, "console_not_found", none.clone()),
        (M::POST, "/api/v1/consoles/n64/firmware", Value::Null, 400, "console_not_enabled", json!({ "console": "Nintendo 64" })),
        (M::POST, "/api/v1/uploads", upload("rom.zip", "n64"), 400, "console_not_enabled", json!({ "console": "Nintendo 64" })),
        (M::POST, "/api/v1/uploads", upload("rom.nsp", "switch"), 400, "file_not_zip", none.clone()),
        (M::POST, "/api/v1/uploads/unknown/complete", Value::Null, 404, "upload_not_found", none.clone()),
        (M::POST, "/api/v1/uploads/unknown/complete", json!({ "console_id": "n64" }), 404, "upload_not_found", none.clone()),
        (M::PUT, settings, json!({ "opencode_model": "a b" }), 400, "opencode_model_invalid", none.clone()),
        (M::PUT, settings, json!({ "opencode_fallback_model": "a b" }), 400, "opencode_model_invalid", none.clone()),
        (M::PUT, settings, json!({ "opencode_fallback_model": "   " }), 400, "opencode_model_invalid", none.clone()),
        (M::PUT, settings, json!({ "retention": "last9" }), 400, "retention_invalid", json!({ "allowed": "last1, last2, last3, all" })),
        (M::PUT, settings, json!({ "cloud_zip_password": "abc" }), 400, "zip_password_too_short", json!({ "min": 4 })),
        (M::PUT, settings, json!({ "cloud_storage_backend": "cloud" }), 400, "cloud_not_connected", none.clone()),
        (M::POST, "/api/v1/cloud/oauth/start", json!({}), 400, "cloud_client_id_missing", none.clone()),
        (M::POST, "/api/v1/cloud/oauth/start", json!({ "provider_id": "dropbox" }), 400, "cloud_provider_unavailable", none.clone()),
    ] {
        server.check(server.send(method, uri, body).await, status, code, params);
    }

    let detect = "/api/v1/consoles/detect";
    let long = "a".repeat(1025);
    for body in [
        json!({}),
        json!({ "file_name": long }),
        json!({ "file_name": "a.zip", "entry_names": [long] }),
        json!({ "file_name": "a.zip", "entry_names": vec!["a"; 5001] }),
    ] {
        server.check(server.send(M::POST, detect, body).await, 400, "invalid_request", none.clone());
    }
    let large = json!({ "file_name": "a".repeat(2 * 1024 * 1024) });
    server.check(server.send(M::POST, detect, large).await, 413, "request_too_large", none.clone());

    let keys = "/api/v1/consoles/switch/keys";
    server.check(server.send_file(keys, "keys.txt", b"a = b").await, 400, "keys_file_invalid", none.clone());
    server.check(server.send_file(keys, "prod.keys", b"").await, 400, "keys_file_missing", none.clone());
    let firmware = "/api/v1/consoles/switch/firmware";
    server.check(server.send_file(firmware, "a.zip", b"").await, 400, "firmware_file_missing", none.clone());
    let game = zip_with("game.nsp", None);
    server.check(server.send_file(firmware, "a.zip", &game).await, 400, "firmware_invalid", json!({ "console": "Nintendo Switch" }));
    let cover = "/api/v1/games/game/cover";
    server.check(server.send_file(cover, "cover.txt", b"text").await, 400, "cover_format_unsupported", none.clone());
    let mib = 1024 * 1024;
    let large = vec![0; 15 * mib + 1];
    server.check(server.send_file(cover, "cover.png", &large).await, 413, "cover_too_large", json!({ "max_mib": 15 }));
    let larger = vec![0; 16 * mib + 1];
    server.check(server.send_file(cover, "cover.png", &larger).await, 413, "request_too_large", none);
}

#[tokio::test]
async fn test_uploaded_archives() {
    let server = Server::new().await;
    let none = Value::Null;
    server.check(server.upload(b"not a zip".to_vec()).await, 400, "zip_invalid", none.clone());
    let empty = ZipWriter::new(Cursor::new(Vec::new())).finish().unwrap().into_inner();
    server.check(server.upload(empty).await, 400, "zip_empty", none.clone());
    for (name, status, code, params) in [
        ("notes.txt", 400, "zip_without_game", none.clone()),
        ("game.bin", 409, "console_undetermined", none.clone()),
        ("game.3ds", 400, "rom_format_unsupported", json!({ "format": "3ds" })),
    ] {
        server.check(server.upload_for("auto", zip_with(name, None)).await, status, code, params);
    }
    let encrypted = sample_zip(Some(ZIP_PASSWORD));
    server.check(server.upload(encrypted.clone()).await, 400, "zip_password_required", none.clone());
    let password = json!({ "cloud_zip_password": "Another99!" });
    server.send(Method::PUT, "/api/v1/settings", password).await;
    server.check(server.upload(encrypted).await, 400, "zip_password_incorrect", none);
}

#[tokio::test]
async fn test_cloud_and_storage_mode() {
    let server = Server::new().await;
    let none = Value::Null;
    let import = || json!({ "file_id": "rom", "file_name": "rom.zip", "console_id": "switch" });
    let uri = "/api/v1/cloud/import-rom";

    server.cloud_mode(None).await;
    let reply = server.send(Method::POST, uri, import()).await;
    server.check(reply, 400, "cloud_zip_password_missing", none.clone());
    server.check(server.upload(sample_zip(None)).await, 400, "cloud_zip_password_missing", none.clone());

    server.cloud_mode(Some(ZIP_PASSWORD)).await;
    // The text of the provider stays in `error` only
    let (status, body) = server.send(Method::POST, uri, import()).await;
    assert!(body["error"].as_str().unwrap().contains("fake cloud file"), "{body}");
    server.check((status, body), 400, "cloud_provider_error", none.clone());
    server.drive.fail_uploads(true);
    server.check(server.upload(sample_zip(None)).await, 400, "cloud_provider_error", none.clone());

    // The failed uploads can still be completed in this mode
    let local = || json!({ "cloud_storage_backend": "local" });
    let settings = "/api/v1/settings";
    server.check(server.send(Method::PUT, settings, local()).await, 409, "storage_busy_upload", none.clone());
    server.state.upload_sessions.write().await.clear();
    let work = server.state.storage_gate.enter().await.start_work();
    server.check(server.send(Method::PUT, settings, local()).await, 409, "storage_busy_work", none);
    drop(work);

    let mut game = sample_game("cloud-game");
    game.rom_path = Some("cloud://google_drive/rom".to_string());
    server.state.game_repo.upsert(&game).await.unwrap();
    let recompile = "/api/v1/games/cloud-game/recompile";
    assert_eq!(server.send(Method::POST, recompile, Value::Null).await.0, StatusCode::OK);
    let reply = server.send(Method::PUT, settings, local()).await;
    server.check(reply, 409, "storage_busy_builds", json!({ "count": 1 }));
}

#[tokio::test]
async fn test_internal_errors_have_a_general_code_and_no_values() {
    let server = Server::new().await;
    // A file where the server needs a folder
    let uploads = server.state.config.uploads_dir();
    std::fs::remove_dir_all(&uploads).unwrap();
    std::fs::write(&uploads, b"").unwrap();
    let body = json!({
        "file_name": "rom.zip", "total_bytes": 10, "console_id": "switch", "auto_recompile": false,
    });
    let (status, body) = server.send(Method::POST, "/api/v1/uploads", body).await;
    let folder = server.tmp.path().to_str().unwrap();
    assert!(!body.to_string().contains(folder), "{body}");
    server.check((status, body), 500, "internal_error", Value::Null);
}

#[tokio::test]
async fn test_engine_services_say_that_the_game_does_not_exist() {
    let server = Server::new().await;
    for action in ["search", "recompile", "cancel", "cover/fetch"] {
        let path = format!("/api/v1/games/none/{action}");
        let reply = server.send(Method::POST, &path, json!({})).await;
        server.check(reply, 404, "game_not_found", Value::Null);
    }
}

#[tokio::test]
async fn test_errors_of_the_engine_services() {
    let text = "record not found".to_string();
    for (error, status, code, retry_after) in [
        (RepoError::Busy(text.clone()).into(), 503, "database_busy", Some("5")),
        (RepoError::GameNotFound(text.clone()).into(), 404, "game_not_found", None),
        (RepoError::Database(text.clone()).into(), 500, "internal_error", None),
        // Not 401: for a client, that status ends its own session
        (
            CodedError::new(ErrorCode::CloudCredentialsRejected, text.clone()),
            400,
            "cloud_credentials_rejected",
            None,
        ),
        (
            CodedError::new(ErrorCode::CloudStorageIdMissing, text.clone()),
            409,
            "cloud_storage_id_missing",
            None,
        ),
        // The text does not decide the code
        (CodedError::internal(text), 500, "internal_error", None),
    ] {
        let response = ApiError::from(error).into_response();
        assert_eq!(response.status().as_u16(), status);
        let header = response.headers().get("retry-after").map(|v| v.to_str().unwrap());
        assert_eq!(header, retry_after, "{code}");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["code"], code);
    }
}

#[tokio::test]
async fn test_openapi_documents_the_error_of_every_operation() {
    let server = Server::new().await;
    let (_, openapi) = server.send(Method::GET, "/api/v1/openapi.json", Value::Null).await;
    for (path, item) in openapi["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            let schema = &operation["responses"]["default"]["content"]["application/json"]["schema"];
            assert_eq!(schema["$ref"], "#/components/schemas/ErrorBody", "{method} {path}");
        }
    }
    let body = &openapi["components"]["schemas"]["ErrorBody"];
    assert_eq!(body["properties"]["code"]["$ref"], "#/components/schemas/ErrorCode");
    assert_eq!(body["required"], json!(["error", "code"]));
}

#[tokio::test]
async fn test_invalid_query_params_model_formats_and_api_token_names() {
    use Method as M;
    let server = Server::new().await;
    let none = Value::Null;
    let settings = "/api/v1/settings";
    let tokens = "/api/v1/api-tokens";

    // Invalid AI scope query params on global endpoints
    for uri in [
        "/api/v1/settings/ai/models?provider=unknown",
        "/api/v1/settings/ai/models?transport=unknown",
        "/api/v1/settings/ai/models?provider=%20%20",
        "/api/v1/settings/ai/usage?provider=unknown",
        "/api/v1/settings/ai/usage?transport=unknown",
    ] {
        server.check(server.send(M::GET, uri, Value::Null).await, 400, "invalid_request", none.clone());
    }
    let (st, _) = server
        .send(M::GET, "/api/v1/settings/ai/models?provider=&transport=", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK);

    // Invalid AI scope query params on per-user endpoints (in per_user mode)
    let (st, _) = server
        .send(M::PUT, settings, json!({ "ai_config_mode": "per_user" }))
        .await;
    assert_eq!(st, StatusCode::OK);
    for uri in [
        "/api/v1/me/ai/models?provider=unknown",
        "/api/v1/me/ai/models?transport=unknown",
        "/api/v1/me/ai/usage?provider=unknown",
        "/api/v1/me/ai/usage?transport=unknown",
    ] {
        server.check(server.send(M::GET, uri, Value::Null).await, 400, "invalid_request", none.clone());
    }
    let (st, _) = server
        .send(M::GET, "/api/v1/me/ai/models?provider=&transport=", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK);

    // Invalid console query filter on GET /api/v1/games
    for uri in [
        "/api/v1/games?console=unknown",
        "/api/v1/games?console=%20%20",
    ] {
        server.check(server.send(M::GET, uri, Value::Null).await, 400, "invalid_request", none.clone());
    }
    for uri in ["/api/v1/games?console=", "/api/v1/games?console=switch"] {
        let (st, _) = server.send(M::GET, uri, Value::Null).await;
        assert_eq!(st, StatusCode::OK, "{uri}");
    }

    // OpenCode model and fallback model require provider/model format
    for body in [
        json!({ "opencode_fallback_model": "no-slash" }),
        json!({ "opencode_fallback_model": "/foo" }),
        json!({ "opencode_fallback_model": "foo/" }),
        json!({ "opencode_fallback_model": "foo//bar" }),
        json!({ "opencode_fallback_model": "foo/bar/" }),
        json!({ "opencode_model": "no-slash" }),
        json!({ "opencode_model": "/foo" }),
        json!({ "opencode_model": "foo/" }),
        json!({ "opencode_model": "foo//bar" }),
        json!({ "opencode_model": "foo/bar/" }),
        json!({ "ai_provider": "opencode", "ai_model": "no-slash" }),
        json!({ "opencode_model": "opencode/big-pickle", "ai_model": "no-slash" }),
    ] {
        server.check(
            server.send(M::PUT, settings, body).await,
            400,
            "opencode_model_invalid",
            none.clone(),
        );
    }
    server.check(
        server
            .send(M::PUT, "/api/v1/me/ai", json!({ "provider": "opencode", "model": "no-slash" }))
            .await,
        400,
        "opencode_model_invalid",
        none.clone(),
    );
    let (st, my_claude) = server
        .send(
            M::PUT,
            "/api/v1/me/ai",
            json!({ "provider": "claude", "model": "claude-sonnet-4-5" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(my_claude["ai"]["model"], "claude-sonnet-4-5");
    for (body, field, expected) in [
        (json!({ "opencode_fallback_model": "auto" }), "opencode_fallback_model", "auto"),
        (json!({ "opencode_fallback_model": "none" }), "opencode_fallback_model", "none"),
        (json!({ "opencode_fallback_model": "" }), "opencode_fallback_model", "auto"),
        (
            json!({ "opencode_fallback_model": "openrouter/anthropic/claude-sonnet-4.5" }),
            "opencode_fallback_model",
            "openrouter/anthropic/claude-sonnet-4.5",
        ),
        (
            json!({ "opencode_model": "openrouter/anthropic/claude-sonnet-4.5" }),
            "opencode_model",
            "openrouter/anthropic/claude-sonnet-4.5",
        ),
    ] {
        let (st, saved) = server.send(M::PUT, settings, body).await;
        assert_eq!(st, StatusCode::OK, "{field}={expected}");
        assert_eq!(saved[field], expected);
    }

    // Non-OpenCode providers keep accepting model IDs without a slash
    let (st, saved) = server
        .send(M::PUT, settings, json!({ "ai_provider": "claude", "ai_model": "claude-sonnet-4-5" }))
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(saved["ai"]["model"], "claude-sonnet-4-5");

    // API token name max length (100 chars) and control character rejection
    server.check(
        server.send(M::POST, tokens, json!({ "name": "a".repeat(5000) })).await,
        400,
        "api_token_name_too_long",
        json!({ "max": 100 }),
    );
    server.check(
        server.send(M::POST, tokens, json!({ "name": "a".repeat(101) })).await,
        400,
        "api_token_name_too_long",
        json!({ "max": 100 }),
    );
    for bad_name in ["bad\nname", "bad\tname", "bad\0name"] {
        server.check(
            server.send(M::POST, tokens, json!({ "name": bad_name })).await,
            400,
            "invalid_request",
            none.clone(),
        );
    }
    let (st, created) = server
        .send(M::POST, tokens, json!({ "name": "a".repeat(100) }))
        .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created["api_token"]["name"].as_str().unwrap().chars().count(), 100);
    let (st, created_utf8) = server
        .send(M::POST, tokens, json!({ "name": "é".repeat(100) }))
        .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created_utf8["api_token"]["name"].as_str().unwrap().chars().count(), 100);
}

#[tokio::test]
async fn test_optional_bodies() {
    let server = Server::new().await;
    let game = "/api/v1/games/game";
    // The body is read before the export or the upload is looked for
    for (uri, status, code) in [
        ("/api/v1/uploads/unknown/complete".to_string(), 404, "upload_not_found"),
        (format!("{game}/export-cloud"), 409, "cloud_storage_inactive"),
    ] {
        for content_type in ["", "application/json", "text/plain"] {
            for body in ["", "{}"] {
                let reply =
                    server.raw(&server.admin, Method::POST, &uri, content_type, body.into()).await;
                server.check(reply, status, code, Value::Null);
            }
            for body in ["{", "[1]", "null"] {
                let reply =
                    server.raw(&server.admin, Method::POST, &uri, content_type, body.into()).await;
                server.check(reply, 400, "invalid_request", Value::Null);
            }
        }
        let large = vec![b' '; 3 * 1024 * 1024];
        let reply = server.raw(&server.admin, Method::POST, &uri, "application/json", large).await;
        server.check(reply, 413, "request_too_large", Value::Null);
    }

    // Who may not build does not learn that the body is wrong
    let user = json!({ "username": "player", "display_name": "", "password": PASSWORD, "role": "USER" });
    server.send(Method::POST, "/api/v1/users", user).await;
    let login = json!({ "username": "player", "password": PASSWORD });
    let (_, session) = server.send(Method::POST, "/api/v1/auth/login", login).await;
    let token = session["token"].as_str().unwrap();
    let uri = format!("{game}/recompile");
    let reply = server.raw(token, Method::POST, &uri, "application/json", b"{".to_vec()).await;
    server.check(reply, 403, "admin_required", Value::Null);
}
