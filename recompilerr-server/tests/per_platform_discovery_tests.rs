mod fakes;

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::opencode_usage_response::OpenCodeUsageResponse;
use recompilerr_server::data::model::platform_repo_assignment::PlatformRepoAssignment;
use recompilerr_server::data::model::platform_repo_status::PlatformRepoStatus;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::model::upstream_author::UpstreamAuthor;
use recompilerr_server::data::model::upstream_project_metadata::UpstreamProjectMetadata;
use recompilerr_server::data::model::user::User;
use recompilerr_server::data::model::user_role::UserRole;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::user_repository::UserRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::ai_provider::{
    AiConnectionTest, AiProvider, DiagnosisResult, DiscoveryResult,
};
use recompilerr_server::engine::ai::discovery_service::DiscoveryFollowUp;
use recompilerr_server::engine::ai::upstream_enrichment::{
    is_public_ip, parse_funding_yml, parse_public_https_host_port, sanitize_readme_html,
};
use recompilerr_server::engine::builder::build_runner::{
    repo_checkout_dir, repo_workspace_slug, LocalSubprocessRunner,
};
use recompilerr_server::engine::builder::work_cleaner::{clean_game_in, WorkRoot};
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::crypto::sign_jwt;
use serde_json::Value;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tower::ServiceExt;

use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

struct DivergentAiProvider;

#[async_trait]
impl AiProvider for DivergentAiProvider {
    fn name(&self) -> &'static str {
        "DivergentFakeAI"
    }

    async fn list_models(&self, _opencode_token: Option<&str>) -> (Vec<String>, String) {
        (vec!["opencode/big-pickle".to_string()], "fallback".to_string())
    }

    async fn get_usage(&self, _opencode_token: Option<&str>) -> OpenCodeUsageResponse {
        OpenCodeUsageResponse {
            quota_available: false,
            quota_source: "unavailable".to_string(),
            quota_message: None,
            rolling_5h: None,
            weekly: None,
            monthly: None,
            local_stats: None,
            fetched_at: Utc::now().to_rfc3339(),
        }
    }

    async fn test_connection(
        &self,
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
    ) -> AiConnectionTest {
        AiConnectionTest {
            ok: true,
            latency_ms: 1,
            message: "ok".to_string(),
            cli_detected: true,
            provider: Default::default(),
            transport: Default::default(),
        }
    }

    async fn discover_project(
        &self,
        _game: &Game,
        enabled_targets: &[TargetOs],
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
        _opencode_fallback_model: Option<&str>,
        _github_token: Option<&str>,
        _simulate: bool,
        _progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        let win_repo = GameRepoInfo {
            name: "win-author/kart-win-recomp".to_string(),
            url: "https://github.com/win-author/kart-win-recomp".to_string(),
            commit_hash: "1111111".to_string(),
            version: "v2.0.0".to_string(),
            last_check_at: Some(Utc::now().to_rfc3339()),
            next_check_at: None,
        };
        let linux_repo = GameRepoInfo {
            name: "linux-fork/kart-linux-vulkan".to_string(),
            url: "https://github.com/linux-fork/kart-linux-vulkan".to_string(),
            commit_hash: "2222222".to_string(),
            version: "v2.1.0-linux".to_string(),
            last_check_at: Some(Utc::now().to_rfc3339()),
            next_check_at: None,
        };

        let mut assignments = Vec::new();
        for &os in enabled_targets {
            match os {
                TargetOs::Windows => assignments.push(PlatformRepoAssignment {
                    target_os: os,
                    status: PlatformRepoStatus::Found,
                    repo: Some(win_repo.clone()),
                    strategy: Some(BuildStrategy {
                        deps: "mingw-w64".to_string(),
                        command: "opencode-agent".to_string(),
                        packaging: "win64.zip".to_string(),
                    }),
                    selection_reason: Some("Best Windows upstream".to_string()),
                    compatibility_note: None,
                    improvements: vec!["DX12/Vulkan Windows build".to_string()],
                    upstream: None,
                    search_pending: false,
                }),
                TargetOs::Linux => assignments.push(PlatformRepoAssignment {
                    target_os: os,
                    status: PlatformRepoStatus::Found,
                    repo: Some(linux_repo.clone()),
                    strategy: Some(BuildStrategy {
                        deps: "cmake, patchelf".to_string(),
                        command: "opencode-agent".to_string(),
                        packaging: "linux.zip".to_string(),
                    }),
                    selection_reason: Some("Active native Linux Vulkan fork".to_string()),
                    compatibility_note: None,
                    improvements: vec!["Native SDL3 + Vulkan".to_string()],
                    upstream: None,
                    search_pending: false,
                }),
                TargetOs::Steamdeck => assignments.push(PlatformRepoAssignment {
                    target_os: os,
                    status: PlatformRepoStatus::NoProjectFound,
                    repo: None,
                    strategy: None,
                    selection_reason: Some("No Steam Deck port yet".to_string()),
                    compatibility_note: None,
                    improvements: vec![],
                    upstream: None,
                    search_pending: false,
                }),
                TargetOs::Macos => {}
            }
        }

        Ok(DiscoveryResult {
            inconclusive: false,
            found: true,
            repo: Some(win_repo),
            strategy: assignments.first().and_then(|a| a.strategy.clone()),
            platform_repos: assignments,
            candidates: Vec::new(),
            improvements: vec!["Per-platform projects matched".to_string()],
            update_summary: None,
            logs: vec![JobLog::now("ok", "[DivergentFakeAI] Completed")],
        })
    }

    async fn diagnose_error(
        &self,
        _game: &Game,
        _error_logs: &[JobLog],
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
        _opencode_fallback_model: Option<&str>,
    ) -> DiagnosisResult {
        DiagnosisResult {
            message: "fake diagnosis".to_string(),
            logs: Vec::new(),
        }
    }
}

#[test]
fn test_repo_workspace_slug_and_checkout_dir() {
    let job_dir = std::path::Path::new("/work/game-1");
    let a1 = repo_checkout_dir(job_dir, Some("https://github.com/Alice/Game-Recomp.git"));
    let a2 = repo_checkout_dir(job_dir, Some("https://github.com/alice/game-recomp/"));
    let b = repo_checkout_dir(job_dir, Some("https://github.com/Bob/Game-Linux-Fork"));

    assert_eq!(a1, a2);
    assert_ne!(a1, b);
    assert_eq!(
        repo_workspace_slug("https://github.com/Alice/Game-Recomp.git"),
        "alice--game-recomp"
    );
    assert_eq!(a1, job_dir.join("repos").join("alice--game-recomp"));
    assert_eq!(b, job_dir.join("repos").join("bob--game-linux-fork"));
}

#[test]
fn test_work_cleaner_keeps_repos_dir_and_strips_game_files() {
    let tmp = TempDir::new().unwrap();
    let root = WorkRoot {
        dir: tmp.path().to_path_buf(),
        protected: vec![],
    };
    let repo_dir = tmp.path().join("g1").join("repos").join("owner--port");
    std::fs::create_dir_all(&repo_dir).unwrap();
    std::fs::write(repo_dir.join("CMakeLists.txt"), "project(port)").unwrap();
    std::fs::write(repo_dir.join("prod.keys"), "fake-key").unwrap();
    std::fs::write(repo_dir.join("dump.nsp"), "PFS0fake").unwrap();

    clean_game_in(&root, "g1").unwrap();
    assert!(repo_dir.join("CMakeLists.txt").exists());
    assert!(!repo_dir.join("prod.keys").exists());
    assert!(!repo_dir.join("dump.nsp").exists());
}

#[test]
fn test_parse_funding_yml_all_platforms() {
    let yml = r#"
# Funding links
github: [alice, "@bob"]
patreon: alice_dev
ko_fi: alicekofi
buy_me_a_coffee: alicecoffee
open_collective: nx-recomp
liberapay: alice
custom:
  - https://example.org/donate
  - javascript:alert(1)
"#;
    let links = parse_funding_yml(yml);
    let urls: Vec<&str> = links.iter().map(|l| l.url.as_str()).collect();
    assert!(urls.contains(&"https://github.com/sponsors/alice"));
    assert!(urls.contains(&"https://github.com/sponsors/bob"));
    assert!(urls.contains(&"https://www.patreon.com/alice_dev"));
    assert!(urls.contains(&"https://ko-fi.com/alicekofi"));
    assert!(urls.contains(&"https://www.buymeacoffee.com/alicecoffee"));
    assert!(urls.contains(&"https://opencollective.com/nx-recomp"));
    assert!(urls.contains(&"https://liberapay.com/alice"));
    assert!(urls.contains(&"https://example.org/donate"));
    assert!(!urls.iter().any(|u| u.starts_with("javascript:")));
}

#[test]
fn test_sanitize_readme_html_strips_xss_and_rewrites_relative_urls() {
    let raw = r#"
<h1>My Recomp</h1>
<script>alert('xss')</script>
<iframe src="https://evil.test"></iframe>
<p onclick="evil()" style="color:red">Hello <a href="docs/INSTALL.md" onmouseover="bad()">Guide</a> and <a href="javascript:alert(1)">Bad</a></p>
<img src="./screenshots/demo.png" onerror="steal()" alt="Demo" />
<img src="data:image/svg+xml,<svg onload=alert(1)>" />
"#;
    let clean = sanitize_readme_html(raw, "alice", "my-recomp", "main");
    assert!(clean.contains("<h1>My Recomp</h1>"));
    assert!(!clean.contains("<script"));
    assert!(!clean.contains("alert('xss')"));
    assert!(!clean.contains("<iframe"));
    assert!(!clean.contains("onclick"));
    assert!(!clean.contains("onmouseover"));
    assert!(!clean.contains("onerror"));
    assert!(!clean.contains("javascript:"));
    assert!(!clean.contains("data:image"));
    assert!(clean.contains("href=\"https://github.com/alice/my-recomp/blob/main/docs/INSTALL.md\""));
    assert!(clean.contains("target=\"_blank\" rel=\"noopener noreferrer\""));
    assert!(clean.contains("src=\"https://raw.githubusercontent.com/alice/my-recomp/main/screenshots/demo.png\""));
    assert!(clean.contains("loading=\"lazy\""));
}

#[test]
fn test_homepage_ssrf_guards_reject_private_and_loopback_targets() {
    use std::net::IpAddr;

    for private_ip in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "fc00::1",
        "fe80::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
    ] {
        let ip: IpAddr = private_ip.parse().unwrap();
        assert!(!is_public_ip(ip), "expected {} to be rejected", private_ip);
    }

    for public_ip in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
        let ip: IpAddr = public_ip.parse().unwrap();
        assert!(is_public_ip(ip), "expected {} to be allowed", public_ip);
    }

    for blocked_url in [
        "http://example.org",
        "https://localhost/admin",
        "https://127.0.0.1:8080/health",
        "https://169.254.169.254/latest/meta-data/",
        "https://[::1]/",
        "https://service.internal/",
        "https://printer.local/",
        "https://user:pass@example.org/",
        "https://github.com/owner/repo",
    ] {
        assert!(
            parse_public_https_host_port(blocked_url).is_none(),
            "expected {} to be rejected",
            blocked_url
        );
    }

    assert_eq!(
        parse_public_https_host_port("https://project.example.org/docs"),
        Some(("project.example.org".to_string(), 443))
    );
    assert_eq!(
        parse_public_https_host_port("https://project.example.org:8443/"),
        Some(("project.example.org".to_string(), 8443))
    );
}

#[test]
fn test_redact_for_user_strips_per_platform_strategy_but_keeps_attribution() {
    let mut game = sample_game("g-redact");
    game.strategy = Some(BuildStrategy {
        deps: "secret".to_string(),
        command: "cmd".to_string(),
        packaging: "pkg".to_string(),
    });
    game.platform_repos = vec![PlatformRepoAssignment {
        target_os: TargetOs::Linux,
        status: PlatformRepoStatus::Found,
        repo: Some(GameRepoInfo {
            name: "alice/recomp".to_string(),
            url: "https://github.com/alice/recomp".to_string(),
            commit_hash: "abcdef1".to_string(),
            version: "v1.0.0".to_string(),
            last_check_at: None,
            next_check_at: None,
        }),
        strategy: Some(BuildStrategy {
            deps: "cmake".to_string(),
            command: "ninja".to_string(),
            packaging: "zip".to_string(),
        }),
        selection_reason: Some("Native Linux Vulkan support".to_string()),
        compatibility_note: None,
        improvements: vec!["60 FPS".to_string()],
        upstream: Some(UpstreamProjectMetadata {
            full_name: "alice/recomp".to_string(),
            html_url: "https://github.com/alice/recomp".to_string(),
            description: Some("Native port".to_string()),
            homepage: None,
            homepage_embeddable: false,
            language: Some("C++".to_string()),
            topics: vec![],
            license_spdx: Some("MIT".to_string()),
            stars: 99,
            forks: 12,
            default_branch: "main".to_string(),
            latest_release_tag: Some("v1.0.0".to_string()),
            opengraph_image_url: None,
            author: Some(UpstreamAuthor {
                login: "alice".to_string(),
                name: Some("Alice".to_string()),
                account_type: "User".to_string(),
                avatar_url: None,
                html_url: "https://github.com/alice".to_string(),
                bio: None,
                blog: None,
                location: None,
                company: None,
                twitter_username: None,
                social_links: vec![],
            }),
            contributors: vec![],
            funding_links: vec![],
            community_links: vec![],
            readme_html: Some("<p>Hi</p>".to_string()),
            fetched_at: Utc::now().to_rfc3339(),
        }),
        search_pending: false,
    }];

    let redacted = game.redact_for_user();
    assert!(redacted.strategy.is_none());
    assert!(redacted.logs.is_empty());
    assert_eq!(redacted.platform_repos.len(), 1);
    assert!(redacted.platform_repos[0].strategy.is_none());
    assert!(redacted.platform_repos[0].repo.is_some());
    assert!(redacted.platform_repos[0].upstream.is_some());
    assert_eq!(
        redacted.platform_repos[0]
            .upstream
            .as_ref()
            .and_then(|u| u.author.as_ref())
            .map(|a| a.login.as_str()),
        Some("alice")
    );
}

#[test]
fn test_per_platform_update_detection_and_partial_targets() {
    let mut game = sample_game("g-update");
    game.has_build = true;
    game.platform_repos = vec![
        PlatformRepoAssignment {
            target_os: TargetOs::Windows,
            status: PlatformRepoStatus::Found,
            repo: Some(GameRepoInfo {
                name: "a/win".to_string(),
                url: "https://github.com/a/win".to_string(),
                commit_hash: "1111111".to_string(),
                version: "v1".to_string(),
                last_check_at: None,
                next_check_at: None,
            }),
            strategy: None,
            selection_reason: None,
            compatibility_note: None,
            improvements: vec![],
            upstream: None,
            search_pending: false,
        },
        PlatformRepoAssignment {
            target_os: TargetOs::Linux,
            status: PlatformRepoStatus::UpdateAvailable,
            repo: Some(GameRepoInfo {
                name: "b/linux-fork".to_string(),
                url: "https://github.com/b/linux-fork".to_string(),
                commit_hash: "2222222".to_string(),
                version: "v2".to_string(),
                last_check_at: None,
                next_check_at: None,
            }),
            strategy: None,
            selection_reason: None,
            compatibility_note: None,
            improvements: vec![],
            upstream: None,
            search_pending: false,
        },
        PlatformRepoAssignment {
            target_os: TargetOs::Steamdeck,
            status: PlatformRepoStatus::NoProjectFound,
            repo: None,
            strategy: None,
            selection_reason: None,
            compatibility_note: None,
            improvements: vec![],
            upstream: None,
            search_pending: false,
        },
    ];
    game.builds = vec![
        BuildArtifact {
            id: "art-w".to_string(),
            game_id: "g-update".to_string(),
            version: "v1".to_string(),
            commit_hash: "1111111".to_string(),
            target_os: TargetOs::Windows,
            gpu_vendor: None,
            file_name: "w.zip".to_string(),
            file_path: "/tmp/w.zip".to_string(),
            size_bytes: 10,
            sha256: "aa".to_string(),
            is_current: true,
            created_at: Utc::now().to_rfc3339(),
            encrypted: false,
            repo_name: Some("a/win".to_string()),
            repo_url: Some("https://github.com/a/win".to_string()),
        },
        BuildArtifact {
            id: "art-l".to_string(),
            game_id: "g-update".to_string(),
            version: "v1".to_string(),
            commit_hash: "1111111".to_string(),
            target_os: TargetOs::Linux,
            gpu_vendor: None,
            file_name: "l.zip".to_string(),
            file_path: "/tmp/l.zip".to_string(),
            size_bytes: 10,
            sha256: "bb".to_string(),
            is_current: true,
            created_at: Utc::now().to_rfc3339(),
            encrypted: false,
            repo_name: Some("a/win".to_string()),
            repo_url: Some("https://github.com/a/win".to_string()),
        },
    ];

    let enabled = TargetOsFlags {
        windows: true,
        linux: true,
        steamdeck: true,
        macos: false,
    };
    assert!(game.is_build_outdated(&enabled));
    assert_eq!(game.targets_to_update(&enabled), vec![TargetOs::Linux]);
}

#[tokio::test]
async fn test_divergent_partial_discovery_build_provenance_and_refresh_endpoint() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();

    let user_repo = Arc::new(FakeUserRepository::default());
    let game_repo = Arc::new(FakeGameRepository::default());
    let artifact_repo = Arc::new(FakeArtifactRepository::default());
    let settings_repo = Arc::new(FakeSettingsRepository::default());
    {
        let mut s = settings_repo.get_settings().await.unwrap();
        s.target_os = TargetOsFlags {
            windows: true,
            linux: true,
            steamdeck: true,
            macos: false,
        };
        settings_repo.save_settings(&s).await.unwrap();
    }

    let state = AppState::from_parts(
        Arc::new(cfg.clone()),
        user_repo.clone(),
        game_repo.clone(),
        artifact_repo.clone(),
        settings_repo.clone(),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(DivergentAiProvider),
        Arc::new(LocalSubprocessRunner),
    );

    let now = Utc::now().to_rfc3339();
    let admin = User {
        id: "u-admin".to_string(),
        username: "admin".to_string(),
        display_name: "Admin".to_string(),
        initials: "AD".to_string(),
        password_hash: "hash".to_string(),
        role: UserRole::Admin,
        active: true,
        last_login_at: None,
        created_at: now.clone(),
        ai_configured: false,
    };
    let regular = User {
        id: "u-user".to_string(),
        username: "player".to_string(),
        display_name: "Player".to_string(),
        initials: "PL".to_string(),
        password_hash: "hash".to_string(),
        role: UserRole::User,
        active: true,
        last_login_at: None,
        created_at: now,
        ai_configured: false,
    };
    user_repo.create(&admin).await.unwrap();
    user_repo.create(&regular).await.unwrap();

    let game = sample_game("g-multi");
    game_repo.upsert(&game).await.unwrap();

    // 1. Run per-platform discovery across Windows, Linux, Steam Deck (partial + divergent)
    let outcome = state
        .discovery_service
        .run_discovery("g-multi", DiscoveryFollowUp::None)
        .await
        .unwrap();
    assert!(outcome.found);
    assert_eq!(outcome.game.platform_repos.len(), 3);
    assert_eq!(
        outcome.game.repo_for_target(TargetOs::Windows).map(|r| r.name.as_str()),
        Some("win-author/kart-win-recomp")
    );
    assert_eq!(
        outcome.game.repo_for_target(TargetOs::Linux).map(|r| r.name.as_str()),
        Some("linux-fork/kart-linux-vulkan")
    );
    assert!(outcome.game.repo_for_target(TargetOs::Steamdeck).is_none());
    assert!(outcome.game.platform_repos[0].upstream.is_some());
    assert!(outcome.game.platform_repos[1].upstream.is_some());

    // 2. Run build job: should build Windows & Linux with their distinct repos and skip Steam Deck
    state.scheduler.execute_build_job("g-multi".to_string()).await;
    let built = game_repo.find_by_id("g-multi").await.unwrap().unwrap();
    assert_eq!(built.status, GameStatus::Ready);
    assert!(built.os_ready.windows);
    assert!(built.os_ready.linux);
    assert!(!built.os_ready.steamdeck);

    let artifacts = artifact_repo.list_by_game("g-multi").await.unwrap();
    let win_art = artifacts.iter().find(|a| a.target_os == TargetOs::Windows).unwrap();
    let lin_art = artifacts.iter().find(|a| a.target_os == TargetOs::Linux).unwrap();
    assert_eq!(win_art.repo_name.as_deref(), Some("win-author/kart-win-recomp"));
    assert_eq!(lin_art.repo_name.as_deref(), Some("linux-fork/kart-linux-vulkan"));
    assert_eq!(win_art.commit_hash, "1111111");
    assert_eq!(lin_art.commit_hash, "2222222");

    // 3. Test POST /api/v1/games/{id}/projects/refresh (admin vs user) + OpenAPI registration
    let app = build_router(state);
    let admin_tok = sign_jwt(&admin, &cfg.jwt_secret, false).unwrap();
    let user_tok = sign_jwt(&regular, &cfg.jwt_secret, false).unwrap();

    let forbidden = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/games/g-multi/projects/refresh")
                .header("authorization", format!("Bearer {}", user_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    let ok_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/games/g-multi/projects/refresh")
                .header("authorization", format!("Bearer {}", admin_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let bytes = ok_resp.into_body().collect().await.unwrap().to_bytes();
    let refreshed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(refreshed["platform_repos"].as_array().unwrap().len(), 3);

    let openapi = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(openapi.status(), StatusCode::OK);
    let doc_bytes = openapi.into_body().collect().await.unwrap().to_bytes();
    let doc: Value = serde_json::from_slice(&doc_bytes).unwrap();
    assert!(doc["paths"]["/api/v1/games/{id}/projects/refresh"].is_object());
    assert!(doc["components"]["schemas"]["UpstreamProjectMetadata"].is_object());
    assert!(doc["components"]["schemas"]["PlatformRepoAssignment"].is_object());
}
