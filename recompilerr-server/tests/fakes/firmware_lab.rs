//! A server that gets the firmware and the keys of a console.

use std::io::{Cursor, Write};
use std::path::PathBuf;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::data::model::game_status::GameStatus;
use serde_json::{json, Value};
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::space_lab::SpaceLab;

pub const FIRMWARE: &str = "/api/v1/consoles/switch/firmware";
const BOUNDARY: &str = "sample-boundary";

pub fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, content) in files {
        zip.start_file(*name, stored).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub struct FirmwareLab {
    pub lab: SpaceLab,
    pub token: String,
}

impl FirmwareLab {
    pub async fn new(total_bytes: u64) -> Self {
        let lab = SpaceLab::new(total_bytes).await;
        lab.state.scheduler.start_background_loops();
        let mut server = Self { lab, token: String::new() };
        let admin = json!({ "username": "admin", "password": "SamplePassword123!" });
        server.token = server.json("/api/v1/auth/setup", admin).await["token"]
            .as_str()
            .unwrap()
            .to_string();
        server
    }

    pub async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = build_router(self.lab.state.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    pub async fn json(&self, uri: &str, body: Value) -> Value {
        let request = self.request(Method::POST, uri).header("content-type", "application/json");
        self.send(request.body(Body::from(body.to_string())).unwrap()).await.1
    }

    pub fn request(&self, method: Method, uri: &str) -> axum::http::request::Builder {
        let auth = format!("Bearer {}", self.token);
        Request::builder().method(method).uri(uri).header("authorization", auth)
    }

    /// `announced` is the value of `Content-Length`.
    pub async fn upload(&self, file: &[u8], announced: Option<u64>) -> (StatusCode, Value) {
        self.upload_to(FIRMWARE, "a.zip", file, announced).await
    }

    pub async fn upload_keys(&self, name: &str, text: &str) -> (StatusCode, Value) {
        self.upload_to("/api/v1/consoles/switch/keys", name, text.as_bytes(), None).await
    }

    async fn upload_to(
        &self,
        uri: &str,
        name: &str,
        file: &[u8],
        announced: Option<u64>,
    ) -> (StatusCode, Value) {
        let start = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\r\n"
        );
        let body = [start.as_bytes(), file, format!("\r\n--{BOUNDARY}--\r\n").as_bytes()].concat();
        let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
        let mut request =
            self.request(Method::POST, uri).header("content-type", content_type);
        if let Some(bytes) = announced {
            request = request.header("content-length", bytes);
        }
        self.send(request.body(Body::from(body)).unwrap()).await
    }

    pub async fn console(&self) -> Value {
        let request = self.request(Method::GET, "/api/v1/consoles").body(Body::empty()).unwrap();
        self.send(request).await.1[0].clone()
    }

    pub fn files(&self) -> Vec<PathBuf> {
        let dir = self.lab.state.config.firmware_dir().join("switch");
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|file| file.path()).collect()
    }

    /// Starts the build of a game and lets it end.
    pub async fn build(&self, id: &str) {
        self.lab.add_game(id).await;
        self.lab.runner.permits.add_permits(1);
        self.lab.enqueue(id).await;
        self.lab.wait_until(id, |game| {
            matches!(game.status, GameStatus::Ready | GameStatus::Failed)
        })
        .await;
    }
}
