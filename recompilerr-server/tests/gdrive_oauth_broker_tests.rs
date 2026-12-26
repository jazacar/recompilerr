//! End-to-end tests for one-click Google Drive OAuth via stateless broker (`drive.file` + Google Picker)
//! and backwards-compatible BYOC (`custom`) mode using the real `GoogleDriveProvider` over local HTTP.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::google_drive_provider::GoogleDriveProvider;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use serde::Deserialize;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;

const PASSWORD: &str = "BrokerTestPass123!";
const ZIP_PASSWORD: &str = "CloudZipPass99!";

struct MockUpstreamState {
    broker_redeem_calls: AtomicUsize,
    broker_refresh_calls: AtomicUsize,
    direct_token_calls: AtomicUsize,
    picker_config_calls: AtomicUsize,
    picker_api_key: Option<String>,
    rom_zip_bytes: Vec<u8>,
}

fn sample_switch_rom_zip() -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default();
        zw.start_file("01007EF00011E000/romfs/game.bin", opts)
            .unwrap();
        zw.write_all(b"synthetic-switch-rom-payload").unwrap();
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

#[derive(Deserialize)]
struct RedeemBody {
    handoff_token: String,
}

#[derive(Deserialize)]
struct RefreshBody {
    refresh_token: String,
}

#[derive(Deserialize)]
struct FilesQuery {
    alt: Option<String>,
}

async fn spawn_mock_upstream(picker_api_key: Option<&str>) -> (String, Arc<MockUpstreamState>) {
    let state = Arc::new(MockUpstreamState {
        broker_redeem_calls: AtomicUsize::new(0),
        broker_refresh_calls: AtomicUsize::new(0),
        direct_token_calls: AtomicUsize::new(0),
        picker_config_calls: AtomicUsize::new(0),
        picker_api_key: picker_api_key.map(String::from),
        rom_zip_bytes: sample_switch_rom_zip(),
    });

    let app = Router::new()
        .route(
            "/broker/google/picker-config",
            get(|State(st): State<Arc<MockUpstreamState>>| async move {
                st.picker_config_calls.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "client_id": "official-broker-client.apps.googleusercontent.com",
                    "app_id": "998877665544",
                    "api_key": st.picker_api_key,
                }))
            }),
        )
        .route(
            "/broker/google/redeem",
            post(|State(st): State<Arc<MockUpstreamState>>, Json(body): Json<RedeemBody>| async move {
                st.broker_redeem_calls.fetch_add(1, Ordering::SeqCst);
                let Some(state_val) = body.handoff_token.strip_prefix("rcb1.sealed.") else {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": "invalid handoff token" })),
                    );
                };
                (
                    StatusCode::OK,
                    Json(json!({
                        "access_token": "ya29.broker-initial",
                        "refresh_token": "1//0g-broker-refresh-token",
                        "expires_in": 3600,
                        "state": state_val,
                    })),
                )
            }),
        )
        .route(
            "/broker/google/refresh",
            post(|State(st): State<Arc<MockUpstreamState>>, Json(body): Json<RefreshBody>| async move {
                st.broker_refresh_calls.fetch_add(1, Ordering::SeqCst);
                if body.refresh_token != "1//0g-broker-refresh-token" {
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({ "error": "invalid refresh token" })),
                    );
                }
                (
                    StatusCode::OK,
                    Json(json!({
                        "access_token": "ya29.broker-refreshed",
                        "expires_in": 3599,
                    })),
                )
            }),
        )
        .route(
            "/google-oauth/token",
            post(|State(st): State<Arc<MockUpstreamState>>, body: String| async move {
                st.direct_token_calls.fetch_add(1, Ordering::SeqCst);
                if body.contains("grant_type=authorization_code") {
                    return (
                        StatusCode::OK,
                        Json(json!({
                            "access_token": "ya29.custom-initial",
                            "refresh_token": "1//0g-custom-refresh-token",
                            "expires_in": 3600,
                        })),
                    );
                }
                (
                    StatusCode::OK,
                    Json(json!({
                        "access_token": "ya29.custom-refreshed",
                        "expires_in": 3600,
                    })),
                )
            }),
        )
        .route(
            "/drive/v3/about",
            get(|headers: HeaderMap| async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                let email = if auth == "Bearer ya29.broker-refreshed" {
                    "broker-gamer@gmail.com"
                } else if auth == "Bearer ya29.custom-refreshed" {
                    "custom-gamer@gmail.com"
                } else {
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({ "error": "unauthorized" })),
                    );
                };
                (
                    StatusCode::OK,
                    Json(json!({
                        "user": { "emailAddress": email, "displayName": "Gamer" },
                        "storageQuota": { "usage": "1073741824", "limit": "16106127360" }
                    })),
                )
            }),
        )
        .route(
            "/drive/v3/files",
            get(|| async {
                Json(json!({
                    "files": [
                        {
                            "id": "folder-recompilerr",
                            "name": "Recompilerr",
                            "mimeType": "application/vnd.google-apps.folder"
                        }
                    ]
                }))
            })
            .post(|| async { Json(json!({ "id": "folder-created-1" })) }),
        )
        .route(
            "/drive/v3/files/{id}",
            get(
                |State(st): State<Arc<MockUpstreamState>>,
                 AxumPath(id): AxumPath<String>,
                 Query(q): Query<FilesQuery>| async move {
                    if q.alt.as_deref() == Some("media") && id == "picker-rom-file-42" {
                        return (StatusCode::OK, st.rom_zip_bytes.clone());
                    }
                    (StatusCode::NOT_FOUND, b"not found".to_vec())
                },
            ),
        )
        .route(
            "/upload/drive/v3/files",
            post(|headers_in: HeaderMap| async move {
                let host = headers_in
                    .get("host")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("127.0.0.1");
                let mut headers = HeaderMap::new();
                headers.insert(
                    "location",
                    format!("http://{}/upload/session/1", host).parse().unwrap(),
                );
                (StatusCode::OK, headers, Json(json!({})))
            }),
        )
        .route(
            "/upload/session/1",
            axum::routing::put(|| async {
                Json(json!({
                    "id": "gd-uploaded-rom-1",
                    "name": "Zelda.zip",
                    "size": "1234",
                    "webViewLink": "https://drive.google.com/file/d/gd-uploaded-rom-1/view"
                }))
            }),
        )
        .with_state(Arc::clone(&state));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{}", addr), state)
}

async fn setup_server(
    base_url: &str,
    broker_enabled: bool,
) -> (Router, AppState, String, String, TempDir) {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let broker_url = broker_enabled.then(|| format!("{}/broker", base_url));
    cfg.gdrive_oauth_broker_url = broker_url.clone();

    let pool = init_database(&cfg.db_path()).await.unwrap();
    let provider = Arc::new(GoogleDriveProvider::with_endpoints(
        format!("{}/google-oauth/auth", base_url),
        format!("{}/google-oauth/token", base_url),
        format!("{}/drive/v3", base_url),
        format!("{}/upload/drive/v3", base_url),
    ));
    let registry = Arc::new(CloudStorageRegistry::with_providers_and_broker(
        vec![provider as Arc<dyn CloudStorageProvider>],
        broker_url,
    ));

    let state = AppState::from_parts_with_cloud(
        Arc::new(cfg),
        Arc::new(UserRepositoryImpl::new(pool.clone())),
        Arc::new(GameRepositoryImpl::new(pool.clone())),
        Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
        Arc::new(SettingsRepositoryImpl::new(pool)),
        Arc::new(ConsoleRegistry::new_default()),
        registry,
        Arc::new(FakeAiProvider::not_found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );
    let app = build_router(state.clone());

    let (_, setup_body) = send(
        &app,
        "",
        Method::POST,
        "/api/v1/auth/setup",
        json!({ "username": "admin", "password": PASSWORD }),
    )
    .await;
    let admin_token = setup_body["token"].as_str().unwrap().to_string();

    let (st, _) = send(
        &app,
        &admin_token,
        Method::POST,
        "/api/v1/users",
        json!({
            "username": "player",
            "display_name": "Player",
            "password": PASSWORD,
            "role": "USER"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (_, login_body) = send(
        &app,
        "",
        Method::POST,
        "/api/v1/auth/login",
        json!({ "username": "player", "password": PASSWORD }),
    )
    .await;
    let user_token = login_body["token"].as_str().unwrap().to_string();

    (app, state, admin_token, user_token, tmp)
}

async fn send(
    app: &Router,
    token: &str,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let bytes = if body.is_null() {
        vec![]
    } else {
        body.to_string().into_bytes()
    };
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if !token.is_empty() {
        req = req.header("authorization", format!("Bearer {}", token));
    }
    let resp = app
        .clone()
        .oneshot(req.body(Body::from(bytes)).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let raw = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

#[tokio::test]
async fn test_broker_one_click_oauth_refresh_picker_and_rom_import() {
    let (base_url, upstream) = spawn_mock_upstream(Some("AIzaMockPickerKey")).await;
    let (app, _state, admin, user, _tmp) = setup_server(&base_url, true).await;

    // 1. Before connecting, providers endpoint advertises broker availability
    let (st, status) = send(&app, &admin, Method::GET, "/api/v1/cloud/providers", Value::Null).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status["oauth_broker_available"], true);
    assert_eq!(status["connected"], false);
    assert_eq!(status["picker_available"], false);

    // 2. Start one-click broker OAuth without any client_id or client_secret
    let (st, start) = send(
        &app,
        &admin,
        Method::POST,
        "/api/v1/cloud/oauth/start",
        json!({
            "mode": "broker",
            "return_url": "http://localhost:5173/settings/storage",
            "handoff_mode": "popup"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "start failed: {start}");
    assert_eq!(start["mode"], "broker");
    assert_eq!(start["broker_origin"], base_url);
    let state_token = start["state"].as_str().unwrap().to_string();
    let auth_url = start["auth_url"].as_str().unwrap();
    assert!(auth_url.starts_with(&format!("{}/broker/google/start?", base_url)));
    assert!(auth_url.contains(&format!("state={}", state_token)));
    assert!(auth_url.contains("mode=popup"));

    // 3. Mismatched state is rejected before consuming the real state
    let (st, err) = send(
        &app,
        &admin,
        Method::POST,
        "/api/v1/cloud/oauth/exchange",
        json!({
            "mode": "broker",
            "handoff_token": format!("rcb1.sealed.{}", state_token),
            "state": "rc-wrong-state"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "cloud_oauth_state_invalid");

    // 4. Complete broker exchange with valid sealed handoff token
    let handoff = format!("rcb1.sealed.{}", state_token);
    let (st, exchanged) = send(
        &app,
        &admin,
        Method::POST,
        "/api/v1/cloud/oauth/exchange",
        json!({
            "mode": "broker",
            "handoff_token": handoff,
            "state": state_token
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "exchange failed: {exchanged}");
    assert_eq!(exchanged["cloud"]["connected"], true);
    assert_eq!(exchanged["cloud"]["oauth_mode"], "broker");
    assert_eq!(exchanged["cloud"]["account_email"], "broker-gamer@gmail.com");
    assert_eq!(exchanged["cloud"]["client_secret_set"], false);
    assert_eq!(exchanged["cloud"]["refresh_token_set"], true);
    assert_eq!(upstream.broker_redeem_calls.load(Ordering::SeqCst), 2);
    assert_eq!(upstream.broker_refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(upstream.direct_token_calls.load(Ordering::SeqCst), 0);

    // 5. Replaying the same handoff/state is rejected (one-time state consumption)
    let (st, replay_err) = send(
        &app,
        &admin,
        Method::POST,
        "/api/v1/cloud/oauth/exchange",
        json!({
            "mode": "broker",
            "handoff_token": handoff,
            "state": state_token
        }),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(replay_err["code"], "cloud_oauth_state_invalid");

    // 6. Test connection reuses cached broker access token
    let (st, test_res) = send(&app, &admin, Method::POST, "/api/v1/cloud/test", json!({})).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(test_res["ok"], true);
    assert_eq!(test_res["email"], "broker-gamer@gmail.com");
    assert_eq!(upstream.broker_refresh_calls.load(Ordering::SeqCst), 1);

    // 7. Providers endpoint now reports broker mode & picker availability for admins only
    let (st, status_after) =
        send(&app, &admin, Method::GET, "/api/v1/cloud/providers", Value::Null).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_after["oauth_mode"], "broker");
    assert_eq!(status_after["picker_available"], true);

    let (st, user_status) =
        send(&app, &user, Method::GET, "/api/v1/cloud/providers", Value::Null).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(user_status["picker_available"], false);
    assert!(user_status["account_email"].is_null());

    // 8. Picker session is admin-only and never exposes refresh_token or client_secret
    let (st, user_err) = send(&app, &user, Method::POST, "/api/v1/cloud/picker-session", json!({})).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(user_err["code"], "admin_required");

    let (st, picker) =
        send(&app, &admin, Method::POST, "/api/v1/cloud/picker-session", json!({})).await;
    assert_eq!(st, StatusCode::OK, "picker failed: {picker}");
    assert_eq!(picker["access_token"], "ya29.broker-refreshed");
    assert_eq!(picker["api_key"], "AIzaMockPickerKey");
    assert_eq!(picker["app_id"], "998877665544");
    assert_eq!(
        picker["client_id"],
        "official-broker-client.apps.googleusercontent.com"
    );
    assert!(!picker.to_string().contains("refresh_token"));
    assert!(!picker.to_string().contains("1//0g-broker-refresh-token"));

    // 9. Activate cloud storage & import a ROM selected via Google Picker (`file_id`)
    let (st, _) = send(
        &app,
        &admin,
        Method::PUT,
        "/api/v1/settings",
        json!({
            "cloud_zip_password": ZIP_PASSWORD,
            "cloud_storage_backend": "cloud"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, imported) = send(
        &app,
        &admin,
        Method::POST,
        "/api/v1/cloud/import-rom",
        json!({
            "file_id": "picker-rom-file-42",
            "file_name": "Breath of the Wild.zip",
            "console_id": "switch",
            "auto_recompile": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "import failed: {imported}");
    assert_eq!(imported["title_id"], "01007EF00011E000");
}

#[tokio::test]
async fn test_broker_disabled_falls_back_cleanly_to_custom_byoc() {
    let (base_url, upstream) = spawn_mock_upstream(None).await;
    let (app, _state, admin, _user, _tmp) = setup_server(&base_url, false).await;

    let (st, status) = send(&app, &admin, Method::GET, "/api/v1/cloud/providers", Value::Null).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status["oauth_broker_available"], false);
    assert_eq!(status["picker_available"], false);

    // Explicitly requesting broker mode fails with cloud_oauth_broker_unavailable
    let (st, err) = send(
        &app,
        &admin,
        Method::POST,
        "/api/v1/cloud/oauth/start",
        json!({ "mode": "broker" }),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "cloud_oauth_broker_unavailable");

    // Existing BYOC flow still works directly against Google OAuth2
    let (st, start) = send(
        &app,
        &admin,
        Method::POST,
        "/api/v1/cloud/oauth/start",
        json!({
            "client_id": "my-byoc-client.apps.googleusercontent.com",
            "client_secret": "GOCSPX-my-byoc-secret",
            "redirect_uri": "http://localhost"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "byoc start failed: {start}");
    assert_eq!(start["mode"], "custom");
    assert!(start["broker_origin"].is_null());

    let (st, exchanged) = send(
        &app,
        &admin,
        Method::POST,
        "/api/v1/cloud/oauth/exchange",
        json!({
            "code": "4/0A-custom-auth-code",
            "redirect_uri": "http://localhost"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "byoc exchange failed: {exchanged}");
    assert_eq!(exchanged["cloud"]["connected"], true);
    assert_eq!(exchanged["cloud"]["oauth_mode"], "custom");
    assert_eq!(exchanged["cloud"]["account_email"], "custom-gamer@gmail.com");
    assert_eq!(upstream.broker_redeem_calls.load(Ordering::SeqCst), 0);
    assert_eq!(upstream.broker_refresh_calls.load(Ordering::SeqCst), 0);
    assert!(upstream.direct_token_calls.load(Ordering::SeqCst) >= 2);

    // Picker session reports unavailable when no Picker API key is configured
    let (st, picker_err) =
        send(&app, &admin, Method::POST, "/api/v1/cloud/picker-session", json!({})).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(picker_err["code"], "cloud_picker_unavailable");
}
