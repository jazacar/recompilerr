#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::model::user::User;
use recompilerr_server::data::model::user_role::UserRole;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::user_repository::UserRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    wrap_cpu_limited_command, wrap_cpu_limited_command_with_max, BuildRunner,
};
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::scheduler::recomp_scheduler::CPU_REFRESH_INTERVAL;
use recompilerr_server::util::cpu_count::CpuCountProvider;
use recompilerr_server::util::crypto::sign_jwt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::broadcast::error::TryRecvError;
use tower::ServiceExt;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_cpu_count::FakeCpuCount;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;

fn build_state_with_cpu(
    tmp: &TempDir,
    initial_settings: AppSettings,
    cpu_count: Arc<FakeCpuCount>,
) -> (AppState, Arc<FakeSettingsRepository>, Arc<FakeUserRepository>) {
    let settings_repo = Arc::new(FakeSettingsRepository::new(initial_settings));
    let user_repo = Arc::new(FakeUserRepository::new());
    let state = AppState::from_parts_with_cpu_count(
        Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap()),
        Arc::clone(&user_repo) as Arc<dyn UserRepository>,
        Arc::new(FakeGameRepository::new()),
        Arc::new(FakeArtifactRepository::new()),
        Arc::clone(&settings_repo) as Arc<dyn SettingsRepository>,
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(CloudStorageRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()) as Arc<dyn BuildRunner>,
        cpu_count as Arc<dyn CpuCountProvider>,
    );
    (state, settings_repo, user_repo)
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {}", t));
    }
    let req = if let Some(json_body) = body {
        builder = builder.header("content-type", "application/json");
        builder
            .body(Body::from(serde_json::to_vec(&json_body).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };

    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).to_string() }));
    (status, parsed)
}

async fn create_admin_token(state: &AppState) -> String {
    let admin = User {
        id: "u-admin".to_string(),
        username: "admin".to_string(),
        display_name: "Admin".to_string(),
        initials: "AD".to_string(),
        role: UserRole::Admin,
        active: true,
        ai_configured: false,
        last_login_at: None,
        password_hash: "not-checked".to_string(),
        created_at: Utc::now().to_rfc3339(),
    };
    state.user_repo.create(&admin).await.unwrap();
    sign_jwt(&admin, &state.config.jwt_secret, false).unwrap()
}

#[tokio::test]
async fn startup_reconciliation_clamps_persisted_cpu_assigned_in_sqlite() {
    let tmp = TempDir::new().unwrap();

    // First boot on an 8-core host: persist cpu_assigned = 8 alongside other settings.
    {
        let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
        let cpu_8 = Arc::new(FakeCpuCount::new(8));
        let state = AppState::from_config_with_cpu_count(cfg, cpu_8).await.unwrap();
        state
            .settings_repo
            .update_settings(&mut |settings| {
                settings.cpu_assigned = 8;
                settings.check_frequency = "daily".to_string();
                settings.quiet_enabled = true;
                true
            })
            .await
            .unwrap();
        let stored = state.settings_repo.get_settings().await.unwrap();
        assert_eq!(stored.cpu_assigned, 8);
    }

    // Second boot after resizing host/VM down to 4 vCPUs: startup must clamp persisted setting.
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let cpu_4 = Arc::new(FakeCpuCount::new(4));
    let state = AppState::from_config_with_cpu_count(cfg, cpu_4).await.unwrap();

    let stored = state.settings_repo.get_settings().await.unwrap();
    assert_eq!(stored.cpu_assigned, 4);
    assert_eq!(stored.check_frequency, "daily");
    assert!(stored.quiet_enabled);

    let status = state.scheduler.server_status().await.unwrap();
    assert_eq!(status.cpu_total, 4);
    assert_eq!(status.cpu_assigned, 4);

    let token = create_admin_token(&state).await;
    let app = build_router(state);
    let (st, body) = send_json(&app, Method::GET, "/api/v1/settings", Some(&token), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["cpu_assigned"], 4);
}

#[tokio::test]
async fn reconcile_cpu_cores_clamps_and_broadcasts_sse_on_core_changes() {
    let tmp = TempDir::new().unwrap();
    let initial = AppSettings {
        cpu_assigned: 8,
        retention: "last3".to_string(),
        ..Default::default()
    };
    let cpu = Arc::new(FakeCpuCount::new(8));
    let (state, settings_repo, _) = build_state_with_cpu(&tmp, initial, Arc::clone(&cpu));
    let mut rx = state.sse_tx.subscribe();

    // Unchanged core count and in-range cpu_assigned: no broadcast.
    let res = state.scheduler.reconcile_cpu_cores().await.unwrap();
    assert_eq!(res.cpu_assigned, 8);
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

    // Simulate host shrinking from 8 -> 4 cores.
    cpu.set(4);
    let res = state.scheduler.reconcile_cpu_cores().await.unwrap();
    assert_eq!(res.cpu_assigned, 4);
    assert_eq!(res.retention, "last3");
    assert_eq!(settings_repo.get_settings().await.unwrap().cpu_assigned, 4);

    match rx.try_recv().expect("expected SSE server_status broadcast") {
        SseEvent::ServerStatus(status) => {
            assert_eq!(status.cpu_total, 4);
            assert_eq!(status.cpu_assigned, 4);
        }
        other => panic!("unexpected SSE event: {:?}", other),
    }

    // Reconciling again with no further change does not emit a duplicate broadcast.
    let res = state.scheduler.reconcile_cpu_cores().await.unwrap();
    assert_eq!(res.cpu_assigned, 4);
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

    // Simulate host growing back from 4 -> 8 cores: cpu_assigned stays 4, SSE broadcasts new total.
    cpu.set(8);
    let res = state.scheduler.reconcile_cpu_cores().await.unwrap();
    assert_eq!(res.cpu_assigned, 4);
    assert_eq!(settings_repo.get_settings().await.unwrap().cpu_assigned, 4);

    match rx.try_recv().expect("expected SSE server_status on core increase") {
        SseEvent::ServerStatus(status) => {
            assert_eq!(status.cpu_total, 8);
            assert_eq!(status.cpu_assigned, 4);
        }
        other => panic!("unexpected SSE event: {:?}", other),
    }
}

#[tokio::test(start_paused = true)]
async fn periodic_cpu_refresh_detects_live_decrease_and_broadcasts_sse() {
    let tmp = TempDir::new().unwrap();
    let initial = AppSettings {
        cpu_assigned: 8,
        ..Default::default()
    };
    let cpu = Arc::new(FakeCpuCount::new(8));
    let (state, settings_repo, _) = build_state_with_cpu(&tmp, initial, Arc::clone(&cpu));
    let mut rx = state.sse_tx.subscribe();

    state.scheduler.start_background_loops();
    tokio::task::yield_now().await;

    // Host cores shrink while the server is already running.
    cpu.set(4);

    // Advance virtual time past the periodic CPU refresh interval.
    tokio::time::advance(CPU_REFRESH_INTERVAL + Duration::from_secs(1)).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }

    let status = loop {
        match rx.try_recv() {
            // The size of the caches is also sent at startup
            Ok(SseEvent::ServerStatus(status)) if status.cpu_assigned == 4 => break status,
            Ok(_) => continue,
            Err(err) => panic!("expected periodic ServerStatus SSE event, got {:?}", err),
        }
    };
    assert_eq!(status.cpu_total, 4);
    assert_eq!(status.cpu_assigned, 4);
    assert_eq!(settings_repo.get_settings().await.unwrap().cpu_assigned, 4);
}

#[tokio::test]
async fn get_and_put_settings_clamp_cpu_assigned_against_live_cores() {
    let tmp = TempDir::new().unwrap();
    let initial = AppSettings {
        cpu_assigned: 8,
        auto_recompile: false,
        ..Default::default()
    };
    let cpu = Arc::new(FakeCpuCount::new(8));
    let (state, settings_repo, _) = build_state_with_cpu(&tmp, initial, Arc::clone(&cpu));
    let token = create_admin_token(&state).await;
    let mut rx = state.sse_tx.subscribe();
    let app = build_router(state);

    // Drop available cores from 8 -> 4 before GET /api/v1/settings.
    cpu.set(4);

    let (st, body) = send_json(&app, Method::GET, "/api/v1/settings", Some(&token), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["cpu_assigned"], 4);
    assert_eq!(settings_repo.get_settings().await.unwrap().cpu_assigned, 4);

    match rx.try_recv().expect("GET /settings should broadcast clamped ServerStatus") {
        SseEvent::ServerStatus(status) => {
            assert_eq!(status.cpu_total, 4);
            assert_eq!(status.cpu_assigned, 4);
        }
        other => panic!("unexpected SSE event: {:?}", other),
    }

    // PUT /api/v1/settings with cpu_assigned above cpu_total clamps to 4.
    let (st, body) = send_json(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&token),
        Some(json!({ "cpu_assigned": 16 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["cpu_assigned"], 4);

    // Drop available cores further to 2 and update an unrelated setting: cpu_assigned still clamps.
    cpu.set(2);
    let (st, body) = send_json(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&token),
        Some(json!({ "auto_recompile": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["cpu_assigned"], 2);
    assert_eq!(body["auto_recompile"], true);
    assert_eq!(settings_repo.get_settings().await.unwrap().cpu_assigned, 2);
}

#[tokio::test]
async fn mcp_get_and_update_settings_reconcile_and_clamp_cpu_assigned() {
    let tmp = TempDir::new().unwrap();
    let initial = AppSettings {
        cpu_assigned: 8,
        auto_recompile: false,
        ..Default::default()
    };
    let cpu = Arc::new(FakeCpuCount::new(8));
    let (state, settings_repo, _) = build_state_with_cpu(&tmp, initial, Arc::clone(&cpu));
    let token = create_admin_token(&state).await;
    let mut rx = state.sse_tx.subscribe();
    let app = build_router(state);

    // Drop available cores from 8 -> 4 before MCP get_settings.
    cpu.set(4);
    let (st, resp) = send_json(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(&token),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "get_settings", "arguments": {} }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resp["result"]["isError"], false);
    assert_eq!(resp["result"]["structuredContent"]["cpu_assigned"], 4);
    assert_eq!(settings_repo.get_settings().await.unwrap().cpu_assigned, 4);

    match rx
        .try_recv()
        .expect("MCP get_settings should broadcast clamped ServerStatus")
    {
        SseEvent::ServerStatus(status) => {
            assert_eq!(status.cpu_total, 4);
            assert_eq!(status.cpu_assigned, 4);
        }
        other => panic!("unexpected SSE event: {:?}", other),
    }

    // MCP update_settings with cpu_assigned above cpu_total clamps to 4.
    let (st, resp) = send_json(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(&token),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "update_settings",
                "arguments": { "cpu_assigned": 16 }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resp["result"]["isError"], false);
    assert_eq!(resp["result"]["structuredContent"]["cpu_assigned"], 4);

    // Drop available cores further to 2 and update an unrelated field via MCP: cpu_assigned still clamps.
    cpu.set(2);
    let (st, resp) = send_json(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(&token),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "update_settings",
                "arguments": { "auto_recompile": true }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resp["result"]["isError"], false);
    assert_eq!(resp["result"]["structuredContent"]["cpu_assigned"], 2);
    assert_eq!(resp["result"]["structuredContent"]["auto_recompile"], true);
    assert_eq!(settings_repo.get_settings().await.unwrap().cpu_assigned, 2);
}

#[test]
fn wrap_cpu_limited_command_with_max_clamps_taskset_core_range() {
    let args = vec!["-c".to_string(), "echo ok".to_string()];

    let cases = [
        (8, 4, "0-3"),
        (2, 4, "0-1"),
        (0, 4, "0-0"),
        (8, 0, "0-0"),
        (1, 1, "0-0"),
    ];

    for (requested, max_cores, expected_range) in cases {
        let cmd = wrap_cpu_limited_command_with_max(requested, max_cores, "sh", &args);
        let argv: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        if cfg!(target_os = "linux") && std::path::Path::new("/usr/bin/taskset").exists() {
            let pos = argv
                .iter()
                .position(|a| a == "taskset" || a == "/usr/bin/taskset")
                .expect("expected taskset in argv");
            assert_eq!(argv[pos + 1], "-c");
            assert_eq!(
                argv[pos + 2], expected_range,
                "requested={}, max_cores={}",
                requested, max_cores
            );
        }
        assert!(argv.ends_with(&["sh".to_string(), "-c".to_string(), "echo ok".to_string()]));
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn wrap_cpu_limited_command_executes_when_requested_cores_exceed_host() {
    let args = vec!["-c".to_string(), "echo ok".to_string()];
    let out = wrap_cpu_limited_command(9999, "sh", &args)
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok");
}
