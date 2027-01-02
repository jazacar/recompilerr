use std::path::Path;

use axum::body::Body;
use axum::http::{header::CONTENT_TYPE, Method, Request, StatusCode};
use chrono::Utc;
use recompilerr_server::api::router::{build_router, ApiDoc};
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::gpu_vendor::GpuVendor;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    build_opencode_target_prompt, BuildRequest,
};
use serde_json::json;
use tempfile::TempDir;
use tower::ServiceExt;
use utoipa::OpenApi;

fn sample_game(id: &str) -> Game {
    let now = Utc::now().to_rfc3339();
    Game {
        id: id.to_string(),
        console_id: ConsoleId::Switch,
        title: "Test Game".to_string(),
        initials: "TG".to_string(),
        title_id: "0100000000010000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: None,
        rom_file_name: None,
        rom_size_bytes: 0,
        rom_encrypted: false,
        status: GameStatus::Ready,
        progress: 100,
        progress_label: "Ready".to_string(),
        phase_index: 5,
        queue_position: None,
        stalled_since: None,
        build_activity: None,
        has_build: true,
        latest_build_size_bytes: 100,
        latest_build_at: Some(now.clone()),
        os_ready: TargetOsFlags {
            windows: true,
            linux: false,
            steamdeck: false,
            macos: false,
        },
        repo: None,
        platform_repos: vec![],
        last_search_at: None,
        update_summary: None,
        error_diagnosis: None,
        improvements: vec![],
        strategy: None,
        candidates: vec![],
        builds: vec![],
        pending_uploads: vec![],
        deleted_builds: vec![],
        logs: vec![],
        created_at: now.clone(),
        updated_at: now,
    }
}

fn sample_artifact(
    id: &str,
    game_id: &str,
    target_os: TargetOs,
    gpu_vendor: Option<GpuVendor>,
    file_path: &Path,
    created_at: &str,
) -> BuildArtifact {
    BuildArtifact {
        id: id.to_string(),
        game_id: game_id.to_string(),
        version: "v1.0.0".to_string(),
        commit_hash: "abc123".to_string(),
        target_os,
        gpu_vendor,
        file_name: format!("{id}.zip"),
        file_path: file_path.to_string_lossy().to_string(),
        size_bytes: 12,
        sha256: "00".repeat(32),
        is_current: true,
        created_at: created_at.to_string(),
        encrypted: false,
        repo_name: None,
        repo_url: None,
    }
}

fn sample_request(target_os: TargetOs, gpu_vendor: Option<GpuVendor>, dir: &Path) -> BuildRequest {
    BuildRequest {
        game_id: "g".to_string(),
        console_id: ConsoleId::Switch,
        game_title: "Super Game".to_string(),
        title_id: "0100000000010000".to_string(),
        repo_url: None,
        commit_hash: "abc123".to_string(),
        version: "v1.0.0".to_string(),
        strategy: None,
        rom_path: None,
        keys_dir: None,
        firmware_path: None,
        firmware_keys: Default::default(),
        work_dir: dir.to_path_buf(),
        opencode_home: dir.to_path_buf(),
        opencode_token: None,
        opencode_model: "opencode/test".to_string(),
        opencode_fallback_model: "auto".to_string(),
        ai_provider: Default::default(),
        ai_transport: Default::default(),
        target_os,
        gpu_vendor,
        cpu_cores: 2,
        memory_limit_mb: None,
        simulate: true,
        cancel: Default::default(),
        full_log: Default::default(),
        metrics_tx: None,
    }
}

#[test]
fn gpu_vendor_round_trips_serde_and_storage_values() {
    for vendor in GpuVendor::ALL {
        let json = serde_json::to_string(&vendor).unwrap();
        let expected = format!("\"{}\"", vendor.as_str());
        assert_eq!(json, expected);
        let parsed: GpuVendor = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, vendor);
        assert_eq!(GpuVendor::from_storage_value(vendor.as_str()), Some(vendor));
    }
    assert_eq!(
        GpuVendor::from_storage_value("amd-dedicated"),
        Some(GpuVendor::AmdDedicated)
    );
    assert_eq!(
        GpuVendor::from_storage_value("AMD-INTEGRATED"),
        Some(GpuVendor::AmdIntegrated)
    );
    assert_eq!(GpuVendor::from_storage_value("unknown"), None);
}

#[test]
fn build_prompt_includes_gpu_target_guidance() {
    let dir = TempDir::new().unwrap();
    for vendor in GpuVendor::ALL {
        let req = sample_request(TargetOs::Linux, Some(vendor), dir.path());
        let prompt = build_opencode_target_prompt(&req, "rom.zip", "keys/", dir.path());
        assert!(prompt.contains("GPU TARGET:"));
        assert!(prompt.contains(vendor.display_name()));
        assert!(prompt.contains(vendor.as_str()));
        assert!(prompt.contains(vendor.prompt_guidance()));
    }

    let plain_req = sample_request(TargetOs::Windows, None, dir.path());
    let plain_prompt = build_opencode_target_prompt(&plain_req, "rom.zip", "keys/", dir.path());
    assert!(!plain_prompt.contains("GPU TARGET:"));
}

#[test]
fn openapi_schema_registers_gpu_vendor() {
    let doc = ApiDoc::openapi();
    let json = serde_json::to_value(&doc).unwrap();
    let schema = &json["components"]["schemas"]["GpuVendor"];
    assert!(schema.is_object(), "GpuVendor missing from OpenAPI schema");
    let enum_vals: Vec<&str> = schema["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        enum_vals,
        vec!["nvidia", "amd_dedicated", "amd_integrated", "intel"]
    );
}

#[tokio::test]
async fn artifacts_coexist_and_retain_per_os_and_gpu_slot() {
    let dir = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(dir.path(), true).unwrap();
    let state = AppState::from_config(config).await.unwrap();

    state.game_repo.upsert(&sample_game("g1")).await.unwrap();

    let nvidia_old = sample_artifact(
        "nv-1",
        "g1",
        TargetOs::Windows,
        Some(GpuVendor::Nvidia),
        &dir.path().join("nv1.zip"),
        "2026-01-01T00:00:00Z",
    );
    let nvidia_new = sample_artifact(
        "nv-2",
        "g1",
        TargetOs::Windows,
        Some(GpuVendor::Nvidia),
        &dir.path().join("nv2.zip"),
        "2026-01-02T00:00:00Z",
    );
    let amd_d = sample_artifact(
        "amd-d-1",
        "g1",
        TargetOs::Windows,
        Some(GpuVendor::AmdDedicated),
        &dir.path().join("amdd.zip"),
        "2026-01-02T00:00:00Z",
    );
    let intel = sample_artifact(
        "intel-1",
        "g1",
        TargetOs::Windows,
        Some(GpuVendor::Intel),
        &dir.path().join("intel.zip"),
        "2026-01-02T00:00:00Z",
    );
    let legacy = sample_artifact(
        "legacy-1",
        "g1",
        TargetOs::Windows,
        None,
        &dir.path().join("legacy.zip"),
        "2026-01-01T00:00:00Z",
    );

    state
        .artifact_repo
        .insert_and_mark_current(&nvidia_old)
        .await
        .unwrap();
    state
        .artifact_repo
        .insert_and_mark_current(&nvidia_new)
        .await
        .unwrap();
    state
        .artifact_repo
        .insert_and_mark_current(&amd_d)
        .await
        .unwrap();
    state
        .artifact_repo
        .insert_and_mark_current(&intel)
        .await
        .unwrap();
    state
        .artifact_repo
        .insert_and_mark_current(&legacy)
        .await
        .unwrap();

    assert_eq!(
        state
            .artifact_repo
            .find_current_for_game_os_gpu("g1", TargetOs::Windows, Some(GpuVendor::Nvidia))
            .await
            .unwrap()
            .map(|a| a.id),
        Some("nv-2".to_string())
    );
    assert_eq!(
        state
            .artifact_repo
            .find_current_for_game_os_gpu("g1", TargetOs::Windows, Some(GpuVendor::AmdDedicated))
            .await
            .unwrap()
            .map(|a| a.id),
        Some("amd-d-1".to_string())
    );
    assert_eq!(
        state
            .artifact_repo
            .find_current_for_game_os_gpu("g1", TargetOs::Windows, Some(GpuVendor::Intel))
            .await
            .unwrap()
            .map(|a| a.id),
        Some("intel-1".to_string())
    );
    assert!(state
        .artifact_repo
        .find_current_for_game_os_gpu("g1", TargetOs::Windows, Some(GpuVendor::AmdIntegrated))
        .await
        .unwrap()
        .is_none());

    let pruned = state
        .artifact_repo
        .enforce_retention("g1", "last1")
        .await
        .unwrap();
    let pruned_ids: Vec<String> = pruned.into_iter().map(|a| a.id).collect();
    assert_eq!(pruned_ids, vec!["nv-1".to_string()]);

    state
        .game_repo
        .save_job(
            "g1",
            true,
            Some(&[TargetOs::Windows]),
            Some(GpuVendor::AmdDedicated),
            None,
        )
        .await
        .unwrap();
    let jobs = state.game_repo.list_jobs().await.unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].gpu_vendor, Some(GpuVendor::AmdDedicated));
}

#[tokio::test]
async fn download_endpoint_rejects_unknown_gpu_vendor_and_filters_by_gpu() {
    let dir = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(dir.path(), true).unwrap();
    let state = AppState::from_config(config).await.unwrap();

    state.game_repo.upsert(&sample_game("g1")).await.unwrap();
    let nv_file = state.config.builds_dir.join("nv.zip");
    let amd_file = state.config.builds_dir.join("amd.zip");
    std::fs::create_dir_all(&state.config.builds_dir).unwrap();
    std::fs::write(&nv_file, b"nvidia-build").unwrap();
    std::fs::write(&amd_file, b"amd-int-buil").unwrap();

    state
        .artifact_repo
        .insert_and_mark_current(&sample_artifact(
            "art-nv",
            "g1",
            TargetOs::Windows,
            Some(GpuVendor::Nvidia),
            &nv_file,
            "2026-01-01T00:00:00Z",
        ))
        .await
        .unwrap();
    state
        .artifact_repo
        .insert_and_mark_current(&sample_artifact(
            "art-amd",
            "g1",
            TargetOs::Windows,
            Some(GpuVendor::AmdIntegrated),
            &amd_file,
            "2026-01-02T00:00:00Z",
        ))
        .await
        .unwrap();

    let app = build_router(state);

    let setup_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/setup")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "gpuadmin", "password": "AdminPassword123!" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let setup_bytes = axum::body::to_bytes(setup_resp.into_body(), 4096)
        .await
        .unwrap();
    let setup_json: serde_json::Value = serde_json::from_slice(&setup_bytes).unwrap();
    let token = setup_json["token"].as_str().unwrap();

    let bad_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/games/g1/download?os=windows&gpu=matrox")
                .header("Authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

    let missing_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/games/g1/download?os=windows&gpu=intel")
                .header("Authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    let ok_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/games/g1/download?os=windows&gpu=nvidia")
                .header("Authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(ok_resp.into_body(), 1024)
        .await
        .unwrap();
    assert_eq!(&body[..], b"nvidia-build");
}
