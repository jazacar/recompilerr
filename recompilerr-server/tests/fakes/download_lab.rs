use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use http_body_util::BodyExt;
use recompilerr_server::api::downloads::download_links::DownloadLinks;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::di::app_state::AppState;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::fakes::fake_clock::FakeClock;
use crate::fakes::sample_game::sample_game;

const PASSWORD: &str = "SamplePassword123!";
pub const LOG_ID: &str = "20260101T100000000Z";
pub const LOG: &str = "/api/v1/games/game/build-logs/20260101T100000000Z";

pub struct DownloadLab {
    pub app: Router,
    pub state: AppState,
    pub clock: Arc<FakeClock>,
    pub admin: String,
    pub player: String,
    tmp: TempDir,
}

impl DownloadLab {
    /// With an administrator, a user called `player`, and two games with a Windows and a Linux build.
    /// The content of each build is its ID.
    pub async fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
        let clock = Arc::new(FakeClock::new());
        let mut state = AppState::from_config(config).await.unwrap();
        state.download_links = Arc::new(DownloadLinks::new(clock.clone()));
        for game_id in ["game", "other"] {
            state.game_repo.upsert(&sample_game(game_id)).await.unwrap();
            for target_os in [TargetOs::Windows, TargetOs::Linux] {
                let id = format!("{}-{}", game_id, target_os.as_str());
                let file = tmp.path().join(&id);
                std::fs::write(&file, &id).unwrap();
                let build = BuildArtifact {
                    file_name: format!("{}.zip", id),
                    size_bytes: id.len() as u64,
                    id,
                    game_id: game_id.to_string(),
                    version: "v1.0.0".to_string(),
                    commit_hash: "abc1234".to_string(),
                    target_os,
                    gpu_vendor: None,
                    file_path: file.to_string_lossy().into_owned(),
                    sha256: "00".to_string(),
                    is_current: true,
                    encrypted: false,
                    created_at: "2026-01-01T10:00:00Z".to_string(),
                    repo_name: None,
                    repo_url: None,
                };
                state.artifact_repo.insert_and_mark_current(&build).await.unwrap();
            }
        }
        let log = state.config.data_dir.join("logs/builds/game").join(LOG_ID);
        std::fs::create_dir_all(&log).unwrap();
        std::fs::write(log.join("1-start.log"), "sample log").unwrap();

        let mut server = Self {
            app: build_router(state.clone()),
            state,
            clock,
            admin: String::new(),
            player: String::new(),
            tmp,
        };
        let account = json!({ "username": "admin", "password": PASSWORD });
        server.admin = server.json(Method::POST, "/api/v1/auth/setup", "", account).await["token"].as_str().unwrap().into();
        let account = json!({ "username": "player", "display_name": "Player", "password": PASSWORD, "role": "USER" });
        server.json(Method::POST, "/api/v1/users", &server.admin, account.clone()).await;
        server.player = server.json(Method::POST, "/api/v1/auth/login", "", account).await["token"].as_str().unwrap().into();
        server
    }

    pub async fn send(&self, method: Method, uri: &str, token: &str, body: Value) -> (StatusCode, HeaderMap, String) {
        let mut request = Request::builder().method(method).uri(uri).header("content-type", "application/json");
        if !token.is_empty() {
            request = request.header("authorization", format!("Bearer {}", token));
        }
        let response = self.app.clone().oneshot(request.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.unwrap().to_bytes();
        (parts.status, parts.headers, String::from_utf8(bytes.to_vec()).unwrap())
    }

    pub async fn json(&self, method: Method, uri: &str, token: &str, body: Value) -> Value {
        let (status, _, text) = self.send(method, uri, token, body).await;
        assert!(status.is_success(), "{}: {}", uri, text);
        serde_json::from_str(&text).unwrap()
    }

    pub async fn link(&self, uri: &str, token: &str) -> String {
        self.json(Method::POST, uri, token, Value::Null).await["url"].as_str().unwrap().to_string()
    }

    /// Opens an address without a session, as the browser does.
    pub async fn open(&self, uri: &str) -> (StatusCode, String) {
        let (status, _, text) = self.send(Method::GET, uri, "", Value::Null).await;
        (status, text)
    }

    pub async fn assert_refused(&self, uri: &str) {
        let (status, text) = self.open(uri).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}: {}", uri, text);
        assert!(text.contains("\"download_link_invalid\""), "{}", text);
    }

    /// The file of a build of the lab.
    pub fn file_of(&self, build: &str) -> PathBuf {
        self.tmp.path().join(build)
    }

    /// Asks for a file without a session, as the browser does.
    pub async fn get(&self, uri: &str, headers: &[(&'static str, &str)]) -> Response {
        self.ask(Method::GET, uri, headers).await
    }

    pub async fn ask(&self, method: Method, uri: &str, headers: &[(&'static str, &str)]) -> Response {
        let mut request = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
    }
}
