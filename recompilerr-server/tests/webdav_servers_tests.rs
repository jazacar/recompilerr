//! The WebDAV client against a real server. `tests/webdav/run.py` starts Nextcloud, Apache and rclone,
//! and runs this for each one. CI does not: it needs Docker images that nothing else uses.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures::StreamExt;
use http_body_util::BodyExt;
use recompilerr_server::data::model::coded_error::CodedError;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::trash_use::TrashUse;
use recompilerr_server::engine::cloud::cloud_storage_provider::{
    CloudCredentials, CloudStorageProvider,
};
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::webdav::account_path::AccountPath;
use recompilerr_server::engine::cloud::webdav::remote_zip::inspect_remote_zip;
use recompilerr_server::engine::cloud::webdav::storage_path::{StoragePath, StorageRoot};
use recompilerr_server::engine::cloud::webdav::webdav_client::WebdavClient;
use recompilerr_server::engine::cloud::webdav::webdav_connection::WebdavConnection;
use recompilerr_server::engine::cloud::webdav::webdav_credentials::WebdavCredentials;
use recompilerr_server::engine::cloud::webdav::webdav_provider::{WebdavProvider, WebdavTarget};
use recompilerr_server::engine::cloud::webdav::webdav_storage::{
    CopyResult, MissingStorageId, StoredFile, WebdavStorage,
};
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::util::secret::Secret;
use serde_json::{json, Value};
use tempfile::NamedTempFile;
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

use fakes::sample_rom::{opens, sample_rom};
use fakes::webdav_lab::WebdavLab;

const UNUSED: MissingStorageId = MissingStorageId::CreateIfUnused { known: None };
const ZIP_PASSWORD: &str = "SampleZip99!";
/// More than what Nextcloud and Apache accept in an upload with their default settings: 1 GiB
const LARGE_BYTES: u64 = 1100 << 20;
const MAX_GROWTH_BYTES: u64 = 64 << 20;

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn client(password: &str, ca_certificate: Option<String>) -> WebdavClient {
    let url = variable("WEBDAV_URL").expect("run it with tests/webdav/run.py");
    let user = variable("WEBDAV_USER").unwrap();
    let credentials = WebdavCredentials::new(&url, &user, Secret::new(password), ca_certificate);
    WebdavClient::new(credentials.unwrap(), WebdavTimeouts::default()).unwrap()
}

fn path(raw: &str) -> AccountPath {
    AccountPath::parse(raw).unwrap()
}

fn code_of<T>(result: Result<T, CodedError>) -> ErrorCode {
    result.err().expect("it should fail").code
}

fn local_file(content: &[u8]) -> NamedTempFile {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(content).unwrap();
    file
}

/// It has the size, but it takes no space in the disk.
fn sparse_file(len: u64) -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    file.as_file().set_len(len).unwrap();
    file
}

/// The content of a file where every MiB is different, so that a part in another place is noticed.
fn numbered_block(number: u64) -> Vec<u8> {
    let mut block = vec![(number % 251) as u8; 1 << 20];
    block[..8].copy_from_slice(&number.to_le_bytes());
    block
}

/// Uploads a file larger than the limit of a request to a server that takes it in parts.
async fn check_upload_in_parts(storage: &WebdavStorage, rom: &StoragePath) {
    let mut file = NamedTempFile::new_in("/var/tmp").unwrap();
    let blocks = LARGE_BYTES >> 20;
    for number in 0..blocks {
        file.write_all(&numbered_block(number)).unwrap();
    }
    let before = peak_memory();
    let started = std::time::Instant::now();
    let large = storage.publish(file.path(), rom).await.unwrap();
    let growth = peak_memory() - before;
    println!("  {blocks} MiB in {:.1} s, {} MiB more of memory", started.elapsed().as_secs_f32(), growth >> 20);
    assert!(growth < MAX_GROWTH_BYTES);
    assert_eq!(large.size_bytes, LARGE_BYTES);
    let mut stream = storage.download(&large.path).await.unwrap().into_stream();
    let (mut pending, mut number) = (Vec::new(), 0);
    while let Some(bytes) = stream.next().await {
        pending.extend_from_slice(&bytes.unwrap());
        while pending.len() >= 1 << 20 {
            assert!(pending[..1 << 20] == numbered_block(number), "MiB {number} has another content");
            pending.drain(..1 << 20);
            number += 1;
        }
    }
    assert_eq!((number, pending.len()), (blocks, 0));
    storage.delete_file(&large.path, TrashUse::Skip).await.unwrap();
}

fn sample_zip(password: Option<&str>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    if let Some(password) = password {
        options = options.with_aes_encryption(AesMode::Aes256, password);
    }
    zip.start_file("Sample Game [0100000000010000].bin", options).unwrap();
    zip.write_all(&(0..9_000_000_u32).map(|i| (i % 251) as u8).collect::<Vec<_>>()).unwrap();
    zip.finish().unwrap().into_inner()
}

fn peak_memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:")).unwrap();
    line.trim().trim_end_matches(" kB").parse::<u64>().unwrap() * 1024
}

fn target(url: &str, root: &str) -> WebdavTarget {
    let password = Secret::new(variable("WEBDAV_PASSWORD").unwrap());
    let ca_certificate = variable("WEBDAV_CA").map(|path| std::fs::read_to_string(path).unwrap());
    let user = variable("WEBDAV_USER").unwrap();
    WebdavTarget {
        credentials: WebdavCredentials::new(url, &user, password, ca_certificate).unwrap(),
        root: StorageRoot::new(path(root)),
        can_create_root: true,
        if_missing: UNUSED,
    }
}

fn copied(result: Result<CopyResult, CodedError>) -> StoredFile {
    match result.unwrap() {
        CopyResult::Stored(file) => file,
        CopyResult::Refused(reason) => panic!("{reason}"),
    }
}

/// Nextcloud shows its trash as another WebDAV folder. The others do not have one.
async fn names_in_the_trash() -> Option<Vec<String>> {
    let client = WebdavClient::new(target(&variable("WEBDAV_TRASH_URL")?, "/").credentials, WebdavTimeouts::default());
    let files = client.unwrap().list(&path("/")).await.unwrap().unwrap();
    Some(files.iter().filter_map(|file| file.path.name()).map(String::from).collect())
}

/// Some of the servers are broken on purpose, and `WEBDAV_ERROR` has what the test must say.
#[tokio::test]
#[ignore = "needs the servers of tests/webdav/run.py"]
async fn test_the_connection_test() {
    let url = variable("WEBDAV_URL").expect("run it with tests/webdav/run.py");
    let provider = WebdavProvider::new(WebdavTimeouts::default());
    let describe = |error: CodedError| {
        println!("  {error}");
        let step = error.params.get("step").map(|step| serde_json::to_value(step).unwrap());
        let code = serde_json::to_value(error.code).unwrap();
        format!("{}:{}", code.as_str().unwrap(), step.unwrap().as_str().unwrap())
    };

    println!("- wrong addresses");
    for case in variable("WEBDAV_WRONG_URLS").unwrap_or_default().split_whitespace() {
        let (url, expected) = case.split_once('=').unwrap();
        println!("  {url}");
        let error = provider.connect(target(url, "Recompilerr")).await.expect_err(url);
        assert_eq!(describe(error), expected, "{url}");
    }

    println!("- connection test");
    let started = std::time::Instant::now();
    let result = provider.connect(target(&url, "New/Storage of the test")).await;
    println!("  {:.1} s", started.elapsed().as_secs_f32());
    if let Some(expected) = variable("WEBDAV_ERROR") {
        assert_eq!(describe(result.expect_err("a broken server")), expected);
        let client = WebdavClient::new(target(&url, "/").credentials, WebdavTimeouts::default());
        let names = client.unwrap().list(&path("/")).await.unwrap().unwrap();
        let names: Vec<_> = names.iter().map(|entry| entry.path.to_string()).collect();
        assert_eq!(names, ["/Own files"], "the test left something");
        return;
    }
    let report = result.unwrap();
    println!("  used: {:?}, limit: {:?}", report.used_bytes, report.limit_bytes);
    assert!(report.is_new_storage);
    let again = provider.connect(target(&url, "New/Storage of the test")).await.unwrap();
    // Nothing was stored in it yet
    assert_eq!((again.storage_id, again.is_new_storage), (report.storage_id, true));

    let names = names_in_the_trash().await.unwrap_or_default();
    assert!(!names.iter().any(|name| name.contains("recompilerr-test")), "{names:?}");

    println!("- browse");
    let WebdavTarget { credentials, root, .. } = target(&url, "New/Storage of the test");
    let connection = WebdavConnection { credentials, root, storage_id: report.storage_id };
    let credentials = CloudCredentials::Webdav(connection);
    provider.test_connection(&credentials).await.unwrap();
    for folder in ["/New", "/New/Storage of the test"] {
        let files = provider.list_files(&credentials, Some(folder), None).await.unwrap();
        assert_eq!(files.len(), 1, "the test left something: {files:?}");
    }
    let files = provider.list_files(&credentials, None, Some("own")).await.unwrap();
    assert_eq!(files.len(), 1);
    let files = provider.list_files(&credentials, Some(&files[0].id), None).await.unwrap();
    let names: Vec<_> = files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["large.zip", "Sample & más [0100] 100%.zip"]);
}

#[tokio::test]
#[ignore = "needs the servers of tests/webdav/run.py"]
async fn test_a_real_server() {
    if variable("WEBDAV_ERROR").is_some() {
        return;
    }
    let password = variable("WEBDAV_PASSWORD").unwrap();
    let ca_certificate = variable("WEBDAV_CA").map(|path| std::fs::read_to_string(path).unwrap());
    let client = client(&password, ca_certificate.clone());
    let root = StorageRoot::new(path("Backups/Recompilerr"));

    println!("- sign in");
    let wrong = self::client(&password[1..], ca_certificate.clone());
    let result = WebdavStorage::connect(wrong, root.clone(), UNUSED).await;
    assert_eq!(code_of(result), ErrorCode::CloudCredentialsRejected);
    if ca_certificate.is_some() {
        let result = WebdavStorage::connect(self::client(&password, None), root.clone(), UNUSED).await;
        let error = result.err().expect("the certificate is not of a public authority");
        assert_eq!(error.code, ErrorCode::CloudUnreachable);
        assert!(error.message.contains("certificate"), "{error}");
    }

    println!("- storage-id, also when several start at once");
    // With few at once, Apache almost never shows the problem that this looks for. With many, a slow
    // server refuses some of them, but the others must have the same ID
    for (i, count) in [3, 24, 24, 24].into_iter().enumerate() {
        let root = StorageRoot::new(path(&format!("Backups/Several {i}")));
        let connect = || WebdavStorage::connect(client.clone(), root.clone(), UNUSED);
        let storages = futures::future::join_all((0..count).map(|_| connect())).await;
        let (storages, refused): (Vec<_>, Vec<_>) = storages.into_iter().partition(Result::is_ok);
        println!("  {} of {count}", storages.len());
        assert!(count > 3 || refused.is_empty(), "{:?}", refused.into_iter().find_map(Result::err));
        let ids: Vec<_> = storages.into_iter().map(|storage| storage.unwrap().id()).collect();
        let last = connect().await.unwrap().id();
        assert!(!ids.is_empty() && ids.iter().all(|id| *id == last), "{i}: {ids:?}, and then {last}");
    }
    let storage = WebdavStorage::connect(client.clone(), root.clone(), UNUSED).await.unwrap();

    println!("- upload, download and names");
    let content = sample_zip(None);
    let file = local_file(&content);
    let target = root.build("game-1", "build-1", "Pokémon: sample.zip");
    let first = storage.publish(file.path(), &target).await.unwrap();
    assert_eq!(first.path, target);
    assert_eq!(code_of(storage.publish(file.path(), &target).await), ErrorCode::CloudProviderError);
    let mut stream = storage.download(&first.path).await.unwrap().into_stream();
    let mut received = Vec::new();
    while let Some(block) = stream.next().await {
        received.extend_from_slice(&block.unwrap());
    }
    assert!(received == content);

    println!("- a file of the user, outside the folder of Recompilerr");
    let own = path("Own files/Sample & más [0100] 100%.zip");
    let (before, summary) = storage.inspect(&own, None).await.unwrap();
    assert_eq!((summary.entry_count, summary.encrypted), (1, false));
    let listed = client.list(&path("Own files")).await.unwrap().unwrap();
    assert!(listed.iter().any(|entry| entry.path == own && entry.size_bytes == before.size_bytes));
    let copy = copied(storage.publish_copy(&before, &root.new_rom("game-1", "own.zip")).await);
    assert_eq!(Some(copy.size_bytes), before.size_bytes);
    let after = client.stat(&own).await.unwrap().unwrap();
    assert_eq!((after.size_bytes, after.modified_at), (before.size_bytes, before.modified_at));

    println!("- an encrypted zip");
    let encrypted = local_file(&sample_zip(Some(ZIP_PASSWORD)));
    let stored = storage.publish(encrypted.path(), &root.new_rom("game-2", "encrypted.zip")).await.unwrap();
    let entry = client.stat(&stored.path.account_path()).await.unwrap().unwrap();
    let summary = inspect_remote_zip(&client, &entry, Some(Secret::new(ZIP_PASSWORD))).await.unwrap();
    assert!(summary.encrypted);
    let wrong = inspect_remote_zip(&client, &entry, Some(Secret::new("OtherZip99!"))).await;
    assert_eq!(code_of(wrong), ErrorCode::ZipPasswordIncorrect);

    println!("- a copy larger than the limit of an upload");
    let large = path("Own files/large.zip");
    let started = std::time::Instant::now();
    let source = client.stat(&large).await.unwrap().expect("run.py creates it");
    let copy = copied(storage.publish_copy(&source, &root.new_rom("game-3", "large.zip")).await);
    println!("  {} MiB in {:.1} s", copy.size_bytes >> 20, started.elapsed().as_secs_f32());
    assert!(copy.size_bytes > 1 << 30);

    let date = client.stat(&copy.path.account_path()).await.unwrap().unwrap().modified_at;
    println!("  the copy has the date of its source: {}", date == source.modified_at);
    let local = NamedTempFile::new().unwrap();
    storage.download_source(&before, local.path(), |_| {}).await.unwrap();
    assert_eq!(Some(local.as_file().metadata().unwrap().len()), before.size_bytes);

    println!("- an export of a build");
    let build = storage.entry(&first.path).await.unwrap();
    let exports = ["export-1", "export-2"].map(|id| root.export(id, "Pokémon: sample.zip"));
    for export in &exports {
        let stored = copied(storage.publish_copy(&build, export).await);
        assert_eq!((&stored.path, stored.size_bytes), (export, content.len() as u64));
    }
    let local = NamedTempFile::new().unwrap();
    let exported = storage.entry(&exports[0]).await.unwrap();
    storage.download_source(&exported, local.path(), |_| {}).await.unwrap();
    assert!(std::fs::read(local.path()).unwrap() == content);
    let after = client.stat(&first.path.account_path()).await.unwrap().unwrap();
    assert_eq!((after.size_bytes, after.modified_at), (build.size_bytes, build.modified_at));
    // One that failed takes its folder with it, and nothing of the other
    storage.delete_file(&exports[1], TrashUse::Skip).await.unwrap();
    let folders = client.list(&path("Backups/Recompilerr/downloads")).await.unwrap().unwrap();
    let names: Vec<_> = folders.iter().filter_map(|entry| entry.path.name()).collect();
    assert_eq!(names, ["export-1"]);

    println!("- the size of an upload, without sending it");
    let started = std::time::Instant::now();
    let checked = storage.check_upload_size(LARGE_BYTES).await;
    println!("  {:.1} s", started.elapsed().as_secs_f32());
    let has_limit = variable("WEBDAV_HAS_UPLOAD_LIMIT").is_some();
    if has_limit && variable("WEBDAV_HIDES_UPLOAD_LIMIT").is_none() {
        assert_eq!(code_of(checked), ErrorCode::CloudFileTooLarge);
    } else {
        checked.unwrap();
    }

    println!("- a large upload");
    let rom = root.new_rom("game-4", "upload.zip");
    if variable("WEBDAV_TAKES_PARTS").is_some() {
        check_upload_in_parts(&storage, &rom).await;
    } else if has_limit {
        let result = storage.publish(sparse_file(LARGE_BYTES).path(), &rom).await;
        assert_eq!(code_of(result), ErrorCode::CloudFileTooLarge);
    } else {
        let before = peak_memory();
        let started = std::time::Instant::now();
        let large = storage.publish(sparse_file(5 << 30).path(), &rom).await.unwrap();
        let growth = peak_memory() - before;
        println!("  5 GiB in {:.1} s, {} MiB more of memory", started.elapsed().as_secs_f32(), growth >> 20);
        assert!(growth < MAX_GROWTH_BYTES);
        storage.delete_file(&large.path, TrashUse::Keep).await.unwrap();
    }

    println!("- deletion");
    let folder = storage.resolve(&format!("{}/builds/game-1", storage.id())).unwrap();
    assert_eq!(code_of(storage.delete_file(&folder, TrashUse::Keep).await), ErrorCode::CloudProviderError);
    for (file, trash) in [
        (first.path, TrashUse::Keep),
        (stored.path, TrashUse::Keep),
        (copy.path, TrashUse::Skip),
    ] {
        storage.delete_file(&file, trash).await.unwrap();
        assert_eq!(client.stat(&file.account_path()).await.unwrap(), None);
        storage.delete_file(&file, trash).await.unwrap();
    }
    let builds = client.list(&folder.account_path()).await.unwrap();
    assert_eq!(builds.unwrap(), [], "the folder of the deleted build is still there");
    let old = storage.old_temporary_files().await.unwrap();
    storage.remove_leftovers(old, &[]).await;
    let leftovers = client.list(&path("Backups/Recompilerr/.recompilerr/tmp")).await.unwrap();
    assert_eq!(leftovers.unwrap(), [], "an upload left its temporary file");
    // Only what was deleted without skipping it, also after the uploads that failed
    if let Some(mut names) = names_in_the_trash().await {
        names.sort();
        println!("  in the trash: {names:?}");
        assert_eq!(names.len(), 2);
        assert!(names[0].starts_with("Pok") && names[1].starts_with("game-2_encrypted-"), "{names:?}");
    }
}

/// Nextcloud copies a file to its trash if that is on another disk, and here the disk is slow.
#[tokio::test]
#[ignore = "needs the servers of tests/webdav/run.py"]
async fn test_a_slow_deletion() {
    let Some(folder) = variable("WEBDAV_SLOW_FOLDER") else { return };
    let client = client(&variable("WEBDAV_PASSWORD").unwrap(), None);
    let root = StorageRoot::new(path(&format!("{folder}/Recompilerr")));
    let storage = WebdavStorage::connect(client.clone(), root.clone(), UNUSED).await.unwrap();
    let source = client.stat(&path("Own files/large.zip")).await.unwrap().expect("run.py creates it");
    let started = std::time::Instant::now();
    let copy = copied(storage.publish_copy(&source, &root.new_rom("game-1", "large.zip")).await);
    println!("- copied in {:.1} s", started.elapsed().as_secs_f32());

    let started = std::time::Instant::now();
    storage.delete_file(&copy.path, TrashUse::Keep).await.unwrap();
    println!("- deleted in {:.1} s", started.elapsed().as_secs_f32());
    assert!(started.elapsed() > std::time::Duration::from_secs(60), "the disk is too fast for this test");
    assert_eq!(client.stat(&copy.path.account_path()).await.unwrap(), None);
    let names = names_in_the_trash().await.unwrap();
    assert!(names.len() == 1 && names[0].starts_with("game-1_large-"), "{names:?}");
}

/// Sends the bytes of a build from `start`, as a browser that resumes its download does.
async fn download(lab: &WebdavLab, uri: &str, start: usize, etag: &str) -> (StatusCode, String, Vec<u8>) {
    let mut request = Request::builder().uri(uri).header("authorization", format!("Bearer {}", lab.user));
    if start > 0 {
        request = request.header("range", format!("bytes={start}-")).header("if-range", etag);
    }
    let response = lab.app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
    let (parts, body) = response.into_parts();
    let etag = parts.headers.get("etag").map_or("", |etag| etag.to_str().unwrap()).to_string();
    (parts.status, etag, body.collect().await.unwrap().to_bytes().to_vec())
}

/// Everything that a user does, through the API and with the providers of a normal server.
#[tokio::test]
#[ignore = "needs the servers of tests/webdav/run.py"]
async fn test_the_whole_path_of_a_game() {
    if variable("WEBDAV_ERROR").is_some() {
        return;
    }
    let (url, root) = (variable("WEBDAV_URL").unwrap(), "Whole path");
    let connection = target(&url, root);
    let client = WebdavClient::new(connection.credentials, WebdavTimeouts::default()).unwrap();
    let ca_certificate = variable("WEBDAV_CA").map(|path| std::fs::read_to_string(path).unwrap());
    let lab = WebdavLab::with_registry(CloudStorageRegistry::new_default()).await;
    lab.connect(json!({
        "url": url, "username": variable("WEBDAV_USER"), "password": variable("WEBDAV_PASSWORD"),
        "root_folder": root, "create_root_folder": true, "ca_certificate": ca_certificate,
    }))
    .await;
    let only_windows = json!({ "windows": true, "linux": false, "steamdeck": false, "macos": false });
    lab.show(json!({
        "cloud_storage_backend": "cloud", "cloud_zip_password": ZIP_PASSWORD, "target_os": only_windows,
    }))
    .await;

    for is_encrypted in [false, true] {
        lab.set_encryption(is_encrypted).await;
        let password = is_encrypted.then_some(ZIP_PASSWORD);
        let id = lab.upload("Sample", &sample_rom("synthetic rom", None)).await.id;
        lab.state.scheduler.execute_build_job(id.clone()).await;
        let game = lab.game(&id).await;
        assert_eq!((game.status, game.pending_uploads.len()), (GameStatus::Ready, 0), "{:?}", game.logs);
        assert_eq!((game.rom_encrypted, game.builds[0].encrypted), (is_encrypted, is_encrypted));

        let uri = format!("/api/v1/games/{id}/download?artifact_id={}", game.builds[0].id);
        let (status, mut etag, package) = download(&lab, &uri, 0, "").await;
        assert_eq!((status, package.len() as u64), (StatusCode::OK, game.builds[0].size_bytes));
        assert!(opens(&package, password));
        // Apache only has a strong ETag when the file is some seconds old
        for _ in 0..10 {
            if etag.is_empty() {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                etag = download(&lab, &uri, 0, "").await.1;
            }
        }
        assert!(!etag.is_empty(), "the download cannot be resumed");
        let (status, _, rest) = download(&lab, &uri, 20, &etag).await;
        assert_eq!(status, StatusCode::PARTIAL_CONTENT);
        assert!(rest == package[20..]);
        println!("- encrypted: {is_encrypted}");

        let export = lab.post(&format!("/api/v1/games/{id}/export-cloud"), Value::Null).await;
        assert_eq!(export["encrypted_aes256"], json!(is_encrypted));
        let (_, exported) = export["file_id"].as_str().unwrap().split_once('/').unwrap();
        let exported = path(&format!("{root}/{exported}"));
        assert_eq!(client.stat(&exported).await.unwrap().unwrap().size_bytes, Some(package.len() as u64));

        let files = [game.rom_path.unwrap(), game.builds[0].file_path.clone()].map(|uri| {
            let (_, file) = uri.strip_prefix("cloud://webdav/").unwrap().split_once('/').unwrap();
            path(&format!("{root}/{file}"))
        });
        for file in &files {
            assert!(client.stat(file).await.unwrap().is_some(), "{file:?}");
        }
        lab.delete_game(&id).await;
        for file in &files {
            assert_eq!(client.stat(file).await.unwrap(), None);
        }
        assert!(client.stat(&exported).await.unwrap().is_some(), "an export is of the user");
    }
}
