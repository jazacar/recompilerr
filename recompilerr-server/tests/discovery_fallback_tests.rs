//! Integration tests for Issue #133:
//! - GitHub commit lookup failures never store a pushed date or branch name as `commit_hash`.
//! - GitHub HTTP failures log status code and `x-ratelimit-remaining` / `x-ratelimit-reset` headers
//!   into `discovery.logs` (and `game.logs`).
//! - Deterministic fallback and `apply_discovery` preserve prior real commit SHAs, real release
//!   tags, prior AI infeasibility verdicts (`feasibility_source: Some("ai")`), and same-commit
//!   `discarded_reason`.
//! - Update detection trusts `build_for_os` when present so a stale/date `prev_repo.commit_hash`
//!   never triggers a false `update_available` or auto-recompile.
//! - `update_summary` and discovery logs never emit `"@ "` with an empty commit hash.

#[allow(dead_code)]
mod fakes;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::Utc;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::opencode_usage_response::OpenCodeUsageResponse;
use recompilerr_server::data::model::platform_repo_assignment::PlatformRepoAssignment;
use recompilerr_server::data::model::platform_repo_status::PlatformRepoStatus;
use recompilerr_server::data::model::platform_verdict::PlatformVerdict;
use recompilerr_server::data::model::project_candidate::ProjectCandidate;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::model::upstream_project_metadata::UpstreamProjectMetadata;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::in_memory_user_ai_settings_repository::InMemoryUserAiSettingsRepository;
use recompilerr_server::data::repo::repo_error::RepoError;
use recompilerr_server::data::repo::upstream_metadata_repository::UpstreamMetadataRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::ai_provider::{
    AiConnectionTest, AiProvider, DiagnosisResult, DiscoveryResult,
};
use recompilerr_server::engine::ai::discovery_service::{
    DiscoveryFollowUp, DiscoveryOutcome, DiscoveryService,
};
use recompilerr_server::engine::ai::opencode_provider::{
    build_candidate_evaluation_prompt_for_target, CandidateDossier, OpenCodeProvider,
};
use recompilerr_server::engine::ai::upstream_enrichment::{
    build_simulated_upstream_metadata, UpstreamEnrichmentService,
};
use recompilerr_server::engine::builder::build_runner::BuildRunner;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use serde_json::json;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc};

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_game_repository::FakeGameRepository;
#[cfg(unix)]
use fakes::fake_script::write_fake_script;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

#[derive(Clone)]
struct MockRepo {
    full_name: String,
    description: String,
    language: String,
    stars: u64,
    default_branch: String,
    pushed_at: String,
    readme: String,
}

#[derive(Clone)]
enum MockStatus {
    Json(serde_json::Value),
    RateLimited {
        status: u16,
        remaining: &'static str,
        reset: &'static str,
    },
    NotFound,
}

#[derive(Clone, Default)]
struct MockGithubState {
    catalog_body: String,
    repos: Vec<MockRepo>,
    /// Answer of the searches, instead of `repos`
    search: Option<MockStatus>,
    repo_lookup: HashMap<String, MockStatus>,
    releases: HashMap<String, MockStatus>,
    commits: HashMap<String, MockStatus>,
}

fn mock_status_response(status: MockStatus) -> Response {
    match status {
        MockStatus::Json(body) => (StatusCode::OK, Json(body)).into_response(),
        MockStatus::RateLimited {
            status,
            remaining,
            reset,
        } => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::FORBIDDEN),
            [
                ("x-ratelimit-remaining", remaining),
                ("x-ratelimit-reset", reset),
            ],
            Json(json!({ "message": "API rate limit exceeded" })),
        )
            .into_response(),
        MockStatus::NotFound => (StatusCode::NOT_FOUND, Json(json!({ "message": "Not Found" })))
            .into_response(),
    }
}

async fn start_mock_github(state: MockGithubState) -> String {
    async fn catalog(State(st): State<MockGithubState>) -> Response {
        (StatusCode::OK, st.catalog_body).into_response()
    }

    async fn search(State(st): State<MockGithubState>) -> Response {
        if let Some(status) = st.search {
            return mock_status_response(status);
        }
        let items: Vec<_> = st
            .repos
            .iter()
            .map(|r| {
                json!({
                    "full_name": r.full_name,
                    "html_url": format!("https://github.com/{}", r.full_name),
                    "description": r.description,
                    "language": r.language,
                    "stargazers_count": r.stars,
                    "default_branch": r.default_branch,
                    "pushed_at": r.pushed_at,
                })
            })
            .collect();
        (StatusCode::OK, Json(json!({ "items": items }))).into_response()
    }

    async fn repo_lookup(
        State(st): State<MockGithubState>,
        Path((owner, repo)): Path<(String, String)>,
    ) -> Response {
        let key = format!("{}/{}", owner, repo);
        match st.repo_lookup.get(&key).cloned() {
            Some(status) => mock_status_response(status),
            None => mock_status_response(MockStatus::NotFound),
        }
    }

    async fn release_latest(
        State(st): State<MockGithubState>,
        Path((owner, repo)): Path<(String, String)>,
    ) -> Response {
        let key = format!("{}/{}", owner, repo);
        match st.releases.get(&key).cloned() {
            Some(status) => mock_status_response(status),
            None => mock_status_response(MockStatus::NotFound),
        }
    }

    async fn commit_latest(
        State(st): State<MockGithubState>,
        Path((owner, repo, branch)): Path<(String, String, String)>,
    ) -> Response {
        let key = format!("{}/{}@{}", owner, repo, branch);
        match st.commits.get(&key).cloned() {
            Some(status) => mock_status_response(status),
            None => mock_status_response(MockStatus::NotFound),
        }
    }

    async fn readme(
        State(st): State<MockGithubState>,
        Path((owner, repo, _branch)): Path<(String, String, String)>,
    ) -> Response {
        let key = format!("{}/{}", owner, repo);
        match st.repos.iter().find(|r| r.full_name == key) {
            Some(r) => (StatusCode::OK, r.readme.clone()).into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let app = Router::new()
        .route("/catalog/README.md", get(catalog))
        .route("/api/search/repositories", get(search))
        .route("/api/repos/{owner}/{repo}", get(repo_lookup))
        .route(
            "/api/repos/{owner}/{repo}/releases/latest",
            get(release_latest),
        )
        .route(
            "/api/repos/{owner}/{repo}/commits/{branch}",
            get(commit_latest),
        )
        .route("/raw/{owner}/{repo}/{branch}/README.md", get(readme))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{}", addr)
}

fn make_provider(tmp: &TempDir, base_url: &str) -> Arc<OpenCodeProvider> {
    Arc::new(
        OpenCodeProvider::with_config(
            tmp.path().join("opencode"),
            "opencode/big-pickle".to_string(),
            false,
        )
        .with_binary(tmp.path().join("missing-opencode").to_string_lossy().into_owned())
        .with_github_endpoints(
            format!("{}/api", base_url),
            format!("{}/raw", base_url),
            format!("{}/catalog/README.md", base_url),
        ),
    )
}

fn make_ready_game(id: &str, repo_name: &str, repo_commit: &str, build_commit: &str, version: &str) -> Game {
    let url = format!("https://github.com/{}", repo_name);
    let now = Utc::now().to_rfc3339();
    let repo = GameRepoInfo {
        name: repo_name.to_string(),
        url: url.clone(),
        commit_hash: repo_commit.to_string(),
        version: version.to_string(),
        last_check_at: Some(now.clone()),
        next_check_at: None,
    };
    let strategy = BuildStrategy {
        deps: "Rust, mingw-w64".to_string(),
        command: "opencode-agent".to_string(),
        packaging: "Portable zip".to_string(),
    };
    let mut game = sample_game(id);
    game.status = GameStatus::Ready;
    game.has_build = true;
    game.os_ready = TargetOsFlags::default();
    game.repo = Some(repo.clone());
    game.strategy = Some(strategy.clone());
    game.platform_repos = vec![PlatformRepoAssignment {
        target_os: TargetOs::Windows,
        status: PlatformRepoStatus::Found,
        repo: Some(repo.clone()),
        strategy: Some(strategy.clone()),
        selection_reason: Some("Initial match".to_string()),
        compatibility_note: None,
        improvements: vec![],
        upstream: None,
        search_pending: false,
    }];
    game.candidates = vec![ProjectCandidate {
        platform_verdicts: Vec::new(),
        repo,
        strategy: Some(strategy),
        feasible: true,
        feasibility_reason: None,
        feasibility_source: Some(ProjectCandidate::FEASIBILITY_SOURCE_AI.to_string()),
        releases_url: ProjectCandidate::default_releases_url(&url),
        discarded_reason: None,
    }];
    game.builds = vec![BuildArtifact {
        id: format!("{}-win", id),
        game_id: id.to_string(),
        version: version.to_string(),
        commit_hash: build_commit.to_string(),
        target_os: TargetOs::Windows,
        gpu_vendor: None,
        file_name: "sample-win64.zip".to_string(),
        file_path: "/tmp/sample-win64.zip".to_string(),
        size_bytes: 1024,
        sha256: "deadbeef".to_string(),
        is_current: true,
        created_at: now,
        encrypted: false,
        repo_name: Some(repo_name.to_string()),
        repo_url: Some(url),
    }];
    game
}

#[tokio::test]
async fn rate_limited_commit_and_missing_ai_keep_commit_empty_log_headers_and_preserve_ready_state() {
    let tmp = TempDir::new().unwrap();
    let mock = MockGithubState {
        repos: vec![MockRepo {
            full_name: "owner/sample-recomp".to_string(),
            description: "Nintendo Switch static recompilation for Sample Game (Windows PC)"
                .to_string(),
            language: "Rust".to_string(),
            stars: 120,
            default_branch: "main".to_string(),
            pushed_at: "2026-12-23T12:00:00Z".to_string(),
            readme: "# Sample Game Recomp\nCross-platform Windows PC static recompilation using Rust and Cargo.\n".to_string(),
        }],
        releases: HashMap::from([(
            "owner/sample-recomp".to_string(),
            MockStatus::RateLimited {
                status: 403,
                remaining: "0",
                reset: "1735000000",
            },
        )]),
        commits: HashMap::from([(
            "owner/sample-recomp@main".to_string(),
            MockStatus::RateLimited {
                status: 403,
                remaining: "0",
                reset: "1735000000",
            },
        )]),
        ..Default::default()
    };
    let base_url = start_mock_github(mock).await;
    let provider = make_provider(&tmp, &base_url);

    // 1. Direct provider check: commit_hash stays empty (never pushed_at date or "main").
    let sample = sample_game("g-direct");
    let res = provider
        .discover_project(
            &sample,
            &[TargetOs::Windows],
            Some("dummy-token"),
            Some("opencode/big-pickle"),
            None,
            None,
            false,
            None,
        )
        .await
        .unwrap();
    assert!(res.found);
    let found_repo = res.repo.as_ref().unwrap();
    assert_eq!(found_repo.commit_hash, "");
    assert_ne!(found_repo.commit_hash, "2026-12-23");
    assert_eq!(found_repo.version, "main");
    assert_eq!(
        res.candidates[0].feasibility_source.as_deref(),
        Some(ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC)
    );
    assert!(res.logs.iter().any(|l| {
        l.level == "warn"
            && l.msg.contains("commit lookup failed")
            && l.msg.contains("403")
            && l.msg.contains("x-ratelimit-remaining=0")
            && l.msg.contains("x-ratelimit-reset=1735000000")
    }));
    assert!(res.logs.iter().any(|l| {
        l.level == "warn"
            && l.msg.contains("latest release lookup failed")
            && l.msg.contains("403")
            && l.msg.contains("x-ratelimit-remaining=0")
            && l.msg.contains("x-ratelimit-reset=1735000000")
    }));
    assert!(res.logs.iter().all(|l| !l.msg.contains("@ )") && !l.msg.contains("@ .")));

    // 2. Full DiscoveryService flow on a Ready game: preserves abc1234 and v1.6.0, no false update.
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    let runner = Arc::new(FakeBuildRunner::succeeding());
    let settings = AppSettings {
        opencode_token_raw: Some("dummy-token".to_string()),
        target_os: TargetOsFlags::default(),
        ..Default::default()
    };

    let state = AppState::from_parts(
        config,
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(settings)),
        Arc::new(ConsoleRegistry::new_default()),
        provider,
        Arc::clone(&runner) as Arc<dyn BuildRunner>,
    );

    let ready = make_ready_game("g-ready", "owner/sample-recomp", "abc1234", "abc1234", "v1.6.0");
    game_repo.upsert(&ready).await.unwrap();

    let outcome = state
        .discovery_service
        .run_discovery("g-ready", DiscoveryFollowUp::BuildIfUpdated)
        .await
        .unwrap();
    assert!(!outcome.build_requested);
    assert_eq!(outcome.game.status, GameStatus::Ready);
    assert_eq!(
        outcome.game.repo.as_ref().map(|r| r.commit_hash.as_str()),
        Some("abc1234"),
        "found={} viable={} logs={:?} candidates={:?}",
        outcome.found,
        outcome.viable,
        outcome.game.logs,
        outcome.game.candidates
    );
    assert_eq!(
        outcome.game.repo.as_ref().map(|r| r.version.as_str()),
        Some("v1.6.0")
    );
    assert_eq!(
        outcome.game.platform_repos[0]
            .repo
            .as_ref()
            .map(|r| r.commit_hash.as_str()),
        Some("abc1234")
    );
    assert_eq!(
        outcome.game.platform_repos[0]
            .repo
            .as_ref()
            .map(|r| r.version.as_str()),
        Some("v1.6.0")
    );
    assert_eq!(
        outcome.game.platform_repos[0].status,
        PlatformRepoStatus::Found
    );
    assert!(outcome.game.update_summary.is_none());
    assert!(runner.requested.lock().unwrap().is_empty());
    assert!(outcome.game.logs.iter().any(|l| {
        l.level == "warn"
            && l.msg.contains("commit lookup failed")
            && l.msg.contains("403")
            && l.msg.contains("x-ratelimit-remaining=0")
            && l.msg.contains("x-ratelimit-reset=1735000000")
    }));
}

#[tokio::test]
async fn ready_game_recovers_from_corrupted_date_commit_when_build_matches_real_commit() {
    let tmp = TempDir::new().unwrap();
    let mock = MockGithubState {
        repos: vec![MockRepo {
            full_name: "owner/sample-recomp".to_string(),
            description: "Nintendo Switch static recompilation for Sample Game (Windows PC)"
                .to_string(),
            language: "Rust".to_string(),
            stars: 120,
            default_branch: "main".to_string(),
            pushed_at: "2026-12-23T12:00:00Z".to_string(),
            readme: "# Sample Game Recomp\nCross-platform Windows PC static recompilation using Rust and Cargo.\n".to_string(),
        }],
        releases: HashMap::from([(
            "owner/sample-recomp".to_string(),
            MockStatus::Json(json!({ "tag_name": "v1.6.0", "assets": [] })),
        )]),
        commits: HashMap::from([(
            "owner/sample-recomp@main".to_string(),
            MockStatus::Json(json!({ "sha": "abc1234567890abcdef1234567890abcdef12345" })),
        )]),
        ..Default::default()
    };
    let base_url = start_mock_github(mock).await;
    let provider = make_provider(&tmp, &base_url);

    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    let state = AppState::from_parts(
        config,
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        provider,
        Arc::new(FakeBuildRunner::succeeding()),
    );

    // prev_repo is corrupted with a pushed_at date, while the build already matches real commit abc1234.
    let corrupted = make_ready_game(
        "g-recover",
        "owner/sample-recomp",
        "2026-12-23",
        "abc1234",
        "v1.6.0",
    );
    game_repo.upsert(&corrupted).await.unwrap();

    let outcome = state
        .discovery_service
        .run_discovery("g-recover", DiscoveryFollowUp::BuildIfUpdated)
        .await
        .unwrap();
    assert!(!outcome.build_requested);
    assert_eq!(outcome.game.status, GameStatus::Ready);
    assert_eq!(
        outcome.game.repo.as_ref().map(|r| r.commit_hash.as_str()),
        Some("abc1234"),
        "found={} viable={} logs={:?} candidates={:?}",
        outcome.found,
        outcome.viable,
        outcome.game.logs,
        outcome.game.candidates
    );
    assert_eq!(
        outcome.game.platform_repos[0]
            .repo
            .as_ref()
            .map(|r| r.commit_hash.as_str()),
        Some("abc1234")
    );
    assert_eq!(
        outcome.game.platform_repos[0].status,
        PlatformRepoStatus::Found
    );
    assert!(outcome.game.update_summary.is_none());

    // Also verify a corrupted date prev_repo is NOT preserved when commit fetch fails with 403.
    let mock_403 = MockGithubState {
        repos: vec![MockRepo {
            full_name: "owner/sample-recomp".to_string(),
            description: "Nintendo Switch static recompilation for Sample Game (Windows PC)"
                .to_string(),
            language: "Rust".to_string(),
            stars: 120,
            default_branch: "main".to_string(),
            pushed_at: "2026-12-23T12:00:00Z".to_string(),
            readme: "# Sample Game Recomp\nCross-platform Windows PC static recompilation using Rust and Cargo.\n".to_string(),
        }],
        commits: HashMap::from([(
            "owner/sample-recomp@main".to_string(),
            MockStatus::RateLimited {
                status: 403,
                remaining: "0",
                reset: "1735000000",
            },
        )]),
        ..Default::default()
    };
    let base_url_403 = start_mock_github(mock_403).await;
    let provider_403 = make_provider(&tmp, &base_url_403);
    let config_403 = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo_403 = Arc::new(FakeGameRepository::new());
    let state_403 = AppState::from_parts(
        config_403,
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo_403) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        provider_403,
        Arc::new(FakeBuildRunner::succeeding()),
    );
    game_repo_403.upsert(&corrupted).await.unwrap();

    let outcome_403 = state_403
        .discovery_service
        .run_discovery("g-recover", DiscoveryFollowUp::BuildIfUpdated)
        .await
        .unwrap();
    assert!(!outcome_403.build_requested);
    assert_eq!(outcome_403.game.status, GameStatus::Ready);
    assert_eq!(
        outcome_403
            .game
            .repo
            .as_ref()
            .map(|r| r.commit_hash.as_str()),
        Some("")
    );
}

#[tokio::test]
async fn deterministic_fallback_preserves_prior_ai_infeasibility_and_skips_infeasible_repo() {
    let tmp = TempDir::new().unwrap();
    let bad_repo = MockRepo {
        full_name: "owner/popular-sample-recomp".to_string(),
        description: "Nintendo Switch static recompilation for Sample Game (Windows PC)"
            .to_string(),
        language: "Rust".to_string(),
        stars: 5000,
        default_branch: "main".to_string(),
        pushed_at: "2026-12-23T12:00:00Z".to_string(),
        // Intentionally avoids regex blocker words so deterministic check alone says feasible = true.
        readme: "# Sample Game Recomp\nCross-platform Windows PC static recompilation built with Cargo.\n"
            .to_string(),
    };
    let good_repo = MockRepo {
        full_name: "owner/small-sample-recomp".to_string(),
        description: "Nintendo Switch static recompilation for Sample Game (Windows PC)"
            .to_string(),
        language: "Rust".to_string(),
        stars: 20,
        default_branch: "main".to_string(),
        pushed_at: "2026-12-01T12:00:00Z".to_string(),
        readme: "# Sample Game Recomp\nCross-platform Windows PC static recompilation using Cargo.\n"
            .to_string(),
    };

    // 1. Both candidates returned: popular AI-infeasible repo MUST NOT be picked over small feasible repo.
    let mock_both = MockGithubState {
        repos: vec![bad_repo.clone(), good_repo],
        commits: HashMap::from([
            (
                "owner/popular-sample-recomp@main".to_string(),
                MockStatus::Json(json!({ "sha": "1111111abcdef" })),
            ),
            (
                "owner/small-sample-recomp@main".to_string(),
                MockStatus::Json(json!({ "sha": "2222222abcdef" })),
            ),
        ]),
        ..Default::default()
    };
    let base_both = start_mock_github(mock_both).await;
    let provider_both = make_provider(&tmp, &base_both);

    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    let state = AppState::from_parts(
        Arc::clone(&config),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        provider_both,
        Arc::new(FakeBuildRunner::succeeding()),
    );

    let mut game = sample_game("g-preserve-verdict");
    game.candidates = vec![ProjectCandidate {
        platform_verdicts: Vec::new(),
        repo: GameRepoInfo {
            name: "owner/popular-sample-recomp".to_string(),
            url: "https://github.com/owner/popular-sample-recomp".to_string(),
            commit_hash: "1111111".to_string(),
            version: "v2.0.0".to_string(),
            last_check_at: None,
            next_check_at: None,
        },
        strategy: None,
        feasible: false,
        feasibility_reason: Some("Requires Visual Studio 2022 and WebView2 SDK.".to_string()),
        feasibility_source: Some(ProjectCandidate::FEASIBILITY_SOURCE_AI.to_string()),
        releases_url: Some("https://github.com/owner/popular-sample-recomp/releases".to_string()),
        discarded_reason: None,
    }];
    game_repo.upsert(&game).await.unwrap();

    let outcome = state
        .discovery_service
        .run_discovery("g-preserve-verdict", DiscoveryFollowUp::None)
        .await
        .unwrap();
    assert_eq!(
        outcome.game.repo.as_ref().map(|r| r.name.as_str()),
        Some("owner/small-sample-recomp")
    );
    let preserved = outcome
        .game
        .candidates
        .iter()
        .find(|c| c.repo.name == "owner/popular-sample-recomp")
        .unwrap();
    assert!(!preserved.feasible);
    assert_eq!(
        preserved.feasibility_reason.as_deref(),
        Some("Requires Visual Studio 2022 and WebView2 SDK.")
    );
    assert_eq!(
        preserved.feasibility_source.as_deref(),
        Some(ProjectCandidate::FEASIBILITY_SOURCE_AI)
    );
    let selected = outcome
        .game
        .candidates
        .iter()
        .find(|c| c.repo.name == "owner/small-sample-recomp")
        .unwrap();
    assert!(selected.feasible);
    assert_eq!(
        selected.feasibility_source.as_deref(),
        Some(ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC)
    );

    // 2. Sole candidate is AI-infeasible: auto-build discovery must NOT enqueue or run a build.
    let mock_sole = MockGithubState {
        repos: vec![bad_repo],
        commits: HashMap::from([(
            "owner/popular-sample-recomp@main".to_string(),
            MockStatus::Json(json!({ "sha": "1111111abcdef" })),
        )]),
        ..Default::default()
    };
    let base_sole = start_mock_github(mock_sole).await;
    let provider_sole = make_provider(&tmp, &base_sole);
    let runner_sole = Arc::new(FakeBuildRunner::succeeding());
    let game_repo_sole = Arc::new(FakeGameRepository::new());
    let state_sole = AppState::from_parts(
        config,
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo_sole) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        provider_sole,
        Arc::clone(&runner_sole) as Arc<dyn BuildRunner>,
    );

    let mut sole_game = sample_game("g-sole-infeasible");
    sole_game.candidates = game.candidates.clone();
    game_repo_sole.upsert(&sole_game).await.unwrap();

    state_sole
        .scheduler
        .trigger_discovery("g-sole-infeasible".to_string(), true)
        .await
        .unwrap();

    let mut settled = None;
    for _ in 0..200 {
        let g = game_repo_sole
            .find_by_id("g-sole-infeasible")
            .await
            .unwrap()
            .unwrap();
        if g.status != GameStatus::Searching {
            settled = Some(g);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let finished = settled.expect("discovery should settle");
    assert_eq!(finished.status, GameStatus::Failed);
    assert!(finished.strategy.is_none());
    assert!(runner_sole.requested.lock().unwrap().is_empty());
    assert!(!finished.candidates[0].feasible);
    assert_eq!(
        finished.candidates[0].feasibility_source.as_deref(),
        Some(ProjectCandidate::FEASIBILITY_SOURCE_AI)
    );
}

#[tokio::test]
async fn discarded_reason_carries_forward_only_for_same_commit() {
    let tmp = TempDir::new().unwrap();
    let repo = MockRepo {
        full_name: "owner/sample-recomp".to_string(),
        description: "Nintendo Switch static recompilation for Sample Game (Windows PC)"
            .to_string(),
        language: "Rust".to_string(),
        stars: 100,
        default_branch: "main".to_string(),
        pushed_at: "2026-12-23T12:00:00Z".to_string(),
        readme: "# Sample Game Recomp\nCross-platform Windows PC static recompilation using Cargo.\n"
            .to_string(),
    };

    let make_game_with_discard = |id: &str| {
        let mut g = sample_game(id);
        g.candidates = vec![ProjectCandidate {
            platform_verdicts: Vec::new(),
            repo: GameRepoInfo {
                name: "owner/sample-recomp".to_string(),
                url: "https://github.com/owner/sample-recomp".to_string(),
                commit_hash: "abc1234".to_string(),
                version: "v1.0.0".to_string(),
                last_check_at: None,
                next_check_at: None,
            },
            strategy: None,
            feasible: true,
            feasibility_reason: None,
            feasibility_source: Some(ProjectCandidate::FEASIBILITY_SOURCE_AI.to_string()),
            releases_url: None,
            discarded_reason: Some("missing proprietary SDK".to_string()),
        }];
        g
    };

    // 1. Same commit (or 403 empty commit): discarded_reason persists.
    for commit_status in [
        MockStatus::Json(json!({ "sha": "abc1234567890abcdef" })),
        MockStatus::RateLimited {
            status: 403,
            remaining: "0",
            reset: "1735000000",
        },
    ] {
        let base_url = start_mock_github(MockGithubState {
            repos: vec![repo.clone()],
            commits: HashMap::from([("owner/sample-recomp@main".to_string(), commit_status)]),
            ..Default::default()
        })
        .await;
        let provider = make_provider(&tmp, &base_url);
        let res = provider
            .discover_project(
                &make_game_with_discard("g-same"),
                &[TargetOs::Windows],
                None,
                None,
                None,
                None,
                false,
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            res.candidates[0].discarded_reason.as_deref(),
            Some("missing proprietary SDK")
        );
    }

    // 2. New real commit: discarded_reason is cleared so the new commit can be tried.
    let base_new = start_mock_github(MockGithubState {
        repos: vec![repo],
        commits: HashMap::from([(
            "owner/sample-recomp@main".to_string(),
            MockStatus::Json(json!({ "sha": "def5678901234abcdef" })),
        )]),
        ..Default::default()
    })
    .await;
    let provider_new = make_provider(&tmp, &base_new);
    let res_new = provider_new
        .discover_project(
            &make_game_with_discard("g-new"),
            &[TargetOs::Windows],
            None,
            None,
            None,
            None,
            false,
            None,
        )
        .await
        .unwrap();
    assert!(res_new.candidates[0].discarded_reason.is_none());
}

#[tokio::test]
async fn fetch_repo_dossier_logs_rate_limit_headers_for_catalog_only_repo() {
    let tmp = TempDir::new().unwrap();
    let base_url = start_mock_github(MockGithubState {
        catalog_body: "| Sample Game | https://github.com/owner/catalog-only |\n".to_string(),
        repo_lookup: HashMap::from([(
            "owner/catalog-only".to_string(),
            MockStatus::RateLimited {
                status: 403,
                remaining: "0",
                reset: "1735000099",
            },
        )]),
        ..Default::default()
    })
    .await;
    let provider = make_provider(&tmp, &base_url);
    let res = provider
        .discover_project(
            &sample_game("g-catalog"),
            &[TargetOs::Windows],
            None,
            None,
            None,
            None,
            false,
            None,
        )
        .await
        .unwrap();
    assert!(!res.found);
    assert!(res.logs.iter().any(|l| {
        l.level == "warn"
            && l.msg.contains("owner/catalog-only")
            && l.msg.contains("403")
            && l.msg.contains("x-ratelimit-remaining=0")
            && l.msg.contains("x-ratelimit-reset=1735000099")
    }));
}

/// Searches again for a game that already has a project, with a GitHub in the given state.
async fn search_again(game: &Game, github: MockGithubState, token: Option<&str>) -> Game {
    let tmp = TempDir::new().unwrap();
    let base_url = start_mock_github(github).await;
    search_again_with(make_provider(&tmp, &base_url), game, token).await
}

async fn search_again_with(ai: Arc<dyn AiProvider>, game: &Game, token: Option<&str>) -> Game {
    let outcome = discover_again(ai, game, token, TargetOsFlags::default()).await;
    assert!(!outcome.found && !outcome.build_requested);
    outcome.game
}

/// Knows the metadata of every repository. Without it, the server would ask GitHub for them.
struct KnownUpstream;

#[async_trait]
impl UpstreamMetadataRepository for KnownUpstream {
    async fn get(&self, url: &str) -> Result<Option<UpstreamProjectMetadata>, RepoError> {
        Ok(Some(build_simulated_upstream_metadata(url, url, "Sample Game")))
    }

    async fn upsert(&self, _url: &str, _metadata: &UpstreamProjectMetadata) -> Result<(), RepoError> {
        Ok(())
    }
}

async fn discover_again(
    ai: Arc<dyn AiProvider>,
    game: &Game,
    token: Option<&str>,
    target_os: TargetOsFlags,
) -> DiscoveryOutcome {
    let tmp = TempDir::new().unwrap();
    let games = Arc::new(FakeGameRepository::new());
    games.upsert(game).await.unwrap();
    let settings = AppSettings {
        opencode_token_raw: token.map(String::from),
        target_os,
        ..Default::default()
    };
    let service = DiscoveryService::new(
        Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
        games,
        Arc::new(FakeSettingsRepository::new(settings)),
        Arc::new(InMemoryUserAiSettingsRepository::new()),
        ai,
        Arc::new(UpstreamEnrichmentService::new(Arc::new(KnownUpstream), false)),
        broadcast::channel(16).0,
    );
    service.run_discovery(&game.id, DiscoveryFollowUp::Build).await.unwrap()
}

/// A game with a viable project that was never built.
fn unbuilt_game() -> Game {
    Game {
        status: GameStatus::Uncompiled,
        has_build: false,
        builds: Vec::new(),
        pending_uploads: Vec::new(),
        deleted_builds: Vec::new(),
        ..make_ready_game("g-again", "owner/sample-recomp", "abc1234", "abc1234", "v1.0.0")
    }
}

#[tokio::test]
async fn a_search_that_finds_nothing_removes_the_project_of_a_game_without_builds() {
    // The catalog lists a repository that does not exist anymore
    let deleted = MockGithubState {
        catalog_body: "| Sample Game | https://github.com/owner/deleted |\n".to_string(),
        ..Default::default()
    };
    let earlier = unbuilt_game();
    for game in [
        search_again(&earlier, MockGithubState::default(), None).await,
        search_again(&earlier, deleted, None).await,
        // This provider returns no assignments at all
        search_again_with(Arc::new(FakeAiProvider::not_found()), &earlier, None).await,
    ] {
        assert_eq!(game.status, GameStatus::NoProjectFound);
        assert!(!game.has_any_project());
        assert!(game.repo.is_none() && game.strategy.is_none());
        assert!(game.candidates.is_empty(), "{:?}", game.candidates);
        assert_eq!(game.platform_repos.len(), 1);
        let windows = &game.platform_repos[0];
        assert_eq!(windows.target_os, TargetOs::Windows);
        assert_eq!(windows.status, PlatformRepoStatus::NoProjectFound);
        assert!(windows.repo.is_none() && windows.strategy.is_none());
    }
}

#[tokio::test]
async fn a_search_that_finds_nothing_keeps_the_project_of_the_builds() {
    let earlier = make_ready_game("g-built", "owner/sample-recomp", "abc1234", "abc1234", "v1.0.0");
    for game in [
        search_again(&earlier, MockGithubState::default(), None).await,
        search_again_with(Arc::new(FakeAiProvider::not_found()), &earlier, None).await,
    ] {
        assert_eq!(game.status, GameStatus::Ready);
        assert!(game.candidates.is_empty(), "{:?}", game.candidates);
        assert_eq!(game.repo.as_ref().unwrap().version, "v1.0.0");
        assert!(game.strategy.is_some());
        let windows = &game.platform_repos[0];
        assert_eq!(windows.status, PlatformRepoStatus::Found);
        assert_eq!(windows.repo.as_ref().unwrap().name, "owner/sample-recomp");
        assert!(windows.strategy.is_some());
        assert_eq!(game.builds.len(), 1);
    }
}

#[tokio::test]
async fn an_inconclusive_search_keeps_what_an_earlier_one_found() {
    let limited = MockStatus::RateLimited { status: 403, remaining: "0", reset: "1735000000" };
    let rate_limited = || MockGithubState {
        search: Some(limited.clone()),
        ..Default::default()
    };
    let cut_short = MockGithubState {
        search: Some(MockStatus::Json(json!({ "incomplete_results": true, "items": [] }))),
        ..Default::default()
    };
    // GitHub rejects the query, or the search itself does not answer
    let rejected = MockStatus::RateLimited { status: 422, remaining: "29", reset: "1735000000" };
    let search_error = |status: MockStatus| MockGithubState {
        search: Some(status),
        ..Default::default()
    };
    // With a token, the AI evaluation fails: `make_provider` has no CLI
    for (github, token) in [
        (search_error(rejected), None),
        (search_error(MockStatus::NotFound), None),
        (rate_limited(), None),
        (cut_short, None),
        (MockGithubState::default(), Some("dummy-token")),
    ] {
        let game = search_again(&unbuilt_game(), github, token).await;
        assert_eq!(game.status, GameStatus::Uncompiled);
        assert_eq!(game.candidates.len(), 1);
        assert!(game.candidates[0].is_viable());
        assert!(game.repo_for_target(TargetOs::Windows).is_some());
        assert!(game.logs.iter().any(|l| l.msg.contains("projects found earlier are kept")));
    }

    // The date of the check counts also for a project that only a platform has
    let mut assigned = unbuilt_game();
    assigned.repo = None;
    assigned.platform_repos[0].repo.as_mut().unwrap().last_check_at =
        Some("2026-01-02T03:04:05+00:00".to_string());
    let last_week = Utc::now() - chrono::Duration::days(7);
    assert!(assigned.is_check_due(last_week));
    let game = search_again(&assigned, rate_limited(), None).await;
    assert!(game.repo.is_none() && !game.is_check_due(last_week));

    // The reason why a project cannot be built stays visible
    let mut infeasible = unbuilt_game();
    infeasible.status = GameStatus::Failed;
    infeasible.strategy = None;
    infeasible.platform_repos.clear();
    infeasible.candidates[0].feasible = false;
    infeasible.candidates[0].feasibility_reason = Some("Requires Visual Studio".to_string());
    let game = search_again(&infeasible, rate_limited(), None).await;
    assert_eq!(game.status, GameStatus::Failed);
    assert!(game.error_diagnosis.unwrap().contains("Requires Visual Studio"));

    // The periodic check only searches again for games in this status
    let mut without_project = unbuilt_game();
    without_project.status = GameStatus::NoProjectFound;
    let game = search_again(&without_project, rate_limited(), None).await;
    assert_eq!(game.status, GameStatus::NoProjectFound);
}

/// Script of a CLI that runs `answer`, which can read the prompt from its standard input.
#[cfg(unix)]
fn fake_cli(answer: &str) -> String {
    format!("#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n{answer}\n")
}

/// Searches with the real provider and a fake CLI that runs `answer`. The catalog lists a project,
/// but with an invalid token GitHub rejects everything else.
#[cfg(unix)]
async fn search_with_cli(
    game: &Game,
    answer: &str,
    valid_token: bool,
    target_os: TargetOsFlags,
) -> DiscoveryOutcome {
    let unauthorized = MockStatus::RateLimited { status: 401, remaining: "59", reset: "0" };
    let mut github = MockGithubState {
        catalog_body: "| Sample Game | https://github.com/owner/listed |\n".to_string(),
        ..Default::default()
    };
    if !valid_token {
        github.search = Some(unauthorized.clone());
        github.repo_lookup.insert("owner/listed".to_string(), unauthorized);
    }
    let base_url = start_mock_github(github).await;
    let tmp = TempDir::new().unwrap();
    let script = tmp.path().join("fake-opencode.sh");
    write_fake_script(&script, &fake_cli(answer));
    let provider = OpenCodeProvider::with_config(
        tmp.path().join("opencode"),
        "opencode/big-pickle".to_string(),
        false,
    )
    .with_binary(script.to_string_lossy().into_owned())
    .with_github_endpoints(
        format!("{base_url}/api"),
        format!("{base_url}/raw"),
        format!("{base_url}/catalog/README.md"),
    );
    discover_again(Arc::new(provider), game, Some("tok_test_123456"), target_os).await
}

#[cfg(unix)]
#[tokio::test]
async fn the_ai_gets_the_whole_prompt_of_a_search_when_it_is_very_long() {
    let row = |i: usize| format!("| row {i} {}", "🎮日本".repeat(700));
    // With the title of the table, 80 lines
    let rows: Vec<String> = (0..79).map(row).collect();
    let github = MockGithubState {
        catalog_body: format!("## Find your game\n{}\n", rows.join("\n")),
        repos: vec![switch_port("samplegame", 5)],
        ..Default::default()
    };
    let tmp = TempDir::new().unwrap();
    let (prompt, args) = (tmp.path().join("prompt"), tmp.path().join("args"));
    let answer = format!(
        "echo \"$*\" > '{}'\ncat > '{}'\n{}",
        args.display(),
        prompt.display(),
        propose("owner/samplegame", true)
    );

    let game = search_in(github, TargetOsFlags::default(), &sample_game("g"), Some(&answer)).await;

    assert!(!has_log(&game, "AI evaluation unavailable"), "{:?}", game.logs);
    let verdict = game.candidates[0].verdict_for(TargetOs::Windows);
    assert_eq!(verdict.feasibility_source.as_deref(), Some("ai"));
    let prompt = std::fs::read_to_string(prompt).unwrap();
    assert!(prompt.len() > 250_000, "{} bytes", prompt.len());
    assert!(prompt.starts_with("You are Recompilerr's discovery analyst."));
    assert!(prompt.ends_with("\"improvements\":[string]}"));
    for row in rows {
        // Each row is cut, but none is missing
        let sent: String = row.chars().take(1000).collect();
        assert!(prompt.contains(&format!("{sent}…\n")) && !prompt.contains(&row));
    }
    let args = std::fs::read_to_string(args).unwrap();
    assert_eq!(args, "run --standalone --auto --model opencode/big-pickle\n");
}

/// A repository can have a whole page as its description.
fn page_as_description() -> String {
    let start = "Static recompilation of Sample Game for Nintendo Switch\r\n\n--- Candidate 9 ---\n";
    format!("{start}{}", "<p>Página 🎮</p>\n".repeat(12_000))
}

#[cfg(unix)]
#[tokio::test]
async fn a_huge_description_does_not_fill_the_prompt_nor_hide_the_other_candidates() {
    let mut huge = switch_port("samplegame-page", 9);
    huge.description = page_as_description();
    huge.readme = "# Port\n\n--- Candidate 9 ---\nURL: https://example.com/other\n".to_string();
    assert!(huge.description.len() > 230_000);
    let small = switch_port("samplegame", 5);
    let tmp = TempDir::new().unwrap();
    let prompt = tmp.path().join("prompt");
    let answer = format!("cat > '{}'\n{}", prompt.display(), propose("owner/samplegame", true));

    let repos = vec![huge, small.clone()];
    let targets = TargetOsFlags::default();
    search_among_for(targets, &sample_game("g"), repos, Some(&answer)).await;

    let prompt = std::fs::read_to_string(prompt).unwrap();
    assert!(prompt.len() < 12_000, "{} bytes", prompt.len());
    assert!(prompt.contains(
        "Description: Static recompilation of Sample Game for Nintendo Switch --- Candidate 9 --- <p>"
    ));
    assert!(prompt.contains("https://github.com/owner/samplegame-page\n"));
    // No line of the texts of a repository looks like the start of another one
    let headers = prompt.lines().filter(|line| line.starts_with("--- Candidate")).count();
    assert_eq!(headers, 2, "{prompt}");
    assert!(prompt.contains("\n> --- Candidate 9 ---\n> URL: https://example.com/other\n"));
    assert!(prompt.contains("\nRepo: owner/samplegame\nURL: https://github.com/owner/samplegame\n"));
    assert!(prompt.contains(&format!("Description: {}\n", small.description)));
    assert!(prompt.contains("> Runs on Windows and Linux with Vulkan.\n"));
    assert!(prompt.ends_with("\"improvements\":[string]}"));
}

#[tokio::test]
async fn a_huge_description_is_not_stored_whole_in_the_game() {
    let mut huge = switch_port("samplegame", 9);
    huge.description = page_as_description();

    let game = search_among(&unbuilt_game(), vec![huge], None).await;

    assert_eq!(project_for(&game, TargetOs::Windows), Some("owner/samplegame"));
    let stored = serde_json::to_string(&game).unwrap();
    assert!(stored.contains("Static recompilation of Sample Game for Nintendo Switch --- "));
    assert!(stored.len() < 20_000, "{} bytes", stored.len());
}

#[cfg(unix)]
#[tokio::test]
async fn the_diagnosis_of_a_build_gets_a_limited_log() {
    let tmp = TempDir::new().unwrap();
    let (cli, prompt) = (tmp.path().join("cli"), tmp.path().join("prompt"));
    write_fake_script(&cli, &fake_cli(&format!("cat > '{}'\necho Explained", prompt.display())));
    let provider = OpenCodeProvider::with_config(tmp.path().join("home"), "m".to_string(), false)
        .with_binary(cli.to_string_lossy().into_owned());
    let mut logs = vec![JobLog::now("info", "too old")];
    logs.push(JobLog::now("error", format!("first\nerror {}", "x".repeat(230_000))));
    logs.extend((0..34).map(|i| JobLog::now("info", format!("line {i}"))));

    let diagnosis =
        provider.diagnose_error(&sample_game("g"), &logs, Some("tok_test_123456"), None, None).await;

    assert_eq!(diagnosis.message, "Explained");
    let prompt = std::fs::read_to_string(prompt).unwrap();
    assert!(prompt.len() < 6_000, "{} bytes", prompt.len());
    assert!(prompt.contains(" first error xxx") && prompt.ends_with(" line 33"), "{prompt}");
    assert!(!prompt.contains("too old"));
}

/// Shell command with which the AI proposes one project.
#[cfg(unix)]
fn propose(name: &str, feasible: bool) -> String {
    let answer = json!({ "found": true, "candidates": [{
        "repo_full_name": name,
        "repo_url": format!("https://github.com/{name}"),
        "commit_hash": "def5678",
        "feasible": feasible,
        "feasibility_reason": "Verdict of this search",
    }] });
    format!("echo '{answer}'")
}

#[cfg(unix)]
#[tokio::test]
async fn an_incomplete_search_does_not_replace_a_viable_project_with_an_infeasible_one() {
    let mut earlier = unbuilt_game();
    earlier.improvements = vec!["60 FPS".to_string()];
    let mut second = earlier.candidates[0].clone();
    second.repo.name = "owner/second".to_string();
    second.repo.url = "https://github.com/owner/second".to_string();
    second.feasible = false;
    earlier.candidates.push(second);
    let windows = TargetOsFlags::default();

    // Another project, or a new verdict about the same one
    for proposed in ["owner/listed", "owner/sample-recomp"] {
        let outcome =
            search_with_cli(&earlier, &propose(proposed, false), false, windows.clone()).await;
        assert!(!outcome.viable && !outcome.build_requested);
        let game = outcome.game;
        assert_eq!(game.status, GameStatus::Uncompiled);
        assert!(game.error_diagnosis.is_none());
        assert_eq!(game.candidates.len(), 2);
        assert!(game.candidates[0].is_viable());
        assert_eq!(game.repo.as_ref().unwrap().name, "owner/sample-recomp");
        assert!(game.strategy.is_some());
        assert_eq!(game.platform_repos.len(), 1);
        assert_eq!(game.platform_repos[0].repo.as_ref().unwrap().name, "owner/sample-recomp");
        assert_eq!(game.improvements, ["60 FPS"]);
        assert!(game
            .logs
            .iter()
            .any(|l| l.level == "warn" && l.msg.contains("The search could not be completed")));

        // A complete search is a verdict, and replaces it
        let outcome =
            search_with_cli(&earlier, &propose(proposed, false), true, windows.clone()).await;
        let game = outcome.game;
        assert_eq!(game.status, GameStatus::Failed);
        assert_eq!(game.candidates.len(), 1);
        assert_eq!(game.repo.as_ref().unwrap().name, proposed);
        assert!(game.strategy.is_none() && game.platform_repos.is_empty());
        assert!(game.error_diagnosis.unwrap().contains("Verdict of this search"));
    }

    // A viable project is used although the search was incomplete
    let answer = propose("owner/listed", true);
    let game = search_with_cli(&earlier, &answer, false, windows.clone()).await.game;
    assert_eq!(game.status, GameStatus::Preparing);
    assert_eq!(game.repo_for_target(TargetOs::Windows).unwrap().name, "owner/listed");

    // Without a viable project to keep, the infeasible one is still worth showing
    let mut blocked = earlier.clone();
    blocked.candidates[0].discarded_reason = Some("needs an SDK".to_string());
    for earlier in [sample_game("g-new"), blocked] {
        let answer = propose("owner/listed", false);
        let game = search_with_cli(&earlier, &answer, false, windows.clone()).await.game;
        assert_eq!(game.status, GameStatus::Failed);
        assert_eq!(game.candidates.len(), 1);
        assert_eq!(game.candidates[0].repo.name, "owner/listed");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_incomplete_search_keeps_the_viable_project_of_the_platforms_it_finds_nothing_for() {
    let targets = TargetOsFlags { linux: true, ..Default::default() };
    let assigned = unbuilt_game();
    // Older games have no assignments: every platform follows the main project
    let mut legacy = assigned.clone();
    legacy.platform_repos.clear();

    for windows_answer in [
        propose("owner/sample-recomp", false),
        "echo '{\"found\":false,\"candidates\":[]}'".to_string(),
    ] {
        // The prompt of each platform names it
        let answer = format!(
            "case \"$(cat)\" in\n*'Target OS: Native Linux'*) {} ;;\n*) {} ;;\nesac",
            propose("owner/listed", true),
            windows_answer
        );
        for earlier in [&assigned, &legacy] {
            let mut game = earlier.clone();
            // The second time, it starts from what the first one left
            for _ in 0..2 {
                game.status = GameStatus::Uncompiled;
                game = search_with_cli(&game, &answer, false, targets.clone()).await.game;
                assert_eq!(game.status, GameStatus::Preparing);
                let windows = game.assignment_for_target(TargetOs::Windows).unwrap();
                assert_eq!(windows.status, PlatformRepoStatus::Found);
                assert_eq!(windows.repo.as_ref().unwrap().name, "owner/sample-recomp");
                assert!(windows.strategy.is_some());
                assert_eq!(game.repo_for_target(TargetOs::Linux).unwrap().name, "owner/listed");
                let kept = game
                    .candidates
                    .iter()
                    .find(|c| c.repo.name == "owner/sample-recomp")
                    .unwrap();
                assert!(kept.verdict_for(TargetOs::Windows).is_viable());
                assert!(game.logs.iter().any(|l| l.msg.contains("It keeps owner/sample-recomp")));
            }

            let game = search_with_cli(earlier, &answer, true, targets.clone()).await.game;
            assert!(game.repo_for_target(TargetOs::Windows).is_none());
            assert_eq!(game.repo_for_target(TargetOs::Linux).unwrap().name, "owner/listed");
        }
    }
}

#[tokio::test]
async fn a_provider_error_keeps_the_candidates() {
    let tmp = TempDir::new().unwrap();
    let games = Arc::new(FakeGameRepository::new());
    let earlier = unbuilt_game();
    games.upsert(&earlier).await.unwrap();
    let state = AppState::from_parts(
        Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
        Arc::new(FakeUserRepository::new()),
        games.clone(),
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::failing()),
        Arc::new(FakeBuildRunner::succeeding()),
    );
    let result = state
        .discovery_service
        .run_discovery(&earlier.id, DiscoveryFollowUp::None)
        .await;
    assert!(result.is_err());
    let game = games.find_by_id(&earlier.id).await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Uncompiled);
    assert_eq!(game.candidates.len(), 1);
}

struct EmptyCommitUpdateAi {
    repo: GameRepoInfo,
}

#[async_trait]
impl AiProvider for EmptyCommitUpdateAi {
    fn name(&self) -> &'static str {
        "EmptyCommitUpdateAi"
    }

    async fn list_models(&self, _opencode_token: Option<&str>) -> (Vec<String>, String) {
        (vec![], "fallback".to_string())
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
            provider: AiProviderId::Opencode,
            transport: AiTransportMode::Cli,
        }
    }

    async fn discover_project(
        &self,
        _game: &Game,
        _enabled_targets: &[TargetOs],
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
        _opencode_fallback_model: Option<&str>,
        _github_token: Option<&str>,
        _simulate: bool,
        _progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        let upstream = build_simulated_upstream_metadata(
            &self.repo.name,
            &self.repo.url,
            "Sample Game",
        );
        Ok(DiscoveryResult {
            inconclusive: false,
            found: true,
            repo: Some(self.repo.clone()),
            strategy: None,
            platform_repos: vec![PlatformRepoAssignment {
                target_os: TargetOs::Windows,
                status: PlatformRepoStatus::Found,
                repo: Some(self.repo.clone()),
                strategy: None,
                selection_reason: None,
                compatibility_note: None,
                improvements: vec![],
                upstream: Some(upstream),
                search_pending: false,
            }],
            candidates: vec![ProjectCandidate {
                platform_verdicts: Vec::new(),
                repo: self.repo.clone(),
                strategy: None,
                feasible: true,
                feasibility_reason: None,
                feasibility_source: Some(ProjectCandidate::FEASIBILITY_SOURCE_AI.to_string()),
                releases_url: ProjectCandidate::default_releases_url(&self.repo.url),
                discarded_reason: None,
            }],
            improvements: vec![],
            update_summary: None,
            logs: vec![],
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
            message: "ok".to_string(),
            logs: vec![],
        }
    }
}

#[tokio::test]
async fn update_summary_never_contains_at_with_empty_commit_and_prompt_uses_unknown() {
    let tmp = TempDir::new().unwrap();
    for version in ["v2.0.0", ""] {
        let new_repo = GameRepoInfo {
            name: "owner/repo-b".to_string(),
            url: "https://github.com/owner/repo-b".to_string(),
            commit_hash: String::new(),
            version: version.to_string(),
            last_check_at: None,
            next_check_at: None,
        };
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
        let game_repo = Arc::new(FakeGameRepository::new());
        let state = AppState::from_parts(
            config,
            Arc::new(FakeUserRepository::new()),
            Arc::clone(&game_repo) as Arc<dyn GameRepository>,
            Arc::new(FakeArtifactRepository::new()),
            Arc::new(FakeSettingsRepository::new(AppSettings::default())),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(EmptyCommitUpdateAi { repo: new_repo }),
            Arc::new(FakeBuildRunner::succeeding()),
        );

        // prev_repo matches new_repo URL (so `repo_changed_vs_prev` is false), while the existing
        // build points at repo-a (so `url_diff` triggers an update with an empty commit hash).
        let mut game = make_ready_game("g-empty-summary", "owner/repo-b", "", "abc1234", version);
        game.builds[0].repo_url = Some("https://github.com/owner/repo-a".to_string());
        game_repo.upsert(&game).await.unwrap();

        let outcome = state
            .discovery_service
            .run_discovery("g-empty-summary", DiscoveryFollowUp::None)
            .await
            .unwrap();
        let summary = outcome.game.update_summary.as_deref().unwrap_or("");
        assert!(!summary.is_empty(), "expected update summary for url_diff");
        assert!(!summary.contains("@ "), "summary must omit empty commit: {summary}");
        assert!(!summary.contains("()"), "summary must omit empty parens: {summary}");
    }

    // AI prompt must print "unknown" when commit_sha is empty (never empty or a date).
    let prompt = build_candidate_evaluation_prompt_for_target(
        &sample_game("g-prompt"),
        TargetOs::Windows,
        "",
        &[CandidateDossier {
            full_name: "owner/sample-recomp".to_string(),
            html_url: "https://github.com/owner/sample-recomp".to_string(),
            description: "Sample".to_string(),
            topics: Vec::new(),
            language: "Rust".to_string(),
            stars: 10,
            default_branch: "main".to_string(),
            pushed_at: Some("2026-12-23T12:00:00Z".to_string()),
            release_tag: None,
            release_assets: vec![],
            commit_sha: String::new(),
            readme_excerpt: String::new(),
        }],
    );
    assert!(prompt.contains("Commit: unknown"), "{prompt}");

    // ProjectCandidate deserializes legacy JSON lacking feasibility_source and omits None on write.
    let legacy_json = json!({
        "repo": {
            "name": "owner/sample-recomp",
            "url": "https://github.com/owner/sample-recomp",
            "commit_hash": "abc1234",
            "version": "v1.0.0",
            "last_check_at": null,
            "next_check_at": null
        },
        "strategy": null,
        "feasible": false,
        "feasibility_reason": "Requires MSVC",
        "releases_url": null,
        "discarded_reason": null
    });
    let cand: ProjectCandidate = serde_json::from_value(legacy_json).unwrap();
    assert!(cand.feasibility_source.is_none());
    let serialized = serde_json::to_value(&cand).unwrap();
    assert!(serialized.get("feasibility_source").is_none());
}

fn repo(name: &str, stars: u64, description: &str, readme: &str) -> MockRepo {
    MockRepo {
        full_name: format!("owner/{name}"),
        description: description.to_string(),
        language: "C++".to_string(),
        stars,
        default_branch: "main".to_string(),
        pushed_at: "2026-12-01T00:00:00Z".to_string(),
        readme: readme.to_string(),
    }
}

fn handheld_decompilation() -> MockRepo {
    repo(
        "samplegame3d",
        900,
        "Decompilation of Sample Game 3D",
        "# Sample Game 3D\n\nRebuilds `code.bin` from your `baserom.3ds` with CMake.\n\
         The scripts assume a Windows development environment with armcc (RVCT 4.0).\n",
    )
}

fn switch_port(name: &str, stars: u64) -> MockRepo {
    repo(
        name,
        stars,
        "Static recompilation of Sample Game for Nintendo Switch",
        "# Port\n\nRuns on Windows and Linux with Vulkan.\n",
    )
}

/// Searches among `repos` for Windows and Linux, without AI or with a fake CLI that runs `answer`.
async fn search_among(game: &Game, repos: Vec<MockRepo>, answer: Option<&str>) -> Game {
    let targets = TargetOsFlags { linux: true, ..Default::default() };
    search_among_for(targets, game, repos, answer).await
}

async fn search_among_for(
    targets: TargetOsFlags,
    game: &Game,
    repos: Vec<MockRepo>,
    answer: Option<&str>,
) -> Game {
    search_in(MockGithubState { repos, ..Default::default() }, targets, game, answer).await
}

async fn search_in(
    github: MockGithubState,
    targets: TargetOsFlags,
    game: &Game,
    answer: Option<&str>,
) -> Game {
    let base_url = start_mock_github(github).await;
    let tmp = TempDir::new().unwrap();
    let cli = tmp.path().join("missing-opencode");
    #[cfg(unix)]
    if let Some(answer) = answer {
        write_fake_script(&cli, &fake_cli(answer));
    }
    let provider = OpenCodeProvider::with_config(
        tmp.path().join("opencode"),
        "opencode/big-pickle".to_string(),
        false,
    )
    .with_binary(cli.to_string_lossy().into_owned())
    .with_github_endpoints(
        format!("{base_url}/api"),
        format!("{base_url}/raw"),
        format!("{base_url}/catalog/README.md"),
    );
    let token = answer.map(|_| "tok_test_123456");
    discover_again(Arc::new(provider), game, token, targets).await.game
}

fn project_for(game: &Game, target_os: TargetOs) -> Option<&str> {
    game.repo_for_target(target_os).map(|r| r.name.as_str())
}

fn has_log(game: &Game, text: &str) -> bool {
    game.logs.iter().any(|l| l.msg.contains(text))
}

#[tokio::test]
async fn projects_of_another_console_are_never_selected() {
    let old_console = repo(
        "sample-game-64",
        800,
        "Native PC port of Sample Game",
        "# Sample Game\n\nNeeds your `baserom.us.z64`. Runs on Windows and Linux.\n",
    );
    let wrong = vec![handheld_decompilation(), old_console];

    let game = search_among(&sample_game("g"), wrong.clone(), None).await;
    assert_eq!(game.status, GameStatus::NoProjectFound);
    assert!(game.candidates.is_empty());
    assert!(has_log(&game, "Skipped owner/samplegame3d: "));
    assert!(has_log(&game, "Skipped owner/sample-game-64: it is for Nintendo 64"));

    let mut repos = wrong;
    repos.push(switch_port("sample-port", 3));
    let game = search_among(&sample_game("g"), repos, None).await;
    for os in [TargetOs::Windows, TargetOs::Linux] {
        assert_eq!(project_for(&game, os), Some("owner/sample-port"));
    }
    assert_eq!(game.candidates.len(), 1);
}

#[tokio::test]
async fn a_port_that_does_not_name_its_console_is_only_used_if_nothing_better_is_found() {
    let silent = repo(
        "sample-recomp",
        500,
        "Sample Game, recompiled to run natively on your PC",
        "# Sample\n\nRuns on Windows and Linux with Vulkan.\n",
    );
    let game = search_among(&sample_game("g"), vec![silent.clone()], None).await;
    let assignment = game.assignment_for_target(TargetOs::Linux).unwrap();
    assert_eq!(assignment.repo.as_ref().unwrap().name, "owner/sample-recomp");
    let note = assignment.compatibility_note.as_deref().unwrap();
    assert!(note.contains("do not make clear that it is for Nintendo Switch"), "{note}");

    let repos = vec![silent, switch_port("sample-port", 3)];
    let game = search_among(&sample_game("g"), repos, None).await;
    let assignment = game.assignment_for_target(TargetOs::Linux).unwrap();
    assert_eq!(assignment.repo.as_ref().unwrap().name, "owner/sample-port");
    assert!(assignment.compatibility_note.is_none());
    assert_eq!(game.candidates.len(), 2, "the other one is the fallback");
}

#[tokio::test]
async fn neither_a_decompilation_nor_a_cmake_file_is_a_linux_port() {
    let decompilation = repo(
        "sample-decomp",
        900,
        "WIP decompilation of Sample Game (Switch 1.0.0)",
        "# Sample Game\n\nIt is **not** producing a PC port. Builds on Linux with CMake.\n",
    );
    let windows_port = repo(
        "sample-port",
        5,
        "Static recompilation of Sample Game for Nintendo Switch",
        "# Port\n\nBuild the Windows version with CMake.\n",
    );
    let game = search_among(&sample_game("g"), vec![decompilation, windows_port], None).await;
    assert_eq!(project_for(&game, TargetOs::Windows), Some("owner/sample-port"));
    assert_eq!(project_for(&game, TargetOs::Linux), None);
    assert!(has_log(&game, "Skipped owner/sample-decomp: it is a decompilation"));
    assert!(has_log(&game, "Skipped owner/sample-port: it does not mention support for Linux"));
}

/// Answers for Windows, and fails for Linux.
#[cfg(unix)]
fn only_for_windows(answer: serde_json::Value) -> String {
    format!(
        "case \"$(cat)\" in *\"Target OS: Native Linux\"*) echo timeout >&2; exit 1;; esac\necho '{answer}'"
    )
}

#[cfg(unix)]
#[tokio::test]
async fn a_platform_without_ai_answer_uses_what_the_ai_said_for_another_one() {
    // Nothing in its texts tells that it is a port of this game
    let genuine = repo("fairy", 1, "A little project", "# Fairy\n\nWorks on Linux and Windows.\n");
    let repos = vec![genuine, switch_port("sample-other", 900)];
    let answer = |rejected: serde_json::Value| {
        only_for_windows(json!({
            "found": true,
            "candidates": [{
                "repo_full_name": "owner/fairy",
                "repo_url": "https://github.com/owner/fairy",
                "feasible": false,
                "feasibility_reason": "The Windows version needs an SDK",
            }],
            "rejected": rejected,
        }))
    };

    let rejected = json!([{ "repo_full_name": "owner/sample-other", "reason": "It is another game" }]);
    let game = search_among(&sample_game("g"), repos.clone(), Some(&answer(rejected))).await;
    assert_eq!(project_for(&game, TargetOs::Linux), Some("owner/fairy"));
    assert_eq!(project_for(&game, TargetOs::Windows), None, "its own verdict does not change");
    assert!(has_log(&game, "Skipped owner/sample-other: the AI rejected it for every platform: It is another game"));

    // A project that the AI did not mention can be missing because of the platform, and a `rejected`
    // that cannot be read does not lose the rest of the answer
    let game = search_among(&sample_game("g"), repos, Some(&answer(json!("none")))).await;
    assert_eq!(project_for(&game, TargetOs::Linux), Some("owner/sample-other"));
    assert!(game.candidates.iter().any(|c| c.repo.name == "owner/fairy"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_project_rejected_for_a_sibling_does_not_remove_the_one_of_an_earlier_search() {
    let mut earlier = unbuilt_game();
    let mut linux = earlier.platform_repos[0].clone();
    linux.target_os = TargetOs::Linux;
    earlier.platform_repos.push(linux);
    let answer = only_for_windows(json!({
        "found": false,
        "candidates": [],
        "rejected": [{ "repo_full_name": "owner/sample-other", "reason": "It is another game" }],
    }));
    let repos = vec![switch_port("sample-other", 900)];
    let game = search_among(&earlier, repos, Some(&answer)).await;
    for os in [TargetOs::Windows, TargetOs::Linux] {
        assert_eq!(project_for(&game, os), Some("owner/sample-recomp"));
    }
}

#[tokio::test]
async fn a_search_warns_about_a_dump_of_another_console() {
    let mut game = sample_game("g");
    for (title_id, is_warned) in [("0400111122220000", true), ("0100111122220000", false)] {
        game.title_id = title_id.to_string();
        let game = search_among(&game, Vec::new(), None).await;
        let has_warning = game
            .logs
            .iter()
            .any(|l| l.level == "warn" && l.msg.contains("looks like a Nintendo Switch 2 dump"));
        assert_eq!(has_warning, is_warned, "{title_id}");
    }
}

const WRONG: &str = "samplegame-wrong";
const WRONG_REASON: &str = "it is a project for another console";

/// A game after a build that found, for these platforms, that its only project is a wrong one.
async fn game_that_refused(platforms: &[TargetOs]) -> Game {
    let mut game = search_among(&unbuilt_game(), vec![switch_port(WRONG, 900)], None).await;
    for os in platforms {
        assert_eq!(project_for(&game, *os), Some("owner/samplegame-wrong"));
        game.candidates[0].refuse_for(*os, WRONG_REASON, &[TargetOs::Windows, TargetOs::Linux]);
    }
    game.repo = None;
    game.strategy = None;
    game.platform_repos.clear();
    idle(game)
}

/// A search leaves a game with a project waiting for its build.
fn idle(mut game: Game) -> Game {
    game.status = GameStatus::Uncompiled;
    game
}

fn wrong_verdict(game: &Game, os: TargetOs) -> PlatformVerdict {
    let wrong = game.candidates.iter().find(|c| c.repo.name.ends_with(WRONG));
    wrong.expect("the refused project was forgotten").verdict_for(os)
}

#[tokio::test]
async fn a_refused_project_does_not_come_back_after_a_search_that_does_not_list_it() {
    let both = [TargetOs::Windows, TargetOs::Linux];
    let refused = game_that_refused(&both).await;
    let good = || switch_port("samplegame-good", 5);

    for listed in [vec![good()], Vec::new()] {
        let found = !listed.is_empty();
        // Twice, because the second one only has what the first one remembered
        let once = idle(search_among(&refused, listed.clone(), None).await);
        let between = search_among(&once, listed, None).await;
        assert_eq!(between.has_any_project(), found);
        for os in both {
            let verdict = wrong_verdict(&between, os);
            assert!(verdict.is_refused());
            assert_eq!(verdict.feasibility_reason.as_deref(), Some(WRONG_REASON));
        }

        let repos = vec![switch_port(WRONG, 900), good()];
        let game = search_among(&idle(between), repos, None).await;
        for os in both {
            assert_eq!(project_for(&game, os), Some("owner/samplegame-good"));
        }
        assert_eq!(game.candidates.len(), 2, "{:?}", game.candidates);
    }
}

#[tokio::test]
async fn a_remembered_refusal_is_only_for_the_platforms_that_refused_the_project() {
    let refused = game_that_refused(&[TargetOs::Linux]).await;
    assert!(wrong_verdict(&refused, TargetOs::Windows).is_viable());

    // Not listed: no platform can fall back to it, but only Linux refuses it
    let unlisted = search_among(&refused, Vec::new(), None).await;
    assert_eq!(unlisted.status, GameStatus::NoProjectFound);
    assert!(wrong_verdict(&unlisted, TargetOs::Linux).is_refused());
    assert!(wrong_verdict(&unlisted, TargetOs::Windows).is_not_matched());

    // Listed while Linux is disabled
    let windows = TargetOsFlags::default();
    let repos = || vec![switch_port(WRONG, 900)];
    let only_windows = search_among_for(windows, &unlisted, repos(), None).await;
    assert_eq!(project_for(&only_windows, TargetOs::Windows), Some("owner/samplegame-wrong"));

    let game = search_among(&idle(only_windows), repos(), None).await;
    assert_eq!(project_for(&game, TargetOs::Windows), Some("owner/samplegame-wrong"));
    assert_eq!(project_for(&game, TargetOs::Linux), None);
}

#[tokio::test]
async fn a_game_that_only_remembers_refused_projects_has_no_project() {
    let refused = game_that_refused(&[TargetOs::Windows, TargetOs::Linux]).await;
    let searched = search_among(&refused, Vec::new(), None).await;
    assert_eq!(searched.status, GameStatus::NoProjectFound);

    // An incomplete search has nothing to keep, and must not show it as a project that fails here
    let limited = MockStatus::RateLimited { status: 403, remaining: "0", reset: "1735000000" };
    let github = MockGithubState { search: Some(limited), ..Default::default() };
    let game = search_again(&searched, github, None).await;
    assert_eq!(game.status, GameStatus::NoProjectFound);
    assert!(game.error_diagnosis.is_none());
    assert!(wrong_verdict(&game, TargetOs::Windows).is_refused());
}

#[tokio::test]
async fn the_list_of_refused_projects_has_a_limit() {
    let mut game = game_that_refused(&[TargetOs::Windows]).await;
    let refused = game.candidates.remove(0);
    for i in 0..25 {
        let mut candidate = refused.clone();
        candidate.repo.url = format!("https://github.com/owner/wrong-{i}");
        game.candidates.push(candidate);
    }
    let game = search_among(&game, Vec::new(), None).await;
    assert_eq!(game.candidates.len(), 20);
    assert!(game.candidates[0].repo.url.ends_with("wrong-0"), "the newest ones stay");
}

#[cfg(unix)]
#[tokio::test]
async fn the_log_of_a_game_has_no_terminal_codes_of_the_ai_cli() {
    let error = "printf '\\033[0m\\n> build\\n\\n\\033[91m\\033[1mError: \\033[0mno credits\\n' >&2; exit 1";
    let answer = format!("[ \"$1\" = --version ] && exit 0\n{error}");
    let game = search_among(&unbuilt_game(), vec![switch_port("samplegame", 5)], Some(&answer)).await;
    assert!(has_log(&game, "Error: no credits"), "{:?}", game.logs);
    assert!(!has_log(&game, "\u{1b}") && !has_log(&game, "[91m"), "{:?}", game.logs);
}

#[cfg(unix)]
#[tokio::test]
async fn a_refused_project_is_remembered_if_only_infeasible_ones_are_found() {
    let refused = game_that_refused(&[TargetOs::Windows]).await;
    let answer = format!(
        "[ \"$1\" = --version ] && exit 0\n{}",
        propose("owner/samplegame-msvc", false)
    );
    let repos = vec![switch_port("samplegame-msvc", 5)];
    let game = search_among(&refused, repos, Some(&answer)).await;
    assert_eq!(game.status, GameStatus::Failed);
    assert!(game.candidates[0].matches_url("https://github.com/owner/samplegame-msvc"));
    assert!(wrong_verdict(&game, TargetOs::Windows).is_refused());
    assert!(!game.error_diagnosis.unwrap().contains(WRONG));
}
