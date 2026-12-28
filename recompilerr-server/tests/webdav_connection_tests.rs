//! A WebDAV storage as a cloud provider: the connection test, the saved connections, what each storage
//! shows, and browsing the account.

#[allow(dead_code)]
mod fakes;

use std::future::Future;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use futures::StreamExt;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use serde_json::{json, Value};
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;

use fakes::fake_webdav_server::{FakeWebdavServer, Fault, Flavor, PASSWORD, USERNAME};
use fakes::sample_rom::sample_rom;
use fakes::webdav_lab::{first_connection, rom_of, WebdavLab};

const ID_FILE: &str = "Recompilerr/.recompilerr/storage-id";
const GOOGLE_TOKEN: &str = "sample-google-token";
const STEPS: [&str; 10] = [
    "address", "root_folder", "create_folder", "upload", "stat", "rename", "list", "read", "delete",
    "storage_id",
];

fn with(mut body: Value, changes: Value) -> Value {
    let fields = body.as_object_mut().unwrap();
    for (name, value) in changes.as_object().unwrap() {
        fields.insert(name.clone(), value.clone());
    }
    body
}

fn names(files: &[Value]) -> Vec<&str> {
    files.iter().map(|file| file["name"].as_str().unwrap()).collect()
}

fn assert_no_test_files(server: &FakeWebdavServer, case: &str) {
    let paths = server.paths();
    assert!(!paths.iter().any(|path| path.contains("recompilerr-test")), "{case}: {paths:?}");
    assert_eq!(server.trash(), [""; 0], "{case}");
}

#[tokio::test]
async fn test_connect_creates_the_storage_only_when_it_is_allowed() {
    for flavor in Flavor::ALL {
        let lab = WebdavLab::new().await;
        let server = FakeWebdavServer::start(flavor).await;
        server.write("Own files/game.zip", b"own");
        let before = server.paths();
        let request = with(first_connection(&server), json!({ "root_folder": "/Backups/Recompilerr/" }));

        let not_allowed = with(request.clone(), json!({ "create_root_folder": false }));
        let (status, error) = lab.refused(not_allowed).await;
        assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("cloud_root_folder_missing")));
        assert_eq!(error["params"], json!({ "folder": "/Backups/Recompilerr", "step": "root_folder" }));
        assert_eq!(server.paths(), before);
        assert_eq!(lab.get("/api/v1/cloud/providers").await["webdav"], Value::Null);

        let answer = lab.connect(request.clone()).await;
        assert_eq!(answer["is_new_storage"], true);
        assert_eq!(answer["steps"], json!(STEPS));
        assert_eq!(answer["insecure_http"], true);
        let takes_parts = lab.get("/api/v1/cloud/providers").await["webdav"]["uploads_in_parts"].clone();
        assert_eq!(takes_parts, flavor == Flavor::Nextcloud);
        let id_file = "Backups/Recompilerr/.recompilerr/storage-id";
        assert_eq!(server.files(), [id_file, "Own files/game.zip"]);
        assert_no_test_files(&server, "after a new storage");
        let stored_id = String::from_utf8(server.read(id_file).unwrap()).unwrap();
        let cloud = &answer["settings"]["cloud"];
        assert_eq!(cloud["active_provider"], "webdav");
        assert_eq!(cloud["connected"], true);
        assert_eq!(cloud["storage_backend"], "local", "connecting does not change the mode");
        assert_eq!(cloud["account_email"], format!("{USERNAME}@127.0.0.1"));
        assert_eq!(cloud["webdav"]["storage_id"], stored_id);
        assert_eq!(cloud["webdav"]["root_folder"], "/Backups/Recompilerr");

        let again = lab.connect(with(request, json!({ "create_root_folder": false }))).await;
        assert_eq!(again["is_new_storage"], false);
        assert_eq!(again["settings"]["cloud"]["webdav"]["storage_id"], stored_id);
        assert_no_test_files(&server, "after a known storage");

        let tested = lab.post("/api/v1/cloud/test", Value::Null).await;
        assert_eq!(tested["ok"], true, "{tested}");
        assert_eq!(tested["code"], Value::Null);
        assert_no_test_files(&server, "after a test");
    }
}

#[tokio::test]
async fn test_each_failure_of_the_connection_test_says_what_is_wrong_and_leaves_nothing() {
    type Break = fn(&FakeWebdavServer);
    let cases: &[(&str, Break, &str, &str)] = &[
        ("wrong password", |s| s.reject_everyone(), "cloud_credentials_rejected", "address"),
        ("a web page", |s| s.always_refuse("PROPFIND", 200), "cloud_url_not_webdav", "address"),
        ("no WebDAV", |s| s.always_refuse("PROPFIND", 405), "cloud_url_not_webdav", "address"),
        ("nothing", |s| s.always_refuse("PROPFIND", 404), "cloud_url_not_webdav", "address"),
        ("a redirect", |s| s.always_refuse("PROPFIND", 301), "cloud_redirect_refused", "address"),
        ("a server that is off", |s| s.always_refuse("PROPFIND", 503), "cloud_unreachable", "address"),
        ("a file as root", |s| s.write("Recompilerr", b"x"), "invalid_request", "root_folder"),
        ("read only", |s| s.always_refuse("MKCOL", 403), "cloud_permission_denied", "create_folder"),
        ("rclone, read only", |s| s.always_refuse("MKCOL", 405), "cloud_permission_denied", "create_folder"),
        ("no uploads", |s| s.always_refuse("PUT", 403), "cloud_permission_denied", "upload"),
        ("a full disk", |s| s.always_refuse("PUT", 507), "cloud_storage_full", "upload"),
        ("half a file", |s| s.fail_next("PUT", Fault::Truncate(10)), "cloud_server_unsupported", "stat"),
        ("a proxy with HTTPS", |s| s.always_refuse("MOVE", 502), "cloud_rename_failed", "rename"),
        ("no renames", |s| s.always_refuse("MOVE", 405), "cloud_rename_failed", "rename"),
        ("no changes", |s| s.always_refuse("MOVE", 403), "cloud_permission_denied", "rename"),
        ("no ranges", |s| s.disable_ranges(), "cloud_server_unsupported", "read"),
    ];
    for flavor in Flavor::ALL {
        let lab = WebdavLab::new().await;
        for (case, break_it, code, step) in cases {
            let server = FakeWebdavServer::start(flavor).await;
            break_it(&server);
            let before = server.paths();
            let (status, error) = lab.refused(first_connection(&server)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{flavor:?}, {case}: {error}");
            assert_eq!((&error["code"], &error["params"]["step"]), (&json!(code), &json!(step)), "{case}");
            assert_eq!(server.paths(), before, "{flavor:?}, {case}");
            let text = error.to_string();
            assert!(!text.contains(PASSWORD) && !text.contains("127.0.0.1"), "{case}: {text}");
            if *code == "cloud_rename_failed" {
                assert!(text.contains("Destination"), "{text}");
            }
            let cloud = &lab.get("/api/v1/settings").await["cloud"];
            assert_eq!(cloud["active_provider"], "google_drive", "{case}");
            assert_eq!(cloud["webdav"], Value::Null, "{case}");
        }
    }
}

#[tokio::test]
async fn test_an_address_without_the_user_of_nextcloud_is_not_sent() {
    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (host, _) = server.url.split_once("/remote.php").unwrap();
    for path in ["/remote.php", "/remote.php/dav/", "/remote.php/dav/files", "/cloud/remote.php/dav/files/"] {
        let request = with(first_connection(&server), json!({ "url": format!("{host}{path}") }));
        let (_, error) = lab.refused(request).await;
        assert_eq!(error["code"], "cloud_url_incomplete", "{path}");
        assert_eq!(error["params"]["step"], "address");
    }
    assert!(server.take_requests().is_empty());
}

#[tokio::test]
async fn test_the_files_of_the_test_are_deleted_after_problems() {
    // The server did not delete the folder at first
    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    server.fail_next("DELETE", Fault::Refuse(423));
    lab.connect(first_connection(&server)).await;
    assert_no_test_files(&server, "a deletion that works later");

    // Answers that are lost, but whose work is done
    server.fail_next("MOVE", Fault::LoseAnswer);
    server.fail_next("DELETE", Fault::LoseAnswer);
    lab.connect(first_connection(&server)).await;
    assert_no_test_files(&server, "answers that are lost");

    // The client goes away in the middle
    server.fail_next("MOVE", Fault::AnswerLate(Duration::from_millis(400)));
    let request = lab.try_connect(first_connection(&server));
    assert!(tokio::time::timeout(Duration::from_millis(200), request).await.is_err());
    assert!(server.paths().iter().any(|path| path.contains("recompilerr-test")));
    wait_until(|| async { !server.paths().iter().any(|path| path.contains("recompilerr-test")) }).await;

    // A server without permission to delete: the test says it
    server.always_refuse("DELETE", 403);
    let (_, error) = lab.refused(first_connection(&server)).await;
    assert_eq!(error["code"], "cloud_permission_denied");
    assert_eq!(error["params"]["step"], "delete");
}

async fn wait_until<F: Future<Output = bool>>(mut is_ready: impl FnMut() -> F) {
    for _ in 0..500 {
        if is_ready().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened");
}

#[tokio::test]
async fn test_the_space_of_the_account_is_unknown_without_a_limit() {
    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    for (quota, used, limit) in [
        (None, Value::Null, Value::Null),
        (Some(("1000", "-3")), json!(1000), Value::Null),
        (Some(("1000", "500")), json!(1000), json!(1500)),
        (Some(("1000", "0")), json!(1000), json!(1000)),
    ] {
        if let Some((used, available)) = quota {
            server.set_quota(used, available);
        }
        let answer = lab.connect(first_connection(&server)).await;
        assert_eq!(answer["storage_used_bytes"], used, "{quota:?}");
        assert_eq!(answer["storage_limit_bytes"], limit, "{quota:?}");
    }
}

#[tokio::test]
async fn test_the_saved_password_is_only_used_where_it_was_typed() {
    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::ModDav).await;
    let other = FakeWebdavServer::start(Flavor::ModDav).await;
    let first = with(first_connection(&server), json!({ "root_folder": "My storage" }));
    lab.connect(first).await;

    // Without the optional fields, the ones of the same server stay
    let same = json!({ "url": server.url, "username": USERNAME });
    let answer = lab.connect(same.clone()).await;
    assert_eq!(answer["settings"]["cloud"]["webdav"]["root_folder"], "/My storage");
    assert_eq!(answer["is_new_storage"], false);
    let empty = with(same.clone(), json!({ "password": "", "root_folder": " " }));
    assert_eq!(lab.connect(empty).await["is_new_storage"], false);

    server.take_requests();
    let https = server.url.replace("http://", "https://");
    for change in [
        json!({ "url": other.url }),
        json!({ "url": https }),
        json!({ "url": server.url.replace("127.0.0.1", "localhost") }),
        json!({ "username": "another-user" }),
    ] {
        let (status, error) = lab.refused(with(same.clone(), change.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error["code"], "cloud_password_required", "{change}");
    }
    assert!(other.take_requests().is_empty() && server.take_requests().is_empty());

    // A new server starts without the folder of the other one
    let answer = lab.connect(first_connection(&other)).await;
    assert_eq!(answer["settings"]["cloud"]["webdav"]["root_folder"], "/Recompilerr");
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test]
async fn test_the_password_never_leaves_the_server() {
    // Also of the other tests of this file: with one for each thread, `tracing` can lose lines
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt().with_writer(log.clone());
    let subscriber = subscriber.with_max_level(tracing::Level::TRACE).finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let mut texts = vec![lab.connect(first_connection(&server)).await.to_string()];
    server.always_refuse("MOVE", 502);
    server.always_refuse("DELETE", 403);
    texts.push(lab.refused(first_connection(&server)).await.1.to_string());
    texts.push(lab.post("/api/v1/cloud/test", Value::Null).await.to_string());
    for uri in ["/api/v1/settings", "/api/v1/cloud/providers", "/api/v1/server/status"] {
        texts.push(lab.get(uri).await.to_string());
    }
    let settings = lab.state.settings_repo.get_settings().await.unwrap();
    texts.push(format!("{settings:?}"));
    texts.push(lab.stored("app_settings").await.unwrap());
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("connected provider=webdav") && log.contains("was not deleted"), "{log}");
    let mut own_lines = log.lines().filter(|line| line.contains("recompilerr_server"));
    assert!(own_lines.all(|line| !line.contains(USERNAME) && !line.contains("/remote.php")), "{log}");
    texts.push(log);
    for text in texts {
        assert!(!text.contains(PASSWORD));
    }
    assert_eq!(lab.stored("cloud_webdav_password").await.as_deref(), Some(PASSWORD));
    assert!(settings.cloud.secrets().contains(&Some(PASSWORD)), "the build logs hide it");

    // The address and the user are only for administrators
    let (_, seen) = lab.send_as(&lab.user, Method::GET, "/api/v1/cloud/providers", Value::Null).await;
    assert_eq!(seen["active_provider"], "webdav");
    assert!(!seen.to_string().contains(USERNAME) && !seen.to_string().contains("127.0.0.1"), "{seen}");
    let (status, _) = lab
        .send_as(&lab.user, Method::POST, "/api/v1/cloud/webdav/connect", first_connection(&server))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_google_drive_and_webdav_keep_their_connections() {
    let lab = WebdavLab::with_google().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&server)).await;
    let provider = |status: &Value, id: &str| {
        let providers = status["providers"].as_array().unwrap();
        providers.iter().find(|provider| provider["id"] == id).unwrap().clone()
    };
    let status = lab.get("/api/v1/cloud/providers").await;
    let google = provider(&status, "google_drive");
    assert_eq!((&google["connected"], &google["has_connection"]), (&json!(false), &json!(true)));
    assert_eq!(provider(&status, "webdav")["connected"], true);
    assert_eq!(lab.stored("cloud_refresh_token").await.as_deref(), Some(GOOGLE_TOKEN));

    // Back to Google Drive without another sign-in, and nothing of it was lost
    lab.show(json!({ "cloud_active_provider": "google_drive" })).await;
    let cloud = lab.state.settings_repo.get_settings().await.unwrap().cloud;
    assert_eq!(cloud.active_provider, CloudProviderId::GoogleDrive);
    assert!(cloud.connected);
    assert_eq!(cloud.account_email.as_deref(), Some("gamer@example.com"));
    assert_eq!(cloud.refresh_token_raw.as_deref(), Some(GOOGLE_TOKEN));
    assert_eq!(cloud.client_secret_raw.as_deref(), Some("sample-client-secret"));
    assert_eq!(cloud.roms_folder_id.as_deref(), Some("roms-folder"));
    assert_eq!(lab.post("/api/v1/cloud/test", Value::Null).await["email"], "gamer@example.com");

    // The other way round: without Google Drive, WebDAV stays
    lab.post("/api/v1/cloud/disconnect", Value::Null).await;
    assert_eq!(lab.stored("cloud_refresh_token").await, None);
    assert_eq!(provider(&lab.get("/api/v1/cloud/providers").await, "webdav")["has_connection"], true);
    lab.show(json!({ "cloud_active_provider": "webdav", "cloud_storage_backend": "cloud" })).await;
    let status = lab.status().await;
    assert_eq!((&status["active_cloud_provider"], &status["cloud_connected"]), (&json!("webdav"), &json!(true)));
}

#[tokio::test]
async fn test_disconnect_forgets_only_the_password_of_webdav() {
    let lab = WebdavLab::with_google().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let request = with(first_connection(&server), json!({ "root_folder": "My storage" }));
    lab.connect(request).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let files = server.files();

    let settings = lab.post("/api/v1/cloud/disconnect", Value::Null).await;
    assert_eq!(settings["cloud"]["storage_backend"], "local");
    assert_eq!(settings["cloud"]["active_provider"], "google_drive");
    assert_eq!(settings["cloud"]["connected"], true, "Google Drive was not disconnected");
    assert_eq!(lab.stored("cloud_webdav_password").await, None);
    let webdav = &lab.get("/api/v1/cloud/providers").await["webdav"];
    assert_eq!((&webdav["connected"], &webdav["root_folder"]), (&json!(false), &json!("/My storage")));
    assert_eq!(server.files(), files);

    // It is not connected, also if a client selects it
    let (status, error) =
        lab.save(json!({ "cloud_active_provider": "webdav", "cloud_storage_backend": "cloud" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_not_connected")));
    let same = json!({ "url": server.url, "username": USERNAME });
    assert_eq!(lab.refused(same.clone()).await.1["code"], "cloud_password_required");
    let answer = lab.connect(with(same, json!({ "password": PASSWORD }))).await;
    assert_eq!(answer["is_new_storage"], false);
    assert_eq!(answer["settings"]["cloud"]["webdav"]["storage_id"], webdav["storage_id"]);
}

#[tokio::test]
async fn test_only_a_complete_google_sign_in_replaces_webdav() {
    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;

    // As the web does it, without the provider
    let start = json!({ "client_id": "sample-client", "client_secret": "sample-secret" });
    let started = lab.post("/api/v1/cloud/oauth/start", start).await;
    assert_eq!(lab.status().await["active_cloud_provider"], "webdav");

    let exchange = json!({ "code": "4/sample", "state": started["state"],
        "redirect_uri": started["redirect_uri"] });
    let settings = lab.post("/api/v1/cloud/oauth/exchange", exchange).await;
    assert_eq!(settings["cloud"]["active_provider"], "google_drive");
    assert_eq!(settings["cloud"]["account_email"], "gamer@example.com");
    // Google Drive needs a ZIP password to store anything, and WebDAV did not
    assert_eq!(settings["cloud"]["storage_backend"], "local");
    lab.show(json!({ "cloud_active_provider": "webdav", "cloud_storage_backend": "cloud" })).await;
    let (status, error) = lab.save(json!({ "cloud_active_provider": "google_drive" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_zip_password_missing")));
}

#[tokio::test]
async fn test_each_storage_shows_only_its_games_and_nothing_is_deleted() {
    let lab = WebdavLab::with_google().await;
    let first = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let second = FakeWebdavServer::start(Flavor::ModDav).await;
    let id_of = |answer: Value| {
        answer["settings"]["cloud"]["webdav"]["storage_id"].as_str().unwrap().to_string()
    };
    let second_id = id_of(lab.connect(first_connection(&second)).await);
    let first_id = id_of(lab.connect(first_connection(&first)).await);
    assert_ne!(first_id, second_id);
    lab.add_game("local-game", "/roms/switch/rom.zip").await;
    lab.add_game("google-game", "cloud://google_drive/rom").await;
    lab.add_game("first-game", &format!("cloud://webdav/{first_id}/roms/rom.zip")).await;
    lab.add_game("second-game", &format!("cloud://webdav/{second_id}/roms/rom.zip")).await;
    for server in [&first, &second] {
        server.write("Recompilerr/roms/rom.zip", b"synthetic rom");
        server.take_requests();
    }

    let google = json!({ "cloud_active_provider": "google_drive", "cloud_storage_backend": "cloud" });
    let webdav = json!({ "cloud_active_provider": "webdav", "cloud_storage_backend": "cloud" });
    for _ in 0..2 {
        lab.show(json!({ "cloud_storage_backend": "local" })).await;
        assert_eq!(lab.games().await, ["local-game"]);
        assert_eq!(lab.status().await["storage_id"], Value::Null);
        lab.show(google.clone()).await;
        assert_eq!(lab.games().await, ["google-game"]);
        lab.show(webdav.clone()).await;
        assert_eq!(lab.games().await, ["first-game"]);
        assert_eq!(lab.status().await["storage_id"], first_id);
        // Straight from one cloud to the other, and back
        lab.show(json!({ "cloud_active_provider": "google_drive" })).await;
        assert_eq!(lab.games().await, ["google-game"]);
        lab.show(json!({ "cloud_active_provider": "webdav" })).await;
        assert_eq!(lab.games().await, ["first-game"]);
    }
    assert!(first.take_requests().is_empty(), "a change of storage has nothing to ask");

    lab.connect(first_connection(&second)).await;
    assert_eq!(lab.games().await, ["second-game"]);
    let (status, _) = lab.send(Method::GET, "/api/v1/games/first-game", Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The same storage in another address
    let moved = first.start_for_same_files().await;
    lab.connect(first_connection(&moved)).await;
    assert_eq!(lab.games().await, ["first-game"]);

    for server in [&first, &second] {
        assert_eq!(server.files(), [ID_FILE, "Recompilerr/roms/rom.zip"]);
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM games").fetch_one(&lab.pool).await.unwrap();
    assert_eq!(count, 4);
}

#[tokio::test]
async fn test_events_tell_two_webdav_storages_apart() {
    let lab = WebdavLab::new().await;
    let first = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let second = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&first)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let first_id = lab.status().await["storage_id"].as_str().unwrap().to_string();
    lab.add_game("first-game", &format!("cloud://webdav/{first_id}/roms/rom.zip")).await;
    let game = lab.state.game_repo.find_by_id("first-game").await.unwrap().unwrap();

    let request = Request::get(format!("/api/v1/events?token={}", lab.admin)).body(Body::empty());
    let response = lab.app.clone().oneshot(request.unwrap()).await.unwrap();
    let mut events = response.into_body().into_data_stream();
    let mut next = async || {
        let chunk = tokio::time::timeout(Duration::from_secs(5), events.next()).await.unwrap();
        String::from_utf8(chunk.unwrap().unwrap().to_vec()).unwrap()
    };
    let send = || lab.state.sse_tx.send(SseEvent::GameUpdated(Box::new(game.clone()))).unwrap();
    assert!(next().await.contains(&first_id));
    send();
    assert!(next().await.contains("first-game"));

    lab.start_new(&second).await;
    let second_id = lab.status().await["storage_id"].as_str().unwrap().to_string();
    let event = next().await;
    assert!(event.contains("server_status") && event.contains(&second_id), "{event}");
    send();
    lab.connect(first_connection(&first)).await;
    let event = next().await;
    assert!(event.contains(&first_id) && !event.contains("first-game"), "a hidden game was sent: {event}");
}

fn id_of(server: &FakeWebdavServer) -> Value {
    json!(String::from_utf8(server.read(ID_FILE).unwrap()).unwrap())
}

fn assert_id_is_missing((status, error): (StatusCode, Value), restorable: Option<&Value>, case: &str) {
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("cloud_storage_id_missing")), "{case}");
    assert_eq!(error["params"].get("storage_id"), restorable, "{case}");
}

#[tokio::test]
async fn test_a_storage_that_lost_its_id_needs_an_answer() {
    let restore = json!({ "missing_id_action": "restore" });
    for flavor in Flavor::ALL {
        for encrypts in [false, true] {
            let case = format!("{flavor:?}, encrypts={encrypts}");
            let server = FakeWebdavServer::start(flavor).await;
            let lab = WebdavLab::with_storage(&server).await;
            // With encryption, the size of the stored file is not the one in the database
            lab.set_encryption(encrypts).await;
            lab.upload("Sample Game", &sample_rom("sample", None)).await;
            let known_id = id_of(&server);
            let request = with(first_connection(&server), json!({ "encrypt_files": encrypts }));

            server.remove(ID_FILE);
            assert_id_is_missing(lab.refused(request.clone()).await, Some(&known_id), &case);
            let tested = lab.post("/api/v1/cloud/test", Value::Null).await;
            assert_eq!((&tested["ok"], &tested["code"]), (&json!(false), &json!("cloud_storage_id_missing")));
            assert_eq!(tested["params"]["storage_id"], known_id, "{case}");
            assert!(server.read(ID_FILE).is_none(), "{case}");

            // The NAS has a new address
            let moved = server.start_for_same_files().await;
            let request = with(request, json!({ "url": moved.url }));
            assert_id_is_missing(lab.refused(request.clone()).await, Some(&known_id), &case);
            let answer = lab.connect(with(request.clone(), restore.clone())).await;
            assert_eq!(answer["settings"]["cloud"]["webdav"]["storage_id"], known_id, "{case}");
            assert_eq!(answer["is_new_storage"], false);
            assert_eq!(id_of(&moved), known_id);
            assert_eq!(lab.games().await.len(), 1, "{case}");

            server.remove(ID_FILE);
            let start_new = json!({ "missing_id_action": "start_new" });
            let answer = lab.connect(with(request, start_new)).await;
            assert_eq!(answer["is_new_storage"], true);
            assert_ne!(answer["settings"]["cloud"]["webdav"]["storage_id"], known_id);
            assert!(lab.games().await.is_empty());
        }
    }

    // Another storage in the same place, while it is connected
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    server.write(ID_FILE, b"0b8f1f3e-52a7-4c0e-9a56-6b1f6c1d2e3f");
    let tested = lab.post("/api/v1/cloud/test", Value::Null).await;
    assert_eq!((&tested["ok"], &tested["code"]), (&json!(false), &json!("cloud_storage_mismatch")));

    // A server that never had a storage has nothing to restore
    let lab = WebdavLab::new().await;
    let (_, error) = lab.refused(with(first_connection(&server), restore)).await;
    assert_eq!(error["code"], "invalid_request");
}

/// The web does not offer it, but a client can still ask for it.
#[tokio::test]
async fn test_an_id_is_not_restored_in_a_folder_without_the_files_of_its_storage() {
    let restore = json!({ "missing_id_action": "restore", "create_root_folder": true });
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let rom = rom_of(&lab.upload("Sample Game", &sample_rom("sample", None)).await);
    let known_id = id_of(&server);
    let own_request = first_connection(&server);
    let name = rom.rsplit('/').next().unwrap();
    server.write("Other/roms/another-game_Sample-0a1b2c3d.zip", b"rom of another storage");
    server.write(&format!("Size/roms/{name}"), b"another file");
    let folder_as_rom = format!("Folder/roms/{name}");
    for folder in ["Folder", "Folder/roms", &folder_as_rom, "Builds", "Builds/builds"] {
        server.create_folder(folder);
    }

    let before = server.paths();
    for folder in ["Other", "Size", "Folder", "Builds"] {
        let request = with(own_request.clone(), json!({ "root_folder": folder }));
        assert_id_is_missing(lab.refused(request.clone()).await, None, folder);
        assert_id_is_missing(lab.refused(with(request, restore.clone())).await, None, folder);
        assert_eq!(server.paths(), before, "{folder}");
        assert_eq!(lab.status().await["storage_id"], known_id, "{folder}");
    }

    // The same folder without its files, and then without its disk
    server.remove(&rom);
    server.remove(ID_FILE);
    assert_id_is_missing(lab.refused(with(own_request.clone(), restore.clone())).await, None, "emptied");
    server.unmount();
    for request in [own_request.clone(), with(own_request, restore)] {
        assert_id_is_missing(lab.refused(request).await, None, "not mounted");
    }
    let tested = lab.post("/api/v1/cloud/test", Value::Null).await;
    assert_eq!(tested["code"], "cloud_storage_id_missing");
    assert_eq!(tested["params"].get("storage_id"), None);
    assert!(server.paths().is_empty(), "nothing is written where a disk should be");
}

/// The disk is not mounted, and the address is another one.
#[tokio::test]
async fn test_a_new_storage_is_never_a_surprise_if_there_are_games() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let lab = WebdavLab::with_storage(&server).await;
        // Without games there is nothing to hide
        let unused = FakeWebdavServer::start(flavor).await;
        assert_eq!(lab.connect(first_connection(&unused)).await["is_new_storage"], true, "{flavor:?}");
        lab.connect(first_connection(&server)).await;
        lab.upload("Sample Game", &sample_rom("sample", None)).await;
        let known_id = id_of(&server);
        let games = lab.games().await;

        // The address changes, and the disk is not there
        let moved = server.start_for_same_files().await;
        moved.unmount();
        assert_id_is_missing(lab.refused(first_connection(&moved)).await, None, "moved");
        // Also in an empty folder that exists, and in local mode
        moved.create_folder("Recompilerr");
        lab.show(json!({ "cloud_storage_backend": "local" })).await;
        assert_id_is_missing(lab.refused(first_connection(&moved)).await, None, "local");
        assert_eq!(moved.paths(), ["Recompilerr"], "{flavor:?}");
        // The name of a folder can still be wrong
        let wrong = json!({ "root_folder": "Wrong", "create_root_folder": false });
        let (_, error) = lab.refused(with(first_connection(&moved), wrong)).await;
        assert_eq!(error["code"], "cloud_root_folder_missing", "{flavor:?}");
        lab.show(json!({ "cloud_storage_backend": "cloud" })).await;

        // Start from zero, and then another empty folder: the games are of the storage before the last
        assert_eq!(lab.start_new(&moved).await["is_new_storage"], true, "{flavor:?}");
        assert!(lab.games().await.is_empty(), "{flavor:?}");
        let third = FakeWebdavServer::start(flavor).await;
        assert_id_is_missing(lab.refused(first_connection(&third)).await, None, "third");

        // The earlier games come back with their storage
        lab.connect(first_connection(&server)).await;
        assert_eq!(lab.status().await["storage_id"], known_id, "{flavor:?}");
        assert_eq!(lab.games().await, games, "{flavor:?}");
    }
}

#[tokio::test]
async fn test_a_failure_to_look_for_the_files_is_not_an_answer() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    lab.upload("Sample Game", &sample_rom("sample", None)).await;
    server.remove(ID_FILE);
    server.refuse_folder("Recompilerr/roms", 503);
    let restore = with(first_connection(&server), json!({ "missing_id_action": "restore" }));
    for request in [first_connection(&server), restore] {
        let (_, error) = lab.refused(request).await;
        assert_eq!((&error["code"], &error["params"]["step"]), (&json!("cloud_unreachable"), &json!("storage_id")));
    }
    let tested = lab.post("/api/v1/cloud/test", Value::Null).await;
    assert_eq!(tested["code"], "cloud_unreachable");
    assert!(server.read(ID_FILE).is_none());
}

#[tokio::test]
async fn test_browsing_shows_the_whole_account_and_only_reads_it() {
    let strange = [
        "Sample & más [0100] 100%.zip", "a+b c#d.ZIP", "50%25 off?.zip", "日本語 ~ 'x' ;=@,.zip",
        "back\\slash \"quoted\" <b>.zip",
    ];
    for flavor in Flavor::ALL {
        let lab = WebdavLab::new().await;
        let server = FakeWebdavServer::start(flavor).await;
        for name in strange {
            server.write(&format!("Año 1+1 #2 [50%]/{name}"), b"1234");
        }
        server.write("Año 1+1 #2 [50%]/notes.txt", b"x");
        server.create_folder("Año 1+1 #2 [50%]/zeta.zip folder");
        server.write("readme.md", b"x");
        server.write("Zelda.zip", b"12345");
        server.create_folder("empty");
        lab.connect(first_connection(&server)).await;
        let (status, error) = lab.send(Method::GET, "/api/v1/cloud/files", Value::Null).await;
        assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("cloud_storage_inactive")));
        lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
        let paths = server.paths();
        server.take_requests();

        let account = lab.browse(&[]).await;
        assert_eq!(names(&account), ["Año 1+1 #2 [50%]", "empty", "Recompilerr", "Zelda.zip"], "{flavor:?}");
        let zelda = &account[3];
        assert_eq!((&zelda["is_folder"], &zelda["size_bytes"]), (&json!(false), &json!(5)));
        assert!(zelda["modified_at"].as_str().unwrap().starts_with("20"));

        let folder = account[0]["id"].as_str().unwrap();
        let files = lab.browse(&[("folder_id", folder)]).await;
        let mut expected = strange.to_vec();
        expected.sort_by_key(|name| name.to_lowercase());
        expected.insert(0, "zeta.zip folder");
        assert_eq!(names(&files), expected, "{flavor:?}");
        for file in &files {
            assert_eq!(file["id"], format!("{folder}/{}", file["name"].as_str().unwrap()));
        }
        assert!(lab.browse(&[("folder_id", "/empty")]).await.is_empty());
        let found = lab.browse(&[("folder_id", folder), ("q", "MÁS")]).await;
        assert_eq!(names(&found), [strange[0]]);

        let requests = server.take_requests();
        assert!(requests.iter().all(|request| request.starts_with("PROPFIND ")), "{requests:?}");
        assert_eq!(requests.len(), 4, "one for each folder");
        assert_eq!(server.paths(), paths);

        for (folder, code) in [("/missing", "cloud_file_not_found"), ("/empty/../..", "invalid_request")] {
            let uri = format!("/api/v1/cloud/files?folder_id={folder}");
            let (status, error) = lab.send(Method::GET, &uri, Value::Null).await;
            assert!(status.is_client_error() && error["code"] == code, "{folder}: {status} {error}");
        }
        let (status, _) = lab.send_as(&lab.user, Method::GET, "/api/v1/cloud/files", Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn test_browsing_a_folder_with_many_files() {
    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    for i in 0..10_000 {
        server.write(&format!("Many/Sample game with a long name [{i:05}].zip"), b"x");
    }
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    server.take_requests();
    let files = lab.browse(&[("folder_id", "/Many")]).await;
    assert_eq!(files.len(), 10_000);
    assert_eq!(files[9_999]["name"], "Sample game with a long name [09999].zip");
    assert_eq!(server.take_requests().len(), 1);
}

#[tokio::test]
async fn test_agents_browse_the_account_too() {
    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    server.write("Games/Zelda.zip", b"12345");
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    for (arguments, expected) in [
        (json!({}), vec!["Games", "Recompilerr"]),
        (json!({ "folder_id": "/Games" }), vec!["Zelda.zip"]),
    ] {
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "list_cloud_files", "arguments": arguments } });
        let answer = lab.post("/api/v1/mcp", call).await;
        let files = answer["result"]["structuredContent"]["files"].as_array().unwrap().clone();
        assert_eq!(names(&files), expected);
    }
}

#[tokio::test]
async fn test_builds_cannot_be_exported_yet_and_a_game_can_be_deleted() {
    let lab = WebdavLab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    server.write("Zelda.zip", b"12345");
    let answer = lab.connect(first_connection(&server)).await;
    let id = answer["settings"]["cloud"]["webdav"]["storage_id"].as_str().unwrap();
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    lab.add_game("webdav-game", &format!("cloud://webdav/{id}/roms/rom.zip")).await;
    server.write("Recompilerr/roms/rom.zip", b"rom");
    let paths = server.paths();
    let (status, error) =
        lab.send(Method::POST, "/api/v1/games/webdav-game/export-cloud", Value::Null).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "cloud_provider_not_enabled");
    assert_eq!(error["params"]["provider"], "WebDAV");
    assert_eq!(server.paths(), paths);

    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "delete_game", "arguments": { "id": "webdav-game" } } });
    let answer = lab.post("/api/v1/mcp", call).await;
    assert_ne!(answer["result"]["isError"], true, "{answer}");
    assert_eq!(lab.games().await, [""; 0]);
    assert_eq!(server.files(), [ID_FILE, "Zelda.zip"]);
}

#[tokio::test]
async fn test_the_storage_does_not_change_during_work() {
    let lab = WebdavLab::new().await;
    let first = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let second = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&first)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let before = lab.status().await["storage_id"].clone();

    let work = lab.state.storage_gate.enter().await.start_work();
    first.take_requests();
    let start_new = json!({ "missing_id_action": "start_new" });
    for request in [first_connection(&second), with(first_connection(&first), start_new)] {
        let (status, error) = lab.refused(request).await;
        assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
    }
    assert_eq!((first.take_requests(), second.take_requests()), (vec![], vec![]));
    assert!(second.paths().is_empty());
    assert_eq!(lab.status().await["storage_id"], before);
    // The same storage is not a change
    lab.connect(first_connection(&first)).await;
    // In local mode, no game is shown or hidden
    let local = WebdavLab::new().await;
    let local_work = local.state.storage_gate.enter().await.start_work();
    local.connect(first_connection(&second)).await;
    drop((work, local_work));
    lab.connect(first_connection(&second)).await;
    assert_ne!(lab.status().await["storage_id"], before);
}

#[tokio::test]
async fn test_a_connection_that_is_not_saved_works_the_next_time() {
    let lab = WebdavLab::new().await;
    let first = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let second = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let id_of = |server: &FakeWebdavServer| String::from_utf8(server.read(ID_FILE).unwrap()).unwrap();

    // The settings cannot be saved
    let full_disk = "CREATE TRIGGER full_disk BEFORE INSERT ON settings \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(full_disk).execute(&lab.pool).await.unwrap();
    let (status, _) = lab.try_connect(first_connection(&first)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(lab.get("/api/v1/cloud/providers").await["webdav"], Value::Null);
    let left_id = id_of(&first);
    sqlx::query("DROP TRIGGER full_disk").execute(&lab.pool).await.unwrap();
    let answer = lab.connect(first_connection(&first)).await;
    assert_eq!(answer["settings"]["cloud"]["webdav"]["storage_id"], left_id);
    assert_eq!(answer["is_new_storage"], true, "the administrator never saw it connected");
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;

    // Work starts during the connection test
    second.fail_next("MOVE", Fault::AnswerLate(Duration::from_millis(500)));
    let work_later = async {
        wait_until(|| async { !second.paths().is_empty() }).await;
        lab.state.storage_gate.enter().await.start_work()
    };
    let ((status, error), work) = tokio::join!(lab.refused(first_connection(&second)), work_later);
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
    assert_eq!(lab.status().await["storage_id"], left_id);
    assert_eq!(second.files(), [ID_FILE], "only an empty storage stays");
    drop(work);
    let left_id = id_of(&second);
    let answer = lab.connect(first_connection(&second)).await;
    assert_eq!(answer["is_new_storage"], true);
    assert_eq!(lab.status().await["storage_id"], left_id);

    // Another server of Recompilerr finds a storage in use
    second.write("Recompilerr/roms/rom.zip", b"rom");
    let answer = WebdavLab::new().await.connect(first_connection(&second)).await;
    assert_eq!(answer["is_new_storage"], false);
}

#[tokio::test]
async fn test_webdav_is_only_available_in_the_preview() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let webdav_of = |status: Value| {
        let webdav = status["providers"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(webdav["id"], "webdav");
        (webdav["enabled"].as_bool().unwrap(), webdav["future"].as_bool().unwrap())
    };
    let mut lab = WebdavLab::with_registry(CloudStorageRegistry::new_default().with_webdav_preview(false)).await;
    assert_eq!(webdav_of(lab.get("/api/v1/cloud/providers").await), (false, true));
    let (status, error) = lab.refused(first_connection(&server)).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_provider_not_enabled")));
    let (_, error) = lab.save(json!({ "cloud_active_provider": "webdav" })).await;
    assert_eq!(error["code"], "cloud_provider_not_enabled");
    assert!(server.take_requests().is_empty());

    lab.restart(CloudStorageRegistry::new_default().with_webdav_preview(true));
    assert_eq!(webdav_of(lab.get("/api/v1/cloud/providers").await), (true, false));
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;

    // Without the preview again: it shows no games, and the administrator can leave it
    lab.restart(CloudStorageRegistry::new_default());
    assert!(lab.games().await.is_empty());
    let (_, error) = lab.send(Method::GET, "/api/v1/cloud/files", Value::Null).await;
    assert_eq!(error["code"], "cloud_provider_not_enabled");
    lab.show(json!({ "cloud_storage_backend": "local" })).await;
}

/// An earlier version replaces all the settings with the default ones if it cannot read them.
#[tokio::test]
async fn test_an_earlier_version_can_read_the_settings() {
    let lab = WebdavLab::with_google().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let stored: Value = serde_json::from_str(&lab.stored("app_settings").await.unwrap()).unwrap();
    assert_eq!(stored["cloud"]["active_provider"], "google_drive");
    assert_eq!(stored["cloud"]["connected"], true);
    assert_eq!(stored["cloud"]["account_email"], "gamer@example.com");

    let read = SettingsRepositoryImpl::new(lab.pool.clone()).get_settings().await.unwrap().cloud;
    assert_eq!(read.active_provider, CloudProviderId::Webdav);
    assert_eq!(read.account_email, Some(format!("{USERNAME}@127.0.0.1")));

    // Without WebDAV, the text is the same as before
    lab.show(json!({ "cloud_active_provider": "google_drive" })).await;
    let stored: Value = serde_json::from_str(&lab.stored("app_settings").await.unwrap()).unwrap();
    assert_eq!(stored["is_webdav_active"], Value::Null);
}
