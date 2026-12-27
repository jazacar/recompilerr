//! End-to-end API and Fake-based engine tests for per-user AI settings & admin global/per_user policy (Issue #29).

#[allow(dead_code)]
mod fakes;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::ai_config::AiConfig;
use recompilerr_server::data::model::ai_config_mode::AiConfigMode;
use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::opencode_usage_response::OpenCodeUsageResponse;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::in_memory_api_token_repository::InMemoryApiTokenRepository;
use recompilerr_server::data::repo::in_memory_user_ai_settings_repository::InMemoryUserAiSettingsRepository;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::upstream_metadata_repository_impl::InMemoryUpstreamMetadataRepository;
use recompilerr_server::data::repo::user_ai_settings_repository::UserAiSettingsRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::ai_provider::{AiConnectionTest, AiProvider, DiscoveryResult};
use recompilerr_server::engine::ai::ai_runtime_config::{user_agent_home_root, AiRuntimeConfig};
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tower::ServiceExt;

use crate::fakes::fake_artifact_repository::FakeArtifactRepository;
use crate::fakes::fake_game_repository::FakeGameRepository;
use crate::fakes::fake_settings_repository::FakeSettingsRepository;
use crate::fakes::fake_user_repository::FakeUserRepository;
use crate::fakes::sample_game::sample_game;

async fn send_req(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {}", tok));
    }
    let req = if let Some(b) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(b.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

#[derive(Default)]
struct RecordedAiCalls {
    discoveries: Mutex<Vec<(Option<String>, PathBuf, String)>>,
    diagnoses: Mutex<Vec<(Option<String>, PathBuf, String)>>,
    builds: Mutex<Vec<(Option<String>, PathBuf, String)>>,
}

struct RecordingAiProvider {
    recorded: Arc<RecordedAiCalls>,
}

#[async_trait]
impl AiProvider for RecordingAiProvider {
    fn name(&self) -> &'static str {
        "RecordingAI"
    }

    async fn list_models(&self, _tok: Option<&str>) -> (Vec<String>, String) {
        (vec!["opencode/big-pickle".to_string()], "fake".to_string())
    }

    async fn get_usage(&self, _tok: Option<&str>) -> OpenCodeUsageResponse {
        OpenCodeUsageResponse {
            quota_available: false,
            quota_source: "fake".to_string(),
            quota_message: None,
            rolling_5h: None,
            weekly: None,
            monthly: None,
            local_stats: None,
            fetched_at: Utc::now().to_rfc3339(),
        }
    }

    async fn test_connection(&self, _tok: Option<&str>, _model: Option<&str>) -> AiConnectionTest {
        AiConnectionTest {
            ok: true,
            latency_ms: 1,
            message: "ok".to_string(),
            cli_detected: true,
            provider: AiProviderId::Opencode,
            transport: AiTransportMode::Cli,
        }
    }

    async fn discover_project(
        &self,
        _game: &Game,
        _enabled_targets: &[TargetOs],
        _tok: Option<&str>,
        _model: Option<&str>,
        _fallback_model: Option<&str>,
        _gh: Option<&str>,
        _sim: bool,
        _progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        Ok(DiscoveryResult {
            inconclusive: false,
            found: true,
            repo: Some(GameRepoInfo {
                name: "example/recomp".to_string(),
                url: "https://github.com/example/recomp".to_string(),
                commit_hash: "abc1234".to_string(),
                version: "v1.0.0".to_string(),
                last_check_at: Some(Utc::now().to_rfc3339()),
                next_check_at: None,
            }),
            strategy: Some(BuildStrategy {
                deps: "cmake".to_string(),
                command: "cmake --build build".to_string(),
                packaging: "zip".to_string(),
            }),
            platform_repos: Vec::new(),
            candidates: Vec::new(),
            improvements: vec![],
            update_summary: None,
            logs: vec![],
        })
    }

    async fn discover_project_with_config(
        &self,
        game: &Game,
        enabled_targets: &[TargetOs],
        cfg: &AiRuntimeConfig,
        github_token: Option<&str>,
        simulate: bool,
        progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        self.recorded.discoveries.lock().unwrap().push((
            cfg.api_key.clone(),
            cfg.agent_home_dir.clone(),
            cfg.model.clone(),
        ));
        self.discover_project(
            game,
            enabled_targets,
            cfg.api_key.as_deref(),
            Some(&cfg.model),
            Some(&cfg.opencode_fallback_model),
            github_token,
            simulate,
            progress_tx,
        )
        .await
    }

    async fn diagnose_error(
        &self,
        _game: &Game,
        _logs: &[JobLog],
        _tok: Option<&str>,
        _model: Option<&str>,
        _fallback_model: Option<&str>,
    ) -> recompilerr_server::engine::ai::ai_provider::DiagnosisResult {
        recompilerr_server::engine::ai::ai_provider::DiagnosisResult {
            message: "diagnosed".to_string(),
            logs: Vec::new(),
        }
    }

    async fn diagnose_error_with_config(
        &self,
        _game: &Game,
        _logs: &[JobLog],
        cfg: &AiRuntimeConfig,
    ) -> recompilerr_server::engine::ai::ai_provider::DiagnosisResult {
        self.recorded.diagnoses.lock().unwrap().push((
            cfg.api_key.clone(),
            cfg.agent_home_dir.clone(),
            cfg.model.clone(),
        ));
        recompilerr_server::engine::ai::ai_provider::DiagnosisResult {
            message: format!("diagnosed-with-{}", cfg.model),
            logs: Vec::new(),
        }
    }
}

struct RecordingBuildRunner {
    recorded: Arc<RecordedAiCalls>,
    fail_build: bool,
}

#[async_trait]
impl BuildRunner for RecordingBuildRunner {
    fn mode_name(&self) -> &'static str {
        "recording"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        self.recorded.builds.lock().unwrap().push((
            req.opencode_token.clone(),
            req.opencode_home.clone(),
            req.opencode_model.clone(),
        ));
        if let Some(tok) = &req.opencode_token {
            req.full_log
                .write("info", &format!("agent output echoed key={}", tok))
                .await;
        }
        if self.fail_build {
            return Err("forced build error for diagnosis test".to_string());
        }
        let staged = req.work_dir.join(&req.game_id).join("staged-win");
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(staged.join("game.exe"), vec![b'M', b'Z', 0, 0]).unwrap();
        Ok(BuildOutput {
            staged_dir: Some(staged),
            logs: vec![],
        })
    }
}

#[tokio::test]
async fn test_per_user_ai_api_policy_isolation_redaction_and_user_deletion() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(cfg).await.unwrap();
    let mut game = sample_game("zelda-per-user");
    game.strategy = Some(BuildStrategy {
        deps: "secret-cmake-deps".to_string(),
        command: "secret-build-command".to_string(),
        packaging: "secret-packaging".to_string(),
    });
    state.game_repo.upsert(&game).await.unwrap();
    let app = build_router(state.clone());

    // Setup admin + global key
    let (st, setup) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({
            "username": "admin",
            "password": "AdminPassword123!",
            "opencode_token": "oc_global_admin_secret_1111"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin_jwt = setup["token"].as_str().unwrap().to_string();

    // Create two standard users: alice and bob
    let (st, alice_u) = send_req(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_jwt),
        Some(json!({ "username": "alice", "display_name": "Alice", "password": "AlicePassword123!", "role": "USER" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let alice_id = alice_u["id"].as_str().unwrap().to_string();

    let (st, _bob_u) = send_req(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_jwt),
        Some(json!({ "username": "bob", "display_name": "Bob", "password": "BobPassword123!", "role": "USER" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (_, alice_login) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "alice", "password": "AlicePassword123!" })),
    )
    .await;
    let alice_jwt = alice_login["token"].as_str().unwrap().to_string();

    let (_, bob_login) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "bob", "password": "BobPassword123!" })),
    )
    .await;
    let bob_jwt = bob_login["token"].as_str().unwrap().to_string();

    // 1. Default mode is `global`: USER gets read-only mode, `ai: null` (never exposes global key!),
    //    and PUT/DELETE/models/usage/test return 403 `ai_per_user_disabled`.
    let (st, me_ai_global) = send_req(&app, Method::GET, "/api/v1/me/ai", Some(&alice_jwt), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(me_ai_global["mode"], "global");
    assert_eq!(me_ai_global["can_edit"], false);
    assert!(me_ai_global["ai"].is_null());
    assert!(!me_ai_global.to_string().contains("oc_global_admin_secret_1111"));

    let (st, err) = send_req(
        &app,
        Method::PUT,
        "/api/v1/me/ai",
        Some(&alice_jwt),
        Some(json!({ "api_key": "oc_alice_secret_2222" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(err["code"], "ai_per_user_disabled");

    for (method, uri, payload) in [
        (Method::DELETE, "/api/v1/me/ai", None),
        (Method::GET, "/api/v1/me/ai/providers", None),
        (Method::GET, "/api/v1/me/ai/models", None),
        (Method::GET, "/api/v1/me/ai/usage", None),
        (
            Method::POST,
            "/api/v1/me/ai/test",
            Some(json!({ "provider": "claude", "transport": "api" })),
        ),
    ] {
        let (st, err) = send_req(&app, method, uri, Some(&alice_jwt), payload).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "expected 403 on {}", uri);
        assert_eq!(err["code"], "ai_per_user_disabled", "expected code on {}", uri);
    }

    // In global mode, USER cannot change global settings OR trigger search/recompile
    let (st, _) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&alice_jwt),
        Some(json!({ "ai_config_mode": "per_user" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/games/zelda-per-user/search",
        Some(&alice_jwt),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 2. Admin switches mode to `per_user`
    let (st, updated_settings) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&admin_jwt),
        Some(json!({ "ai_config_mode": "per_user" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(updated_settings["ai_config_mode"], "per_user");

    // Server status advertises `per_user` to standard users too
    let (st, status_user) = send_req(&app, Method::GET, "/api/v1/server/status", Some(&alice_jwt), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_user["ai_config_mode"], "per_user");

    // 3. Unconfigured USER in `per_user` mode gets 400 `user_ai_not_configured` (NEVER falls back to global key!)
    let (st, unconf_search) = send_req(
        &app,
        Method::POST,
        "/api/v1/games/zelda-per-user/search",
        Some(&alice_jwt),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(unconf_search["code"], "user_ai_not_configured");

    let (st, unconf_recomp) = send_req(
        &app,
        Method::POST,
        "/api/v1/games/zelda-per-user/recompile",
        Some(&alice_jwt),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(unconf_recomp["code"], "user_ai_not_configured");

    // 4. Alice saves her own key; Bob still sees unconfigured (full isolation!)
    let (st, alice_saved) = send_req(
        &app,
        Method::PUT,
        "/api/v1/me/ai",
        Some(&alice_jwt),
        Some(json!({
            "provider": "claude",
            "transport": "api",
            "model": "claude-sonnet-4-5",
            "api_key": "sk-ant-api03-alice-personal-secret-9999"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(alice_saved["configured"], true);
    assert_eq!(alice_saved["ai"]["provider"], "claude");
    assert_eq!(alice_saved["ai"]["api_key_set"], true);
    assert!(!alice_saved.to_string().contains("sk-ant-api03-alice-personal-secret-9999"));

    // Bob's view does NOT see Alice's key or config
    let (st, bob_view) = send_req(&app, Method::GET, "/api/v1/me/ai", Some(&bob_jwt), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bob_view["configured"], false);
    assert_eq!(bob_view["ai"]["api_key_set"], false);
    assert!(!bob_view.to_string().contains("alice"));

    // Admin sees `ai_configured` boolean in user list, never the key
    let (st, users_list) = send_req(&app, Method::GET, "/api/v1/users", Some(&admin_jwt), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!users_list.to_string().contains("sk-ant-api03-alice-personal-secret-9999"));
    let alice_row = users_list
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "alice")
        .unwrap();
    let bob_row = users_list
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "bob")
        .unwrap();
    assert_eq!(alice_row["ai_configured"], true);
    assert_eq!(bob_row["ai_configured"], false);

    // 5. Alice can test her personal connection, list models & usage, and trigger search (response redacted!)
    let (st, alice_test) = send_req(
        &app,
        Method::POST,
        "/api/v1/me/ai/test",
        Some(&alice_jwt),
        Some(json!({ "provider": "claude", "transport": "api", "model": "claude-sonnet-4-5" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(alice_test["ok"], true);

    let (st, alice_models) = send_req(&app, Method::GET, "/api/v1/me/ai/models", Some(&alice_jwt), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(alice_models["provider"], "claude");

    let (st, alice_usage) = send_req(&app, Method::GET, "/api/v1/me/ai/usage", Some(&alice_jwt), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(alice_usage["provider"], "claude");

    let (st, search_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/games/zelda-per-user/search",
        Some(&alice_jwt),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    // Standard USER response must still be redacted (no strategy / technical logs)
    assert!(search_resp["strategy"].is_null());
    assert_eq!(search_resp["logs"].as_array().unwrap().len(), 0);

    // 6. Switching to `global` preserves Alice's stored config; switching back restores it
    let (st, _) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&admin_jwt),
        Some(json!({ "ai_config_mode": "global" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, alice_global) = send_req(&app, Method::GET, "/api/v1/me/ai", Some(&alice_jwt), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(alice_global["ai"].is_null());

    let (st, _) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&admin_jwt),
        Some(json!({ "ai_config_mode": "per_user" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, alice_restored) = send_req(&app, Method::GET, "/api/v1/me/ai", Some(&alice_jwt), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(alice_restored["configured"], true);
    assert_eq!(alice_restored["ai"]["provider"], "claude");

    // 7. Deleting Alice removes BOTH her stored user_ai_settings row AND her isolated agent home dir
    let alice_home = user_agent_home_root(&state.config, &alice_id);
    std::fs::create_dir_all(alice_home.join(".opencode")).unwrap();
    std::fs::write(alice_home.join(".opencode").join("session.json"), "{}").unwrap();
    assert!(alice_home.exists());

    let (st, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/users/{}", alice_id),
        Some(&admin_jwt),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(state.user_ai_repo.get(&alice_id).await.unwrap().is_none());
    assert!(!alice_home.exists());

    // 8. OpenAPI documents all new /api/v1/me/ai* routes and schemas
    let (st, doc) = send_req(&app, Method::GET, "/api/v1/openapi.json", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(doc["paths"]["/api/v1/me/ai"]["get"].is_object());
    assert!(doc["paths"]["/api/v1/me/ai"]["put"].is_object());
    assert!(doc["paths"]["/api/v1/me/ai"]["delete"].is_object());
    assert!(doc["paths"]["/api/v1/me/ai/providers"]["get"].is_object());
    assert!(doc["paths"]["/api/v1/me/ai/models"]["get"].is_object());
    assert!(doc["paths"]["/api/v1/me/ai/usage"]["get"].is_object());
    assert!(doc["paths"]["/api/v1/me/ai/test"]["post"].is_object());
    assert!(doc["components"]["schemas"]["AiConfigMode"].is_object());
    assert!(doc["components"]["schemas"]["UserAiSettingsResponse"].is_object());
}

#[tokio::test]
async fn test_two_users_jobs_use_own_keys_and_isolated_homes_while_scheduled_uses_global() {
    let tmp = TempDir::new().unwrap();
    let cfg = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let recorded = Arc::new(RecordedAiCalls::default());

    let user_repo = Arc::new(FakeUserRepository::default());
    let user_ai_repo = Arc::new(InMemoryUserAiSettingsRepository::new());
    let game_repo = Arc::new(FakeGameRepository::default());
    let artifact_repo = Arc::new(FakeArtifactRepository::default());
    let settings_repo = Arc::new(FakeSettingsRepository::default());

    // Configure global key + switch to per_user mode
    settings_repo
        .update_settings(&mut |s| {
            s.opencode_token_raw = Some("GLOBAL_SERVER_KEY".to_string());
            s.ai.set_key_for(AiProviderId::Opencode, Some("GLOBAL_SERVER_KEY".to_string()));
            s.ai.model = "opencode/global-model".to_string();
            s.opencode_model = "opencode/global-model".to_string();
            s.ai_config_mode = AiConfigMode::PerUser;
            s.refresh_masked_tokens();
            true
        })
        .await
        .unwrap();

    // Configure two distinct users with distinct keys & models
    let mut alice_ai = AiConfig {
        provider: AiProviderId::Opencode,
        transport: AiTransportMode::Cli,
        model: "opencode/alice-model".to_string(),
        connected: true,
        ..Default::default()
    };
    alice_ai.set_key_for(AiProviderId::Opencode, Some("ALICE_PERSONAL_KEY".to_string()));
    user_ai_repo.save("u-alice", &alice_ai).await.unwrap();

    let mut bob_ai = AiConfig {
        provider: AiProviderId::Opencode,
        transport: AiTransportMode::Cli,
        model: "opencode/bob-model".to_string(),
        connected: true,
        ..Default::default()
    };
    bob_ai.set_key_for(AiProviderId::Opencode, Some("BOB_PERSONAL_KEY".to_string()));
    user_ai_repo.save("u-bob", &bob_ai).await.unwrap();

    let mut g_alice = sample_game("game-alice");
    g_alice.repo = None;
    g_alice.strategy = None;
    g_alice.platform_repos.clear();
    let mut g_bob = sample_game("game-bob");
    g_bob.repo = None;
    g_bob.strategy = None;
    g_bob.platform_repos.clear();
    let mut g_sched = sample_game("game-sched");
    g_sched.status = GameStatus::NoProjectFound;
    g_sched.last_search_at = Some((Utc::now() - chrono::Duration::days(10)).to_rfc3339());
    g_sched.repo = None;
    g_sched.strategy = None;
    g_sched.platform_repos.clear();

    game_repo.upsert(&g_alice).await.unwrap();
    game_repo.upsert(&g_bob).await.unwrap();
    game_repo.upsert(&g_sched).await.unwrap();

    let state = AppState::from_parts_full(
        Arc::clone(&cfg),
        user_repo,
        user_ai_repo.clone(),
        Arc::new(InMemoryApiTokenRepository::new()),
        game_repo.clone(),
        artifact_repo,
        settings_repo,
        Arc::new(InMemoryUpstreamMetadataRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(CloudStorageRegistry::new_default()),
        Arc::new(RecordingAiProvider {
            recorded: Arc::clone(&recorded),
        }),
        Arc::new(RecordingBuildRunner {
            recorded: Arc::clone(&recorded),
            fail_build: true, // forces mark_job_failed -> diagnose_error_with_config too!
        }),
    );

    // Run build jobs for Alice and Bob (each triggers discovery + build + failed diagnosis!)
    state
        .scheduler
        .execute_build_job_for_user("game-alice".to_string(), Some("u-alice".to_string()))
        .await;
    state
        .scheduler
        .execute_build_job_for_user("game-bob".to_string(), Some("u-bob".to_string()))
        .await;

    // Run periodic scheduled check (must use GLOBAL_SERVER_KEY even in per_user mode!)
    state.scheduler.run_periodic_check(1).await;

    // Verify discoveries: Alice used ALICE_PERSONAL_KEY + .users/u-alice, Bob used BOB_PERSONAL_KEY + .users/u-bob, scheduled used GLOBAL_SERVER_KEY!
    {
        let discoveries = recorded.discoveries.lock().unwrap();
        assert_eq!(discoveries.len(), 3);
        assert_eq!(discoveries[0].0.as_deref(), Some("ALICE_PERSONAL_KEY"));
        assert!(discoveries[0].1.to_string_lossy().contains(".users/u-alice"));
        assert_eq!(discoveries[0].2, "opencode/alice-model");

        assert_eq!(discoveries[1].0.as_deref(), Some("BOB_PERSONAL_KEY"));
        assert!(discoveries[1].1.to_string_lossy().contains(".users/u-bob"));
        assert_eq!(discoveries[1].2, "opencode/bob-model");

        assert_eq!(discoveries[2].0.as_deref(), Some("GLOBAL_SERVER_KEY"));
        assert!(!discoveries[2].1.to_string_lossy().contains(".users/"));

        // Verify builds used each requester's own key & isolated home directory
        let builds = recorded.builds.lock().unwrap();
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].0.as_deref(), Some("ALICE_PERSONAL_KEY"));
        assert!(builds[0].1.to_string_lossy().contains(".users/u-alice"));
        assert_eq!(builds[1].0.as_deref(), Some("BOB_PERSONAL_KEY"));
        assert!(builds[1].1.to_string_lossy().contains(".users/u-bob"));

        // Verify error diagnoses also used each requester's own key & isolated home directory!
        let diagnoses = recorded.diagnoses.lock().unwrap();
        assert_eq!(diagnoses.len(), 2);
        assert_eq!(diagnoses[0].0.as_deref(), Some("ALICE_PERSONAL_KEY"));
        assert_eq!(diagnoses[1].0.as_deref(), Some("BOB_PERSONAL_KEY"));
    }

    // Verify full build logs redact each user's personal API key via SecretRedactor
    for (game_id, secret) in [
        ("game-alice", "ALICE_PERSONAL_KEY"),
        ("game-bob", "BOB_PERSONAL_KEY"),
    ] {
        let logs = cfg.build_logs().list(game_id);
        assert!(!logs.is_empty(), "expected a full build log for {}", game_id);
        let mut combined = String::new();
        for path in cfg.build_logs().files(game_id, &logs[0].id) {
            combined.push_str(&std::fs::read_to_string(path).unwrap());
        }
        assert!(
            !combined.contains(secret),
            "full build log for {} leaked personal API key",
            game_id
        );
        assert!(
            combined.contains("agent output echoed key=[REDACTED]"),
            "full build log for {} did not contain redacted marker",
            game_id
        );
    }

    // Verify if a user clears their key before a job starts, it fails cleanly WITHOUT using GLOBAL_SERVER_KEY!
    user_ai_repo.delete("u-alice").await.unwrap();
    let mut g_no_key = sample_game("game-cleared-key");
    g_no_key.status = GameStatus::Queued;
    game_repo.upsert(&g_no_key).await.unwrap();
    state
        .scheduler
        .execute_build_job_for_user("game-cleared-key".to_string(), Some("u-alice".to_string()))
        .await;
    let stored = game_repo.find_by_id("game-cleared-key").await.unwrap().unwrap();
    assert_eq!(stored.status, GameStatus::Failed);
    assert!(stored
        .error_diagnosis
        .as_deref()
        .unwrap_or("")
        .contains("personal AI agent is not configured"));
    // No extra build/discovery call was made with GLOBAL_SERVER_KEY!
    assert_eq!(recorded.builds.lock().unwrap().len(), 2);
}
