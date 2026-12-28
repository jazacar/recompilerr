//! Downloads that go on after a cut: parts of a file, the content that they are of, and how long their
//! links last.

#[allow(dead_code)]
mod fakes;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use recompilerr_server::api::downloads::download_links::{
    LINK_LIFETIME, MAX_LINK_LIFETIME, RESUME_LIFETIME,
};
use recompilerr_server::api::router::build_router;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::google_drive_provider::GoogleDriveProvider;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;

use fakes::download_lab::DownloadLab;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::fake_webdav_server::{hours_ago, FakeWebdavServer, Fault, Flavor};
use fakes::webdav_lab::WebdavLab;

const LINUX: &str = "/api/v1/games/game/download?os=linux";
const SECOND: Duration = Duration::from_secs(1);

/// Larger than one block of a body.
fn sample(seed: u32) -> Vec<u8> {
    (0..100_000_u32).map(|i| (i.wrapping_mul(seed) / 7 % 251) as u8).collect()
}

fn header<'a>(response: &'a Response, name: &str) -> &'a str {
    response.headers().get(name).map_or("", |value| value.to_str().unwrap())
}

async fn content(response: Response) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

/// Reads one block and closes the connection.
async fn cut(response: Response) -> Vec<u8> {
    let mut body = response.into_body();
    let block = body.frame().await.unwrap().unwrap().into_data().unwrap().to_vec();
    assert!(!block.is_empty() && block.len() < 100_000);
    block
}

/// With a Linux build of `sample(3)`.
async fn lab() -> (DownloadLab, Vec<u8>) {
    let lab = DownloadLab::new().await;
    std::fs::write(lab.file_of("game-linux"), sample(3)).unwrap();
    (lab, sample(3))
}

impl DownloadLab {
    async fn new_link(&self) -> String {
        self.link(LINUX, &self.player).await
    }

    async fn is_valid(&self, link: &str) -> bool {
        self.ask(Method::HEAD, link, &[]).await.status() == StatusCode::OK
    }

    async fn part(&self, link: &str, range: &str) -> Response {
        let response = self.get(link, &[("range", range)]).await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT, "{range}");
        response
    }
}

#[tokio::test]
async fn test_a_part_of_a_build() {
    let (lab, file) = lab().await;
    let link = lab.new_link().await;
    let whole = lab.get(&link, &[]).await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!((header(&whole, "accept-ranges"), header(&whole, "content-length")), ("bytes", "100000"));
    let etag = header(&whole, "etag").to_string();
    assert!(etag.starts_with('"') && etag.len() == 34, "{etag}");
    let head = lab.ask(Method::HEAD, &link, &[("range", "bytes=5-")]).await;
    assert_eq!((head.status(), head.headers()), (StatusCode::OK, whole.headers()));
    assert_eq!(content(whole).await, file);

    for (range, first, end) in
        [("bytes=0-0", 0, 1), ("bytes=500-9999", 500, 10_000), ("bytes=99000-", 99_000, 100_000), ("bytes=-7", 99_993, 100_000)]
    {
        let part = lab.part(&link, range).await;
        assert_eq!(header(&part, "content-range"), format!("bytes {first}-{}/100000", end - 1));
        assert_eq!(header(&part, "content-length"), (end - first).to_string());
        assert_eq!(header(&part, "content-type"), "application/zip");
        assert_eq!(header(&part, "content-disposition"), "attachment; filename=\"game-linux.zip\"");
        assert_eq!(header(&part, "etag"), etag);
        assert_eq!(content(part).await, file[first..end]);
    }

    let outside = lab.get(&link, &[("range", "bytes=100000-")]).await;
    assert_eq!(outside.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(header(&outside, "content-range"), "bytes */100000");
    for range in ["bytes=0-1,5-6", "bytes=nothing"] {
        let whole = lab.get(&link, &[("range", range)]).await;
        assert_eq!((whole.status(), content(whole).await), (StatusCode::OK, file.clone()));
    }
}

/// Each client says in its own way which content it has.
#[tokio::test]
async fn test_a_download_never_joins_two_contents() {
    let (lab, _) = lab().await;
    let link = lab.new_link().await;
    let first = lab.get(&link, &[]).await;
    let etag = header(&first, "etag").to_string();
    cut(first).await;
    let chromium = [("range", "bytes=500-"), ("if-range", etag.as_str())];
    let firefox = [("range", "bytes=500-"), ("if-match", etag.as_str())];
    let curl = [("range", "bytes=500-")];
    for headers in [&chromium[..], &firefox, &curl] {
        assert_eq!(lab.get(&link, headers).await.status(), StatusCode::PARTIAL_CONTENT);
    }

    // The same path and size
    std::fs::remove_file(lab.file_of("game-linux")).unwrap();
    std::fs::write(lab.file_of("game-linux"), sample(5)).unwrap();
    for headers in [&chromium[..], &curl, &curl] {
        let whole = lab.get(&link, headers).await;
        assert_eq!((whole.status(), content(whole).await), (StatusCode::OK, sample(5)));
    }
    assert_eq!(lab.get(&link, &firefox).await.status(), StatusCode::PRECONDITION_FAILED);
    // Who knows the new content can go on with it
    let whole = lab.get(&link, &[]).await;
    let new = [("range", "bytes=500-"), ("if-range", header(&whole, "etag"))];
    assert_eq!(content(lab.get(&link, &new).await).await, sample(5)[500..]);
}

/// An older web opens an address with the session, which has the platform and not the build.
#[tokio::test]
async fn test_an_address_of_an_older_web_can_go_on() {
    let (lab, file) = lab().await;
    let old = format!("{LINUX}&token={}", lab.player);
    let first = lab.get(&old, &[]).await;
    let etag = header(&first, "etag").to_string();
    for condition in ["if-range", "if-match"] {
        let part = lab.get(&old, &[("range", "bytes=500-"), (condition, &etag)]).await;
        assert_eq!((part.status(), content(part).await), (StatusCode::PARTIAL_CONTENT, file[500..].to_vec()));
    }
    // The next one can be of a newer build
    let unsure = lab.get(&old, &[("range", "bytes=500-")]).await;
    assert_eq!((unsure.status(), content(unsure).await), (StatusCode::OK, file.clone()));
    let exact = format!("/api/v1/games/game/download?artifact_id=game-linux&token={}", lab.player);
    assert_eq!(content(lab.part(&exact, "bytes=500-").await).await, file[500..]);
}

#[tokio::test]
async fn test_a_link_lasts_while_its_download_can_go_on() {
    let (lab, file) = lab().await;
    let link = lab.new_link().await;
    let first = lab.get(&link, &[]).await;
    lab.clock.advance(RESUME_LIFETIME * 2);
    assert!(lab.is_valid(&link).await, "it has a connection");
    let start = cut(first).await;
    lab.clock.advance(RESUME_LIFETIME - SECOND);
    let part = lab.part(&link, &format!("bytes={}-", start.len())).await;
    assert_eq!([start, cut(part).await].concat(), file[..8192]);
    lab.clock.advance(RESUME_LIFETIME - SECOND);
    assert!(lab.is_valid(&link).await);
    // Looking at it is not a download
    lab.clock.advance(SECOND);
    lab.assert_refused(&link).await;
}

#[tokio::test]
async fn test_a_link_has_a_maximum_life() {
    let (lab, file) = lab().await;
    let (link, busy) = (lab.new_link().await, lab.new_link().await);
    let open = lab.get(&link, &[]).await;
    let step = RESUME_LIFETIME / 2;
    for _ in 0..MAX_LINK_LIFETIME.as_secs() / step.as_secs() {
        cut(lab.get(&busy, &[]).await).await;
        assert!(lab.is_valid(&link).await && lab.is_valid(&busy).await);
        lab.clock.advance(step);
    }
    for link in [&link, &busy] {
        lab.assert_refused(link).await;
    }
    // What is open goes on, and does not give more time to its link
    assert_eq!(content(open).await, file);
    lab.assert_refused(&link).await;
}

#[tokio::test]
async fn test_a_complete_download_ends_the_extra_time_of_its_link() {
    let (lab, _) = lab().await;
    // In one connection, in two after a cut, and in the parts of a download manager, in any order
    let whole = lab.new_link().await;
    content(lab.get(&whole, &[]).await).await;
    let resumed = lab.new_link().await;
    let start = cut(lab.get(&resumed, &[]).await).await.len();
    content(lab.part(&resumed, &format!("bytes={start}-")).await).await;
    let in_parts = lab.new_link().await;
    for range in ["bytes=60000-", "bytes=0-29999", "bytes=30000-59999"] {
        content(lab.part(&in_parts, range).await).await;
    }
    // Some of it was not sent
    let missing = lab.new_link().await;
    for range in ["bytes=60000-", "bytes=0-29999", "bytes=30001-59999"] {
        content(lab.part(&missing, range).await).await;
    }
    // The rest is still open
    let open = lab.new_link().await;
    let first = lab.part(&open, "bytes=0-49999").await;
    content(lab.part(&open, "bytes=50000-").await).await;

    // The last bytes can be lost after they were sent
    lab.clock.advance(LINK_LIFETIME - SECOND);
    for link in [&whole, &resumed, &in_parts] {
        assert!(lab.is_valid(link).await);
    }
    lab.clock.advance(SECOND);
    for link in [&whole, &resumed, &in_parts] {
        lab.assert_refused(link).await;
    }
    assert!(lab.is_valid(&missing).await && lab.is_valid(&open).await);
    content(first).await;
    lab.clock.advance(LINK_LIFETIME);
    lab.assert_refused(&open).await;
}

#[tokio::test]
async fn test_a_download_that_goes_on_checks_the_account() {
    let (lab, _) = lab().await;
    let link = lab.new_link().await;
    cut(lab.get(&link, &[]).await).await;
    let player = lab.state.user_repo.find_by_username("player").await.unwrap().unwrap();
    let uri = format!("/api/v1/users/{}", player.id);
    lab.json(Method::PATCH, &uri, &lab.admin, json!({ "active": false })).await;
    let refused = lab.get(&link, &[("range", "bytes=500-")]).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_new_links_do_not_end_a_download() {
    let (lab, _) = lab().await;
    let link = lab.new_link().await;
    cut(lab.get(&link, &[]).await).await;
    for _ in 0..120 {
        lab.new_link().await;
    }
    assert!(lab.is_valid(&link).await);
}

#[derive(Default)]
struct Drive {
    file: Vec<u8>,
    ignores_ranges: bool,
    has_no_checksum: bool,
    /// What the file is after the next download starts
    next: Option<Vec<u8>>,
    requests: Vec<String>,
}

type SharedDrive = Arc<Mutex<Drive>>;

/// A Google Drive with one file, and its address.
async fn fake_drive() -> (String, SharedDrive) {
    async fn file(
        State(drive): State<SharedDrive>,
        Query(query): Query<Vec<(String, String)>>,
        headers: HeaderMap,
    ) -> Response {
        let mut drive = drive.lock().unwrap();
        let file = drive.file.clone();
        if !query.iter().any(|(name, value)| name == "alt" && value == "media") {
            drive.requests.push("look".to_string());
            let checksum = (!drive.has_no_checksum).then(|| hex::encode(Sha256::digest(&file)));
            return Json(json!({ "size": file.len().to_string(), "md5Checksum": checksum })).into_response();
        }
        if let Some(next) = drive.next.take() {
            drive.file = next;
        }
        let range = headers.get("range").map(|range| range.to_str().unwrap().to_string());
        drive.requests.push(range.clone().unwrap_or("whole".to_string()));
        let Some(range) = range.filter(|_| !drive.ignores_ranges) else { return file.into_response() };
        let (first, last) = range.strip_prefix("bytes=").unwrap().split_once('-').unwrap();
        let (first, last): (usize, usize) = (first.parse().unwrap(), last.parse().unwrap());
        let content_range = [("content-range", format!("bytes {first}-{last}/{}", file.len()))];
        (StatusCode::PARTIAL_CONTENT, content_range, file[first..=last].to_vec()).into_response()
    }
    let drive = SharedDrive::default();
    drive.lock().unwrap().file = sample(3);
    let app = Router::new()
        .route("/token", post(|| async { Json(json!({ "access_token": "sample", "expires_in": 3600 })) }))
        .route("/drive/files/{id}", get(file))
        .with_state(Arc::clone(&drive));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, drive)
}

/// A lab whose Linux build is in Google Drive.
async fn google_lab(provider: Arc<dyn CloudStorageProvider>) -> DownloadLab {
    let mut lab = DownloadLab::new().await;
    let cloud = CloudConfig {
        connected: true,
        client_id: Some("sample-client".to_string()),
        client_secret_raw: Some("sample-client-secret".to_string()),
        refresh_token_raw: Some("sample-google-token".to_string()),
        ..Default::default()
    };
    lab.state.settings_repo.save_settings(&AppSettings { cloud, ..Default::default() }).await.unwrap();
    lab.state.cloud_registry = Arc::new(CloudStorageRegistry::with_providers(vec![provider]));
    lab.app = build_router(lab.state.clone());
    let mut build = lab.state.artifact_repo.find_by_id("game-linux").await.unwrap().unwrap();
    build.id = "in-cloud".to_string();
    build.file_path = "cloud://google_drive/file-1".to_string();
    build.size_bytes = 100_000;
    lab.state.artifact_repo.insert_and_mark_current(&build).await.unwrap();
    lab
}

async fn drive_lab() -> (DownloadLab, SharedDrive) {
    let (url, drive) = fake_drive().await;
    let urls = ["auth", "token", "drive", "upload"].map(|path| format!("{url}/{path}"));
    let [auth, token, api, upload] = urls;
    (google_lab(Arc::new(GoogleDriveProvider::with_endpoints(auth, token, api, upload))).await, drive)
}

#[tokio::test]
async fn test_a_part_of_a_build_in_google_drive() {
    let (lab, drive) = drive_lab().await;
    let link = lab.new_link().await;
    let head = lab.ask(Method::HEAD, &link, &[]).await;
    assert_eq!(std::mem::take(&mut drive.lock().unwrap().requests), ["look"]);
    let whole = lab.get(&link, &[]).await;
    assert_eq!(whole.headers(), head.headers());
    assert_eq!((header(&whole, "accept-ranges"), header(&whole, "content-length")), ("bytes", "100000"));
    let etag = header(&whole, "etag").to_string();
    assert_eq!(content(whole).await, sample(3));

    drive.lock().unwrap().requests.clear();
    let resume = [("range", "bytes=500-"), ("if-range", etag.as_str())];
    let part = lab.get(&link, &resume).await;
    assert_eq!((part.status(), header(&part, "content-length")), (StatusCode::PARTIAL_CONTENT, "99500"));
    assert_eq!(header(&part, "content-range"), "bytes 500-99999/100000");
    assert_eq!(content(part).await, sample(3)[500..]);
    assert_eq!(drive.lock().unwrap().requests, ["look", "bytes=500-99999", "look"]);

    drive.lock().unwrap().ignores_ranges = true;
    let whole = lab.get(&link, &resume).await;
    assert_eq!((whole.status(), header(&whole, "content-range")), (StatusCode::OK, ""));
    assert_eq!(content(whole).await, sample(3));
}

#[tokio::test]
async fn test_a_file_that_changes_in_google_drive_is_not_joined() {
    let (lab, drive) = drive_lab().await;
    let link = lab.new_link().await;
    let first = lab.get(&link, &[]).await;
    let etag = header(&first, "etag").to_string();
    drop(first);
    let resume = [("range", "bytes=500-"), ("if-range", etag.as_str())];
    // Between the look and the answer
    drive.lock().unwrap().next = Some(sample(5));
    let failed = lab.get(&link, &resume).await;
    assert_eq!(failed.status(), StatusCode::BAD_REQUEST);
    let whole = lab.get(&link, &resume).await;
    assert_eq!((whole.status(), content(whole).await), (StatusCode::OK, sample(5)));
}

#[tokio::test]
async fn test_a_cloud_that_cannot_tell_its_content_sends_it_whole() {
    let (drive_lab, drive) = drive_lab().await;
    drive.lock().unwrap().has_no_checksum = true;
    let provider = FakeCloudStorageProvider::new();
    provider.seed_file("file-1", "build.zip", "builds", sample(3));
    for lab in [drive_lab, google_lab(Arc::new(provider)).await] {
        let link = lab.new_link().await;
        assert!(lab.is_valid(&link).await);
        let whole = lab.get(&link, &[("range", "bytes=500-")]).await;
        assert_eq!((whole.status(), header(&whole, "accept-ranges")), (StatusCode::OK, "none"));
        assert_eq!((header(&whole, "etag"), header(&whole, "content-length")), ("", "100000"));
        assert_eq!(content(whole).await, sample(3));
    }
}

/// A WebDAV storage with a build, and the address to download it.
async fn webdav_build(server: &FakeWebdavServer) -> (WebdavLab, String) {
    const PATH: &str = "builds/game/one/build.zip";
    let lab = WebdavLab::with_storage(server).await;
    server.write_dated(&format!("Recompilerr/{PATH}"), &sample(3), hours_ago(1));
    let id = server.read("Recompilerr/.recompilerr/storage-id").unwrap();
    let id = String::from_utf8(id).unwrap().trim().to_string();
    let local = DownloadLab::new().await;
    let mut build = local.state.artifact_repo.find_by_id("game-linux").await.unwrap().unwrap();
    build.file_path = format!("cloud://webdav/{id}/{PATH}");
    lab.add_game("game", &format!("cloud://webdav/{id}/roms/game.zip")).await;
    lab.state.artifact_repo.insert_and_mark_current(&build).await.unwrap();
    let link = lab.send_as(&lab.user, Method::POST, LINUX, Value::Null).await.1;
    let link = link["url"].as_str().unwrap().to_string();
    (lab, link)
}

async fn ask_webdav(lab: &WebdavLab, uri: &str, headers: &[(&'static str, &str)]) -> Response {
    use tower::ServiceExt;
    let mut request = axum::http::Request::builder().uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    lab.app.clone().oneshot(request.body(axum::body::Body::empty()).unwrap()).await.unwrap()
}

#[tokio::test]
async fn test_a_part_of_a_build_in_webdav() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let (lab, link) = webdav_build(&server).await;
        let whole = ask_webdav(&lab, &link, &[]).await;
        if flavor == Flavor::ModDav {
            // Its ETag is weak while the file is recent, and this one always is
            assert_eq!((header(&whole, "accept-ranges"), header(&whole, "etag")), ("none", ""));
            assert_eq!(content(whole).await, sample(3));
            continue;
        }
        let etag = header(&whole, "etag").to_string();
        assert_eq!((header(&whole, "accept-ranges"), header(&whole, "content-length")), ("bytes", "100000"));
        assert_eq!(content(whole).await, sample(3));

        // Also if the storage cuts it in the middle
        server.fail_next("GET", Fault::Cut(20_000));
        let resume = [("range", "bytes=500-89999"), ("if-range", etag.as_str())];
        let part = ask_webdav(&lab, &link, &resume).await;
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(header(&part, "content-range"), "bytes 500-89999/100000");
        assert_eq!(content(part).await, sample(3)[500..90_000]);

        server.write_dated("Recompilerr/builds/game/one/build.zip", &sample(5), hours_ago(1));
        let whole = ask_webdav(&lab, &link, &resume).await;
        assert_eq!((whole.status(), content(whole).await), (StatusCode::OK, sample(5)));

        server.disable_ranges();
        let headers = [("range", "bytes=500-"), ("if-range", etag.as_str())];
        let whole = ask_webdav(&lab, &link, &headers).await;
        assert_eq!((whole.status(), content(whole).await), (StatusCode::OK, sample(5)));
    }
}
