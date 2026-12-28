//! Uploads, imports and settings on a disk with little space, through the API.

#[allow(dead_code)]
mod fakes;

use std::collections::HashSet;
use std::io::{Cursor, Write};
use std::time::Instant;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use recompilerr_server::api::handlers::upload_handler::reap_uploads;
use recompilerr_server::api::router::build_router;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::upload_session::UPLOAD_IDLE_LIMIT;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::engine::space::disk_place::DiskPlace;
use recompilerr_server::engine::space::disk_reservation::DiskReservation;
use recompilerr_server::engine::space::place_bytes::PlaceBytes;
use recompilerr_server::engine::space::space_holder::SpaceHolder;
use recompilerr_server::engine::space::space_plan::SpacePlan;
use recompilerr_server::engine::space::space_request::{BuildDetails, SpaceRequest};
use serde_json::{json, Value};
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use fakes::space_lab::{SpaceLab, GB};

const PASSWORD: &str = "SamplePassword123!";
const KB: u64 = 1024;

struct Api {
    lab: SpaceLab,
    app: Router,
    token: String,
}

impl Api {
    /// The server keeps 10 KB free, so that small files can fill the disk.
    async fn new(total_bytes: u64) -> Self {
        let lab = SpaceLab::with_config(total_bytes, |config| {
            config.min_free_bytes = 10 * KB;
        })
        .await;
        let app = build_router(lab.state.clone());
        let mut api = Self { lab, app, token: String::new() };
        let admin = json!({ "username": "admin", "password": PASSWORD });
        let (_, body) = api.send(Method::POST, "/api/v1/auth/setup", admin).await;
        api.token = body["token"].as_str().unwrap().to_string();
        api
    }

    async fn raw(&self, method: Method, uri: &str, body: Vec<u8>) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {}", self.token))
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn send(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let bytes = if body.is_null() { vec![] } else { body.to_string().into_bytes() };
        self.raw(method, uri, bytes).await
    }

    async fn create_upload(&self, total_bytes: u64) -> (StatusCode, Value) {
        let body = json!({
            "file_name": "sample.zip", "total_bytes": total_bytes, "console_id": "switch",
            "game_name": "Uploaded Game", "auto_recompile": false,
        });
        self.send(Method::POST, "/api/v1/uploads", body).await
    }

    async fn start_upload(&self, total_bytes: u64) -> String {
        let (status, session) = self.create_upload(total_bytes).await;
        assert_eq!(status, StatusCode::CREATED, "{session}");
        format!("/api/v1/uploads/{}", session["id"].as_str().unwrap())
    }

    /// The space of a build that runs.
    async fn reserve_build(&self, bytes: u64) -> DiskReservation {
        let lock = self.lab.state.space.work_locks().try_lock("a").unwrap();
        let plan = SpacePlan::single(PlaceBytes::of(DiskPlace::Work, bytes));
        let request = SpaceRequest {
            holder: SpaceHolder::Build { title: "Game a".to_string() },
            plan: plan.clone(),
            known: plan.clone(),
            build: Some(BuildDetails {
                game_id: "a",
                lock: &lock,
                place: DiskPlace::Work,
                input_bytes: 0,
                ahead: &HashSet::new(),
                plan_without_cache: plan.clone(),
                known_without_cache: plan,
            }),
        };
        self.lab.state.space.reserve(request).await.unwrap()
    }

    fn parts(&self) -> usize {
        std::fs::read_dir(self.lab.state.config.uploads_dir()).map_or(0, |files| files.count())
    }

    async fn make_uploads_idle(&self) {
        for session in self.lab.state.upload_sessions.write().await.values_mut() {
            session.last_activity -= UPLOAD_IDLE_LIMIT;
        }
        reap_uploads(&self.lab.state, Instant::now()).await;
    }
}

/// A valid ROM file of about `bytes`.
fn sample_zip(bytes: u64) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("0100000000010000/exefs/main.nso", stored).unwrap();
    zip.write_all(&vec![7; bytes as usize]).unwrap();
    zip.finish().unwrap().into_inner()
}

#[tokio::test]
async fn an_upload_cannot_use_the_space_of_a_build() {
    let api = Api::new(1000 * KB).await;
    let build = api.reserve_build(800 * KB).await;
    let (status, body) = api.create_upload(300 * KB).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{body}");
    assert_eq!(body["code"], "disk_space_reserved");
    assert!(body["error"].as_str().unwrap().contains("running work"), "{body}");
    assert!(body["params"]["missing_bytes"].is_number(), "{body}");
    assert_eq!(api.parts(), 0);

    drop(build);
    let upload = api.start_upload(300 * KB).await;
    // The same the other way round, until the upload is cancelled
    assert_eq!(api.create_upload(800 * KB).await.0, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(api.send(Method::DELETE, &upload, Value::Null).await.0, StatusCode::OK);
    api.start_upload(800 * KB).await;
}

#[tokio::test]
async fn an_upload_that_is_bigger_than_announced_cannot_use_the_space_of_a_build() {
    let api = Api::new(1000 * KB).await;
    let upload = api.start_upload(10 * KB).await;
    let build = api.reserve_build(800 * KB).await;
    let rom = sample_zip(400 * KB);
    let (status, body) = api.raw(Method::PATCH, &upload, rom.clone()).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{body}");
    drop(build);
    let (status, body) = api.raw(Method::PATCH, &upload, rom).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_upload_that_can_never_fit_says_how_much_is_missing() {
    let api = Api::new(1000 * KB).await;
    let (status, body) = api.create_upload(5000 * KB).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(body["code"], "disk_space_insufficient");
    let missing = body["params"]["missing_bytes"].as_u64().unwrap();
    assert_eq!(missing / (100 * KB), 40, "{body}");
}

#[tokio::test]
async fn an_upload_is_told_that_a_build_waits_for_the_space() {
    let api = Api::new(15 * GB).await;
    api.lab.add_game("a").await;
    api.lab.add_game("b").await;
    api.lab.state.scheduler.start_background_loops();
    // It has its space before the builds, so they do not affect it
    let rom = sample_zip(100 * KB);
    let before = api.start_upload(rom.len() as u64).await;
    api.lab.enqueue("a").await;
    api.lab.wait_until_started(1).await;
    api.lab.enqueue("b").await;
    api.lab.wait_until_waiting("b").await;

    let (status, body) = api.create_upload(GB).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{body}");
    assert_eq!(body["code"], "disk_space_reserved");
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("The build of Game b is waiting for the disk space"), "{error}");

    assert_eq!(api.raw(Method::PATCH, &before, rom).await.0, StatusCode::OK);
    let (status, body) =
        api.send(Method::POST, &format!("{before}/complete"), Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[tokio::test]
async fn an_upload_frees_its_space_when_it_ends() {
    let api = Api::new(1000 * KB).await;
    let rom = sample_zip(400 * KB);
    let upload = api.start_upload(rom.len() as u64).await;
    assert_eq!(api.raw(Method::PATCH, &upload, rom).await.0, StatusCode::OK);
    let (status, body) =
        api.send(Method::POST, &format!("{upload}/complete"), Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // The session stays for a while, but only the ROM uses the disk
    api.start_upload(500 * KB).await;
}

#[tokio::test]
async fn an_idle_upload_gives_back_what_it_has_not_used_and_can_go_on() {
    let api = Api::new(1000 * KB).await;
    let rom = sample_zip(600 * KB);
    let (first, second) = rom.split_at(200 * KB as usize);
    let upload = api.start_upload(rom.len() as u64).await;
    assert_eq!(api.raw(Method::PATCH, &upload, first.to_vec()).await.0, StatusCode::OK);
    assert_eq!(api.create_upload(600 * KB).await.0, StatusCode::INSUFFICIENT_STORAGE);

    api.make_uploads_idle().await;
    let other = api.start_upload(600 * KB).await;
    let next = format!("{upload}?offset={}", first.len());
    let (status, body) = api.raw(Method::PATCH, &next, second.to_vec()).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{body}");

    // Nothing was lost: the same chunk works when there is space
    assert_eq!(api.send(Method::DELETE, &other, Value::Null).await.0, StatusCode::OK);
    let (status, body) = api.raw(Method::PATCH, &next, second.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) =
        api.send(Method::POST, &format!("{upload}/complete"), Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[tokio::test]
async fn an_import_reserves_the_download_and_its_encrypted_copy() {
    let api = Api::new(1000 * KB).await;
    let cloud = CloudConfig {
        storage_backend: StorageBackendMode::Cloud,
        connected: true,
        client_id: Some("fake-client-id".to_string()),
        client_secret_raw: Some("fake-secret".to_string()),
        refresh_token_raw: Some("fake-refresh".to_string()),
        zip_password_raw: Some("SampleZip99!".to_string()),
        ..Default::default()
    };
    let settings = AppSettings { cloud, ..Default::default() };
    api.lab.settings.save_settings(&settings).await.unwrap();
    api.lab.drive.seed_file("rom", "rom.zip", "roms", sample_zip(300 * KB));
    let import = json!({ "file_id": "rom", "file_name": "rom.zip", "console_id": "switch",
        "game_name": "Imported Game" });

    // Enough for the file, but not for both copies
    let build = api.reserve_build(500 * KB).await;
    let (status, body) =
        api.send(Method::POST, "/api/v1/cloud/import-rom", import.clone()).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{body}");
    assert_eq!(body["code"], "disk_space_reserved");

    drop(build);
    let (status, body) = api.send(Method::POST, "/api/v1/cloud/import-rom", import).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    api.reserve_build(900 * KB).await;
}
