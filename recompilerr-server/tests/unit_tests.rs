mod fakes;

use std::io::{Read, Write};
use std::sync::Arc;

use chrono::{Utc, Weekday};
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::blackout_window::BlackoutWindow;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::check_frequency::CheckFrequency;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::game::{
    format_version_and_commit, is_placeholder_version, is_real_commit_hash, is_same_commit,
    sanitize_commit_hash, Game,
};
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::project_candidate::ProjectCandidate;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::recomp_job::merge_targets;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::model::user::User;
use recompilerr_server::data::model::user_role::UserRole;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::opencode_fallback::{
    allowed_job_models, classify_fallback_reason, format_fallback_log, normalize_fallback_setting,
    resolve_fallback_model,
};
use recompilerr_server::engine::ai::opencode_provider::{
    assess_candidate_feasibility, assess_readme_feasibility, build_candidate_evaluation_prompt,
    build_game_keywords, build_search_queries, extract_json_object, format_github_http_failure,
    parse_ai_triage_decision, parse_opencode_go_usage_json, parse_opencode_models_output,
    parse_opencode_stats_json, rank_candidates, text_matches_game, CandidateDossier, CandidateMeta,
};
use recompilerr_server::engine::builder::build_refusal::BuildRefusal;
use recompilerr_server::engine::builder::build_runner::{is_same_git_repo, BUILD_CANCELLED};
use recompilerr_server::engine::builder::work_cleaner::{
    parse_git_origin_url, read_safe_git_origin_url, reset_for_candidate_switch_in, WorkRoot,
};
use recompilerr_server::engine::builder::portable_packager::package_portable_zip;
use recompilerr_server::engine::cloud::cloud_path::{format_cloud_uri, is_cloud_uri, parse_cloud_uri};
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::google_drive_provider::extract_oauth_code_from_input;
use recompilerr_server::engine::console::console_adapter::{ConsoleAdapter, RomInspection};
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::console::switch_adapter::SwitchAdapter;
use recompilerr_server::engine::cover::cover_fetcher::{
    detect_cover_bytes_extension, pick_best_nintendo_eu_image,
};
use recompilerr_server::engine::scheduler::recomp_scheduler::is_in_blackout_at;
use recompilerr_server::util::file_progress::FileProgress;
use recompilerr_server::util::crypto::{
    decoy_password_hash, hash_password, is_masked, load_or_create_jwt_secret, mask_key, mask_password,
    sign_jwt, verify_jwt, verify_password, JwtClaims,
};
use recompilerr_server::util::zip_crypto::{
    decrypt_zip_to_plain_streaming, encrypt_zip_aes256_streaming, inspect_zip_archive,
    is_zip_encrypted,
};
use recompilerr_server::util::terminal_text::{command_text, strip_ansi_codes};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::fakes::fake_ai_provider::FakeAiProvider;
use crate::fakes::fake_artifact_repository::FakeArtifactRepository;
use crate::fakes::fake_build_runner::FakeBuildRunner;
use crate::fakes::fake_cloud_provider::FakeCloudStorageProvider;
use crate::fakes::fake_game_repository::FakeGameRepository;
use crate::fakes::fake_settings_repository::FakeSettingsRepository;
use crate::fakes::fake_user_repository::FakeUserRepository;

#[test]
fn test_blackout_window_daytime_and_weekend() {
    let rules = vec![
        BlackoutWindow {
            id: "r1".to_string(),
            start: "09:00".to_string(),
            end: "23:00".to_string(),
            days: vec!["L", "M", "X", "J", "V"]
                .into_iter()
                .map(String::from)
                .collect(),
        },
        BlackoutWindow {
            id: "r2".to_string(),
            start: "11:00".to_string(),
            end: "16:00".to_string(),
            days: vec!["S", "D"].into_iter().map(String::from).collect(),
        },
    ];

    // Disabled -> always false
    assert_eq!(is_in_blackout_at(Weekday::Mon, 12 * 60, false, &rules), (false, None));

    // Exact start inclusive (09:00 Monday)
    assert_eq!(
        is_in_blackout_at(Weekday::Mon, 9 * 60, true, &rules),
        (true, Some("23:00".to_string()))
    );
    // Exact end exclusive (23:00 Monday)
    assert_eq!(is_in_blackout_at(Weekday::Mon, 23 * 60, true, &rules), (false, None));
    // Before start (08:59 Wednesday)
    assert_eq!(
        is_in_blackout_at(Weekday::Wed, 8 * 60 + 59, true, &rules),
        (false, None)
    );
    // Weekend daytime (14:00 Saturday)
    assert_eq!(
        is_in_blackout_at(Weekday::Sat, 14 * 60, true, &rules),
        (true, Some("16:00".to_string()))
    );
    // Weekend evening (18:00 Sunday)
    assert_eq!(
        is_in_blackout_at(Weekday::Sun, 18 * 60, true, &rules),
        (false, None)
    );
}

#[test]
fn test_blackout_window_overnight_rollover() {
    let rules = vec![BlackoutWindow {
        id: "night".to_string(),
        start: "22:00".to_string(),
        end: "06:00".to_string(),
        days: vec!["L", "V"].into_iter().map(String::from).collect(),
    }];

    // Monday 23:30 -> inside overnight window
    assert_eq!(
        is_in_blackout_at(Weekday::Mon, 23 * 60 + 30, true, &rules),
        (true, Some("06:00".to_string()))
    );
    // Tuesday 03:00 -> rollover from Monday's overnight window!
    assert_eq!(
        is_in_blackout_at(Weekday::Tue, 3 * 60, true, &rules),
        (true, Some("06:00".to_string()))
    );
    // Tuesday 06:00 -> window ended
    assert_eq!(
        is_in_blackout_at(Weekday::Tue, 6 * 60, true, &rules),
        (false, None)
    );
    // Saturday 02:00 -> rollover from Friday!
    assert_eq!(
        is_in_blackout_at(Weekday::Sat, 2 * 60, true, &rules),
        (true, Some("06:00".to_string()))
    );
    // Sunday 02:00 -> Saturday was not in rule -> outside window
    assert_eq!(
        is_in_blackout_at(Weekday::Sun, 2 * 60, true, &rules),
        (false, None)
    );
}

#[test]
fn test_switch_adapter_zip_and_title_id_inspection() {
    let tmp = TempDir::new().unwrap();
    let adapter = SwitchAdapter;

    // 1. Valid zip with TitleID in internal entry
    let zip_path = tmp.path().join("my_switch_dump.zip");
    {
        let file = std::fs::File::create(&zip_path).unwrap();
        let mut zw = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        zw.start_file("010093801237C000/exefs/main.nso", opts)
            .unwrap();
        zw.write_all(b"NSO0-BINARY-DATA").unwrap();
        zw.finish().unwrap();
    }

    let info = adapter
        .inspect_rom_archive(&zip_path, "my_switch_dump.zip")
        .unwrap();
    assert_eq!(info.title_id, "010093801237C000");
    assert_eq!(info.inferred_title.as_deref(), Some("Metroid Dread"));
    assert_eq!(info.entry_count, 1);

    // 2. Reject invalid non-zip file
    let bad_path = tmp.path().join("corrupt.zip");
    std::fs::write(&bad_path, b"not a zip at all").unwrap();
    assert!(adapter.inspect_rom_archive(&bad_path, "corrupt.zip").is_err());

    // 3. Reject empty zip
    let empty_zip = tmp.path().join("empty.zip");
    {
        let file = std::fs::File::create(&empty_zip).unwrap();
        let zw = ZipWriter::new(file);
        zw.finish().unwrap();
    }
    assert!(adapter.inspect_rom_archive(&empty_zip, "empty.zip").is_err());

    // 4. Keys validation
    let valid_keys = b"header_key = 0123456789ABCDEF\nmaster_key_00 = FEDCBA9876543210\n";
    let key_msg = adapter
        .validate_aux_key_file("prod.keys", valid_keys)
        .unwrap();
    assert!(key_msg.contains("2 keys verified"));
    assert!(adapter.validate_aux_key_file("readme.txt", valid_keys).is_err());
}

#[test]
fn test_crypto_password_jwt_masking_and_secret_persistence() {
    let hash = hash_password("Recompilerr2026!").unwrap();
    assert!(verify_password("Recompilerr2026!", &hash));
    assert!(!verify_password("WrongPassword!", &hash));

    let user = User {
        id: "u-1".to_string(),
        username: "admin".to_string(),
        display_name: "Admin User".to_string(),
        initials: "AU".to_string(),
        role: UserRole::Admin,
        active: true,
        password_hash: hash,
        last_login_at: None,
        created_at: Utc::now().to_rfc3339(),
        ai_configured: false,
    };

    let token = sign_jwt(&user, "super-secret-key", false).unwrap();
    let claims = verify_jwt(&token, "super-secret-key").unwrap();
    assert_eq!(claims.sub, "u-1");
    assert_eq!(claims.username, "admin");
    assert_eq!(claims.role, UserRole::Admin);
    assert!(verify_jwt(&token, "different-secret").is_err());

    let tmp = TempDir::new().unwrap();
    let s1 = load_or_create_jwt_secret(None, tmp.path()).unwrap();
    assert_eq!(s1.len(), 64); // 32-byte hex
    let s2 = load_or_create_jwt_secret(None, tmp.path()).unwrap();
    assert_eq!(s1, s2);
}

#[test]
fn test_labels_of_saved_secrets() {
    let dots = Some("••••••••".to_string());
    for nothing in [None, Some(""), Some("  ")] {
        assert_eq!((mask_password(nothing), mask_key(nothing)), (None, None));
    }
    let long = "sample-".repeat(20);
    for password in ["test", "sample-phrase", "sample phrase ñ", long.as_str()] {
        assert_eq!(mask_password(Some(password)), dots);
    }
    assert_eq!(mask_key(Some("sample_key_01234567")), dots);
    assert_eq!(mask_key(Some(" sample_key_0123456789 ")), Some("••••••••6789".to_string()));

    // Also the text of earlier versions
    for text in ["••••••••", "••••••••6789", "sample_k••••6789"] {
        assert!(is_masked(text), "{text}");
    }
    assert!(!is_masked("sample•phrase••"));
}

#[tokio::test]
async fn test_scheduler_pipeline_with_fakes_success_and_failure() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());

    let user_repo = Arc::new(FakeUserRepository::new());
    let game_repo = Arc::new(FakeGameRepository::new());
    let artifact_repo = Arc::new(FakeArtifactRepository::new());
    let initial_settings = AppSettings {
        retention: "last1".to_string(),
        ..Default::default()
    };
    let settings_repo = Arc::new(FakeSettingsRepository::new(initial_settings));

    let state = AppState::from_parts(
        Arc::clone(&config),
        user_repo,
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::clone(&artifact_repo) as Arc<dyn ArtifactRepository>,
        settings_repo,
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );

    let now = Utc::now().to_rfc3339();
    let seed_game = Game {
        id: "metroid-dread".to_string(),
        console_id: ConsoleId::Switch,
        title: "Metroid Dread".to_string(),
        initials: "MD".to_string(),
        title_id: "010093801237C000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: None,
        rom_file_name: Some("metroid.zip".to_string()),
        rom_size_bytes: 1024,
        rom_encrypted: false,
        status: GameStatus::Uncompiled,
        progress: 0,
        progress_label: None,
        phase_index: 0,
        queue_position: None,
        stalled_since: None,
        build_activity: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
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
    };
    game_repo.upsert(&seed_game).await.unwrap();

    let mut sse_rx = state.sse_tx.subscribe();
    state
        .scheduler
        .execute_build_job("metroid-dread".to_string())
        .await;

    let updated = game_repo.find_by_id("metroid-dread").await.unwrap().unwrap();
    assert_eq!(updated.status, GameStatus::Ready);
    assert!(updated.has_build);
    assert_eq!(updated.progress, 100);
    assert!(updated.os_ready.windows);

    let artifacts = artifact_repo.list_by_game("metroid-dread").await.unwrap();
    assert_eq!(artifacts.len(), 1);
    assert!(std::path::Path::new(&artifacts[0].file_path).exists());
    // Verify the packaged artifact is a genuine zip file
    let zip_file = std::fs::File::open(&artifacts[0].file_path).unwrap();
    let zip = zip::ZipArchive::new(zip_file).unwrap();
    assert!(!zip.is_empty());

    // Verify SSE broadcast occurred
    assert!(sse_rx.try_recv().is_ok());

    // Now test failure preserves existing build and sets error_diagnosis
    let failing_state = AppState::from_parts(
        Arc::clone(&config),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::clone(&artifact_repo) as Arc<dyn ArtifactRepository>,
        Arc::new(FakeSettingsRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::failing()),
    );

    failing_state
        .scheduler
        .execute_build_job("metroid-dread".to_string())
        .await;

    let failed = game_repo.find_by_id("metroid-dread").await.unwrap().unwrap();
    assert_eq!(failed.status, GameStatus::Failed);
    assert!(failed.has_build); // Previous build preserved!
    assert!(failed
        .error_diagnosis
        .as_deref()
        .unwrap_or("")
        .contains("Fake diagnosis"));

    // Verify retention prunes older artifacts
    let extra = BuildArtifact {
        id: "art-old".to_string(),
        game_id: "metroid-dread".to_string(),
        version: "v0.1.0".to_string(),
        commit_hash: "0000001".to_string(),
        target_os: TargetOs::Windows,
        gpu_vendor: None,
        file_name: "old.zip".to_string(),
        file_path: tmp.path().join("old.zip").to_string_lossy().to_string(),
        size_bytes: 10,
        sha256: "abc".to_string(),
        is_current: false,
        created_at: "2025-01-01T00:00:00Z".to_string(),
        encrypted: false,
        repo_name: None,
        repo_url: None,
    };
    artifact_repo.insert_raw(&extra).await.unwrap();
    let pruned = artifact_repo
        .enforce_retention("metroid-dread", "last1")
        .await
        .unwrap();
    assert_eq!(pruned.len(), 1);
    assert_eq!(pruned[0].id, "art-old");
}

#[test]
fn test_opencode_discovery_helpers_and_strict_packager() {
    let mk_keywords = build_game_keywords("Mario Kart 8 Deluxe");
    assert!(mk_keywords.contains(&"mk8dx".to_string()));
    assert!(mk_keywords.contains(&"mk8".to_string()));

    let smpj_keywords = build_game_keywords("Super Mario Party Jamboree");
    assert!(smpj_keywords.contains(&"smpj".to_string()));
    assert!(smpj_keywords.contains(&"jamboree".to_string()));

    let now = Utc::now().to_rfc3339();
    let mk_game = Game {
        id: "mario-kart-8-deluxe".to_string(),
        console_id: ConsoleId::Switch,
        title: "Mario Kart 8 Deluxe".to_string(),
        initials: "MK".to_string(),
        title_id: "0100152000022000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: None,
        rom_file_name: None,
        rom_size_bytes: 0,
        rom_encrypted: false,
        status: GameStatus::Uncompiled,
        progress: 0,
        progress_label: None,
        phase_index: 0,
        queue_position: None,
        stalled_since: None,
        build_activity: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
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
    };
    let queries = build_search_queries(&mk_game);
    assert!(queries.iter().any(|q| q.contains("0100152000022000")));
    assert!(queries.iter().any(|q| q.contains("mk8dx")));

    let raw_reply = "> build · big-pickle\n```json\n{\"found\": true, \"repo_full_name\": \"owner/repo\"}\n```";
    let json_slice = extract_json_object(raw_reply).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(json_slice).unwrap();
    assert_eq!(parsed["found"], true);
    assert_eq!(parsed["repo_full_name"], "owner/repo");

    let models = parse_opencode_models_output(
        "opencode-go/deepseek-v4.1-flash\nopencode/flint-v1.1-free\nopencode/big-pickle\n> ignored header\n",
    );
    assert_eq!(models[0], "opencode/big-pickle");
    assert_eq!(models[1], "opencode/flint-v1.1-free");
    assert_eq!(models[2], "opencode-go/deepseek-v4.1-flash");

    // Strict game matching must never confuse Mario Kart World with Mario Kart 8 Deluxe or SMPJ
    assert!(!text_matches_game(
        "Super Mario Party Jamboree",
        "0100965017338800",
        "adriadam10/mkw-recomp Mario Kart World static recompilation for Windows PC"
    ));
    assert!(!text_matches_game(
        "Mario Kart 8 Deluxe",
        "0100152000022000",
        "adriadam10/mkw-recomp Mario Kart World static recompilation for Windows PC"
    ));
    assert!(!text_matches_game(
        "Mario Kart 8 Deluxe",
        "0100152000022000",
        "STS78721/MKW-THWOMP Mario Kart World static recompilation requiring 8 GB RAM"
    ));
    assert!(text_matches_game(
        "Super Mario Party Jamboree",
        "0100965017338800",
        "STS78721/SMPJ-DiceBreaker 100% Pure-Rust native PC static recompilation of Super Mario Party Jamboree"
    ));
    assert!(!text_matches_game(
        "Mario Kart 8 Deluxe",
        "0100152000022000",
        "STS78721/MKW-THWOMP Mario Kart World static recompilation requiring 8 GB RAM"
    ));
    assert!(text_matches_game(
        "Mario Kart 8 Deluxe",
        "0100152000022000",
        "example/mk8dx-recomp Mario Kart 8 Deluxe static recompilation for Windows"
    ));

    // OpenCode Go quota parser (5h rolling, weekly, monthly)
    let go_json = r#"{
      "usage": {
        "rolling": { "status": "ok", "percent": 30, "resetsAt": "2026-12-23T21:00:00.000Z" },
        "weekly": { "status": "ok", "percent": 45, "resetsAt": "2026-12-28T00:00:00.000Z" },
        "monthly": { "status": "ok", "percent": 12.5, "resetsAt": "2027-01-01T00:00:00.000Z" }
      }
    }"#;
    let (rolling, weekly, monthly) = parse_opencode_go_usage_json(go_json).unwrap();
    assert_eq!(rolling.unwrap().remaining_percent, 70.0);
    assert_eq!(weekly.unwrap().remaining_percent, 55.0);
    assert_eq!(monthly.unwrap().remaining_percent, 87.5);

    // OpenCode CLI local stats JSON parser
    let stats_json = r#"{
      "sessions": 7, "prompts": 42, "cost": 2.35,
      "tokens": { "input": 100000, "output": 25000, "reasoning": 50000, "cache": { "read": 500000 } }
    }"#;
    let parsed_stats = parse_opencode_stats_json(stats_json).unwrap();
    assert_eq!(parsed_stats.sessions, 7);
    assert_eq!(parsed_stats.prompts, 42);
    assert_eq!(parsed_stats.cache_read_tokens, 500000);

    // ANSI escape code stripping for clean UI logs
    assert_eq!(
        strip_ansi_codes("\x1b[90mwaiting for 1 background job\x1b[0m"),
        "waiting for 1 background job"
    );
    for (raw, text) in [
        ("\x1b[0m\n> build\r\n\n\x1b[91m\x1b[1mError: \x1b[0mno key\n", "> build\n\nError: no key"),
        ("\x1b]8;;https://a.example\x1b\\link\x1b]8;;\x07 end", "link end"),
        ("\x1b]0;title\x07a\x1b(Bb\x1b[?25l\x1b7c\td\x08", "abc\td"),
        ("ends in the middle \x1b[9", "ends in the middle"),
    ] {
        assert_eq!(command_text(raw.as_bytes()), text);
    }

    // CoverFetcher helpers: magic bytes, Nintendo EU ranking
    assert_eq!(detect_cover_bytes_extension(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
    assert_eq!(detect_cover_bytes_extension(&[0x89, 0x50, 0x4E, 0x47]), Some("png"));
    assert_eq!(detect_cover_bytes_extension(b"<html>error</html>"), None);

    let docs = vec![
        serde_json::json!({
            "title": "Mario Kart World",
            "image_url_sq_s": "https://www.nintendo.com/eu/mkw.jpg"
        }),
        serde_json::json!({
            "title": "Mario Kart 8 Deluxe",
            "image_url": "https://www.nintendo.com/eu/05_packshots/PS_NSwitch_MarioKart8Deluxe_PEGI_image500w.jpg",
            "image_url_sq_s": "https://www.nintendo.com/eu/sq_mk8.jpg"
        }),
    ];
    let (chosen_url, is_packshot) = pick_best_nintendo_eu_image("Mario Kart 8 Deluxe", &docs).unwrap();
    assert!(is_packshot);
    assert!(chosen_url.contains("MarioKart8Deluxe"));

    // In real production mode (allow_stub_fallback = false), packaging an empty staged dir MUST fail
    let tmp = TempDir::new().unwrap();
    let empty_staged = tmp.path().join("staged");
    std::fs::create_dir_all(&empty_staged).unwrap();
    let err = package_portable_zip(
        "mario-kart-8-deluxe",
        "Mario Kart 8 Deluxe",
        "0100152000022000",
        "v1.0.0",
        "abc1234",
        TargetOs::Windows,
        Some(&empty_staged),
        &tmp.path().join("builds"),
        false,
        None,
        &Default::default(),
    );
    assert!(err.is_err());

    // Packager must include portable binaries while excluding recompilerr-saves/
    let populated_staged = tmp.path().join("staged-saves-test");
    std::fs::create_dir_all(populated_staged.join("recompilerr-saves")).unwrap();
    std::fs::write(populated_staged.join("game.exe"), vec![b'M', b'Z', 0, 1]).unwrap();
    std::fs::write(
        populated_staged.join("recompilerr-saves").join("slot0.sav"),
        b"DO-NOT-PACK",
    )
    .unwrap();
    let pkg = package_portable_zip(
        "mario-kart-8-deluxe",
        "Mario Kart 8 Deluxe",
        "0100152000022000",
        "v1.0.0",
        "abc1234",
        TargetOs::Windows,
        Some(&populated_staged),
        &tmp.path().join("builds"),
        false,
        None,
        &Default::default(),
    )
    .unwrap();
    let zip_file = std::fs::File::open(&pkg.file_path).unwrap();
    let mut archive = zip::ZipArchive::new(zip_file).unwrap();
    let names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().unwrap().to_string())
        .collect();
    assert!(names.iter().any(|n| n == "game.exe"));
    assert!(!names.iter().any(|n| n.contains("recompilerr-saves")));
}

#[test]
fn a_large_file_tells_its_size_and_can_be_stopped() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("copy");
    let mut file = std::fs::File::create(&path).unwrap();
    let progress = FileProgress::default();
    progress.copy(&mut &b"data"[..], &mut file, &path).unwrap();
    assert_eq!(progress.written(), 4);
    progress.stop();
    assert!(progress.copy(&mut std::io::repeat(0), &mut file, &path).is_err(), "without an end");
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 4);
}

#[tokio::test]
async fn test_aes256_zip_crypto_and_cloud_primary_storage_pipeline() {
    let tmp = TempDir::new().unwrap();

    // 1. Cloud URI & OAuth code parser helpers
    let uri = format_cloud_uri(CloudProviderId::GoogleDrive, "1AbCdEfG");
    assert_eq!(uri, "cloud://google_drive/1AbCdEfG");
    assert!(is_cloud_uri(&uri));
    assert_eq!(
        parse_cloud_uri(&uri),
        Some((CloudProviderId::GoogleDrive, "1AbCdEfG".to_string()))
    );
    assert_eq!(
        extract_oauth_code_from_input("http://localhost/?code=4/0A-TEST-CODE&scope=drive"),
        "4/0A-TEST-CODE"
    );
    assert_eq!(extract_oauth_code_from_input("raw-code-99"), "raw-code-99");

    // 2. AES-256 ZIP encryption / inspection / decryption roundtrip
    let plain_zip = tmp.path().join("plain_rom.zip");
    {
        let f = std::fs::File::create(&plain_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        zw.start_file("0100152000022000/exefs/main.nso", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"NSO0-MK8DX-BYTES").unwrap();
        zw.finish().unwrap();
    }
    let enc_zip = tmp.path().join("enc_rom.zip");
    let password = random_password();
    encrypt_zip_aes256_streaming(&plain_zip, &enc_zip, None, &password).unwrap();
    assert!(is_zip_encrypted(&enc_zip).unwrap());

    // Wrong/missing password MUST fail inspection; correct password succeeds
    assert!(inspect_zip_archive(&enc_zip, None).is_err());
    assert!(inspect_zip_archive(&enc_zip, Some("WrongPass")).is_err());
    let summary = inspect_zip_archive(&enc_zip, Some(password.as_str())).unwrap();
    assert!(summary.encrypted);
    assert_eq!(summary.entry_count, 1);

    // Decrypt to plain temp zip for build tools
    let dec_zip = tmp.path().join("dec_rom.zip");
    decrypt_zip_to_plain_streaming(&enc_zip, &dec_zip, &password, &Default::default()).unwrap();
    assert!(!is_zip_encrypted(&dec_zip).unwrap());
    let stopped = FileProgress::default();
    stopped.stop();
    let err = decrypt_zip_to_plain_streaming(&enc_zip, &dec_zip, &password, &stopped);
    assert!(err.unwrap_err().contains("almost full"));

    // 3. Full Cloud Primary Storage pipeline via FakeCloudStorageProvider
    let fake_drive = Arc::new(FakeCloudStorageProvider::new());
    fake_drive.seed_file(
        "gd-rom-mk8",
        "Mario_Kart_8.zip",
        "folder:Recompilerr/roms",
        std::fs::read(&enc_zip).unwrap(),
    );
    let cloud_registry = Arc::new(CloudStorageRegistry::with_providers(vec![
        Arc::clone(&fake_drive) as Arc<dyn CloudStorageProvider>,
    ]));

    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    let artifact_repo = Arc::new(FakeArtifactRepository::new());
    let mut cloud_cfg = CloudConfig {
        storage_backend: StorageBackendMode::Cloud,
        active_provider: CloudProviderId::GoogleDrive,
        connected: true,
        account_email: Some("gamer@example.com".to_string()),
        client_id: Some("fake-client-id".to_string()),
        client_secret_raw: Some("fake-secret".to_string()),
        refresh_token_raw: Some("fake-refresh".to_string()),
        zip_password_raw: Some(password.clone()),
        ..Default::default()
    };
    cloud_cfg.refresh_masked_secrets();
    let settings = AppSettings {
        cloud: cloud_cfg,
        ..Default::default()
    };
    let settings_repo = Arc::new(FakeSettingsRepository::new(settings));

    let state = AppState::from_parts_with_cloud(
        Arc::clone(&config),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::clone(&artifact_repo) as Arc<dyn ArtifactRepository>,
        settings_repo,
        Arc::new(ConsoleRegistry::new_default()),
        cloud_registry,
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );

    let now = Utc::now().to_rfc3339();
    let cloud_game = Game {
        id: "mario-kart-8-deluxe".to_string(),
        console_id: ConsoleId::Switch,
        title: "Mario Kart 8 Deluxe".to_string(),
        initials: "MK".to_string(),
        title_id: "0100152000022000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: Some("cloud://google_drive/gd-rom-mk8".to_string()),
        rom_file_name: Some("Mario_Kart_8.zip".to_string()),
        rom_size_bytes: 512,
        rom_encrypted: false,
        status: GameStatus::Uncompiled,
        progress: 0,
        progress_label: None,
        phase_index: 0,
        queue_position: None,
        stalled_since: None,
        build_activity: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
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
    };
    game_repo.upsert(&cloud_game).await.unwrap();

    state
        .scheduler
        .execute_build_job("mario-kart-8-deluxe".to_string())
        .await;

    let updated = game_repo
        .find_by_id("mario-kart-8-deluxe")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.status, GameStatus::Ready);
    assert!(updated.has_build);

    let arts = artifact_repo
        .list_by_game("mario-kart-8-deluxe")
        .await
        .unwrap();
    assert_eq!(arts.len(), 1);
    assert!(arts[0].file_path.starts_with("cloud://google_drive/"));

    // Verify uploaded build in Fake Drive is AES-256 encrypted with the configured password
    let (_, cloud_fid) = parse_cloud_uri(&arts[0].file_path).unwrap();
    let uploaded_bytes = fake_drive.get_bytes(&cloud_fid).unwrap();
    let verify_path = tmp.path().join("downloaded_from_drive.zip");
    std::fs::write(&verify_path, &uploaded_bytes).unwrap();
    assert!(is_zip_encrypted(&verify_path).unwrap());
    assert!(inspect_zip_archive(&verify_path, Some(password.as_str())).is_ok());

    // Verify local builds_dir stayed completely empty (0 permanent local files!)
    let local_game_builds = config.builds_dir.join("mario-kart-8-deluxe");
    assert!(!local_game_builds.exists());
}

#[tokio::test]
async fn test_multi_os_windows_linux_steamdeck_pipeline_and_per_os_retention() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    let artifact_repo = Arc::new(FakeArtifactRepository::new());
    let settings = AppSettings {
        retention: "last1".to_string(),
        target_os: TargetOsFlags {
            windows: true,
            linux: true,
            steamdeck: true,
            macos: false,
        },
        ..AppSettings::default()
    };
    let settings_repo = Arc::new(FakeSettingsRepository::new(settings));

    let state = AppState::from_parts(
        Arc::clone(&config),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::clone(&artifact_repo) as Arc<dyn ArtifactRepository>,
        settings_repo,
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );

    let now = Utc::now().to_rfc3339();
    let game = Game {
        id: "metroid-dread".to_string(),
        console_id: ConsoleId::Switch,
        title: "Metroid Dread".to_string(),
        initials: "MD".to_string(),
        title_id: "010093801237C000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: None,
        rom_file_name: Some("Metroid_Dread.zip".to_string()),
        rom_size_bytes: 1024,
        rom_encrypted: false,
        status: GameStatus::Uncompiled,
        progress: 0,
        progress_label: None,
        phase_index: 0,
        queue_position: None,
        stalled_since: None,
        build_activity: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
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
    };
    game_repo.upsert(&game).await.unwrap();

    state
        .scheduler
        .execute_build_job("metroid-dread".to_string())
        .await;

    let updated = game_repo
        .find_by_id("metroid-dread")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.status, GameStatus::Ready);
    assert!(updated.os_ready.windows);
    assert!(updated.os_ready.linux);
    assert!(updated.os_ready.steamdeck);
    assert!(!updated.os_ready.macos);

    // retention = "last1" must retain 1 current artifact PER target OS (3 total!)
    let arts = artifact_repo.list_by_game("metroid-dread").await.unwrap();
    assert_eq!(arts.len(), 3);
    assert!(arts.iter().any(|a| a.target_os == TargetOs::Windows && a.file_name.contains("Win64")));
    assert!(arts.iter().any(|a| a.target_os == TargetOs::Linux && a.file_name.contains("Linux64")));
    let deck_art = arts
        .iter()
        .find(|a| a.target_os == TargetOs::Steamdeck)
        .expect("Steam Deck artifact must exist");
    assert!(deck_art.file_name.contains("SteamDeck"));

    // Verify Unix executable permissions (+x) are preserved inside Steam Deck portable zip
    let deck_zip_file = std::fs::File::open(&deck_art.file_path).unwrap();
    let mut deck_archive = zip::ZipArchive::new(deck_zip_file).unwrap();
    let mut found_exec_launcher = false;
    for i in 0..deck_archive.len() {
        let entry = deck_archive.by_index(i).unwrap();
        if entry.name().unwrap().ends_with("-SteamDeck.sh") {
            let mode = entry.unix_mode().unwrap_or(0);
            assert_ne!(mode & 0o111, 0, "Steam Deck launcher must be executable (+x)");
            found_exec_launcher = true;
        }
    }
    assert!(found_exec_launcher, "Expected -SteamDeck.sh launcher in portable zip");
}

#[test]
fn test_decoy_password_hash_costs_the_same_as_real_ones() {
    // "$argon2id$v=19$m=...,t=...,p=...$salt$hash": everything before the salt sets the cost.
    let cost = |hash: &str| hash.split('$').take(4).collect::<Vec<_>>().join("$");
    let decoy = decoy_password_hash();
    assert!(decoy.starts_with("$argon2id$"));
    assert_eq!(cost(decoy), cost(&hash_password("any").unwrap()));
    assert!(!verify_password("", decoy));
}

const JWT_TEST_SECRET: &str = "super-secret-key";

/// HS256 token issued by jsonwebtoken 9.3.1 (server <= 0.0.9) with `JWT_TEST_SECRET`, exp = 2100-01-01.
const LEGACY_JWT: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzI1NiJ9.eyJleHAiOjQxMDI0NDQ4MDAsImlhdCI6MTc2NjUzNDQwMCwicm9sZSI6IkFETUlOIiwic3ViIjoidS0xIiwidXNlcm5hbWUiOiJhZG1pbiJ9.4ozCMsyHaYEwBaoWtsoJPobP7tJcjaYi_5dsSeBr_hk";

/// Small encrypted archives, each with `content` in `game/main.nso`, written by zip 2.6.1
/// (server <= 0.0.9, AES-256) and by Info-ZIP (`zip -P`, ZipCrypto).
#[derive(serde::Deserialize)]
struct EncryptedZipFixtures {
    password: String,
    content: String,
    aes256_zip_2_6_1_hex: String,
    zipcrypto_info_zip_hex: String,
}

fn load_encrypted_zip_fixtures() -> EncryptedZipFixtures {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/encrypted_zips.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn random_password() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn jwt_test_claims(exp_offset_secs: i64) -> JwtClaims {
    let now = Utc::now().timestamp();
    JwtClaims {
        sub: "u-1".to_string(),
        username: "admin".to_string(),
        role: UserRole::Admin,
        iat: (now - 7200) as usize,
        exp: (now + exp_offset_secs) as usize,
    }
}

fn encode_test_jwt(alg: Algorithm, claims: &JwtClaims, secret: &str) -> String {
    encode(
        &Header::new(alg),
        claims,
        &EncodingKey::from_secret(secret.as_bytes()).unwrap(),
    )
    .unwrap()
}

fn read_zip_entry(zip_path: &std::path::Path, name: &str, password: Option<&str>) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip_path).unwrap()).unwrap();
    let mut out = Vec::new();
    match password {
        Some(pw) => archive
            .by_name_decrypt(name, pw.as_bytes())
            .unwrap()
            .read_to_end(&mut out),
        None => archive.by_name(name).unwrap().read_to_end(&mut out),
    }
    .unwrap();
    out
}

#[test]
fn test_jwt_accepts_valid_and_legacy_tokens() {
    let token = encode_test_jwt(Algorithm::HS256, &jwt_test_claims(3600), JWT_TEST_SECRET);
    assert_eq!(verify_jwt(&token, JWT_TEST_SECRET).unwrap().sub, "u-1");

    // Sessions issued before the jsonwebtoken 10 upgrade must stay valid.
    let legacy = verify_jwt(LEGACY_JWT, JWT_TEST_SECRET).unwrap();
    assert_eq!(legacy.sub, "u-1");
    assert_eq!(legacy.username, "admin");
    assert_eq!(legacy.role, UserRole::Admin);
    assert_eq!(legacy.exp, 4_102_444_800);
}

#[test]
fn test_jwt_rejects_expired_wrong_signature_and_other_algorithms() {
    let expired = encode_test_jwt(Algorithm::HS256, &jwt_test_claims(-3600), JWT_TEST_SECRET);
    assert!(verify_jwt(&expired, JWT_TEST_SECRET)
        .unwrap_err()
        .contains("ExpiredSignature"));

    let claims = jwt_test_claims(3600);
    let foreign = encode_test_jwt(Algorithm::HS256, &claims, "another-secret");
    assert!(verify_jwt(&foreign, JWT_TEST_SECRET)
        .unwrap_err()
        .contains("InvalidSignature"));

    // Same secret, but only HS256 is accepted.
    for alg in [Algorithm::HS384, Algorithm::HS512] {
        let other_alg = encode_test_jwt(alg, &claims, JWT_TEST_SECRET);
        assert!(verify_jwt(&other_alg, JWT_TEST_SECRET)
            .unwrap_err()
            .contains("InvalidAlgorithm"));
    }

    // Unsigned token: {"typ":"JWT","alg":"none"} with an otherwise valid payload.
    let payload = LEGACY_JWT.split('.').nth(1).unwrap();
    let unsigned = format!("eyJ0eXAiOiJKV1QiLCJhbGciOiJub25lIn0.{}.", payload);
    assert!(verify_jwt(&unsigned, JWT_TEST_SECRET).is_err());

    // A token without `exp` must never be accepted.
    let without_exp = encode(
        &Header::default(),
        &serde_json::json!({ "sub": "u-1", "username": "admin", "role": "ADMIN", "iat": 0 }),
        &EncodingKey::from_secret(JWT_TEST_SECRET.as_bytes()).unwrap(),
    )
    .unwrap();
    assert!(verify_jwt(&without_exp, JWT_TEST_SECRET).is_err());
}

#[test]
fn test_jwt_empty_secret_returns_an_error() {
    let user = User {
        id: "u-1".to_string(),
        username: "admin".to_string(),
        display_name: "Admin User".to_string(),
        initials: "AU".to_string(),
        role: UserRole::Admin,
        active: true,
        password_hash: String::new(),
        last_login_at: None,
        created_at: Utc::now().to_rfc3339(),
        ai_configured: false,
    };
    assert!(sign_jwt(&user, "", false)
        .unwrap_err()
        .contains("jwt signing failed"));
    assert!(verify_jwt(LEGACY_JWT, "")
        .unwrap_err()
        .contains("invalid token"));
}

#[test]
fn test_zip_aes256_roundtrip_preserves_content_and_rejects_wrong_password() {
    let tmp = TempDir::new().unwrap();
    let password = random_password();
    let new_password = random_password();
    // Larger than any internal copy buffer so the streaming path is exercised.
    let big: Vec<u8> = (0..300_000u32).flat_map(|n| n.to_le_bytes()).collect();
    let plain = tmp.path().join("plain.zip");
    {
        let mut zw = ZipWriter::new(std::fs::File::create(&plain).unwrap());
        let opts = SimpleFileOptions::default();
        zw.add_directory("romfs/", opts).unwrap();
        zw.start_file("romfs/data.bin", opts).unwrap();
        zw.write_all(&big).unwrap();
        zw.start_file("romfs/empty.bin", opts).unwrap();
        zw.finish().unwrap();
    }

    let encrypted = tmp.path().join("encrypted.zip");
    encrypt_zip_aes256_streaming(&plain, &encrypted, None, &password).unwrap();
    let bytes = std::fs::read(&encrypted).unwrap();
    // Central directory entries carry the WinZip AES extra field: vendor "AE", strength 3 = AES-256.
    assert!(bytes.windows(3).any(|w| w == b"AE\x03"));
    assert_eq!(
        read_zip_entry(&encrypted, "romfs/data.bin", Some(&password)),
        big
    );
    {
        let mut archive =
            zip::ZipArchive::new(std::fs::File::open(&encrypted).unwrap()).unwrap();
        let entry = archive
            .by_name_decrypt("romfs/data.bin", password.as_bytes())
            .unwrap();
        assert!(entry.encrypted());
        assert_eq!(entry.compression(), zip::CompressionMethod::Deflated);
    }

    let decrypted = tmp.path().join("decrypted.zip");
    decrypt_zip_to_plain_streaming(&encrypted, &decrypted, &password, &Default::default()).unwrap();
    assert!(!is_zip_encrypted(&decrypted).unwrap());
    assert_eq!(read_zip_entry(&decrypted, "romfs/data.bin", None), big);
    assert_eq!(
        inspect_zip_archive(&decrypted, None).unwrap().entry_names,
        vec!["romfs/", "romfs/data.bin", "romfs/empty.bin"]
    );

    // Wrong password: decrypting and re-encrypting must both fail.
    let out = tmp.path().join("must-not-be-valid.zip");
    assert!(decrypt_zip_to_plain_streaming(&encrypted, &out, &new_password, &Default::default())
        .unwrap_err()
        .contains("Incorrect ZIP password"));
    assert!(
        encrypt_zip_aes256_streaming(&encrypted, &out, Some("WrongPass"), &new_password)
            .unwrap_err()
            .message
            .contains("Incorrect ZIP password")
    );

    // Re-encrypting with a new password must retire the old one.
    let rotated = tmp.path().join("rotated.zip");
    encrypt_zip_aes256_streaming(
        &encrypted,
        &rotated,
        Some(&password),
        &new_password,
    )
    .unwrap();
    assert!(inspect_zip_archive(&rotated, Some(&password)).is_err());
    assert_eq!(
        read_zip_entry(&rotated, "romfs/data.bin", Some(&new_password)),
        big
    );
}

#[test]
fn test_zip_reads_legacy_aes256_and_zipcrypto_archives() {
    let fixtures = load_encrypted_zip_fixtures();
    let tmp = TempDir::new().unwrap();
    for (label, fixture) in [
        ("aes256", &fixtures.aes256_zip_2_6_1_hex),
        ("zipcrypto", &fixtures.zipcrypto_info_zip_hex),
    ] {
        let src = tmp.path().join(format!("{}.zip", label));
        std::fs::write(&src, hex::decode(fixture).unwrap()).unwrap();

        assert!(is_zip_encrypted(&src).unwrap(), "{}", label);
        let missing = inspect_zip_archive(&src, None).unwrap_err();
        assert!(missing.message.contains("password-protected"), "{}: {}", label, missing);
        assert_eq!(missing.code, ErrorCode::ZipPasswordRequired, "{}", label);
        let wrong = inspect_zip_archive(&src, Some("WrongPass")).unwrap_err();
        assert_eq!(wrong.code, ErrorCode::ZipPasswordIncorrect, "{}", label);
        let summary = inspect_zip_archive(&src, Some(&fixtures.password)).unwrap();
        assert_eq!(summary.entry_names, vec!["game/main.nso"], "{}", label);

        let dst = tmp.path().join(format!("{}-plain.zip", label));
        decrypt_zip_to_plain_streaming(&src, &dst, &fixtures.password, &Default::default()).unwrap();
        assert_eq!(
            read_zip_entry(&dst, "game/main.nso", None),
            fixtures.content.as_bytes(),
            "{}",
            label
        );
    }
}

#[test]
fn test_zip_rejects_tampered_aes256_data() {
    let fixtures = load_encrypted_zip_fixtures();
    let tmp = TempDir::new().unwrap();
    let mut bytes = hex::decode(&fixtures.aes256_zip_2_6_1_hex).unwrap();
    // Local header (30) + name (13) + extra (31) + salt (16) + password verifier (2) = first data byte.
    bytes[92] ^= 0xff;
    let src = tmp.path().join("tampered.zip");
    std::fs::write(&src, bytes).unwrap();
    let out = tmp.path().join("out.zip");
    assert!(
        decrypt_zip_to_plain_streaming(&src, &out, &fixtures.password, &Default::default())
            .is_err()
    );
}

#[test]
fn test_zip_accepts_entry_names_with_invalid_utf8() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("odd-name.zip");
    {
        let mut zw = ZipWriter::new(std::fs::File::create(&src).unwrap());
        // The non-ASCII name sets the UTF-8 flag; its two bytes are corrupted below.
        zw.start_file("a\u{e9}.bin", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"DATA").unwrap();
        zw.finish().unwrap();
    }
    let mut bytes = std::fs::read(&src).unwrap();
    for i in 0..bytes.len() - 1 {
        if bytes[i..i + 2] == [0xc3, 0xa9] {
            bytes[i + 1] = 0xff;
        }
    }
    std::fs::write(&src, bytes).unwrap();

    let summary = inspect_zip_archive(&src, None).unwrap();
    assert_eq!(summary.entry_count, 1);
    // Falls back to CP437, the original ZIP name encoding.
    assert_eq!(summary.entry_names, vec!["a\u{251c}\u{a0}.bin"]);
}

#[cfg(unix)]
#[test]
fn test_encrypted_portable_package_keeps_exec_bits_zip64_and_excludes_saves() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let password = random_password();
    let staged = tmp.path().join("staged");
    std::fs::create_dir_all(staged.join("recompilerr-saves")).unwrap();
    std::fs::write(staged.join("recompilerr-saves/slot0.sav"), b"DO-NOT-PACK").unwrap();
    // Name, content, mode on disk and mode in the package. The modes on disk are the ones that
    // other umasks leave, so the package must not copy them.
    let files: [(&str, &[u8], u32, u32); 6] = [
        ("run.sh", b"#!/bin/sh\n", 0o775, 0o755),
        ("data.bin", b"DATA", 0o664, 0o644),
        // Executable only by its bit, then only by its content
        ("tool", b"TOOL", 0o700, 0o755),
        ("game", b"\x7fELF", 0o664, 0o755),
        ("private.cfg", b"CFG", 0o600, 0o644),
        ("readonly.dat", b"DAT", 0o444, 0o644),
    ];
    for (name, content, on_disk, _) in files {
        std::fs::write(staged.join(name), content).unwrap();
        std::fs::set_permissions(staged.join(name), std::fs::Permissions::from_mode(on_disk))
            .unwrap();
    }

    let pkg = package_portable_zip(
        "game",
        "Game",
        "0100152000022000",
        "v1.0.0",
        "abc1234",
        TargetOs::Linux,
        Some(&staged),
        &tmp.path().join("builds"),
        false,
        Some(&password),
        &Default::default(),
    )
    .unwrap();

    // large_file(true): the first local header stores its sizes in the ZIP64 extra field.
    let bytes = std::fs::read(&pkg.file_path).unwrap();
    assert_eq!(&bytes[18..26], &[0xff; 8]);

    let mut archive =
        zip::ZipArchive::new(std::fs::File::open(&pkg.file_path).unwrap()).unwrap();
    assert_eq!(archive.len(), files.len());
    for (name, _, _, mode) in files {
        let entry = archive
            .by_name_decrypt(name, password.as_bytes())
            .unwrap();
        assert!(entry.encrypted());
        assert_eq!(entry.unix_mode().unwrap() & 0o777, mode, "{}", name);
    }
    assert!(inspect_zip_archive(&pkg.file_path, Some("WrongPass")).is_err());
}

const SMO_BASE_NSP: &str = "Super Mario Odyssey [0100000000010000][v0].nsp";
const SMO_UPDATE_NSP: &str = "SUPER MARIO ODYSSEY [0100000000010800][v393216][Update v1.4.1].nsp";
const SMO_OLD_UPDATE_NSP: &str = "Super Mario Odyssey [0100000000010800][v262144].nsp";
const SMO_DLC_NSP: &str = "Super Mario Odyssey [0100000000011001][v0][DLC].nsp";

fn inspect_synthetic_zip(file_name: &str, entries: &[&str]) -> RomInspection {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("upload.zip");
    let mut zw = ZipWriter::new(std::fs::File::create(&path).unwrap());
    for entry in entries {
        zw.start_file(*entry, SimpleFileOptions::default()).unwrap();
        zw.write_all(b"synthetic").unwrap();
    }
    zw.finish().unwrap();
    SwitchAdapter.inspect_rom_archive(&path, file_name).unwrap()
}

#[test]
fn test_base_title_id_wins_in_any_entry_order() {
    for entries in [
        [SMO_UPDATE_NSP, SMO_BASE_NSP, SMO_OLD_UPDATE_NSP, SMO_DLC_NSP],
        [SMO_BASE_NSP, SMO_UPDATE_NSP, SMO_DLC_NSP, SMO_OLD_UPDATE_NSP],
        [SMO_DLC_NSP, SMO_OLD_UPDATE_NSP, SMO_UPDATE_NSP, SMO_BASE_NSP],
    ] {
        let info = inspect_synthetic_zip("game.zip", &entries);
        assert_eq!(info.title_id, "0100000000010000", "{:?}", entries);
        assert_eq!(info.inferred_title.as_deref(), Some("Super Mario Odyssey"));
    }

    // A base ID found as such beats the one derived from another game's update
    let info = inspect_synthetic_zip("game.zip", &["[010093801237C800].nsp", SMO_BASE_NSP]);
    assert_eq!(info.title_id, "0100000000010000");
}

#[test]
fn test_update_or_dlc_alone_resolves_to_the_base_title_id() {
    for entry in [SMO_UPDATE_NSP, SMO_DLC_NSP] {
        assert_eq!(inspect_synthetic_zip("game.zip", &[entry]).title_id, "0100000000010000");
    }
}

#[test]
fn test_title_id_in_the_zip_name() {
    for name in [
        "Game [0100000000010000].zip",
        "Game [0100000000010800].zip",
        "Game [0100000000010800] [0100000000010000].zip",
        // Multi-byte characters before the ID
        "Pokémon é [0100000000010000].zip",
    ] {
        assert_eq!(inspect_synthetic_zip(name, &["game.nsp"]).title_id, "0100000000010000", "{}", name);
    }

    // With two base IDs, the zip name has priority over its entries
    let info = inspect_synthetic_zip("Game [010093801237C000].zip", &[SMO_BASE_NSP]);
    assert_eq!(info.title_id, "010093801237C000");
}

#[test]
fn test_other_identifiers_are_kept_only_as_a_last_resort() {
    let other = "05AbCdEf12345678.bin";
    assert_eq!(inspect_synthetic_zip("game.zip", &[other]).title_id, "05ABCDEF12345678");
    assert_eq!(inspect_synthetic_zip("game.zip", &[other, SMO_UPDATE_NSP]).title_id, "0100000000010000");

    // Longer hexadecimal names, such as NCA hashes, are not TitleIDs
    let hash = inspect_synthetic_zip("game.zip", &["01000000000108000100000000010800.nca"]).title_id;
    assert_ne!(hash, "0100000000010000");
}

#[test]
fn test_base_title_id_mapping() {
    for (id, base) in [
        ("01007EF00011E000", Some("01007EF00011E000")),
        ("01007EF00011E800", Some("01007EF00011E000")),
        // DLC IDs start at base + 0x1000
        ("01007EF00011F001", Some("01007EF00011E000")),
        ("01007ef00011f0ff", Some("01007EF00011E000")),
        ("05ABCDEF12345000", None),
        ("0100ZZ", None),
    ] {
        assert_eq!(SwitchAdapter::base_title_id(id).as_deref(), base, "{}", id);
    }
}

#[test]
fn same_commit_accepts_short_hashes() {
    assert!(is_same_commit("abc1234", "abc1234"));
    assert!(is_same_commit("abc1234", "abc1234def5678"));
    assert!(is_same_commit("abc1234def5678", "abc1234"));
    assert!(is_same_commit("abc1234", ""));
    assert!(!is_same_commit("abc1234", "abc1235"));
    assert!(!is_same_commit("abc", "abc1234"));
}

#[test]
fn check_frequency_values_and_intervals() {
    for (value, days) in [
        ("daily", Some(1)),
        ("3days", Some(3)),
        ("weekly", Some(7)),
        ("biweekly", Some(14)),
        ("manual", None),
    ] {
        let freq = CheckFrequency::from_value(value).expect(value);
        assert_eq!(freq.as_str(), value);
        assert_eq!(freq.interval_days(), days, "{value}");
    }
    assert_eq!(
        CheckFrequency::from_value(" Weekly "),
        Some(CheckFrequency::Weekly)
    );
    assert_eq!(CheckFrequency::from_value("15days"), None);
    assert_eq!(CheckFrequency::from_value(""), None);
}

#[test]
fn merged_targets_are_a_union_that_a_full_build_absorbs() {
    use TargetOs::{Linux, Steamdeck, Windows};
    assert_eq!(
        merge_targets(Some(vec![Linux, Windows]), Some(vec![Windows, Steamdeck])),
        Some(vec![Linux, Windows, Steamdeck])
    );
    assert_eq!(merge_targets(None, Some(vec![Linux])), None);
    assert_eq!(merge_targets(Some(vec![Linux]), None), None);
}

#[test]
fn test_assess_candidate_feasibility_catches_container_blockers_and_respects_negations() {
    let repo = GameRepoInfo {
        name: "owner/game-recomp".to_string(),
        url: "https://github.com/owner/game-recomp".to_string(),
        commit_hash: "1234567".to_string(),
        version: "v1.0.0".to_string(),
        last_check_at: None,
        next_check_at: None,
    };

    // Even when the model optimistically marks feasible = true, Visual Studio / MSVC / WebView2
    // in strategy.deps or command must be deterministically flagged as infeasible.
    for (deps, cmd, expected_fragment) in [
        ("Visual Studio 2022, Windows 10 SDK", "cmake --build build", "Visual Studio"),
        ("MSVC, Ninja, SDL2", "cmake -B build", "MSVC"),
        ("CMake, Microsoft WebView2 SDK", "cmake --build build", "WebView2"),
        ("C++20, CMake", "msbuild Game.sln /p:Configuration=Release", "Visual Studio"),
        ("Xbox GDK, DirectX SDK", "devenv Game.sln /build Release", "Xbox GDK"),
        ("Xcode only, macOS SDK", "xcodebuild -scheme Game", "macOS / Xcode"),
        ("VS2019, WinRT", "cl.exe main.cpp", "Visual Studio"),
    ] {
        let strat = BuildStrategy {
            deps: deps.to_string(),
            command: cmd.to_string(),
            packaging: "Portable zip".to_string(),
        };
        let (feasible, reason) = assess_candidate_feasibility(
            &repo,
            Some(&strat),
            Some(true),
            Some("Looks good"),
        );
        assert!(!feasible, "expected blocker for deps='{deps}' cmd='{cmd}'");
        assert!(
            reason
                .as_deref()
                .unwrap_or("")
                .contains(expected_fragment),
            "expected '{expected_fragment}' in reason: {reason:?}"
        );
    }

    // Feasible Debian container strategies pass, including prose that negates Visual Studio / MSVC.
    let linux_strat = BuildStrategy {
        deps: "Clang 19, CMake, Ninja, mingw-w64, SDL2, Vulkan".to_string(),
        command: "cmake -B build -G Ninja && ninja -C build".to_string(),
        packaging: "Portable zip".to_string(),
    };
    let (feasible, reason) = assess_candidate_feasibility(
        &repo,
        Some(&linux_strat),
        Some(true),
        Some("Does not require Visual Studio or MSVC; builds cleanly with mingw-w64."),
    );
    assert!(feasible, "negated Visual Studio must not trigger false blocker: {reason:?}");

    // Model marking feasible = false is respected even if strategy.deps has no blocker keywords.
    let (feasible, reason) = assess_candidate_feasibility(
        &repo,
        Some(&linux_strat),
        Some(false),
        Some("Depends on proprietary closed Windows binary tools."),
    );
    assert!(!feasible);
    assert!(reason.unwrap().contains("proprietary"));

    // README feasibility check: cross-platform README mentioning Visual Studio + Linux stays viable,
    // whereas Windows-only VS2022 or WebView2 README is flagged infeasible.
    let (cross_ok, _) = assess_readme_feasibility(
        "Build on Windows with Visual Studio 2022, or on Linux with Clang and CMake.",
        "Native PC port",
    );
    assert!(cross_ok);
    let (vs_only_ok, vs_reason) = assess_readme_feasibility(
        "Prerequisites: Visual Studio 2022 with Windows 11 SDK. Open Game.sln and press F7.",
        "Windows port",
    );
    assert!(!vs_only_ok);
    assert!(vs_reason.unwrap().contains("Visual Studio"));
    let (wv2_ok, wv2_reason) = assess_readme_feasibility(
        "Uses Microsoft WebView2 launcher (Linux documentation TBD).",
        "PC port",
    );
    assert!(!wv2_ok);
    assert!(wv2_reason.unwrap().contains("WebView2"));
    let (not_win_only_ok, _) = assess_readme_feasibility(
        "This port is not Windows-only, it builds and runs on Linux with CMake.",
        "Cross-platform PC port",
    );
    assert!(not_win_only_ok);
}

#[test]
fn test_rank_candidates_always_prefers_feasible_then_releases_stars_and_activity() {
    let make = |name: &str, feasible: bool, discarded: Option<&str>| ProjectCandidate {
        platform_verdicts: Vec::new(),
        repo: GameRepoInfo {
            name: name.to_string(),
            url: format!("https://github.com/{}", name),
            commit_hash: "abc1234".to_string(),
            version: "v1.0.0".to_string(),
            last_check_at: None,
            next_check_at: None,
        },
        strategy: None,
        feasible,
        feasibility_reason: None,
        feasibility_source: None,
        releases_url: ProjectCandidate::default_releases_url(&format!("https://github.com/{}", name)),
        discarded_reason: discarded.map(String::from),
    };

    let ranked = rank_candidates(vec![
        (
            make("owner/popular-msvc", false, None),
            CandidateMeta {
                stars: 5000,
                has_release: true,
                pushed_at: Some("2026-04-01T00:00:00Z".to_string()),
                unsure_console: false,
                original_order: 0,
            },
        ),
        (
            make("owner/viable-old", true, None),
            CandidateMeta {
                stars: 80,
                has_release: false,
                pushed_at: Some("2025-01-01T00:00:00Z".to_string()),
                unsure_console: false,
                original_order: 1,
            },
        ),
        (
            make("owner/viable-best", true, None),
            CandidateMeta {
                stars: 120,
                has_release: true,
                pushed_at: Some("2026-03-20T00:00:00Z".to_string()),
                unsure_console: false,
                original_order: 2,
            },
        ),
        (
            make("owner/viable-newer-release", true, None),
            CandidateMeta {
                stars: 120,
                has_release: true,
                pushed_at: Some("2026-04-10T00:00:00Z".to_string()),
                unsure_console: false,
                original_order: 3,
            },
        ),
    ]);

    let names: Vec<&str> = ranked.iter().map(|c| c.repo.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "owner/viable-newer-release",
            "owner/viable-best",
            "owner/viable-old",
            "owner/popular-msvc",
        ]
    );
}

#[test]
fn test_parse_ai_triage_decision_ranked_list_and_legacy_single_object() {
    // 1. New ranked list format (wrapped in markdown fence + preamble)
    let ranked_raw = "Analysis complete:\n```json\n{\
        \"found\": true,\
        \"candidates\": [\
            {\
                \"repo_full_name\": \"team/win-only\",\
                \"repo_url\": \"https://github.com/team/win-only\",\
                \"version\": \"v2.0.0\",\
                \"commit_hash\": \"aaa1111\",\
                \"feasible\": false,\
                \"feasibility_reason\": \"Requires Visual Studio 2022 and WebView2 SDK\",\
                \"deps\": \"Visual Studio 2022, WebView2\",\
                \"command\": \"msbuild game.sln\"\
            },\
            {\
                \"repo_full_name\": \"team/rust-recomp\",\
                \"repo_url\": \"https://github.com/team/rust-recomp\",\
                \"version\": \"v1.2.0\",\
                \"commit_hash\": \"bbb2222\",\
                \"feasible\": true,\
                \"feasibility_reason\": \"Pure Rust with x86_64-pc-windows-gnu support\",\
                \"deps\": \"Rust, mingw-w64\",\
                \"command\": \"cargo build --release --target x86_64-pc-windows-gnu\"\
            }\
        ],\
        \"improvements\": [\"60 FPS\"]\
    }\n```";
    let parsed = parse_ai_triage_decision(ranked_raw).unwrap();
    assert!(parsed.found);
    assert_eq!(parsed.candidates.len(), 2);
    assert_eq!(parsed.candidates[0].feasible, Some(false));
    assert_eq!(parsed.candidates[1].feasible, Some(true));

    // 2. Legacy single-object JSON shape remains backward-compatible
    let legacy_raw = r#"{"found":true,"repo_full_name":"legacy/port","repo_url":"https://github.com/legacy/port","version":"v0.5","commit_hash":"deadbee","deps":"Clang, CMake, Ninja","command":"cmake --build build","packaging":"Portable zip","compatibility_note":null,"improvements":["Native Vulkan"]}"#;
    let legacy = parse_ai_triage_decision(legacy_raw).unwrap();
    assert!(legacy.found);
    assert_eq!(legacy.candidates.len(), 1);
    assert_eq!(legacy.candidates[0].repo_full_name.as_deref(), Some("legacy/port"));
    assert_eq!(legacy.candidates[0].deps.as_deref(), Some("Clang, CMake, Ninja"));

    // 3. Prompt explicitly documents the Debian build container and non-available SDKs
    let sample = fakes::sample_game::sample_game("g");
    let prompt = build_candidate_evaluation_prompt(
        &sample,
        "",
        &[CandidateDossier {
            full_name: "owner/repo".to_string(),
            html_url: "https://github.com/owner/repo".to_string(),
            description: "Switch recomp".to_string(),
            topics: Vec::new(),
            language: "Rust".to_string(),
            stars: 42,
            default_branch: "main".to_string(),
            pushed_at: Some("2026-04-01T00:00:00Z".to_string()),
            release_tag: Some("v1.0.0".to_string()),
            release_assets: vec![],
            commit_sha: "abc1234".to_string(),
            readme_excerpt: "Build with cargo".to_string(),
        }],
    );
    assert!(prompt.contains("Debian Linux x86_64"));
    assert!(prompt.contains("mingw-w64") || prompt.contains("MinGW-w64"));
    assert!(prompt.contains("x86_64-pc-windows-gnu"));
    assert!(prompt.contains("Visual Studio"));
    assert!(prompt.contains("WebView2"));
    assert!(prompt.contains("\"candidates\""));
}

#[test]
fn test_build_refusals_and_candidate_work_reset() {
    let refusal = BuildRefusal::from_error;
    assert_eq!(
        refusal("BUILD_BLOCKED: requires MSVC 2022"),
        Some(BuildRefusal::Blocked("requires MSVC 2022".to_string()))
    );
    assert_eq!(
        refusal("[OpenCode] BUILD_BLOCKED: missing WebView2 SDK"),
        Some(BuildRefusal::Blocked("missing WebView2 SDK".to_string()))
    );
    assert_eq!(
        refusal("INCOMPATIBLE: it is a Nintendo 3DS project"),
        Some(BuildRefusal::WrongProject("it is a Nintendo 3DS project".to_string()))
    );
    assert_eq!(
        refusal("BUILD_BLOCKED: SYSTEM_DATA: upload the firmware"),
        Some(BuildRefusal::MissingSystemData("upload the firmware".to_string()))
    );
    assert!(matches!(
        refusal("BUILD_BLOCKED:SYSTEM_DATA:"),
        Some(BuildRefusal::MissingSystemData(reason)) if !reason.is_empty()
    ));
    assert_eq!(
        refusal("BUILD_BLOCKED: DOES_NOT_START: no shader compiles"),
        Some(BuildRefusal::DoesNotStart("no shader compiles".to_string()))
    );
    assert!(matches!(
        refusal("BUILD_BLOCKED:DOES_NOT_START:"),
        Some(BuildRefusal::DoesNotStart(reason)) if !reason.is_empty()
    ));
    assert_eq!(
        refusal("WRONG_DUMP: needs update 1.2.0"),
        Some(BuildRefusal::WrongDump("needs update 1.2.0".to_string()))
    );
    for other in [
        BUILD_CANCELLED,
        "simulated linker error code 2",
        "the script prints INCOMPATIBLE: for other games",
    ] {
        assert_eq!(refusal(other), None);
    }

    // Work folder reset for candidate switch deletes old repo & staged files while keeping rom/ & cache/.
    let tmp = TempDir::new().unwrap();
    let work_dir = tmp.path().join("work");
    let game_dir = work_dir.join("game-1");
    std::fs::create_dir_all(game_dir.join("repo")).unwrap();
    std::fs::create_dir_all(game_dir.join("rom")).unwrap();
    std::fs::create_dir_all(game_dir.join("cache")).unwrap();
    std::fs::create_dir_all(game_dir.join("tmp")).unwrap();
    std::fs::create_dir_all(game_dir.join("staged-windows")).unwrap();
    std::fs::write(game_dir.join("repo/old.rs"), b"old repo").unwrap();
    std::fs::write(game_dir.join("rom/rom_build_plain.zip"), b"rom data").unwrap();
    std::fs::write(game_dir.join("cache/tool.bin"), b"cached tool").unwrap();
    std::fs::write(game_dir.join("tmp/scratch.txt"), b"scratch").unwrap();
    std::fs::write(game_dir.join("staged-windows/partial.exe"), b"partial").unwrap();

    let root = WorkRoot {
        dir: work_dir,
        protected: vec![],
    };
    reset_for_candidate_switch_in(&root, "game-1").unwrap();

    assert!(!game_dir.join("repo").exists(), "old candidate repo must be removed");
    assert!(
        !game_dir.join("staged-windows").exists(),
        "old staged output must be removed"
    );
    assert!(
        !game_dir.join("tmp/scratch.txt").exists(),
        "old tmp files must be cleared"
    );
    assert!(game_dir.join("tmp").is_dir(), "fresh tmp/ must be recreated");
    assert!(
        game_dir.join("rom/rom_build_plain.zip").exists(),
        "prepared ROM copy must survive candidate switch"
    );
    assert!(
        game_dir.join("cache/tool.bin").exists(),
        "reusable toolchain cache must survive candidate switch"
    );
}

#[test]
fn opencode_fallback_resolution_and_normalization() {
    // Normalization
    assert_eq!(normalize_fallback_setting("").unwrap(), "auto");
    assert_eq!(normalize_fallback_setting("auto").unwrap(), "auto");
    assert_eq!(normalize_fallback_setting(" AUTO ").unwrap(), "auto");
    assert_eq!(normalize_fallback_setting("none").unwrap(), "none");
    assert_eq!(normalize_fallback_setting(" NONE ").unwrap(), "none");
    assert_eq!(
        normalize_fallback_setting("  opencode-go/deepseek-v4-pro  ").unwrap(),
        "opencode-go/deepseek-v4-pro"
    );
    assert!(normalize_fallback_setting("   ").is_err());
    assert!(normalize_fallback_setting("provider / model").is_err());
    assert!(normalize_fallback_setting("opencode/bad\nmodel").is_err());
    assert!(normalize_fallback_setting(&"a".repeat(121)).is_err());

    // Resolution: auto
    assert_eq!(
        resolve_fallback_model("opencode/big-pickle", "auto").as_deref(),
        Some("opencode-go/deepseek-v4.1-flash")
    );
    assert_eq!(
        resolve_fallback_model("opencode/big-pickle", "").as_deref(),
        Some("opencode-go/deepseek-v4.1-flash")
    );
    assert_eq!(
        resolve_fallback_model("opencode-go/deepseek-v4-pro", "auto").as_deref(),
        Some("opencode/big-pickle")
    );
    assert_eq!(
        resolve_fallback_model("opencode/deepseek-v4.1-flash-free", "auto").as_deref(),
        Some("opencode/big-pickle")
    );

    // Resolution: disabled
    assert_eq!(resolve_fallback_model("opencode/big-pickle", "none"), None);
    assert_eq!(resolve_fallback_model("opencode-go/deepseek-v4-pro", "NONE"), None);

    // Resolution: specific model & same-as-main skipped
    assert_eq!(
        resolve_fallback_model("opencode/big-pickle", "opencode-go/deepseek-v4-pro").as_deref(),
        Some("opencode-go/deepseek-v4-pro")
    );
    assert_eq!(
        resolve_fallback_model("opencode/big-pickle", "opencode/big-pickle"),
        None
    );
    assert_eq!(
        resolve_fallback_model("opencode/big-pickle", "OPENCODE/BIG-PICKLE"),
        None
    );

    // Gateway model whitelist
    assert_eq!(
        allowed_job_models("opencode/big-pickle", "none"),
        vec!["opencode/big-pickle"]
    );
    assert_eq!(
        allowed_job_models("opencode/big-pickle", "auto"),
        vec!["opencode/big-pickle", "opencode-go/deepseek-v4.1-flash"]
    );
    assert_eq!(
        allowed_job_models("opencode/big-pickle", "opencode-go/deepseek-v4-pro"),
        vec!["opencode/big-pickle", "opencode-go/deepseek-v4-pro"]
    );
    assert_eq!(
        allowed_job_models("opencode/big-pickle", "opencode/big-pickle"),
        vec!["opencode/big-pickle"]
    );

    // Log format includes both models and reason
    let line = format_fallback_log(
        "opencode/big-pickle",
        "opencode-go/deepseek-v4-pro",
        "quota or rate limit reached",
    );
    assert!(line.contains("opencode/big-pickle"));
    assert!(line.contains("opencode-go/deepseek-v4-pro"));
    assert!(line.contains("quota or rate limit reached"));
}

#[test]
fn opencode_fallback_error_classification() {
    // Should trigger fallback with appropriate reason
    for (msg, expected) in [
        ("Error: HTTP 429 Too Many Requests", "quota or rate limit reached"),
        ("insufficient_quota: monthly limit reached", "quota or rate limit reached"),
        ("API rate limit exceeded for plan", "quota or rate limit reached"),
        ("Out of credits for this workspace", "quota or rate limit reached"),
        ("HTTP 401 Unauthorized: invalid API key", "authentication or API key error"),
        ("Error: 403 Forbidden - authentication failed", "authentication or API key error"),
        ("ProviderModelNotFoundError: opencode/ghost", "model unavailable"),
        ("Error: model 'opencode/ghost' was not found", "model unavailable"),
        ("invalid model identifier: foo/bar", "model unavailable"),
        ("unknown model opencode-go/removed", "model unavailable"),
        ("HTTP/1.1 502 Bad Gateway", "provider error"),
        ("503 Service Unavailable from upstream", "provider error"),
        ("Error: provider unavailable", "provider error"),
        ("The model service did not answer.", "provider error"),
    ] {
        assert_eq!(
            classify_fallback_reason(msg),
            Some(expected),
            "expected fallback for: {msg}"
        );
    }

    // Must NOT trigger fallback on project build errors, cancellations, or timeouts
    for non_fallback in [
        "build failed (exit status: 1): src/main.cpp:401:12: error: expected ';' before '}' token",
        "build failed (exit status: 1): CMake Error at CMakeLists.txt:503: Could NOT find SDL3 (missing: SDL3_LIBRARY)",
        "build failed (exit status: 1): cmake: command not found",
        "build failed (exit status: 1): ld: library not found for -lSDL3",
        "build failed (exit status: 1): fatal error: SDL3/SDL.h: No such file or directory",
        "build failed (exit status: 1): error: model.o not found",
        "build failed (exit status: 1): fatal: repository 'https://github.com/org/repo' not found",
        "build failed (exit status: 1): error[E0429]: cannot find value in this scope",
        "build failed (exit status: 1): write error: Disk quota exceeded",
        "build failed (exit status: 1): cargo test failed: 3 failed, 12 passed",
        "build failed (exit status: 1): error: 429 bytes overflow at line 502",
        "build cancelled",
        "INCOMPATIBLE: requires Switch 2 update files",
        "BUILD_BLOCKED: missing prod.keys",
        "build process timed out after 3600s",
    ] {
        assert_eq!(
            classify_fallback_reason(non_fallback),
            None,
            "must NOT trigger fallback for: {non_fallback}"
        );
    }
}

#[tokio::test]
async fn persisted_settings_without_fallback_model_deserializes_to_auto() {
    // 1. Direct AppSettings JSON without opencode_fallback_model
    let legacy_app_json = serde_json::json!({
        "opencode_connected": true,
        "opencode_model": "opencode-go/deepseek-v4-pro",
        "opencode_token_masked": null,
        "opencode_token_set": false,
        "github_token_masked": null,
        "github_token_set": false,
        "cpu_assigned": 4,
        "concurrency": 1,
        "check_frequency": "weekly",
        "auto_recompile": false,
        "retention": "last2",
        "quiet_enabled": false,
        "quiet_rules": [],
        "target_os": { "windows": true, "linux": false, "steamdeck": false, "macos": false }
    });
    let deserialized: AppSettings = serde_json::from_value(legacy_app_json).unwrap();
    assert_eq!(deserialized.opencode_fallback_model, "auto");

    // 2. Real SQLite settings row from an earlier version without opencode_fallback_model
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("legacy.db")).await.unwrap();
    let legacy_persisted = serde_json::json!({
        "opencode_connected": true,
        "opencode_model": "opencode-go/deepseek-v4-pro",
        "cpu_assigned": 4,
        "concurrency": 1,
        "check_frequency": "weekly",
        "auto_recompile": false,
        "retention": "last2",
        "quiet_enabled": false,
        "quiet_rules": [],
        "target_os": { "windows": true, "linux": false, "steamdeck": false, "macos": false }
    })
    .to_string();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('app_settings', ?)")
        .bind(legacy_persisted)
        .execute(&pool)
        .await
        .unwrap();

    let repo = SettingsRepositoryImpl::new(pool);
    let loaded = repo.get_settings().await.unwrap();
    assert_eq!(loaded.opencode_model, "opencode-go/deepseek-v4-pro");
    assert_eq!(loaded.opencode_fallback_model, "auto");
    assert_eq!(
        loaded.cloud.oauth_mode,
        recompilerr_server::data::model::cloud_oauth_mode::CloudOAuthMode::Custom
    );
}

#[test]
fn test_parse_gdrive_oauth_broker_url_validation_and_opt_out() {
    use recompilerr_server::config::parse_gdrive_oauth_broker_url;

    assert_eq!(parse_gdrive_oauth_broker_url(None, None).unwrap(), None);
    assert_eq!(
        parse_gdrive_oauth_broker_url(None, Some("https://oauth.recompilerr.dev/")).unwrap(),
        Some("https://oauth.recompilerr.dev".to_string())
    );
    // Explicit empty string overrides default to disable broker mode
    assert_eq!(
        parse_gdrive_oauth_broker_url(Some(""), Some("https://oauth.recompilerr.dev")).unwrap(),
        None
    );
    assert_eq!(
        parse_gdrive_oauth_broker_url(Some("   "), Some("https://oauth.recompilerr.dev")).unwrap(),
        None
    );
    assert_eq!(
        parse_gdrive_oauth_broker_url(Some("https://broker.local/v1/"), None).unwrap(),
        Some("https://broker.local/v1".to_string())
    );

    assert!(parse_gdrive_oauth_broker_url(Some("ftp://broker.local"), None).is_err());
    assert!(parse_gdrive_oauth_broker_url(Some("javascript:alert(1)"), None).is_err());
    assert!(parse_gdrive_oauth_broker_url(Some("https://user:pass@broker.local"), None).is_err());
    assert!(parse_gdrive_oauth_broker_url(Some("not a url"), None).is_err());
}

#[test]
fn test_extract_broker_handoff_token_from_raw_and_urls() {
    use recompilerr_server::engine::cloud::google_drive_provider::extract_broker_handoff_token;

    assert_eq!(
        extract_broker_handoff_token("  rcb1.iv123.ct456  "),
        "rcb1.iv123.ct456"
    );
    assert_eq!(
        extract_broker_handoff_token(
            "http://localhost:5173/settings/storage#gdrive_handoff=rcb1.aaa.bbb&gdrive_state=rc-1"
        ),
        "rcb1.aaa.bbb"
    );
    assert_eq!(
        extract_broker_handoff_token(
            "https://recomp.example.com/settings/storage?gdrive_handoff=rcb1.ccc.ddd"
        ),
        "rcb1.ccc.ddd"
    );
}

#[test]
fn test_cloud_credentials_for_broker_and_custom_modes() {
    use recompilerr_server::data::model::cloud_config::CloudConfig;
    use recompilerr_server::data::model::cloud_oauth_mode::CloudOAuthMode;
    use recompilerr_server::data::model::error_code::ErrorCode;
    use recompilerr_server::engine::cloud::cloud_storage_provider::CloudCredentials;
    use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
    use recompilerr_server::engine::cloud::google_drive_credentials::GoogleOAuthClient;

    let broker_cfg = CloudConfig {
        oauth_mode: CloudOAuthMode::Broker,
        connected: true,
        refresh_token_raw: Some("1//broker-refresh".to_string()),
        ..Default::default()
    };

    // Works without client_id / client_secret when broker is enabled
    let reg_with_broker =
        CloudStorageRegistry::new_default_with_broker(Some("https://oauth.example.com/".to_string()));
    let CloudCredentials::GoogleDrive(creds) = reg_with_broker.credentials_for(&broker_cfg).unwrap() else {
        panic!("not the credentials of Google Drive");
    };
    assert_eq!(creds.refresh_token.expose(), "1//broker-refresh");
    assert!(matches!(
        &creds.client,
        GoogleOAuthClient::Broker { broker_url } if broker_url == "https://oauth.example.com"
    ));

    // Fails cleanly when broker is disabled on the server
    let reg_without_broker = CloudStorageRegistry::new_default_with_broker(None);
    let err = reg_without_broker.credentials_for(&broker_cfg).unwrap_err();
    assert_eq!(err.code, ErrorCode::CloudOauthBrokerUnavailable);

    // Custom BYOC still requires client_id & client_secret
    let legacy_json = serde_json::json!({
        "storage_backend": "local",
        "active_provider": "google_drive",
        "connected": true,
        "client_id": "my-client.apps.googleusercontent.com",
        "client_secret_set": true,
        "refresh_token_set": true,
        "zip_password_set": false,
        "roms_folder_name": "Recompilerr/roms",
        "builds_folder_name": "Recompilerr/builds",
        "exports_folder_name": "Recompilerr/downloads"
    });
    let mut custom_cfg: CloudConfig = serde_json::from_value(legacy_json).unwrap();
    assert_eq!(custom_cfg.oauth_mode, CloudOAuthMode::Custom);
    custom_cfg.refresh_token_raw = Some("1//custom-refresh".to_string());
    assert_eq!(
        reg_without_broker.credentials_for(&custom_cfg).unwrap_err().code,
        ErrorCode::CloudClientSecretMissing
    );
    custom_cfg.client_secret_raw = Some("GOCSPX-secret".to_string());
    let CloudCredentials::GoogleDrive(custom_creds) =
        reg_without_broker.credentials_for(&custom_cfg).unwrap()
    else {
        panic!("not the credentials of Google Drive");
    };
    assert_eq!(custom_creds.refresh_token.expose(), "1//custom-refresh");
    assert!(matches!(
        &custom_creds.client,
        GoogleOAuthClient::Custom { client_id, client_secret }
            if client_id == "my-client.apps.googleusercontent.com"
                && client_secret.expose() == "GOCSPX-secret"
    ));
    assert!(custom_creds.is_same_authorization(&custom_creds.clone()));
    assert!(!custom_creds.is_same_authorization(&creds));
}

#[test]
fn test_opencode_model_parsing_and_empty_rejection() {
    use recompilerr_server::engine::ai::ai_provider_registry::parse_opencode_model;

    assert_eq!(
        parse_opencode_model("opencode-go/deepseek-v4.1-flash").unwrap(),
        (
            true,
            "deepseek-v4.1-flash".to_string(),
            "opencode-go/deepseek-v4.1-flash".to_string()
        )
    );
    assert_eq!(
        parse_opencode_model("opencode/big-pickle").unwrap(),
        (
            false,
            "big-pickle".to_string(),
            "opencode/big-pickle".to_string()
        )
    );
    assert_eq!(
        parse_opencode_model("  big-pickle  ").unwrap(),
        (
            false,
            "big-pickle".to_string(),
            "opencode/big-pickle".to_string()
        )
    );
    assert!(parse_opencode_model("").is_err());
    assert!(parse_opencode_model("   ").is_err());
    assert!(parse_opencode_model("opencode-go/").is_err());
    assert!(parse_opencode_model("opencode-go/   ").is_err());
    assert!(parse_opencode_model("opencode/").is_err());
    assert!(parse_opencode_model("opencode/   ").is_err());
}

#[test]
fn test_opencode_protocol_inference_and_route_resolution() {
    use recompilerr_server::engine::ai::ai_provider_registry::{
        infer_opencode_protocol, resolve_opencode_route, AiApiBaseUrls, OpenCodeWireProtocol,
    };

    assert_eq!(
        infer_opencode_protocol("claude-haiku-5-5"),
        OpenCodeWireProtocol::AnthropicMessages
    );
    assert_eq!(
        infer_opencode_protocol("minimax-m3"),
        OpenCodeWireProtocol::AnthropicMessages
    );
    assert_eq!(
        infer_opencode_protocol("minimax-m3-preview"),
        OpenCodeWireProtocol::AnthropicMessages
    );
    assert_eq!(
        infer_opencode_protocol("qwen3.7-max"),
        OpenCodeWireProtocol::AnthropicMessages
    );
    assert_eq!(
        infer_opencode_protocol("qwen3.8-max"),
        OpenCodeWireProtocol::AnthropicMessages
    );
    assert_eq!(
        infer_opencode_protocol("qwen4-plus"),
        OpenCodeWireProtocol::AnthropicMessages
    );
    assert_eq!(
        infer_opencode_protocol("gemini-4-argon"),
        OpenCodeWireProtocol::GeminiGenerateContent
    );
    assert_eq!(
        infer_opencode_protocol("gpt-5.6-luna"),
        OpenCodeWireProtocol::OpenAiResponses
    );
    assert_eq!(
        infer_opencode_protocol("gpt-6-luna"),
        OpenCodeWireProtocol::OpenAiResponses
    );
    assert_eq!(
        infer_opencode_protocol("grok-4"),
        OpenCodeWireProtocol::OpenAiResponses
    );
    assert_eq!(
        infer_opencode_protocol("muse-1"),
        OpenCodeWireProtocol::OpenAiResponses
    );
    assert_eq!(
        infer_opencode_protocol("subq-2"),
        OpenCodeWireProtocol::OpenAiResponses
    );
    assert_eq!(
        infer_opencode_protocol("codex-mini"),
        OpenCodeWireProtocol::OpenAiResponses
    );
    for chat_model in [
        "deepseek-v4.1-flash",
        "glm-5.4",
        "kimi-k3.1-pro",
        "mimo-v2.6-flash-free",
        "minimax-m4",
        "big-pickle",
    ] {
        assert_eq!(
            infer_opencode_protocol(chat_model),
            OpenCodeWireProtocol::OpenAiChatCompletions,
            "expected chat-completions for {chat_model}"
        );
    }

    let bases = AiApiBaseUrls {
        opencode_zen: "https://zen.example/v1/".to_string(),
        opencode_go: "https://go.example/".to_string(),
        opencode_inference: "https://inf.example/".to_string(),
        ..AiApiBaseUrls::default()
    };

    // Go URLs across all 4 protocols
    assert_eq!(
        resolve_opencode_route("opencode-go/deepseek-v4.1-flash", &bases, None)
            .unwrap()
            .url,
        "https://go.example/openai/v1/chat/completions"
    );
    assert_eq!(
        resolve_opencode_route("opencode-go/claude-haiku-5-5", &bases, None)
            .unwrap()
            .url,
        "https://go.example/anthropic/v1/messages"
    );
    assert_eq!(
        resolve_opencode_route("opencode-go/models/gemini-4-argon", &bases, None)
            .unwrap()
            .url,
        "https://go.example/google/v1beta/models/gemini-4-argon:generateContent"
    );
    assert_eq!(
        resolve_opencode_route("opencode-go/gpt-5.6-luna", &bases, None)
            .unwrap()
            .url,
        "https://go.example/openai/v1/responses"
    );

    // Zen uses opencode_zen for chat/completions and opencode_inference for other protocols
    assert_eq!(
        resolve_opencode_route("opencode/big-pickle", &bases, None)
            .unwrap()
            .url,
        "https://zen.example/v1/chat/completions"
    );
    assert_eq!(
        resolve_opencode_route("opencode/claude-haiku-5-5", &bases, None)
            .unwrap()
            .url,
        "https://inf.example/anthropic/v1/messages"
    );
    assert_eq!(
        resolve_opencode_route("gemini-4-argon", &bases, None)
            .unwrap()
            .url,
        "https://inf.example/google/v1beta/models/gemini-4-argon:generateContent"
    );
    assert_eq!(
        resolve_opencode_route("opencode/gpt-6-luna", &bases, None)
            .unwrap()
            .url,
        "https://inf.example/openai/v1/responses"
    );

    // Cached protocol overrides heuristic
    let overridden = resolve_opencode_route(
        "opencode-go/deepseek-custom-msg",
        &bases,
        Some(OpenCodeWireProtocol::AnthropicMessages),
    )
    .unwrap();
    assert_eq!(overridden.protocol, OpenCodeWireProtocol::AnthropicMessages);
    assert_eq!(overridden.url, "https://go.example/anthropic/v1/messages");

    // Empty model and empty Gemini model after stripping `models/` are rejected
    assert!(resolve_opencode_route("opencode-go/", &bases, None).is_err());
    assert!(resolve_opencode_route("opencode/", &bases, None).is_err());
    assert!(resolve_opencode_route(
        "opencode-go/models/",
        &bases,
        Some(OpenCodeWireProtocol::GeminiGenerateContent),
    )
    .is_err());
}

#[test]
fn test_opencode_protocol_selection_and_catalog_parsing() {
    use recompilerr_server::engine::ai::ai_provider_registry::{
        opencode_model_is_chat_with_tools, parse_opencode_models, parse_opencode_protocol_name,
        select_opencode_protocol, OpenCodeWireProtocol,
    };
    use serde_json::json;

    assert_eq!(
        parse_opencode_protocol_name("Chat_Completions"),
        Some(OpenCodeWireProtocol::OpenAiChatCompletions)
    );
    assert_eq!(
        parse_opencode_protocol_name("anthropic/messages"),
        Some(OpenCodeWireProtocol::AnthropicMessages)
    );
    assert_eq!(
        parse_opencode_protocol_name("generate_content"),
        Some(OpenCodeWireProtocol::GeminiGenerateContent)
    );
    assert_eq!(
        parse_opencode_protocol_name("openai-responses"),
        Some(OpenCodeWireProtocol::OpenAiResponses)
    );
    assert_eq!(parse_opencode_protocol_name("unknown-api"), None);

    // `api` as object prefers chat-completions over responses even if recommended_api is responses
    assert_eq!(
        select_opencode_protocol(&json!({
            "recommended_api": "responses",
            "api": { "chat-completions": true, "responses": true }
        })),
        Some(OpenCodeWireProtocol::OpenAiChatCompletions)
    );
    // `api` as object ignores false/null entries
    assert_eq!(
        select_opencode_protocol(&json!({
            "api": { "chat-completions": false, "messages": null, "responses": true }
        })),
        Some(OpenCodeWireProtocol::OpenAiResponses)
    );
    // `api` as array selects preferred protocol order
    assert_eq!(
        select_opencode_protocol(&json!({
            "api": ["responses", "generate-content", "messages"]
        })),
        Some(OpenCodeWireProtocol::AnthropicMessages)
    );
    // Non-responses recommended_api wins over other supported APIs
    assert_eq!(
        select_opencode_protocol(&json!({
            "recommended_api": "messages",
            "api": { "chat-completions": true, "messages": true }
        })),
        Some(OpenCodeWireProtocol::AnthropicMessages)
    );
    assert_eq!(select_opencode_protocol(&json!({})), None);

    assert!(opencode_model_is_chat_with_tools(&json!({ "id": "minimal" })));
    assert!(opencode_model_is_chat_with_tools(&json!({
        "type": "chat",
        "capabilities": { "tools": { "supported": true } }
    })));
    assert!(!opencode_model_is_chat_with_tools(&json!({ "type": "embedding" })));
    assert!(!opencode_model_is_chat_with_tools(&json!({ "type": "image" })));
    assert!(!opencode_model_is_chat_with_tools(&json!({
        "type": "chat",
        "capabilities": { "tools": { "supported": false } }
    })));

    let parsed_go = parse_opencode_models(
        &json!({
            "data": [
                { "id": "opencode-go/model-b", "type": "chat", "recommended_api": "messages" },
                { "id": "model-a", "type": "chat", "api": ["chat-completions", "responses"] },
                { "id": "model-a", "type": "chat", "api": ["chat-completions"] },
                { "id": "opencode-go/", "type": "chat" },
                { "id": "embed-1", "type": "embedding" },
                { "id": "no-tools", "type": "chat", "capabilities": { "tools": { "supported": false } } }
            ]
        }),
        true,
    )
    .unwrap();
    assert_eq!(
        parsed_go.models,
        vec!["opencode-go/model-a", "opencode-go/model-b"]
    );
    assert!(parsed_go.protocols.contains(&(
        "opencode-go/model-b".to_string(),
        OpenCodeWireProtocol::AnthropicMessages
    )));
    assert!(parsed_go.protocols.contains(&(
        "opencode-go/model-a".to_string(),
        OpenCodeWireProtocol::OpenAiChatCompletions
    )));
    assert!(parse_opencode_models(&json!({ "data": [] }), false).is_none());
    assert!(parse_opencode_models(&json!({ "items": [] }), false).is_none());
}

#[test]
fn test_opencode_responses_text_input_serialization_and_session_id() {
    use recompilerr_server::engine::ai::ai_provider_registry::{
        extract_responses_text, new_opencode_session_id,
    };
    use recompilerr_server::engine::builder::api_build_agent::{
        serialize_input_openai_responses, AgentMessage, ToolCall, ToolResultEntry,
    };
    use serde_json::json;

    // `output_text` takes precedence when non-empty
    assert_eq!(
        extract_responses_text(&json!({
            "output_text": "  top-level answer  ",
            "output": [{
                "type": "message",
                "content": [{ "type": "output_text", "text": "fallback" }]
            }]
        })),
        "top-level answer"
    );
    // Falls back to concatenating message blocks in `output`, ignoring reasoning items
    assert_eq!(
        extract_responses_text(&json!({
            "output_text": "   ",
            "output": [
                { "type": "reasoning", "summary": [{ "text": "ignored" }] },
                {
                    "type": "message",
                    "content": [
                        { "type": "output_text", "text": "line 1" },
                        { "type": "text", "text": "line 2" }
                    ]
                }
            ]
        })),
        "line 1\nline 2"
    );
    assert_eq!(extract_responses_text(&json!({})), "");

    let input = serialize_input_openai_responses(&[
        AgentMessage::UserText("build it".to_string()),
        AgentMessage::Assistant {
            text: "   ".to_string(),
            tool_calls: vec![ToolCall {
                id: "call_1".to_string(),
                name: "read_file".to_string(),
                args: json!({ "path": "README.md" }),
            }],
        },
        AgentMessage::ToolResults(vec![ToolResultEntry {
            tool_call_id: "call_1".to_string(),
            name: "read_file".to_string(),
            output: "notes".to_string(),
        }]),
        AgentMessage::Assistant {
            text: "done".to_string(),
            tool_calls: vec![],
        },
    ]);
    assert_eq!(input.len(), 4);
    assert_eq!(input[0], json!({ "role": "user", "content": "build it" }));
    assert_eq!(input[1]["type"], "function_call");
    assert_eq!(input[1]["call_id"], "call_1");
    assert_eq!(input[1]["name"], "read_file");
    assert_eq!(input[1]["arguments"], "{\"path\":\"README.md\"}");
    assert_eq!(
        input[2],
        json!({
            "type": "function_call_output",
            "call_id": "call_1",
            "output": "notes"
        })
    );
    assert_eq!(input[3], json!({ "role": "assistant", "content": "done" }));

    let s1 = new_opencode_session_id();
    let s2 = new_opencode_session_id();
    assert!(s1.starts_with("ses_"));
    assert_eq!(s1.len(), 36);
    assert_ne!(s1, s2);
}

#[test]
fn test_parse_git_origin_url_cases() {
    let cfg = "\
# leading comment\r\n\
; semicolon comment\r\n\
[core]\r\n\
\tfsmonitor = touch /tmp/should-not-run\r\n\
[include]\r\n\
\tpath = /etc/gitconfig\r\n\
[includeIf \"gitdir:/tmp/\"]\r\n\
\tpath = /etc/gitconfig\r\n\
[remote \"upstream\"]\r\n\
\turl = https://github.com/other/upstream.git\r\n\
[remote \"ORIGIN\"]\r\n\
\turl = https://github.com/wrong-case/repo.git\r\n\
[REMOTE \"origin\"] # header comment\r\n\
\tURL = \"https://github.com/Alice/Game-Recomp.git\" ; inline comment\r\n\
\turl = https://github.com/Alice/Second.git\r\n";
    assert_eq!(
        parse_git_origin_url(cfg).as_deref(),
        Some("https://github.com/Alice/Game-Recomp.git")
    );

    let hash_in_quotes = "[remote \"origin\"]\n\turl = \"https://example.com/a#b.git\" # comment\n";
    assert_eq!(
        parse_git_origin_url(hash_in_quotes).as_deref(),
        Some("https://example.com/a#b.git")
    );

    let escaped = "[remote \"origin\"]\n\turl = \"https://example.com/a\\\"b\\\\c.git\"\n";
    assert_eq!(
        parse_git_origin_url(escaped).as_deref(),
        Some("https://example.com/a\"b\\c.git")
    );

    let unquoted_inline = "[remote\t\"origin\"]\nurl=https://github.com/alice/repo.git # trailing\n";
    assert_eq!(
        parse_git_origin_url(unquoted_inline).as_deref(),
        Some("https://github.com/alice/repo.git")
    );

    let only_include = "[include]\n\tpath = /tmp/evil\n[remote \"origin\"]\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n";
    assert_eq!(parse_git_origin_url(only_include), None);

    let unclosed = "[remote \"origin\"]\n\turl = \"https://github.com/alice/repo.git\n";
    assert_eq!(parse_git_origin_url(unclosed), None);

    let bad_header = "[remote \"origin\"] garbage\n\turl = https://github.com/alice/repo.git\n";
    assert_eq!(parse_git_origin_url(bad_header), None);
}

#[test]
fn test_read_safe_git_origin_url_security() {
    let tmp = tempfile::TempDir::new().unwrap();
    let game_dir = tmp.path().join("game");
    let repo_dir = game_dir.join("repo");
    std::fs::create_dir_all(repo_dir.join(".git")).unwrap();
    let marker = tmp.path().join("fsmonitor-ran");
    let cfg = format!(
        "[core]\n\tfsmonitor = touch {}\n[include]\n\tpath = /missing\n[remote \"origin\"]\n\turl = https://github.com/Alice/Game.git\n",
        marker.display()
    );
    std::fs::write(repo_dir.join(".git/config"), cfg).unwrap();

    assert_eq!(
        read_safe_git_origin_url(&game_dir, &repo_dir).as_deref(),
        Some("https://github.com/Alice/Game.git")
    );
    assert!(is_same_git_repo(
        &game_dir,
        &repo_dir,
        "https://github.com/alice/game/"
    ));
    assert!(!is_same_git_repo(
        &game_dir,
        &repo_dir,
        "https://github.com/bob/other.git"
    ));
    assert!(!marker.exists(), "git fsmonitor must never be executed");

    // Submodule gitdir inside game_dir is supported
    let sub_dir = repo_dir.join("sub");
    let sub_git_dir = repo_dir.join(".git/modules/sub");
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::create_dir_all(&sub_git_dir).unwrap();
    std::fs::write(sub_dir.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();
    std::fs::write(
        sub_git_dir.join("config"),
        "[remote \"origin\"]\n\turl = https://github.com/Alice/Sub.git\n",
    )
    .unwrap();
    assert_eq!(
        read_safe_git_origin_url(&game_dir, &sub_dir).as_deref(),
        Some("https://github.com/Alice/Sub.git")
    );

    // Submodule gitdir outside game_dir is rejected
    let outside_git = tmp.path().join("outside.git");
    std::fs::create_dir_all(&outside_git).unwrap();
    std::fs::write(
        outside_git.join("config"),
        "[remote \"origin\"]\n\turl = https://github.com/Evil/Outside.git\n",
    )
    .unwrap();
    std::fs::write(
        sub_dir.join(".git"),
        format!("gitdir: {}\n", outside_git.display()),
    )
    .unwrap();
    assert_eq!(read_safe_git_origin_url(&game_dir, &sub_dir), None);

    // Oversized config (> 64 KiB) is rejected
    let huge_cfg = format!(
        "[remote \"origin\"]\n\turl = https://github.com/Alice/Big.git\n# {}\n",
        "a".repeat(70 * 1024)
    );
    std::fs::write(repo_dir.join(".git/config"), huge_cfg).unwrap();
    assert_eq!(read_safe_git_origin_url(&game_dir, &repo_dir), None);

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        // Symlinked .git/config is rejected
        let secret_cfg = tmp.path().join("secret-config");
        std::fs::write(
            &secret_cfg,
            "[remote \"origin\"]\n\turl = https://github.com/Evil/Symlink.git\n",
        )
        .unwrap();
        std::fs::remove_file(repo_dir.join(".git/config")).unwrap();
        symlink(&secret_cfg, repo_dir.join(".git/config")).unwrap();
        assert_eq!(read_safe_git_origin_url(&game_dir, &repo_dir), None);

        // Symlinked .git is rejected
        let sym_repo = game_dir.join("sym-dot-git");
        std::fs::create_dir_all(&sym_repo).unwrap();
        symlink(&outside_git, sym_repo.join(".git")).unwrap();
        assert_eq!(read_safe_git_origin_url(&game_dir, &sym_repo), None);

        // Symlinked repo_dir is rejected
        let real_outside_repo = tmp.path().join("real-outside-repo");
        std::fs::create_dir_all(real_outside_repo.join(".git")).unwrap();
        std::fs::write(
            real_outside_repo.join(".git/config"),
            "[remote \"origin\"]\n\turl = https://github.com/Evil/Repo.git\n",
        )
        .unwrap();
        let sym_repo_dir = game_dir.join("sym-repo");
        symlink(&real_outside_repo, &sym_repo_dir).unwrap();
        assert_eq!(read_safe_git_origin_url(&game_dir, &sym_repo_dir), None);
    }
}

#[test]
fn real_commit_hash_and_sanitize_reject_dates_and_placeholders() {
    for valid in [
        "abc1234",
        "  ABCDEF0  ",
        "0123456789abcdef0123456789abcdef01234567",
    ] {
        assert!(is_real_commit_hash(valid), "expected valid: {valid:?}");
        assert_eq!(sanitize_commit_hash(valid), valid.trim());
    }
    for invalid in [
        "",
        "   ",
        "abc123",
        "0123456789abcdef0123456789abcdef012345678",
        "main",
        "master",
        "unknown",
        "local01",
        "2026-12-23",
        "abc123z",
    ] {
        assert!(!is_real_commit_hash(invalid), "expected invalid: {invalid:?}");
        assert_eq!(sanitize_commit_hash(invalid), "");
    }
}

#[test]
fn placeholder_version_and_format_version_and_commit() {
    for placeholder in ["", "  ", "main", "MAIN", "master", "Master"] {
        assert!(is_placeholder_version(placeholder), "{placeholder:?}");
    }
    for real in ["v1.6.0", "1.0.0", "nightly-2026-12-23"] {
        assert!(!is_placeholder_version(real), "{real:?}");
    }

    assert_eq!(format_version_and_commit("v1.6.0", "abc1234"), "v1.6.0 @ abc1234");
    assert_eq!(format_version_and_commit("v1.6.0", ""), "v1.6.0");
    assert_eq!(format_version_and_commit("  ", "abc1234"), "abc1234");
    assert_eq!(format_version_and_commit("", ""), "unknown");
}

#[test]
fn project_candidate_carry_forward_preserves_ai_verdicts_and_same_commit_discards() {
    let make = |url: &str, commit: &str, feasible: bool, reason: Option<&str>, source: Option<&str>, discarded: Option<&str>| {
        ProjectCandidate {
            platform_verdicts: Vec::new(),
            repo: GameRepoInfo {
                name: "owner/repo".to_string(),
                url: url.to_string(),
                commit_hash: commit.to_string(),
                version: "v1.0.0".to_string(),
                last_check_at: None,
                next_check_at: None,
            },
            strategy: None,
            feasible,
            feasibility_reason: reason.map(String::from),
            feasibility_source: source.map(String::from),
            releases_url: None,
            discarded_reason: discarded.map(String::from),
        }
    };

    let prev_ai_infeasible = make(
        "https://github.com/owner/repo.git",
        "abc1234",
        false,
        Some("Requires Visual Studio 2022"),
        Some(ProjectCandidate::FEASIBILITY_SOURCE_AI),
        Some("BUILD_BLOCKED"),
    );

    // Deterministic feasible candidate at the same commit inherits AI infeasibility + discard.
    let mut det = make(
        "https://github.com/OWNER/REPO/",
        "abc1234",
        true,
        None,
        Some(ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC),
        None,
    );
    det.carry_forward_from(&prev_ai_infeasible);
    assert!(!det.feasible);
    assert_eq!(det.feasibility_reason.as_deref(), Some("Requires Visual Studio 2022"));
    assert_eq!(det.feasibility_source.as_deref(), Some(ProjectCandidate::FEASIBILITY_SOURCE_AI));
    assert_eq!(det.discarded_reason.as_deref(), Some("BUILD_BLOCKED"));

    // Empty incoming commit still counts as the same commit for discarded_reason.
    let mut det_empty = make(
        "https://github.com/owner/repo",
        "",
        true,
        None,
        Some(ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC),
        None,
    );
    det_empty.carry_forward_from(&prev_ai_infeasible);
    assert_eq!(det_empty.discarded_reason.as_deref(), Some("BUILD_BLOCKED"));

    // New real commit clears discarded_reason while still preserving AI infeasibility.
    let mut det_new = make(
        "https://github.com/owner/repo",
        "def5678",
        true,
        None,
        Some(ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC),
        None,
    );
    det_new.carry_forward_from(&prev_ai_infeasible);
    assert!(!det_new.feasible);
    assert!(det_new.discarded_reason.is_none());

    // A fresh AI evaluation claiming feasibility is NOT overridden by an older AI verdict.
    let mut ai_new = make(
        "https://github.com/owner/repo",
        "def5678",
        true,
        Some("Linux support added"),
        Some(ProjectCandidate::FEASIBILITY_SOURCE_AI),
        None,
    );
    ai_new.carry_forward_from(&prev_ai_infeasible);
    assert!(ai_new.feasible);
    assert_eq!(ai_new.feasibility_reason.as_deref(), Some("Linux support added"));

    // Mismatched repo URL is untouched.
    let mut other = make(
        "https://github.com/owner/other",
        "abc1234",
        true,
        None,
        Some(ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC),
        None,
    );
    other.carry_forward_from(&prev_ai_infeasible);
    assert!(other.feasible);
    assert!(other.discarded_reason.is_none());
}

#[test]
fn format_github_http_failure_includes_status_and_rate_limit_headers() {
    assert_eq!(
        format_github_http_failure("commit lookup", 403, Some("0"), Some("1735000000")),
        "commit lookup: HTTP 403 (x-ratelimit-remaining=0, x-ratelimit-reset=1735000000)"
    );
    assert_eq!(
        format_github_http_failure("commit lookup", 429, Some("0"), None),
        "commit lookup: HTTP 429 (x-ratelimit-remaining=0)"
    );
    assert_eq!(
        format_github_http_failure("release lookup", 502, None, Some("  ")),
        "release lookup: HTTP 502"
    );
}

#[test]
fn test_incremental_sha256_sequential_rewind_gap_and_retry() {
    use recompilerr_server::data::model::upload_session::IncrementalSha256;
    use sha2::{Digest, Sha256};

    let full = b"hello world upload";
    let expected = hex::encode(Sha256::digest(full));

    let mut hasher = IncrementalSha256::new();
    assert_eq!(hasher.hashed_bytes(), 0);
    assert!(hasher.update_at(0, &full[..5]));
    assert_eq!(hasher.hashed_bytes(), 5);
    assert!(hasher.update_at(5, b""));
    assert_eq!(hasher.hashed_bytes(), 5);
    assert!(hasher.update_at(5, &full[5..]));
    assert_eq!(hasher.hashed_bytes(), full.len() as u64);
    // Size mismatch returns None; exact match is non-consuming for retries.
    assert_eq!(hasher.finalize_if_complete(full.len() as u64 - 1), None);
    assert_eq!(
        hasher.finalize_if_complete(full.len() as u64),
        Some(expected.clone())
    );
    assert_eq!(hasher.finalize_if_complete(full.len() as u64), Some(expected));

    // Rewind invalidates permanently, even after subsequent sequential appends.
    let mut rewound = IncrementalSha256::new();
    assert!(rewound.update_at(0, b"abcdef"));
    assert!(!rewound.update_at(2, b"XY"));
    assert!(!rewound.update_at(6, b"gh"));
    assert_eq!(rewound.finalize_if_complete(8), None);

    // Gap invalidates permanently.
    let mut gapped = IncrementalSha256::new();
    assert!(gapped.update_at(0, b"abc"));
    assert!(!gapped.update_at(4, b"e"));
    assert_eq!(gapped.finalize_if_complete(5), None);
}

#[test]
fn test_upload_session_is_in_progress_states() {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use recompilerr_server::data::model::upload_session::{
        IncrementalSha256, UploadFinalizationState, UploadSession, UPLOAD_ABANDONED_TTL,
        UPLOAD_IDLE_LIMIT,
    };
    use recompilerr_server::engine::storage::storage_scope::StorageScope;
    use tokio::sync::{watch, Mutex};

    use fakes::sample_game::sample_game;

    let now = Instant::now();
    let make = |last_activity: Instant, finalization: UploadFinalizationState| UploadSession {
        id: "up-test".to_string(),
        file_name: "rom.zip".to_string(),
        game_name: None,
        console_id: ConsoleId::Switch.into(),
        awaits_console: false,
        uploaded_bytes: 10,
        total_bytes: 10,
        chunk_size: 16,
        auto_recompile: false,
        temp_path: "/tmp/up-test.part".to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        storage_scope: StorageScope::Local,
        last_activity,
        chunk_lock: Arc::new(Mutex::new(())),
        incremental_sha256: Some(IncrementalSha256::new()),
        finalization,
        pending_commit: None,
        space: None,
    };

    const { assert!(UPLOAD_IDLE_LIMIT.as_secs() < UPLOAD_ABANDONED_TTL.as_secs()) };

    // Idle within limit is in progress; at/beyond limit is not.
    assert!(make(now - (UPLOAD_IDLE_LIMIT - Duration::from_secs(1)), UploadFinalizationState::Idle)
        .is_in_progress(now));
    assert!(!make(now - UPLOAD_IDLE_LIMIT, UploadFinalizationState::Idle).is_in_progress(now));

    // Completing is always in progress even if last_activity is stale.
    let (_tx, rx) = watch::channel(None);
    assert!(make(
        now - UPLOAD_ABANDONED_TTL,
        UploadFinalizationState::Completing(rx)
    )
    .is_in_progress(now));

    // Completed never blocks a storage mode switch.
    assert!(!make(
        now,
        UploadFinalizationState::Completed {
            game: Box::new(sample_game("done")),
            completed_at: now,
        }
    )
    .is_in_progress(now));
}

#[test]
fn test_pending_upload_commit_recognizes_its_rom() {
    use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
    use recompilerr_server::data::model::upload_session::PendingUploadCommit;

    use fakes::sample_game::sample_game;

    let local = PendingUploadCommit::Local {
        game_id: "game".to_string(),
        final_rom_path: "/roms/switch/game_rom.zip".into(),
        moved_by_rename: true,
    };
    let cloud = PendingUploadCommit::Cloud {
        game_id: "game".to_string(),
        provider_id: CloudProviderId::GoogleDrive,
        file_id: "rom-1".to_string(),
    };
    let mut game = sample_game("game");
    for (rom_path, is_local, is_cloud) in [
        (None, false, false),
        (Some("/roms/switch/game_rom.zip"), true, false),
        (Some("/roms/switch/game_other.zip"), false, false),
        (Some("cloud://google_drive/rom-1"), false, true),
        (Some("cloud://google_drive/rom-2"), false, false),
    ] {
        game.rom_path = rom_path.map(String::from);
        assert_eq!(local.is_rom_of(&game), is_local, "{rom_path:?}");
        assert_eq!(cloud.is_rom_of(&game), is_cloud, "{rom_path:?}");
    }
}

#[test]
fn test_format_local_ingest_log_variants() {
    use recompilerr_server::api::handlers::upload_handler::format_local_ingest_log;

    assert_eq!(
        format_local_ingest_log("game.zip", 1024, Some("0123456789abcdef9999")),
        "[Ingest] Stored game.zip (1024 bytes, SHA-256 0123456789ab...)."
    );
    assert_eq!(
        format_local_ingest_log("tiny.zip", 4, Some("abcd")),
        "[Ingest] Stored tiny.zip (4 bytes, SHA-256 abcd...)."
    );
    assert_eq!(
        format_local_ingest_log("rewound.zip", 2048, None),
        "[Ingest] Stored rewound.zip (2048 bytes)."
    );
}

#[test]
fn test_is_orphan_upload_file_name_patterns() {
    use recompilerr_server::api::handlers::upload_handler::is_orphan_upload_file_name;

    assert!(is_orphan_upload_file_name("up-abc123.part"));
    assert!(is_orphan_upload_file_name("cloud_upload_enc_deadbeef.zip"));
    assert!(!is_orphan_upload_file_name("up-abc123.zip"));
    assert!(!is_orphan_upload_file_name("cloud_import_123.zip"));
    assert!(!is_orphan_upload_file_name("other.part"));
    assert!(!is_orphan_upload_file_name("game.zip"));
}

#[test]
fn test_parse_docker_stats_cpu_cores() {
    use recompilerr_server::util::cpu_usage::parse_docker_stats_cpu_cores;

    assert_eq!(parse_docker_stats_cpu_cores("250.00%\n"), Some(2.5));
    assert_eq!(parse_docker_stats_cpu_cores("0.00%"), Some(0.0));
    for bad in ["", "--", "--%", "50", "-1%", "NaN%", "inf%", "1%\n2%"] {
        assert_eq!(parse_docker_stats_cpu_cores(bad), None, "{bad:?}");
    }
}
