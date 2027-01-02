//! Moving a game to another console. All the TitleIDs are made up.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::platform_repo_assignment::PlatformRepoAssignment;
use recompilerr_server::data::model::platform_repo_status::PlatformRepoStatus;
use recompilerr_server::data::model::platform_verdict::PlatformVerdict;
use recompilerr_server::data::model::project_candidate::ProjectCandidate;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tower::ServiceExt;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

const GAME: &str = "/api/v1/games/game";
const PROJECT: &str = "https://github.com/owner/project";
const SWITCH_ID: &str = "01000000DEAD0000";
const SWITCH2_ID: &str = "04000000DEAD0000";

struct Lab {
    app: Router,
    state: AppState,
    games: Arc<FakeGameRepository>,
    admin: String,
    _tmp: TempDir,
}

impl Lab {
    async fn new(game: Game) -> Self {
        let tmp = TempDir::new().unwrap();
        let games = Arc::new(FakeGameRepository::new());
        games.upsert(&game).await.unwrap();
        let state = AppState::from_parts(
            Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap()),
            Arc::new(FakeUserRepository::new()),
            games.clone(),
            Arc::new(FakeArtifactRepository::new()),
            Arc::new(FakeSettingsRepository::new(AppSettings::default())),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(FakeAiProvider::found()),
            Arc::new(FakeBuildRunner::succeeding()),
        );
        let app = build_router(state.clone());
        let mut lab = Self { app, state, games, admin: String::new(), _tmp: tmp };
        let account = json!({ "username": "admin", "password": "SamplePassword123!" });
        let (_, body) = lab.send(Method::POST, "/api/v1/auth/setup", account).await;
        lab.admin = body["token"].as_str().unwrap().to_string();
        lab
    }

    async fn send(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {}", self.admin))
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn patch(&self, body: Value) -> (StatusCode, Value) {
        self.send(Method::PATCH, GAME, body).await
    }

    async fn stored(&self) -> Game {
        self.games.find_by_id("game").await.unwrap().unwrap()
    }

    async fn moved_to(&self, console: &str) -> Game {
        let (status, body) = self.patch(json!({ "console_id": console })).await;
        assert_eq!((status, body["console_id"].as_str()), (StatusCode::OK, Some(console)), "{body}");
        self.stored().await
    }
}

fn has_line(game: &Game, level: &str, text: &str) -> bool {
    game.logs.iter().any(|line| line.level == level && line.msg.contains(text))
}

/// A game that knows a project for Windows, which a build refused, and waits for a search for Linux.
fn game_with_projects() -> Game {
    let repo = GameRepoInfo {
        name: "owner/project".to_string(),
        url: PROJECT.to_string(),
        commit_hash: "abc1234".to_string(),
        version: "v1.0.0".to_string(),
        last_check_at: None,
        next_check_at: None,
    };
    let candidate = ProjectCandidate {
        repo: repo.clone(),
        strategy: None,
        feasible: false,
        feasibility_reason: Some("for another console".to_string()),
        feasibility_source: Some(ProjectCandidate::FEASIBILITY_SOURCE_BUILD.to_string()),
        releases_url: None,
        discarded_reason: None,
        platform_verdicts: vec![PlatformVerdict {
            feasibility_source: Some(ProjectCandidate::FEASIBILITY_SOURCE_BUILD.to_string()),
            ..PlatformVerdict::not_matched(TargetOs::Windows)
        }],
    };
    Game {
        title_id: SWITCH_ID.to_string(),
        rom_path: Some("/roms/switch/sample.zip".to_string()),
        rom_file_name: Some("sample.zip".to_string()),
        repo: Some(repo.clone()),
        platform_repos: vec![
            PlatformRepoAssignment {
                status: PlatformRepoStatus::Found,
                repo: Some(repo),
                ..PlatformRepoAssignment::without_project(TargetOs::Windows)
            },
            PlatformRepoAssignment {
                search_pending: true,
                ..PlatformRepoAssignment::without_project(TargetOs::Linux)
            },
        ],
        candidates: vec![candidate],
        improvements: vec!["60 FPS".to_string()],
        update_summary: Some("Windows: project".to_string()),
        error_diagnosis: Some("It failed".to_string()),
        last_search_at: Some(Utc::now().to_rfc3339()),
        ..sample_game("game")
    }
}

fn windows_build() -> BuildArtifact {
    BuildArtifact {
        id: "build".to_string(),
        game_id: "game".to_string(),
        target_os: TargetOs::Windows,
        gpu_vendor: None,
        version: "v0.9.0".to_string(),
        commit_hash: "0000000".to_string(),
        file_name: "sample-win.zip".to_string(),
        file_path: "/builds/sample-win.zip".to_string(),
        size_bytes: 10,
        sha256: "0".repeat(64),
        is_current: true,
        encrypted: false,
        repo_name: Some("owner/project".to_string()),
        repo_url: Some(PROJECT.to_string()),
        created_at: Utc::now().to_rfc3339(),
    }
}

#[tokio::test]
async fn a_new_console_clears_the_projects_and_keeps_the_builds() {
    let mut game = game_with_projects();
    game.status = GameStatus::UpdateAvailable;
    game.has_build = true;
    game.os_ready.windows = true;
    game.builds = vec![windows_build()];
    let lab = Lab::new(game).await;
    let before = lab.stored().await;
    assert!(before.candidates[0].is_only_refused());
    assert_eq!(before.platforms_pending_search(), [TargetOs::Linux]);

    let game = lab.moved_to("switch2").await;
    assert!(!game.has_any_project() && game.candidates.is_empty());
    assert!(game.platforms_pending_search().is_empty());
    assert!(game.strategy.is_none() && game.improvements.is_empty());
    assert_eq!((&game.update_summary, &game.error_diagnosis, &game.last_search_at), (&None, &None, &None));

    assert_eq!((game.status, game.progress), (GameStatus::Ready, 100));
    assert!(game.has_build && game.os_ready.windows);
    assert_eq!(game.builds.len(), 1);
    assert_eq!(game.title_id, SWITCH_ID);
    assert_eq!(game.rom_path.as_deref(), Some("/roms/switch/sample.zip"));
    assert!(has_line(&game, "info", "from Nintendo Switch to Nintendo Switch 2"));

    // The refused project can be found again, because it can be for this console
    let (status, _) = lab.send(Method::POST, &format!("{GAME}/search"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..200 {
        if !lab.stored().await.status.is_working() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let game = lab.stored().await;
    assert!(game.has_any_project() && !game.status.is_working(), "{:?}", game.status);
}

#[tokio::test]
async fn a_game_without_builds_is_as_if_it_was_never_searched() {
    for status in [GameStatus::Failed, GameStatus::NoProjectFound, GameStatus::Uncompiled] {
        let lab = Lab::new(Game { status, ..game_with_projects() }).await;
        let game = lab.moved_to("switch2").await;
        assert_eq!((game.status, game.progress), (GameStatus::Uncompiled, 0), "{status:?}");
        assert_eq!((game.phase_index, &game.progress_label), (0, &None), "{status:?}");
    }
}

#[tokio::test]
async fn the_console_does_not_change_while_the_game_is_busy() {
    use GameStatus::{Preparing, Queued, Recompiling, Searching};
    for status in [Searching, Preparing, Queued, Recompiling] {
        let lab = Lab::new(Game { status, ..game_with_projects() }).await;
        let (code, body) = lab.patch(json!({ "console_id": "switch2", "title": "New" })).await;
        assert_eq!((code, body["code"].as_str()), (StatusCode::CONFLICT, Some("game_busy")));
        let game = lab.stored().await;
        assert_eq!((game.console_id, game.title.as_str()), (ConsoleId::Switch, "Sample Game"));
        assert!(game.has_any_project());

        // The form can send the console that the game already has
        let (code, _) = lab.patch(json!({ "console_id": "switch", "title": "New" })).await;
        assert_eq!(code, StatusCode::OK);
        let game = lab.stored().await;
        assert_eq!((game.status, game.title.as_str()), (status, "New"));
        assert!(game.has_any_project());
    }
}

#[tokio::test]
async fn invalid_changes_save_nothing() {
    let lab = Lab::new(game_with_projects()).await;
    for (body, code) in [
        (json!({ "console_id": "n64" }), "console_not_enabled"),
        (json!({ "console_id": "switch2", "selected_candidate_url": PROJECT }), "invalid_request"),
        (json!({ "console_id": "switch2", "title": " " }), "game_title_empty"),
    ] {
        let (status, reply) = lab.patch(body).await;
        assert_eq!((status, reply["code"].as_str()), (StatusCode::BAD_REQUEST, Some(code)));
    }
    let game = lab.stored().await;
    assert_eq!(game.console_id, ConsoleId::Switch);
    assert!(game.has_any_project());
}

#[tokio::test]
async fn a_made_up_title_id_follows_the_console_and_a_real_one_gets_a_warning() {
    let made_up = |console| {
        let adapter = ConsoleRegistry::new_default().get(console).unwrap();
        adapter.made_up_title_id("sample.zip").unwrap()
    };
    let mut game = game_with_projects();
    game.console_id = ConsoleId::Switch2;
    game.title_id = made_up(ConsoleId::Switch2);
    let game = Lab::new(game).await.moved_to("switch").await;
    assert_eq!(game.title_id, made_up(ConsoleId::Switch));
    assert!(!has_line(&game, "warn", ""), "{:?}", game.logs);

    let mut game = game_with_projects();
    game.console_id = ConsoleId::Switch2;
    game.title_id = SWITCH2_ID.to_string();
    let game = Lab::new(game).await.moved_to("switch").await;
    assert_eq!(game.title_id, SWITCH2_ID);
    assert!(has_line(&game, "warn", "looks like a Nintendo Switch 2 dump"));
}

#[tokio::test]
async fn a_refresh_of_the_projects_does_not_bring_back_the_ones_of_the_other_console() {
    let lab = Lab::new(game_with_projects()).await;
    let gate = Arc::new(Semaphore::new(0));
    *lab.games.next_update_gate.lock().unwrap() = Some(gate.clone());
    let service = lab.state.discovery_service.clone();
    let refresh = tokio::spawn(async move { service.refresh_project_metadata("game").await });
    while lab.games.next_update_gate.lock().unwrap().is_some() {
        tokio::task::yield_now().await;
    }

    lab.moved_to("switch2").await;
    gate.add_permits(1);
    refresh.await.unwrap().unwrap();
    assert!(!lab.stored().await.has_any_project());
}

#[tokio::test]
async fn an_mcp_client_can_change_the_console() {
    let lab = Lab::new(game_with_projects()).await;
    let call = |console: Value| {
        let arguments = json!({ "id": "game", "console_id": console });
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "update_game", "arguments": arguments },
        });
        lab.send(Method::POST, "/api/v1/mcp", body)
    };
    for invalid in [json!("unknown"), json!(2), json!("n64")] {
        let (_, reply) = call(invalid.clone()).await;
        assert_eq!(reply["result"]["isError"], true, "{invalid}: {reply}");
    }
    assert_eq!(lab.stored().await.console_id, ConsoleId::Switch);

    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let (_, reply) = lab.send(Method::POST, "/api/v1/mcp", body).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let tool = tools.iter().find(|tool| tool["name"] == "update_game").unwrap();
    let offered = &tool["inputSchema"]["properties"]["console_id"]["enum"];
    assert_eq!(offered, &json!(["switch", "switch2"]));

    let (_, reply) = call(json!("switch2")).await;
    assert_eq!(reply["result"]["structuredContent"]["console_id"], "switch2", "{reply}");
    assert!(!lab.stored().await.has_any_project());
}
