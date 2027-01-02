//! Exports of builds to the WebDAV storage: a copy inside the server when it is possible, exports that
//! go on without their request, and what a failure, a deletion or a restart leaves.

#[allow(dead_code)]
mod fakes;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::cloud_export::CloudExport;
use recompilerr_server::data::model::cloud_export_result::CloudExportResult;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::storage::cloud_exports::{CloudExports, ExportRun, ExportStart, KEPT_EXPORTS};
use serde_json::{json, Value};
use tokio::runtime::Runtime;
use uuid::Uuid;

use fakes::fake_webdav_server::{FakeWebdavServer, Fault, Flavor};
use fakes::sample_rom::{opens, sample_rom};
use fakes::webdav_lab::{path_of, wait_until, WebdavLab, ZIP_PASSWORD};

const GAME: &str = "sample";
const EXPORT: &str = "/api/v1/games/sample/export-cloud";
const FOREVER: Fault = Fault::AnswerLate(Duration::from_secs(600));

fn late(millis: u64) -> Fault {
    Fault::AnswerLate(Duration::from_millis(millis))
}

/// A game in WebDAV with a build for one platform.
async fn new_build(server: &FakeWebdavServer) -> WebdavLab {
    build_in(WebdavLab::with_storage(server).await).await
}

async fn build_in(lab: WebdavLab) -> WebdavLab {
    lab.show(json!({ "target_os": { "windows": true, "linux": false, "steamdeck": false, "macos": false } }))
        .await;
    lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
    lab.state.scheduler.execute_build_job(GAME.to_string()).await;
    assert_eq!(lab.game(GAME).await.status, GameStatus::Ready);
    lab
}

async fn stored_build(lab: &WebdavLab) -> BuildArtifact {
    lab.state.artifact_repo.list_by_game(GAME).await.unwrap().remove(0)
}

async fn export(lab: &WebdavLab) -> (StatusCode, Value) {
    lab.send(Method::POST, EXPORT, Value::Null).await
}

async fn export_well(lab: &WebdavLab) -> Value {
    lab.post(EXPORT, Value::Null).await
}

async fn refused_export(lab: &WebdavLab) -> String {
    let (status, error) = export(lab).await;
    assert!(!status.is_success(), "{error}");
    error["code"].as_str().unwrap().to_string()
}

async fn exports_of(lab: &WebdavLab, token: &str) -> Vec<Value> {
    let (status, exports) = lab.send_as(token, Method::GET, "/api/v1/cloud/exports", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{exports}");
    exports.as_array().unwrap().clone()
}

/// The path in the account of an exported file.
fn exported(result: &Value) -> String {
    path_of(&format!("cloud://webdav/{}", result["file_id"].as_str().unwrap()))
}

fn count(requests: &[String], method: &str) -> usize {
    requests.iter().filter(|request| request.starts_with(&format!("{method} "))).count()
}

async fn wait_for_request(server: &FakeWebdavServer, method: &str) {
    let mut requests = Vec::new();
    wait_until(method, async || {
        requests.extend(server.take_requests());
        count(&requests, method) > 0
    })
    .await;
}

/// Everything in the folder for exports, also the folders.
fn downloads(server: &FakeWebdavServer) -> Vec<String> {
    let mut paths = server.paths();
    paths.retain(|path| path.starts_with("Recompilerr/downloads/"));
    paths
}

async fn assert_nothing_left(lab: &WebdavLab, server: &FakeWebdavServer) {
    assert_eq!(downloads(server), [""; 0]);
    assert_eq!(server.stored_files().len(), 2, "only the ROM and the build");
    assert_eq!((lab.waiting_files().await, lab.local_uploads()), (vec![], 0));
}

// Copy, or download and upload

#[tokio::test]
async fn test_an_export_is_a_copy_inside_the_server() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let lab = new_build(&server).await;
        let build = stored_build(&lab).await;
        let package = server.read(&path_of(&build.file_path)).unwrap();
        // A copy has no limit of size
        server.set_upload_limit(Some(100));
        server.take_requests();
        // Any user can export, as with Google Drive
        let (status, result) = lab.send_as(&lab.user, Method::POST, EXPORT, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let requests = server.take_requests();
        assert_eq!((count(&requests, "COPY"), count(&requests, "PUT"), count(&requests, "MOVE")), (1, 0, 1));
        assert!(!requests.contains(&format!("GET {}", path_of(&build.file_path))), "{requests:?}");

        let path = exported(&result);
        assert!(path.starts_with("Recompilerr/downloads/") && path.ends_with(&format!("/{}", build.file_name)));
        assert!(server.read(&path).unwrap() == package);
        assert!(server.read(&path_of(&build.file_path)).unwrap() == package);
        for (key, value) in [
            ("provider_id", json!("webdav")),
            ("file_name", json!(build.file_name)),
            ("web_view_link", Value::Null),
            ("size_bytes", json!(package.len())),
            ("encrypted_aes256", json!(false)),
        ] {
            assert_eq!(result[key], value, "{key}");
        }
        assert_eq!((lab.waiting_files().await, lab.local_uploads()), (vec![], 0));

        // Another request is another file, and it does not touch the first one
        let second = exported(&export_well(&lab).await);
        assert_ne!(second, path);
        assert!(server.read(&path).unwrap() == package && server.read(&second).unwrap() == package);
        assert_eq!(server.trash(), [""; 0]);
    }
}

/// It never takes the password away, and it only downloads a build to add it.
#[tokio::test]
async fn test_the_encryption_of_an_export() {
    for (build_has_it, encrypt_files, is_copy) in
        [(false, false, true), (false, true, false), (true, true, true), (true, false, true)]
    {
        let case = format!("{build_has_it} {encrypt_files}");
        let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
        let lab = WebdavLab::with_storage(&server).await;
        lab.set_encryption(build_has_it).await;
        let lab = build_in(lab).await;
        assert_eq!(stored_build(&lab).await.encrypted, build_has_it);
        lab.show(json!({ "cloud_encrypt_files": encrypt_files })).await;
        server.take_requests();
        let result = export_well(&lab).await;
        let requests = server.take_requests();
        assert_eq!(count(&requests, "COPY"), usize::from(is_copy), "{case}: {requests:?}");
        assert_eq!(count(&requests, "PUT"), usize::from(!is_copy), "{case}: {requests:?}");
        let file = server.read(&exported(&result)).unwrap();
        let is_encrypted = build_has_it || encrypt_files;
        assert_eq!(result["encrypted_aes256"], is_encrypted, "{case}");
        assert_eq!(result["size_bytes"], file.len(), "{case}");
        assert_eq!(opens(&file, None), !is_encrypted, "{case}");
        assert!(opens(&file, is_encrypted.then_some(ZIP_PASSWORD)), "{case}");
        let step = if is_copy { "copying" } else { "uploading" };
        assert_eq!(exports_of(&lab, &lab.admin).await[0]["step"], step, "{case}");
        assert_eq!((lab.waiting_files().await, lab.local_uploads()), (vec![], 0));
    }
}

#[tokio::test]
async fn test_a_server_that_does_not_copy_gets_an_upload() {
    let server = FakeWebdavServer::start(Flavor::ModDav).await;
    let lab = new_build(&server).await;
    server.always_refuse("COPY", 405);
    let path = exported(&export_well(&lab).await);
    let build = path_of(&stored_build(&lab).await.file_path);
    assert!(server.read(&path) == server.read(&build));
    // Nor the folder of the attempt to copy it
    assert_eq!(downloads(&server).len(), 2, "{:?}", downloads(&server));
    assert_eq!((lab.waiting_files().await, lab.local_uploads()), (vec![], 0));
}

/// As in Google Drive, only a game of the cloud can have one, from an earlier version.
#[tokio::test]
async fn test_a_local_build_is_uploaded() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_build(&server).await;
    let local = lab.state.config.builds_dir.join("local.zip");
    let package = server.read(&path_of(&stored_build(&lab).await.file_path)).unwrap();
    std::fs::create_dir_all(&lab.state.config.builds_dir).unwrap();
    std::fs::write(&local, &package).unwrap();
    let query = sqlx::query("UPDATE build_artifacts SET file_path = ?").bind(local.to_str().unwrap());
    query.execute(&lab.pool).await.unwrap();

    let plain = export_well(&lab).await;
    assert!(server.read(&exported(&plain)).unwrap() == package);
    assert_eq!(plain["encrypted_aes256"], false);
    lab.set_encryption(true).await;
    let encrypted = export_well(&lab).await;
    let file = server.read(&exported(&encrypted)).unwrap();
    assert!(!opens(&file, None) && opens(&file, Some(ZIP_PASSWORD)));
    assert_eq!(encrypted["encrypted_aes256"], true);
    assert!(std::fs::read(&local).unwrap() == package);
    assert_eq!((lab.waiting_files().await, lab.local_uploads()), (vec![], 0));

    std::fs::remove_file(&local).unwrap();
    assert_eq!(refused_export(&lab).await, "build_file_missing");
}

// Errors

#[tokio::test]
async fn test_an_export_that_fails_leaves_nothing() {
    for (encrypts, method, fault, code) in [
        (false, "COPY", Fault::Refuse(507), "cloud_storage_full"),
        (false, "COPY", Fault::Refuse(423), "cloud_file_locked"),
        (false, "MOVE", Fault::Refuse(403), "cloud_permission_denied"),
        (true, "PUT", Fault::Refuse(413), "cloud_file_too_large"),
        (true, "PUT", Fault::Truncate(10), "cloud_provider_error"),
        (true, "MOVE", Fault::Refuse(507), "cloud_storage_full"),
    ] {
        let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
        let lab = new_build(&server).await;
        lab.set_encryption(encrypts).await;
        server.fail_next(method, fault);
        assert_eq!(refused_export(&lab).await, code, "{method}");
        assert_nothing_left(&lab, &server).await;
        let last = &exports_of(&lab, &lab.admin).await[0];
        assert_eq!((&last["status"], &last["error"]["code"]), (&json!("failed"), &json!(code)));
        // Its error is not kept for the next request
        export_well(&lab).await;
    }
}

#[tokio::test]
async fn test_a_build_that_is_not_there_is_not_exported() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_build(&server).await;
    let build = stored_build(&lab).await;
    let (status, error) = lab.send(Method::POST, EXPORT, json!({ "artifact_id": "unknown" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::NOT_FOUND, &json!("build_not_found")));
    let (status, error) = lab.send(Method::POST, EXPORT, json!({ "os": "linux" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::NOT_FOUND, &json!("build_not_found")));

    server.remove(&path_of(&build.file_path));
    assert_eq!(refused_export(&lab).await, "cloud_file_not_found");
    for other in ["cloud://google_drive/build", &format!("cloud://webdav/{}/builds/a/b/c.zip", Uuid::new_v4())] {
        let query = sqlx::query("UPDATE build_artifacts SET file_path = ?").bind(other);
        query.execute(&lab.pool).await.unwrap();
        assert_eq!(refused_export(&lab).await, "build_in_other_cloud", "{other}");
    }
    assert_eq!(downloads(&server), [""; 0]);
}

/// A disk that is not mounted is not a deleted build.
#[tokio::test]
async fn test_an_export_to_a_storage_that_is_not_mounted() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_build(&server).await;
    server.unmount();
    assert_eq!(refused_export(&lab).await, "cloud_storage_id_missing");
}

/// If it stayed as one to delete, the next start would delete a file that the user already has.
#[tokio::test]
async fn test_an_export_that_cannot_be_kept_is_an_error() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_build(&server).await;
    let locked = "CREATE TRIGGER locked BEFORE DELETE ON cloud_deletions \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(locked).execute(&lab.pool).await.unwrap();
    refused_export(&lab).await;
    assert_eq!(downloads(&server), [""; 0]);
    assert_eq!(lab.waiting_files().await.len(), 1);
}

// Exports that take long

#[tokio::test]
async fn test_a_long_export_goes_on_after_its_answer() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = build_in(WebdavLab::with_storage_and_wait(&server, Duration::from_millis(400)).await).await;
    server.take_requests();
    server.fail_next("COPY", late(1000));
    let (status, error) = export(&lab).await;
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("cloud_export_running")), "{error}");
    let running = &exports_of(&lab, &lab.admin).await[0];
    assert_eq!(error["params"]["export_id"], running["id"]);
    assert_eq!((&running["status"], &running["step"]), (&json!("running"), &json!("copying")));
    assert_eq!((&running["result"], &running["finished_at"]), (&Value::Null, &Value::Null));

    // The same request joins it, and gets its result once
    let result = loop {
        let (status, answer) = export(&lab).await;
        if status == StatusCode::OK {
            break answer;
        }
        assert_eq!(answer["params"]["export_id"], running["id"]);
    };
    assert_eq!(count(&server.take_requests(), "COPY"), 1);
    assert!(server.read(&exported(&result)).is_some());
    let ended = exports_of(&lab, &lab.admin).await;
    assert_eq!((ended.len(), &ended[0]["result"], &ended[0]["status"]), (1, &result, &json!("completed")));
    assert_ne!(exported(&export_well(&lab).await), exported(&result));
}

/// A proxy or a browser can close the request, and then the user tries again.
#[tokio::test]
async fn test_a_closed_request_does_not_stop_or_repeat_the_export() {
    for ends_before_the_repetition in [false, true] {
        let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
        let lab = new_build(&server).await;
        server.take_requests();
        server.fail_next("COPY", late(500));
        tokio::select! {
            (_, answer) = export(&lab) => panic!("{answer}"),
            () = wait_for_request(&server, "COPY") => {}
        }
        if ends_before_the_repetition {
            wait_until("the export", async || {
                exports_of(&lab, &lab.admin).await[0]["status"] == "completed"
            })
            .await;
            // Its result is only for the user who asked for it
            let (_, other) = lab.send_as(&lab.user, Method::POST, EXPORT, Value::Null).await;
            assert_ne!(other["file_id"], exports_of(&lab, &lab.admin).await[1]["result"]["file_id"]);
            server.take_requests();
        }
        let result = export_well(&lab).await;
        assert_eq!(count(&server.take_requests(), "COPY"), 0);
        assert!(server.read(&exported(&result)).is_some());
    }
}

#[tokio::test]
async fn test_a_client_can_ask_not_to_wait_and_only_sees_its_exports() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_build(&server).await;
    server.fail_next("COPY", late(300));
    let body = json!({ "background": true });
    let (status, started) = lab.send_as(&lab.user, Method::POST, EXPORT, body.clone()).await;
    assert_eq!((status, &started["status"]), (StatusCode::ACCEPTED, &json!("running")), "{started}");
    assert_eq!((&started["game_id"], &started["error"]), (&json!(GAME), &Value::Null));
    assert_eq!(started["artifact_id"], stored_build(&lab).await.id);
    let (_, again) = lab.send_as(&lab.user, Method::POST, EXPORT, body.clone()).await;
    assert_eq!(again["id"], started["id"]);
    wait_until("the export", async || exports_of(&lab, &lab.user).await[0]["status"] == "completed").await;

    // The client looks for the result in the list, so the same request is a new export
    let (_, second) = lab.send(Method::POST, EXPORT, body).await;
    assert_ne!(second["id"], started["id"]);
    let ids = |exports: Vec<Value>| exports.iter().map(|export| export["id"].clone()).collect::<Vec<_>>();
    assert_eq!(ids(exports_of(&lab, &lab.user).await), [started["id"].clone()]);
    assert_eq!(ids(exports_of(&lab, &lab.admin).await), [second["id"].clone(), started["id"].clone()]);
    wait_until("the second", async || exports_of(&lab, &lab.admin).await[0]["status"] == "completed").await;
    // Its task can need a moment more to let the storage change
    wait_until("the change of storage", async || {
        lab.save(json!({ "cloud_storage_backend": "local" })).await.0 == StatusCode::OK
    })
    .await;
    assert_eq!(exports_of(&lab, &lab.admin).await, [Value::Null; 0]);
}

#[tokio::test]
async fn test_the_storage_and_the_password_wait_for_an_export() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_build(&server).await;
    lab.set_encryption(true).await;
    server.take_requests();
    server.fail_next("PUT", late(500));
    let meanwhile = async {
        wait_for_request(&server, "PUT").await;
        for change in [json!({ "cloud_storage_backend": "local" }), json!({ "cloud_zip_password": "Another-Zip99!" })] {
            let (status, error) = lab.save(change).await;
            assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
        }
    };
    let (result, ()) = tokio::join!(export_well(&lab), meanwhile);
    assert!(opens(&server.read(&exported(&result)).unwrap(), Some(ZIP_PASSWORD)));
}

// Deletions and restarts

#[tokio::test]
async fn test_an_export_stays_after_its_game_is_deleted() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_build(&server).await;
    let path = exported(&export_well(&lab).await);
    lab.delete_game(GAME).await;
    wait_until("the deletions", async || lab.waiting_files().await.is_empty()).await;
    assert_eq!(server.stored_files(), [path]);
    let (status, error) = export(&lab).await;
    assert_eq!((status, &error["code"]), (StatusCode::NOT_FOUND, &json!("game_not_found")));
}

#[tokio::test]
async fn test_a_build_that_is_deleted_during_its_export() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_build(&server).await;
    let build = path_of(&stored_build(&lab).await.file_path);
    server.take_requests();
    server.fail_next("COPY", late(500));
    let deletion = async {
        wait_for_request(&server, "COPY").await;
        server.remove(&build);
    };
    let (code, ()) = tokio::join!(refused_export(&lab), deletion);
    assert!(code.starts_with("cloud_"), "{code}");
    assert_eq!(downloads(&server), [""; 0]);
    assert_eq!((server.stored_files().len(), lab.waiting_files().await.len()), (1, 0));
}

/// It can stop during the copy, before the file has its name, and during an upload.
#[test]
fn test_a_restart_during_an_export_leaves_nothing() {
    let outside = Runtime::new().unwrap();
    for (encrypts, method, fault) in
        [(false, "COPY", FOREVER), (false, "MOVE", FOREVER), (true, "PUT", Fault::Freeze(100)), (true, "MOVE", FOREVER)]
    {
        let server = outside.block_on(FakeWebdavServer::start(Flavor::Nextcloud));
        let first_run = Runtime::new().unwrap();
        let (mut lab, kept) = first_run.block_on(async {
            let lab = new_build(&server).await;
            // One that ended is not one to delete
            let kept = exported(&export_well(&lab).await);
            lab.set_encryption(encrypts).await;
            server.take_requests();
            server.fail_next(method, fault);
            tokio::select! {
                (_, answer) = export(&lab) => panic!("{method}: {answer}"),
                () = wait_for_request(&server, method) => {}
            }
            assert_eq!(lab.waiting_files().await.len(), 1);
            (lab, kept)
        });
        first_run.shutdown_background();
        outside.block_on(async {
            lab.restart_after_a_crash().await;
            assert_eq!(exports_of(&lab, &lab.admin).await, [Value::Null; 0]);
            lab.first_round().await;
            lab.round(13 * 60).await;
            assert_eq!(lab.waiting_files().await, [""; 0]);
            assert_eq!(downloads(&server).len(), 2, "{method}: {:?}", downloads(&server));
            assert!(server.read(&kept).is_some());
            assert_eq!(server.stored_files().len(), 3);
            export_well(&lab).await;
        });
    }
}

// The list

#[test]
fn test_only_the_last_exports_are_kept() {
    let exports = CloudExports::default();
    let storage_id = Uuid::new_v4();
    let start = |n: usize| -> Option<ExportRun> {
        let build = BuildArtifact { id: n.to_string(), ..sample_build() };
        match exports.start(CloudExport::new(storage_id, &build, false, "user".to_string())) {
            ExportStart::New(run) => Some(run),
            ExportStart::Known(_) => None,
        }
    };
    let running = start(0).unwrap();
    for n in 1..=KEPT_EXPORTS + 5 {
        start(n).unwrap().finish(Ok(sample_result()));
    }
    let kept = exports.list(storage_id, None);
    assert_eq!(kept.len(), KEPT_EXPORTS + 1);
    assert_eq!(kept[0].artifact_id, (KEPT_EXPORTS + 5).to_string());
    assert_eq!(kept[KEPT_EXPORTS].artifact_id, "0", "one that is running is always there");
    assert!(start(0).is_none());
    running.finish(Ok(sample_result()));
    assert_eq!(exports.list(Uuid::new_v4(), None), []);
    assert_eq!(exports.list(storage_id, Some("other")), []);
}

fn sample_result() -> CloudExportResult {
    CloudExportResult {
        provider_id: CloudProviderId::Webdav,
        file_id: "file".to_string(),
        file_name: "sample.zip".to_string(),
        web_view_link: None,
        size_bytes: 3,
        encrypted_aes256: false,
    }
}

fn sample_build() -> BuildArtifact {
    BuildArtifact {
        id: String::new(),
        game_id: GAME.to_string(),
        version: "v1.0.0".to_string(),
        commit_hash: "abc1234".to_string(),
        target_os: TargetOs::Windows,
        gpu_vendor: None,
        file_name: "sample.zip".to_string(),
        file_path: String::new(),
        size_bytes: 3,
        sha256: "sample".to_string(),
        is_current: true,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        encrypted: false,
        repo_name: None,
        repo_url: None,
    }
}
