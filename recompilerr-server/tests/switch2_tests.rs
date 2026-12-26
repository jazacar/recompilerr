//! Nintendo Switch 2 console adapter, discovery, build metadata, work cleanup, and API flows.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::opencode_provider::{
    build_search_queries, candidate_matches_console,
};
use recompilerr_server::engine::builder::build_runner::{
    build_opencode_target_prompt, BuildRequest,
};
use recompilerr_server::engine::builder::work_cleaner::{clean_game, prepare_job};
use recompilerr_server::engine::console::console_adapter::ConsoleAdapter;
use recompilerr_server::engine::console::switch2_adapter::Switch2Adapter;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::fakes::sample_game::sample_game;

fn build_synthetic_zip(entry_name: &str, content: &[u8]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(entry_name, SimpleFileOptions::default())
        .unwrap();
    zip.write_all(content).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn test_switch2_adapter_inspection_title_ids_and_key_validation() {
    let adapter = Switch2Adapter;
    assert_eq!(adapter.id(), ConsoleId::Switch2);
    assert!(adapter.enabled());
    assert!(!adapter.future());

    // Base, update (+0x800), and DLC (+0x1000 + n) normalize to the same base TitleID
    assert_eq!(
        Switch2Adapter::base_title_id("0400123456780000").as_deref(),
        Some("0400123456780000")
    );
    assert_eq!(
        Switch2Adapter::base_title_id("0400123456780800").as_deref(),
        Some("0400123456780000")
    );
    assert_eq!(
        Switch2Adapter::base_title_id("0400123456781001").as_deref(),
        Some("0400123456780000")
    );

    // Base Switch 2 TitleID wins over update/DLC entries regardless of order
    let detected = Switch2Adapter::detect_title_id([
        "0400123456780800/update.nsp2",
        "0400123456780000/base.nsp2",
    ]);
    assert_eq!(detected.as_deref(), Some("0400123456780000"));

    // Filename cleanup strips Switch 2 tags, extensions, versions, brackets, and TitleIDs
    assert_eq!(
        Switch2Adapter::clean_title_from_filename(
            "Sample_Quest_Switch2_v1.2_[0400123456780000]_dump.zip"
        ),
        "Sample Quest"
    );
    assert_eq!(
        Switch2Adapter::clean_title_from_filename(
            "Sample.Game.v1.2.0400123456780000.zip"
        ),
        "Sample Game"
    );
    assert_eq!(
        Switch2Adapter::clean_title_from_filename(
            "Mario.Kart.8.Deluxe.v3.0.1.0400123456780000.zip"
        ),
        "Mario Kart 8 Deluxe"
    );

    let tmp = TempDir::new().unwrap();
    let zip_path = tmp.path().join("Sample_Quest_NS2.zip");
    std::fs::write(
        &zip_path,
        build_synthetic_zip("0400ABCDEF000000/exefs/main.nso", b"synthetic-switch2-data"),
    )
    .unwrap();
    let inspection = adapter
        .inspect_rom_archive(&zip_path, "Sample_Quest_NS2.zip")
        .unwrap();
    assert_eq!(inspection.title_id, "0400ABCDEF000000");
    assert_eq!(inspection.inferred_title.as_deref(), Some("Sample Quest"));
    assert!(inspection.summary.contains("Switch 2"));

    // Key validation accepts .keys and rejects non-.keys or empty files
    let ok_msg = adapter
        .validate_aux_key_file("switch2.keys", b"master_key_00 = 0000\nheader_key = 1111\n")
        .unwrap();
    assert!(ok_msg.contains("2 keys verified"));
    assert!(adapter.validate_aux_key_file("readme.txt", b"a=b").is_err());
    assert!(adapter.validate_aux_key_file("switch2.keys", b"").is_err());
}

#[test]
fn test_console_aware_discovery_and_build_prompt_for_switch2() {
    let mut game = sample_game("sample-sw2");
    game.console_id = ConsoleId::Switch2;
    game.title = "Sample Kart World".to_string();
    game.title_id = "0400111122220000".to_string();

    let queries = build_search_queries(&game);
    assert!(queries.iter().any(|q| q.contains("switch2") || q.contains("switch 2")));
    assert!(queries.iter().any(|q| q.contains("decomp")));

    // Switch 2 rejects Switch 1-only repositories and matches Switch 2 repos
    assert!(!candidate_matches_console(
        ConsoleId::Switch2,
        "0400111122220000",
        "sample kart world nintendo switch recompilation for windows"
    ));
    assert!(candidate_matches_console(
        ConsoleId::Switch2,
        "0400111122220000",
        "sample kart world nintendo switch 2 decompilation project for linux and windows"
    ));

    // Switch 1 rejects Switch 2-only repos unless Switch 1 is also supported
    assert!(!candidate_matches_console(
        ConsoleId::Switch,
        "0100152000022000",
        "sample kart switch 2 edition recompilation"
    ));
    assert!(candidate_matches_console(
        ConsoleId::Switch,
        "0100152000022000",
        "sample kart switch 1 & 2 static recompilation"
    ));

    // Build prompt carries Switch 2 metadata
    let tmp = TempDir::new().unwrap();
    let req = BuildRequest {
        game_id: game.id.clone(),
        console_id: ConsoleId::Switch2,
        game_title: game.title.clone(),
        title_id: game.title_id.clone(),
        repo_url: None,
        commit_hash: "abc1234".to_string(),
        version: "v0.1.0".to_string(),
        strategy: None,
        rom_path: None,
        keys_dir: None,
        work_dir: tmp.path().to_path_buf(),
        opencode_home: tmp.path().join("opencode"),
        opencode_token: None,
        opencode_model: "opencode/big-pickle".to_string(),
        opencode_fallback_model: "auto".to_string(),
        ai_provider: Default::default(),
        ai_transport: Default::default(),
        target_os: TargetOs::Windows,
        cpu_cores: 2,
        simulate: false,
        cancel: Default::default(),
        full_log: Default::default(),
        metrics_tx: None,
    };
    let prompt = build_opencode_target_prompt(&req, "rom.zip", "keys/switch2", tmp.path());
    assert!(prompt.contains("Nintendo Switch 2 (switch2"));
}

#[test]
fn test_work_cleaner_removes_switch2_dumps_and_keys() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    prepare_job(&config, "sw2-game").unwrap();

    let repo_dir = config.work_dir.join("sw2-game").join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let dump_nsp2 = repo_dir.join("extracted.nsp2");
    let dump_xci2 = repo_dir.join("extracted.xci2");
    let dump_keys = repo_dir.join("switch2.keys");
    let keep_obj = config.work_dir.join("sw2-game").join("cache").join("unit.o");
    std::fs::write(&dump_nsp2, b"synthetic").unwrap();
    std::fs::write(&dump_xci2, b"synthetic").unwrap();
    std::fs::write(&dump_keys, b"key_00 = 0000").unwrap();
    std::fs::write(&keep_obj, b"compiled object").unwrap();

    clean_game(&config, "sw2-game").unwrap();
    assert!(!dump_nsp2.exists(), "nsp2 should be removed after build");
    assert!(!dump_xci2.exists(), "xci2 should be removed after build");
    assert!(!dump_keys.exists(), "switch2.keys should be removed after build");
    assert!(keep_obj.exists(), "reusable object cache should remain");
}

#[tokio::test]
async fn test_switch2_api_console_keys_upload_and_filtering() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let keys_dir = config.keys_dir();
    let state = AppState::from_config(config).await.unwrap();
    let app = build_router(state);

    // Setup admin
    let setup_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/setup")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "username": "admin", "password": "AdminPassword123!" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(setup_resp.status(), StatusCode::CREATED);
    let setup_json: Value = serde_json::from_slice(
        &setup_resp.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    let token = setup_json["token"].as_str().unwrap().to_string();

    // 1. /api/v1/consoles lists switch2 as enabled and non-future
    let consoles_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/consoles")
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(consoles_resp.status(), StatusCode::OK);
    let consoles: Value = serde_json::from_slice(
        &consoles_resp.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    let sw2 = consoles
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "switch2")
        .expect("switch2 console must be registered");
    assert_eq!(sw2["enabled"], true);
    assert_eq!(sw2["future"], false);

    // 2. Upload Switch 2 keys -> stored separately under <DATA_DIR>/keys/switch2/
    let boundary = "switch2-keys-boundary";
    let multipart_body = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"switch2.keys\"\r\nContent-Type: text/plain\r\n\r\nmaster_key_00 = 0123456789ABCDEF\r\n--{b}--\r\n",
        b = boundary
    );
    let keys_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/consoles/switch2/keys")
                .header("authorization", format!("Bearer {}", token))
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(multipart_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(keys_resp.status(), StatusCode::OK);
    let keys_json: Value = serde_json::from_slice(
        &keys_resp.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(keys_json["id"], "switch2");
    assert_eq!(keys_json["aux_status"], "configured");
    assert!(keys_dir.join("switch2").join("switch2.keys").exists());
    assert!(!keys_dir.join("switch").join("switch2.keys").exists());

    // 3. Upload a synthetic Switch 2 .zip backup
    let rom_bytes = build_synthetic_zip("0400999988880000/exefs/main.nso", b"synthetic-sw2-rom");
    let init_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/uploads")
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "file_name": "Sample_Switch2_Game.zip",
                        "total_bytes": rom_bytes.len(),
                        "console_id": "switch2",
                        "game_name": "Sample Switch 2 Title",
                        "auto_recompile": false,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(init_resp.status(), StatusCode::CREATED);
    let session: Value = serde_json::from_slice(
        &init_resp.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    let upload_id = session["id"].as_str().unwrap();

    let chunk_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri(format!("/api/v1/uploads/{}", upload_id))
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", "application/octet-stream")
                .body(Body::from(rom_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(chunk_resp.status(), StatusCode::OK);

    let complete_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/v1/uploads/{}/complete", upload_id))
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(complete_resp.status(), StatusCode::CREATED);
    let created: Value = serde_json::from_slice(
        &complete_resp.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(created["console_id"], "switch2");
    assert_eq!(created["title_id"], "0400999988880000");

    // 4. Filtering games by console=switch2 vs console=switch works cleanly
    let sw2_games_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/games?console=switch2")
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sw2_games_resp.status(), StatusCode::OK);
    let sw2_games: Value = serde_json::from_slice(
        &sw2_games_resp.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(sw2_games.as_array().unwrap().len(), 1);
    assert_eq!(sw2_games[0]["title"], "Sample Switch 2 Title");

    let sw1_games_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/games?console=switch")
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let sw1_games: Value = serde_json::from_slice(
        &sw1_games_resp.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert!(sw1_games.as_array().unwrap().is_empty());
}
