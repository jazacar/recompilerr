//! The WebDAV client and its safety rules, against a local server that also fails on purpose.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures::{Stream, StreamExt};
use recompilerr_server::data::model::coded_error::CodedError;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::trash_use::TrashUse;
use recompilerr_server::engine::cloud::webdav::account_path::AccountPath;
use recompilerr_server::engine::cloud::webdav::nextcloud_upload::{uploads_in_parts, PART_BYTES};
use recompilerr_server::engine::cloud::webdav::remote_zip::inspect_remote_zip;
use recompilerr_server::engine::cloud::webdav::storage_path::{StoragePath, StorageRoot};
use recompilerr_server::engine::cloud::webdav::webdav_client::WebdavClient;
use recompilerr_server::engine::cloud::webdav::webdav_credentials::WebdavCredentials;
use recompilerr_server::engine::cloud::webdav::webdav_storage::{CopyResult, MissingStorageId, WebdavStorage};
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use recompilerr_server::engine::storage::cloud_deletions::LONGEST_WORK;
use recompilerr_server::util::secret::Secret;
#[cfg(target_os = "linux")]
use recompilerr_server::util::upload_connection::with_send_limit;
use tempfile::NamedTempFile;
use tokio::runtime::Runtime;
use tokio::time::{sleep, timeout};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

use fakes::fake_webdav_server::{
    hours_ago, FakeWebdavServer, Fault, Flavor, PASSWORD, UPLOADS, USERNAME,
};

const ID_FILE: &str = "Recompilerr/.recompilerr/storage-id";
const ROM: &str = "Recompilerr/roms/game-1_My_Game.zip";
const UNUSED: MissingStorageId = MissingStorageId::CreateIfUnused { known: None };

fn timeouts() -> WebdavTimeouts {
    WebdavTimeouts {
        connect: Duration::from_secs(5),
        metadata: Duration::from_secs(5),
        idle: Duration::from_secs(1),
        finish_base: Duration::from_secs(4),
        finish_bytes_per_sec: 1 << 30,
        poll: Duration::from_millis(50),
        announce: Duration::from_millis(200),
        client_wait: Duration::from_secs(20),
        retry: Duration::from_millis(10),
    }
}

fn client(server: &FakeWebdavServer) -> WebdavClient {
    client_with(server, timeouts())
}

fn client_with(server: &FakeWebdavServer, timeouts: WebdavTimeouts) -> WebdavClient {
    let credentials = WebdavCredentials::new(&server.url, USERNAME, Secret::new(PASSWORD), None);
    WebdavClient::new(credentials.unwrap(), timeouts).unwrap()
}

fn root() -> StorageRoot {
    StorageRoot::new(path("/Recompilerr"))
}

fn path(raw: &str) -> AccountPath {
    AccountPath::parse(raw).unwrap()
}

fn rom() -> StoragePath {
    stored("roms/game-1_My_Game.zip")
}

/// The path of a file below the root folder.
fn stored(relative: &str) -> StoragePath {
    root().resolve(relative).unwrap()
}

async fn connect(
    server: &FakeWebdavServer,
    if_missing: MissingStorageId,
) -> Result<WebdavStorage, CodedError> {
    WebdavStorage::connect(client(server), root(), if_missing).await
}

/// A server with a new storage, and the requests since then.
async fn new_storage(flavor: Flavor) -> (FakeWebdavServer, WebdavStorage) {
    let server = FakeWebdavServer::start(flavor).await;
    let storage = connect(&server, UNUSED).await.unwrap();
    server.take_requests();
    (server, storage)
}

/// Larger than what the sockets keep in memory, so that a cut always finds the client sending.
fn sample_content() -> Vec<u8> {
    (0..12_000_000_u32).map(|i| (i / 7 % 251) as u8).collect()
}

fn local_file(content: &[u8]) -> NamedTempFile {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(content).unwrap();
    file
}

/// Copies a file as it is now.
async fn copy(
    server: &FakeWebdavServer,
    storage: &WebdavStorage,
    source: &str,
    target: &StoragePath,
) -> Result<CopyResult, CodedError> {
    let entry = client(server).stat(&path(source)).await.unwrap().unwrap();
    storage.publish_copy(&entry, target).await
}

fn stored_files(server: &FakeWebdavServer) -> Vec<String> {
    server.files().into_iter().filter(|file| file != ID_FILE).collect()
}

/// The uploads since the last look at the requests.
fn uploads(server: &FakeWebdavServer) -> Vec<String> {
    server.take_requests().into_iter().filter(|request| request.starts_with("PUT ")).collect()
}

async fn read_all(storage: &WebdavStorage, file: &StoragePath) -> std::io::Result<Vec<u8>> {
    let download = storage.download(file).await.map_err(std::io::Error::other)?;
    let size = download.size_bytes();
    let mut stream = download.into_stream();
    let mut content = Vec::new();
    while let Some(block) = stream.next().await {
        content.extend_from_slice(&block?);
    }
    assert_eq!(content.len() as u64, size);
    Ok(content)
}

async fn error_of_download(mut stream: impl Stream<Item = std::io::Result<Bytes>> + Unpin) -> String {
    loop {
        match stream.next().await.expect("it ended as if it were complete") {
            Ok(_) => {}
            Err(e) => break e.to_string(),
        }
    }
}

fn error_of<T>(result: Result<T, CodedError>) -> ErrorCode {
    let error = result.err().expect("it should fail");
    for secret in [PASSWORD, USERNAME, "127.0.0.1"] {
        assert!(!error.message.contains(secret), "{}", error.message);
    }
    error.code
}

// Upload

#[tokio::test]
async fn test_publish_gives_the_final_name_only_to_a_complete_file() {
    let content = sample_content();
    let file = local_file(&content);
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        let stored = storage.publish(file.path(), &rom()).await.unwrap();
        assert_eq!(stored.path, rom());
        assert_eq!(stored.size_bytes, content.len() as u64);
        assert!(server.read(ROM).unwrap() == content, "{flavor:?}");
        assert_eq!(stored_files(&server), [ROM], "{flavor:?}");
        assert_eq!(storage.reference(&stored.path), format!("{}/roms/game-1_My_Game.zip", storage.id()));

        // Nextcloud can take half a second for each one
        let requests = server.take_requests();
        let methods: Vec<_> = requests.iter().map(|r| r.split(' ').next().unwrap()).collect();
        assert_eq!(methods, ["GET", "MKCOL", "PUT", "PROPFIND", "MOVE", "PROPFIND"], "{flavor:?}");
        assert!(requests[2].starts_with("PUT Recompilerr/.recompilerr/tmp/"), "{requests:?}");
    }
}

/// The folder of a build never exists, and a missing one has a different error on each server.
#[tokio::test]
async fn test_publish_creates_the_folders_that_are_missing() {
    let file = local_file(b"synthetic build");
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        server.remove("Recompilerr/.recompilerr/tmp");
        let target = root().build("game-1", "build-1", "My Game (v1.0).zip");
        storage.publish(file.path(), &target).await.unwrap();
        let expected = "Recompilerr/builds/game-1/build-1/My_Game_v1.0.zip";
        assert_eq!(stored_files(&server), [expected], "{flavor:?}");
    }
}

/// Two uploads at once can create `roms/`. The second one gets 423 on Nextcloud and rclone, and 403 on
/// Apache.
#[tokio::test]
async fn test_a_folder_that_another_upload_creates_is_not_an_error() {
    let file = local_file(b"synthetic rom");
    let refused = [Fault::Refuse(423), Fault::Refuse(503), Fault::LoseAnswer];
    for fault in [403, 423, 500].map(Fault::AnswerAfterWork).into_iter().chain(refused) {
        let (server, storage) = new_storage(Flavor::Nextcloud).await;
        server.fail_next("MKCOL", fault);
        let stored = storage.publish(file.path(), &rom()).await;
        assert_eq!(stored.map(|stored| stored.path), Ok(rom()), "{fault:?}");
    }

    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    for _ in 0..3 {
        server.fail_next("MKCOL", Fault::Refuse(403));
    }
    assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudPermissionDenied);
    assert!(!server.take_requests().iter().any(|request| request.starts_with("PUT")));
}

#[tokio::test]
async fn test_a_failed_upload_leaves_nothing() {
    let file = local_file(&sample_content());
    for (fault, code, attempts) in [
        (Fault::Cut(1_000_000), ErrorCode::CloudUnreachable, 2),
        (Fault::Freeze(1_000_000), ErrorCode::CloudUnreachable, 2),
        (Fault::Truncate(1_000_000), ErrorCode::CloudProviderError, 1),
        (Fault::Refuse(401), ErrorCode::CloudCredentialsRejected, 1),
        (Fault::Refuse(403), ErrorCode::CloudPermissionDenied, 1),
        (Fault::Refuse(413), ErrorCode::CloudFileTooLarge, 1),
        (Fault::Refuse(423), ErrorCode::CloudFileLocked, 1),
        (Fault::Refuse(507), ErrorCode::CloudStorageFull, 1),
        (Fault::Refuse(302), ErrorCode::CloudRedirectRefused, 1),
        // They have the code of a cut, but they are answers
        (Fault::Refuse(408), ErrorCode::CloudUnreachable, 1),
        (Fault::Refuse(429), ErrorCode::CloudUnreachable, 1),
        (Fault::Refuse(502), ErrorCode::CloudUnreachable, 1),
        (Fault::Refuse(503), ErrorCode::CloudUnreachable, 1),
        (Fault::Refuse(504), ErrorCode::CloudUnreachable, 1),
        (Fault::Refuse(500), ErrorCode::CloudProviderError, 1),
    ] {
        let (server, storage) = new_storage(Flavor::ModDav).await;
        for _ in 0..attempts {
            server.fail_next("PUT", fault);
        }
        assert_eq!(error_of(storage.publish(file.path(), &rom()).await), code, "{fault:?}");
        assert_eq!(stored_files(&server), [""; 0], "{fault:?}");
        assert_eq!(uploads(&server).len(), attempts, "{fault:?}");
    }
}

/// The temporary folder is missing, and the server cannot create it.
#[tokio::test]
async fn test_an_upload_does_not_start_again_because_of_its_folder() {
    let file = local_file(&sample_content());
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.fail_next("PUT", Fault::Refuse(409));
    // `roms/` is created before the upload
    server.fail_next("MKCOL", Fault::AnswerLate(Duration::ZERO));
    for _ in 0..3 {
        server.fail_next("MKCOL", Fault::Refuse(503));
    }
    assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudUnreachable);
    assert_eq!(uploads(&server).len(), 1);
}

/// The server can still have the first file open, so the second one has another name.
#[tokio::test]
async fn test_an_upload_that_is_cut_starts_again_once() {
    let content = sample_content();
    let file = local_file(&content);
    for flavor in Flavor::ALL {
        for fault in [Fault::Cut(1_000_000), Fault::Freeze(1_000_000)] {
            let (server, storage) = new_storage(flavor).await;
            server.fail_next("PUT", fault);
            storage.publish(file.path(), &rom()).await.unwrap();
            assert!(server.read(ROM).unwrap() == content, "{flavor:?}: {fault:?}");
            assert_eq!(stored_files(&server), [ROM], "{flavor:?}: {fault:?}");
            let uploads = uploads(&server);
            assert!(uploads.len() == 2 && uploads[0] != uploads[1], "{uploads:?}");
        }
    }
}

/// The disk of the server can be another one after a cut.
#[tokio::test]
async fn test_a_cut_upload_only_starts_again_in_the_same_storage() {
    let file = local_file(&sample_content());
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.fail_next("PUT", Fault::Cut(1_000_000));
    // The ID is read before each upload
    server.fail_next("GET", Fault::AnswerLate(Duration::ZERO));
    server.fail_next("GET", Fault::Refuse(404));
    let error = error_of(storage.publish(file.path(), &rom()).await);
    assert_eq!(error, ErrorCode::CloudStorageIdMissing);
    assert_eq!(uploads(&server).len(), 1);
    assert_eq!(stored_files(&server), [""; 0]);
}

/// What a second upload leaves has its own name.
#[tokio::test]
async fn test_the_files_of_both_attempts_are_deleted_later() {
    let file = local_file(&sample_content());
    for faults in [1, 2] {
        let (server, storage) = new_storage(Flavor::Rclone).await;
        for _ in 0..faults {
            server.fail_next("PUT", Fault::Freeze(1_000_000));
        }
        server.always_refuse("MOVE", 503);
        server.always_refuse("DELETE", 503);
        storage.publish(file.path(), &rom()).await.unwrap_err();
        assert_eq!(stored_files(&server).len(), 2);

        let server = server.start_for_same_files().await;
        let storage = WebdavStorage::connect(client(&server), root(), UNUSED).await.unwrap();
        for left in stored_files(&server) {
            server.write_dated(&left, b"partial", hours_ago(25));
        }
        let old = storage.old_temporary_files().await.unwrap();
        assert_eq!(old.len(), 2);
        storage.remove_leftovers(old, &[rom()]).await;
        assert_eq!(stored_files(&server).len(), 2, "both are of a file that is in use");
        storage.delete_file(&rom(), TrashUse::Skip).await.unwrap();
        assert_eq!(stored_files(&server), [""; 0]);
    }
}

/// A server that waits for its disk reads nothing. By default, the HTTP client told the kernel to cut
/// that connection after 30 seconds, although the server is alive.
#[tokio::test]
async fn test_a_pause_of_the_server_does_not_cut_an_upload() {
    let content = sample_content();
    let file = local_file(&content);
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.fail_next("PUT", Fault::Pause(1_000_000, Duration::from_millis(700)));
    storage.publish(file.path(), &rom()).await.unwrap();
    assert!(server.read(ROM).unwrap() == content);
    assert_eq!(uploads(&server).len(), 1);
    #[cfg(target_os = "linux")]
    {
        let limits = fakes::send_limits::send_limits_to(&server.url);
        assert!(!limits.is_empty() && limits.iter().all(Duration::is_zero), "{limits:?}");
    }
}

#[test]
fn test_a_busy_disk_has_minutes() {
    let limits = WebdavTimeouts::default();
    let minutes = |minutes: u64| Duration::from_secs(minutes * 60);
    assert_eq!((limits.idle, limits.finish(0)), (minutes(5), minutes(5)));
    // The slowest `PROPFIND` that was measured, on a server with a busy disk, took 46 seconds
    assert_eq!(limits.metadata, minutes(2));
    assert!(limits.metadata * 3 > limits.idle, "its three tries end before the upload does");
}

/// The server has the whole file, but is too busy to say it.
#[tokio::test]
async fn test_a_silent_server_does_not_lose_an_upload() {
    let content = sample_content();
    let file = local_file(&content);
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let times = WebdavTimeouts { metadata: Duration::from_millis(500), ..timeouts() };
    let storage = WebdavStorage::connect(client_with(&server, times), root(), UNUSED).await.unwrap();
    server.take_requests();
    for _ in 0..2 {
        server.fail_next("PROPFIND", Fault::AnswerLate(Duration::from_secs(600)));
    }
    storage.publish(file.path(), &rom()).await.unwrap();
    assert!(server.read(ROM).unwrap() == content);
    assert_eq!(uploads(&server).len(), 1);
}

/// Why `TCP_USER_TIMEOUT` cannot be a short one: the kernel also counts the time of a server that
/// answers that it cannot take more now.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_the_kernel_cuts_a_server_that_is_alive() {
    let server = FakeWebdavServer::start(Flavor::ModDav).await;
    let upload = async |limit| {
        server.fail_next("PUT", Fault::Pause(1_000_000, Duration::from_secs(3)));
        let http = with_send_limit(reqwest::Client::builder(), limit).build().unwrap();
        let request = http.put(format!("{}file", server.url)).basic_auth(USERNAME, Some(PASSWORD));
        request.body(vec![0; 60 << 20]).send().await.map(|answer| answer.status().is_success())
    };
    let (short, none) = tokio::join!(upload(Some(Duration::from_secs(1))), upload(None));
    assert!(short.is_err(), "{short:?}");
    assert!(none.unwrap());
}

/// Nextcloud copies a file to its trash if that is on another disk, or if another account shares the
/// folder.
#[tokio::test]
async fn test_a_deletion_has_more_time_for_a_large_file() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let metadata = Duration::from_millis(300);
    let times = WebdavTimeouts { metadata, finish_base: metadata, finish_bytes_per_sec: 1 << 20, ..timeouts() };
    let client = client_with(&server, times);
    let storage = WebdavStorage::connect(client, root(), UNUSED).await.unwrap();
    let slow = Fault::AnswerLate(Duration::from_millis(900));
    server.write_zeros(ROM, 5 << 20);
    server.fail_next("DELETE", slow);
    storage.delete_file(&rom(), TrashUse::Keep).await.unwrap();
    assert_eq!(server.trash(), [ROM]);

    // With a small file, this client leaves. The server goes on, and nothing starts again
    server.write(ROM, b"small");
    server.fail_next("DELETE", slow);
    server.take_requests();
    assert_eq!(error_of(storage.delete_file(&rom(), TrashUse::Keep).await), ErrorCode::CloudUnreachable);
    assert_eq!(error_of(storage.delete_file(&rom(), TrashUse::Keep).await), ErrorCode::CloudFileLocked);
    while server.read(ROM).is_some() {
        sleep(Duration::from_millis(20)).await;
    }
    storage.delete_file(&rom(), TrashUse::Keep).await.unwrap();
    assert_eq!(server.trash(), [ROM, ROM]);
    let requests = server.take_requests();
    assert_eq!(requests.iter().filter(|request| request.starts_with("DELETE")).count(), 2, "{requests:?}");
}

/// The server has the file, but its answer says otherwise or never comes. Sending gigabytes again
/// would end in the same way.
#[tokio::test]
async fn test_a_lost_answer_does_not_lose_the_upload() {
    let content = sample_content();
    let file = local_file(&content);
    let later = Fault::WorkLater(Duration::from_millis(300));
    // Longer than a transfer can be stopped, because the server still works on the file
    let late = Fault::AnswerLate(Duration::from_millis(1500));
    for method in ["PUT", "MOVE"] {
        for fault in [Fault::LoseAnswer, Fault::AnswerAfterWork(500), Fault::AnswerAfterWork(504), later, late] {
            let (server, storage) = new_storage(Flavor::Nextcloud).await;
            server.fail_next(method, fault);
            let stored = storage.publish(file.path(), &rom()).await;
            assert_eq!(stored.unwrap().path, rom(), "{method} {fault:?}");
            assert!(server.read(ROM).unwrap() == content, "{method} {fault:?}");
            assert_eq!(stored_files(&server), [ROM], "{method} {fault:?}");
            // It waits for the answer, instead of taking it for lost
            if matches!(fault, Fault::AnswerLate(_)) {
                let requests = server.take_requests();
                assert_eq!(requests.iter().filter(|r| r.starts_with("PROPFIND")).count(), 2);
            }
        }
    }
}

/// The time that the server has to end its work starts after the upload, which can take hours.
#[tokio::test]
async fn test_a_slow_upload_leaves_time_for_the_work_of_the_server() {
    let content = sample_content();
    let file = local_file(&content);
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let finish_base = Duration::from_millis(400);
    let times = WebdavTimeouts { finish_base, idle: Duration::from_secs(5), ..timeouts() };
    let client = client_with(&server, times);
    let storage = WebdavStorage::connect(client, root(), UNUSED).await.unwrap();
    server.take_requests();

    let (upload, work) = (Duration::from_millis(700), Duration::from_millis(100));
    server.fail_next("PUT", Fault::SlowUploadAndWorkLater(upload, work));
    let stored = storage.publish(file.path(), &rom()).await;
    assert_eq!(stored.map(|stored| stored.path), Ok(rom()));
    assert!(server.read(ROM).unwrap() == content);
    assert_eq!(uploads(&server).len(), 1);
}

#[tokio::test]
async fn test_a_move_that_did_nothing_is_tried_again() {
    let file = local_file(b"synthetic rom");
    // The first one still holds the file, or has part of it with its final name
    for second in [423, 412] {
        let (server, storage) = new_storage(Flavor::Nextcloud).await;
        server.fail_next("MOVE", Fault::Refuse(503));
        server.fail_next("MOVE", Fault::Refuse(second));
        storage.publish(file.path(), &rom()).await.unwrap();
        assert_eq!(stored_files(&server), [ROM], "{second}");
    }

    // Not forever, and without the final name
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    for _ in 0..3 {
        server.fail_next("MOVE", Fault::Refuse(503));
    }
    let other = stored("roms/game-2_Other.zip");
    assert_eq!(error_of(storage.publish(file.path(), &other).await), ErrorCode::CloudUnreachable);
    assert!(!stored_files(&server).iter().any(|file| file.contains("game-2")));

    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.fail_next("MOVE", Fault::Refuse(403));
    assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudPermissionDenied);
    assert_eq!(stored_files(&server), [""; 0]);
}

#[tokio::test]
async fn test_publish_never_replaces_what_has_its_name() {
    let file = local_file(b"new content");
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        server.write(ROM, b"other file");
        assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudProviderError);
        assert_eq!(server.read(ROM).unwrap(), b"other file", "{flavor:?}");
        assert_eq!(stored_files(&server), [ROM], "{flavor:?}");

        server.remove(ROM);
        let inside = format!("{ROM}/inside.zip");
        server.write(&inside, b"inside a folder");
        assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudProviderError);
        assert_eq!(stored_files(&server), [inside.as_str()], "{flavor:?}");
    }
}

/// The server only answers before the content if it refuses the size.
#[tokio::test]
async fn test_the_size_of_an_upload_is_checked_without_sending_it() {
    const MIB: u64 = 1 << 20;
    // Nextcloud takes a large file in parts, see `test_the_parts_are_checked_without_sending_them`
    for flavor in [Flavor::ModDav, Flavor::Rclone] {
        let (server, storage) = new_storage(flavor).await;
        server.set_upload_limit(Some(1 << 30));
        let started = Instant::now();
        let error = error_of(storage.check_upload_size(1025 * MIB).await);
        assert_eq!(error, ErrorCode::CloudFileTooLarge, "{flavor:?}");
        assert!(started.elapsed() < timeouts().announce, "{flavor:?}: it waited after the answer");
        storage.check_upload_size(1024 * MIB).await.unwrap();
        sleep(Duration::from_millis(50)).await;
        assert_eq!(stored_files(&server), [""; 0], "{flavor:?}");
        assert_eq!(server.trash(), [""; 0]);

        // One that is not announced, because it is small
        server.take_requests();
        storage.check_upload_size(MIB).await.unwrap();
        assert_eq!(server.take_requests(), [""; 0]);
    }

    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.remove(ID_FILE);
    server.create_folder("Recompilerr/roms");
    assert_eq!(error_of(storage.check_upload_size(300 * MIB).await), ErrorCode::CloudStorageIdMissing);
    // The upload would get the same answer
    for (status, code) in [
        (507, ErrorCode::CloudStorageFull),
        (503, ErrorCode::CloudUnreachable),
        (500, ErrorCode::CloudProviderError),
        (207, ErrorCode::CloudProviderError),
    ] {
        let (server, storage) = new_storage(Flavor::ModDav).await;
        server.fail_next("PUT", Fault::Refuse(status));
        assert_eq!(error_of(storage.check_upload_size(300 * MIB).await), code);
    }
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.reject_everyone();
    let error = error_of(storage.check_upload_size(300 * MIB).await);
    assert_eq!(error, ErrorCode::CloudCredentialsRejected);
}

// Upload in parts

const TEST_PART: u64 = 5_000_000;
/// Of `sample_content`
const PARTS: usize = 3;
const NO_FAULT: Fault = Fault::AnswerLate(Duration::ZERO);

/// `new_storage` on Nextcloud, with parts of `TEST_PART`, and with the parts of another program.
async fn storage_with_parts() -> (FakeWebdavServer, WebdavStorage) {
    let (server, _) = new_storage(Flavor::Nextcloud).await;
    server.write(&other_parts(), b"of another program");
    let storage = open_with_parts(&server, timeouts()).await;
    server.take_requests();
    (server, storage)
}

async fn open_with_parts(server: &FakeWebdavServer, timeouts: WebdavTimeouts) -> WebdavStorage {
    let client = client_with(server, timeouts).with_part_bytes(TEST_PART);
    WebdavStorage::connect(client, root(), UNUSED).await.unwrap()
}

fn other_parts() -> String {
    format!("{UPLOADS}/web-file-upload-1/1")
}

/// The files of Recompilerr, also the parts, after a look at the ones of the other program.
fn own_files(server: &FakeWebdavServer) -> Vec<String> {
    let mut files = stored_files(server);
    let count = files.len();
    files.retain(|file| *file != other_parts());
    assert_eq!(files.len(), count - 1, "the parts of another program are gone");
    files
}

/// How many times each part was sent.
fn sent_parts(requests: &[String]) -> Vec<usize> {
    let count = |part: usize| {
        let name = format!("/{part:05}");
        requests.iter().filter(|r| r.starts_with("parts:PUT ") && r.ends_with(&name)).count()
    };
    (1..=PARTS).map(count).collect()
}

fn methods(requests: &[String]) -> Vec<&str> {
    requests.iter().map(|request| request.split(' ').next().unwrap()).collect()
}

fn single_uploads(requests: &[String]) -> usize {
    requests.iter().filter(|request| request.starts_with("PUT ")).count()
}

fn has_parts_folder(server: &FakeWebdavServer) -> bool {
    server.paths().iter().any(|path| path.starts_with(&format!("{UPLOADS}/recompilerr-")))
}

#[tokio::test]
async fn test_a_large_file_goes_to_nextcloud_in_parts() {
    let content = sample_content();
    let file = local_file(&content);
    let (server, storage) = storage_with_parts().await;
    // The whole file would be refused
    server.set_upload_limit(Some(TEST_PART as usize));
    let stored = storage.publish(file.path(), &rom()).await.unwrap();
    assert_eq!((stored.path, stored.size_bytes), (rom(), content.len() as u64));
    assert!(server.read(ROM).unwrap() == content);
    assert_eq!(own_files(&server), [ROM]);
    assert!(!has_parts_folder(&server));

    let requests = server.take_requests();
    let expected = [
        "GET", "MKCOL", "MKCOL", "parts:MKCOL", "parts:PUT", "parts:PUT", "parts:PUT", "GET", "DELETE",
        "parts:MOVE", "PROPFIND", "MOVE", "PROPFIND",
    ];
    assert_eq!(methods(&requests), expected);
    assert_eq!(server.trash(), [""; 0]);

    // One that is not larger than a part
    let small = local_file(&content[..TEST_PART as usize]);
    storage.publish(small.path(), &stored_rom("small")).await.unwrap();
    let requests = server.take_requests();
    assert_eq!(methods(&requests), ["GET", "MKCOL", "PUT", "PROPFIND", "MOVE", "PROPFIND"]);
}

fn stored_rom(name: &str) -> StoragePath {
    stored(&format!("roms/{name}.zip"))
}

/// Some servers have the addresses of Nextcloud without its protocol. The others are never asked.
#[tokio::test]
async fn test_a_server_without_parts_gets_a_single_upload() {
    let content = sample_content();
    let file = local_file(&content);
    let others = Flavor::ALL.map(|flavor| (flavor, 405));
    let refusals = [403, 404, 409, 410, 501].map(|status| (Flavor::Nextcloud, status));
    for (flavor, status) in others.into_iter().chain(refusals) {
        let (server, _) = new_storage(flavor).await;
        server.disable_parts(status);
        let storage = open_with_parts(&server, timeouts()).await;
        server.take_requests();
        storage.publish(file.path(), &rom()).await.unwrap();
        assert!(server.read(ROM).unwrap() == content, "{flavor:?} {status}");
        assert_eq!(stored_files(&server), [ROM], "{flavor:?} {status}");
        let requests = server.take_requests();
        assert_eq!(single_uploads(&requests), 1, "{flavor:?} {status}");
        let has_asked = requests.iter().any(|request| request.starts_with("parts:"));
        assert_eq!(has_asked, flavor == Flavor::Nextcloud);
    }
}

#[tokio::test]
async fn test_only_the_part_that_is_cut_is_sent_again() {
    let content = sample_content();
    let file = local_file(&content);
    for fault in [Fault::Cut(1_000_000), Fault::Freeze(1_000_000), Fault::LoseAnswer] {
        let (server, storage) = storage_with_parts().await;
        server.fail_next("parts:PUT", NO_FAULT);
        server.fail_next("parts:PUT", fault);
        server.fail_next("parts:PUT", Fault::Cut(2_000_000));
        // Nextcloud can still have the part locked by the request that was cut
        server.fail_next("parts:PUT", Fault::Refuse(423));
        storage.publish(file.path(), &rom()).await.unwrap();
        assert!(server.read(ROM).unwrap() == content, "{fault:?}");
        assert_eq!(own_files(&server), [ROM], "{fault:?}");
        assert_eq!(sent_parts(&server.take_requests()), [1, 4, 1], "{fault:?}");
    }

    let (server, storage) = storage_with_parts().await;
    server.fail_next("parts:PUT", NO_FAULT);
    for _ in 0..5 {
        server.fail_next("parts:PUT", Fault::Cut(1_000_000));
    }
    assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudUnreachable);
    assert_eq!(sent_parts(&server.take_requests()), [1, 5, 0]);
    assert_eq!(own_files(&server), [""; 0]);
    assert!(!has_parts_folder(&server));
}

#[tokio::test]
async fn test_a_part_that_the_server_refuses_is_not_sent_again() {
    let file = local_file(&sample_content());
    for (status, code) in [
        (401, ErrorCode::CloudCredentialsRejected),
        (403, ErrorCode::CloudPermissionDenied),
        // Their folder is gone, which does not mean that the server takes no parts
        (404, ErrorCode::CloudProviderError),
        (413, ErrorCode::CloudFileTooLarge),
        (423, ErrorCode::CloudFileLocked),
        (429, ErrorCode::CloudUnreachable),
        (500, ErrorCode::CloudProviderError),
        (503, ErrorCode::CloudUnreachable),
        (507, ErrorCode::CloudStorageFull),
    ] {
        let (server, storage) = storage_with_parts().await;
        server.fail_next("parts:PUT", NO_FAULT);
        server.fail_next("parts:PUT", Fault::Refuse(status));
        assert_eq!(error_of(storage.publish(file.path(), &rom()).await), code, "{status}");
        let requests = server.take_requests();
        assert_eq!((sent_parts(&requests), single_uploads(&requests)), (vec![1, 1, 0], 0), "{status}");
        assert_eq!(own_files(&server), [""; 0], "{status}");
        assert!(!has_parts_folder(&server), "{status}");
    }
}

/// A proxy that does not wait for the server, with a part and with the join.
#[tokio::test]
async fn test_an_unclear_answer_about_the_parts_is_checked() {
    let content = sample_content();
    let file = local_file(&content);
    let later = Fault::WorkLater(Duration::from_millis(300));
    for (method, fault) in [
        ("parts:PUT", later),
        ("parts:PUT", Fault::AnswerAfterWork(500)),
        ("parts:MOVE", later),
        ("parts:MOVE", Fault::LoseAnswer),
        ("parts:MOVE", Fault::AnswerAfterWork(500)),
        ("parts:MOVE", Fault::AnswerAfterWork(504)),
    ] {
        let (server, storage) = storage_with_parts().await;
        server.fail_next(method, fault);
        storage.publish(file.path(), &rom()).await.unwrap();
        assert!(server.read(ROM).unwrap() == content, "{method} {fault:?}");
        assert_eq!(own_files(&server), [ROM], "{method} {fault:?}");
        let requests = server.take_requests();
        assert_eq!(sent_parts(&requests), [1; PARTS], "{method} {fault:?}");
        assert_eq!(requests.iter().filter(|r| r.starts_with("parts:MOVE")).count(), 1);
    }
}

#[tokio::test]
async fn test_a_join_that_fails_leaves_nothing() {
    let file = local_file(&sample_content());
    for (method, fault, code) in [
        ("parts:MOVE", Fault::Refuse(404), ErrorCode::CloudProviderError),
        ("parts:MOVE", Fault::Refuse(423), ErrorCode::CloudFileLocked),
        ("parts:MOVE", Fault::Refuse(500), ErrorCode::CloudProviderError),
        ("parts:MOVE", Fault::Refuse(507), ErrorCode::CloudStorageFull),
        // The server did nothing, and says it in no way
        ("parts:MOVE", Fault::Refuse(504), ErrorCode::CloudUnreachable),
        // The sizes of the parts are not the one of the file
        ("parts:PUT", Fault::Truncate(1_000_000), ErrorCode::CloudProviderError),
    ] {
        let (server, _) = storage_with_parts().await;
        let finish_base = Duration::from_millis(300);
        let storage = open_with_parts(&server, WebdavTimeouts { finish_base, ..timeouts() }).await;
        server.fail_next(method, fault);
        assert_eq!(error_of(storage.publish(file.path(), &rom()).await), code, "{fault:?}");
        assert_eq!(single_uploads(&server.take_requests()), 0, "{fault:?}");
        assert_eq!(own_files(&server), [""; 0], "{fault:?}");
        assert!(!has_parts_folder(&server), "{fault:?}");
    }
}

/// The disk of the server can be another one after hours of parts, which are outside it.
#[tokio::test]
async fn test_the_parts_are_only_joined_in_the_same_storage() {
    let file = local_file(&sample_content());
    let (server, storage) = storage_with_parts().await;
    server.fail_next("GET", NO_FAULT);
    server.fail_next("GET", Fault::Refuse(404));
    let error = error_of(storage.publish(file.path(), &rom()).await);
    assert_eq!(error, ErrorCode::CloudStorageIdMissing);
    assert!(!server.take_requests().iter().any(|request| request.starts_with("parts:MOVE")));
    assert_eq!(own_files(&server), [""; 0]);
}

#[tokio::test]
async fn test_a_file_in_parts_never_replaces_another_one() {
    let file = local_file(&sample_content());
    let (server, storage) = storage_with_parts().await;
    server.write(ROM, b"another game");
    assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudProviderError);
    assert_eq!(server.read(ROM).unwrap(), b"another game");
    assert_eq!(own_files(&server), [ROM]);
}

/// The server stops in the middle. Later, or after it starts again, it deletes the file or uploads it.
#[tokio::test]
async fn test_the_parts_of_a_crash_are_deleted() {
    let content = sample_content();
    let file = local_file(&content);
    let forever = Duration::from_secs(600);
    for uploads_again in [false, true] {
        for (method, fault) in [("parts:PUT", Fault::Freeze(100)), ("parts:MOVE", Fault::AnswerLate(forever))] {
            let (server, storage) = storage_with_parts().await;
            if method == "parts:PUT" {
                server.fail_next(method, NO_FAULT);
            }
            server.fail_next(method, fault);
            {
                let target = rom();
                let publish = storage.publish(file.path(), &target);
                let mut requests = Vec::new();
                let progress = async {
                    let count = if method == "parts:PUT" { 2 } else { 1 };
                    while requests.iter().filter(|r: &&String| r.starts_with(method)).count() < count {
                        requests.extend(server.take_requests());
                        sleep(Duration::from_millis(5)).await;
                    }
                };
                tokio::select! {
                    result = publish => panic!("{method}: {result:?}"),
                    _ = timeout(Duration::from_secs(10), progress) => {}
                }
            }
            assert!(has_parts_folder(&server), "{method}");

            let storage = open_with_parts(&server, timeouts()).await;
            if uploads_again {
                storage.publish(file.path(), &rom()).await.unwrap();
                assert!(server.read(ROM).unwrap() == content, "{method}");
                assert_eq!(own_files(&server), [ROM], "{method}");
            } else {
                storage.delete_file(&rom(), TrashUse::Skip).await.unwrap();
                assert_eq!(own_files(&server), [""; 0], "{method}");
            }
            assert!(!has_parts_folder(&server), "{method}");
        }
    }
}

/// While the parts cannot be deleted, the server could still join them.
#[tokio::test]
async fn test_a_deletion_waits_for_the_parts() {
    let (server, storage) = storage_with_parts().await;
    for (status, code) in [(423, ErrorCode::CloudFileLocked), (503, ErrorCode::CloudUnreachable)] {
        server.fail_next("parts:DELETE", Fault::Refuse(status));
        assert_eq!(error_of(storage.delete_file(&rom(), TrashUse::Skip).await), code);
    }
    // A server without them
    for status in [403, 405] {
        server.fail_next("parts:DELETE", Fault::Refuse(status));
        storage.delete_file(&rom(), TrashUse::Skip).await.unwrap();
    }
    // Only a file that never was in the library can have parts
    server.write(ROM, b"rom");
    server.take_requests();
    storage.delete_file(&rom(), TrashUse::Keep).await.unwrap();
    assert!(!server.take_requests().iter().any(|request| request.starts_with("parts:")));
}

#[tokio::test]
async fn test_the_parts_are_checked_without_sending_them() {
    const LARGE: u64 = 20 << 30;
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.set_upload_limit(Some(1 << 30));
    storage.check_upload_size(LARGE).await.unwrap();
    assert!(!has_parts_folder(&server));
    let requests = server.take_requests();
    let expected = ["GET", "MKCOL", "parts:MKCOL", "parts:PUT", "parts:DELETE"];
    assert_eq!(methods(&requests), expected);

    server.set_upload_limit(Some(PART_BYTES as usize - 1));
    assert_eq!(error_of(storage.check_upload_size(LARGE).await), ErrorCode::CloudFileTooLarge);
    server.set_upload_limit(None);
    server.fail_next("parts:PUT", Fault::Refuse(507));
    assert_eq!(error_of(storage.check_upload_size(LARGE).await), ErrorCode::CloudStorageFull);
    assert!(!has_parts_folder(&server));

    // Then it is about the whole file
    server.disable_parts(404);
    server.set_upload_limit(Some(1 << 30));
    assert_eq!(error_of(storage.check_upload_size(LARGE).await), ErrorCode::CloudFileTooLarge);

    // Nothing is created in a folder where the disk is not mounted
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.unmount();
    storage.check_upload_size(LARGE).await.unwrap_err();
    assert_eq!(server.paths(), [""; 0]);
}

#[test]
fn test_the_address_says_who_takes_parts() {
    for (url, expected) in [
        ("https://cloud.example/remote.php/dav/files/sample-user/", true),
        ("https://cloud.example/nextcloud/remote.php/dav/files/sample%20user", true),
        ("https://cloud.example/remote.php/dav/files/sample-user/Games/", true),
        ("https://cloud.example/remote.php/dav/files/", false),
        ("https://cloud.example/remote.php/webdav/", false),
        ("https://nas.example/dav/files/", false),
        ("not an address", false),
    ] {
        assert_eq!(uploads_in_parts(url), expected, "{url}");
    }
    // The limits of the protocol, and the ones that many servers and proxies have
    const { assert!(PART_BYTES > 5_000_000 && PART_BYTES < 100_000_000) };
}

#[tokio::test]
async fn test_an_empty_or_missing_local_file_is_not_sent() {
    let (server, storage) = new_storage(Flavor::Rclone).await;
    let file = local_file(b"");
    assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudProviderError);
    let missing = file.path().with_extension("missing");
    assert_eq!(storage.publish(&missing, &rom()).await.unwrap_err().code, ErrorCode::InternalError);
    assert_eq!(server.take_requests(), [""; 0]);
}

#[tokio::test]
async fn test_leftovers_are_removed_after_a_day() {
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    // The temporary file of a copy that is running, with the date of its source
    let file = local_file(b"synthetic rom");
    let running = stored("roms/running.zip");
    server.fail_next("MOVE", Fault::Refuse(503));
    server.fail_next("MOVE", Fault::Refuse(503));
    server.fail_next("MOVE", Fault::Refuse(503));
    storage.publish(file.path(), &running).await.unwrap_err();
    let in_use = stored_files(&server).remove(0);
    server.write_dated(&in_use, b"partial", hours_ago(500));

    server.write_dated("Recompilerr/.recompilerr/tmp/old", b"partial", hours_ago(25));
    server.write_dated("Recompilerr/.recompilerr/tmp/recent", b"partial", hours_ago(23));
    server.write_dated(ROM, b"rom", hours_ago(1000));
    let recent = "Recompilerr/.recompilerr/tmp/recent";
    let old = storage.old_temporary_files().await.unwrap();
    storage.remove_leftovers(old, std::slice::from_ref(&running)).await;
    let mut left = [in_use.as_str(), recent, ROM];
    left.sort();
    assert_eq!(stored_files(&server), left);

    let old = storage.old_temporary_files().await.unwrap();
    storage.remove_leftovers(old, &[rom()]).await;
    assert_eq!(stored_files(&server), [recent, ROM]);
}

/// Another disk can be mounted in the same folder, with a storage of somebody else.
#[tokio::test]
async fn test_the_leftovers_of_another_storage_are_not_touched() {
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.write_dated("Recompilerr/.recompilerr/tmp/old", b"partial", hours_ago(500));
    for (id, code) in [
        (Some(Uuid::new_v4()), ErrorCode::CloudStorageMismatch),
        (None, ErrorCode::CloudStorageIdMissing),
    ] {
        match id {
            Some(id) => server.write(ID_FILE, id.to_string().as_bytes()),
            None => server.remove(ID_FILE),
        }
        assert_eq!(error_of(storage.old_temporary_files().await), code);
    }
}

/// A file that never was in the library can be under any of its two names, or in none.
#[tokio::test]
async fn test_a_deletion_that_skips_the_trash_also_deletes_the_temporary_file() {
    let file = local_file(b"synthetic rom");
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        for _ in 0..3 {
            server.fail_next("MOVE", Fault::Refuse(503));
        }
        storage.publish(file.path(), &rom()).await.unwrap_err();
        assert_eq!(stored_files(&server).len(), 1, "a move in progress could still need it");
        storage.delete_file(&rom(), TrashUse::Skip).await.unwrap();
        assert_eq!(stored_files(&server), [""; 0], "{flavor:?}");
        storage.delete_file(&rom(), TrashUse::Skip).await.unwrap();

        // While the temporary file cannot be deleted, the other one could still appear
        server.write("Recompilerr/roms/other.zip", b"other");
        storage.publish(file.path(), &rom()).await.unwrap();
        server.always_refuse("DELETE", 423);
        let error = error_of(storage.delete_file(&rom(), TrashUse::Skip).await);
        assert_eq!(error, ErrorCode::CloudFileLocked);
    }
}

// Copy inside the server

#[tokio::test]
async fn test_a_copy_of_a_file_of_the_user_only_reads_it() {
    let content = sample_content();
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        let source = "My ROMs/Pokémon & más [0100] 100%.zip";
        server.write(source, &content);
        let copied = copy(&server, &storage, source, &rom()).await.unwrap();
        assert!(matches!(copied, CopyResult::Stored(file) if file.size_bytes == content.len() as u64));
        assert!(server.read(source).unwrap() == content && server.read(ROM).unwrap() == content);
        assert_eq!(stored_files(&server).len(), 2, "{flavor:?}");
        let requests = server.take_requests();
        assert!(!requests.iter().any(|r| r.starts_with("PUT")), "{requests:?}");
        let about_it: Vec<_> = requests.iter().filter(|r| r.contains("My ROMs")).collect();
        let look = format!("PROPFIND {source}");
        assert_eq!(about_it, [&look, &format!("COPY {source}"), &look]);
    }
}

#[tokio::test]
async fn test_a_copy_that_ends_after_the_answer_of_a_proxy_is_used() {
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.write("own.zip", b"own file");
    let later = Fault::WorkLater(Duration::from_millis(300));
    for (fault, target) in [(later, "roms/first.zip"), (Fault::LoseAnswer, "roms/second.zip")] {
        server.fail_next("COPY", fault);
        copy(&server, &storage, "own.zip", &stored(target)).await.unwrap();
        assert_eq!(server.read(&format!("Recompilerr/{target}")).unwrap(), b"own file");
    }
}

/// The slowest copy that was measured: 6.6 GB in 532 s. Larger files were slower.
#[test]
fn test_the_work_of_a_server_has_a_wide_margin() {
    let limits = WebdavTimeouts::default();
    assert!(limits.finish(6_600_000_000) > Duration::from_secs(4 * 532));
    assert!(limits.finish(20_000_000_000) > Duration::from_secs(20 * 4 * 81));
    // What waits for the end of that work, or looks for what it left, waits longer
    assert!(LONGEST_WORK.to_std().unwrap() > limits.finish(100_000_000_000));
}

/// The request and the look at the file after it share one limit.
#[tokio::test]
async fn test_the_time_of_a_copy_counts_once() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let limit = Duration::from_secs(2);
    let times = WebdavTimeouts { finish_base: limit, ..timeouts() };
    let storage = WebdavStorage::connect(client_with(&server, times), root(), UNUSED).await.unwrap();
    server.write("own.zip", b"own file");
    server.fail_next("COPY", Fault::AnswerLate(Duration::from_secs(600)));
    let started = Instant::now();
    let result = copy(&server, &storage, "own.zip", &rom()).await;
    assert_eq!(error_of(result), ErrorCode::CloudUnreachable);
    let elapsed = started.elapsed();
    assert!(limit <= elapsed && elapsed < limit * 2, "{elapsed:?}");
}

/// The limit of a large copy is of hours, but not to find out that the server is off.
#[test]
fn test_a_server_that_goes_off_during_a_copy_is_noticed() {
    let (client_side, server_side) = (Runtime::new().unwrap(), Runtime::new().unwrap());
    let server = server_side.block_on(FakeWebdavServer::start(Flavor::Nextcloud));
    server.write("own.zip", b"own file");
    server.fail_next("COPY", Fault::AnswerLate(Duration::from_secs(600)));
    let result = client_side.block_on(async {
        let times = WebdavTimeouts { finish_base: Duration::from_secs(600), ..timeouts() };
        let storage = WebdavStorage::connect(client_with(&server, times), root(), UNUSED).await.unwrap();
        let target = rom();
        let stop = async {
            while !server.take_requests().iter().any(|request| request.starts_with("COPY")) {
                sleep(Duration::from_millis(20)).await;
            }
            server_side.shutdown_background();
        };
        let copied = async { tokio::join!(copy(&server, &storage, "own.zip", &target), stop).0 };
        timeout(Duration::from_secs(30), copied).await
    });
    assert_eq!(error_of(result.expect("it waits for a server that is off")), ErrorCode::CloudUnreachable);
}

/// Another way to store the file can work only after some of the errors.
#[tokio::test]
async fn test_a_copy_that_the_server_refuses_leaves_nothing() {
    let (server, storage) = new_storage(Flavor::ModDav).await;
    server.write("folder/own.zip", b"own file");
    for (status, code, can_be_downloaded) in [
        (403, ErrorCode::CloudPermissionDenied, true),
        (405, ErrorCode::CloudServerUnsupported, true),
        (501, ErrorCode::CloudServerUnsupported, true),
        (400, ErrorCode::CloudProviderError, true),
        (500, ErrorCode::CloudProviderError, true),
        (401, ErrorCode::CloudCredentialsRejected, false),
        (404, ErrorCode::CloudFileNotFound, false),
        (423, ErrorCode::CloudFileLocked, false),
        (507, ErrorCode::CloudStorageFull, false),
    ] {
        server.fail_next("COPY", Fault::Refuse(status));
        let started = Instant::now();
        let error = match copy(&server, &storage, "folder/own.zip", &rom()).await {
            Ok(CopyResult::Refused(error)) if can_be_downloaded => error,
            Err(error) if !can_be_downloaded => error,
            other => panic!("{status}: {other:?}"),
        };
        assert_eq!(error.code, code);
        // It ended, so there is nothing to wait for
        assert!(started.elapsed() < Duration::from_secs(2), "{status}: {:?}", started.elapsed());
        assert_eq!(stored_files(&server), ["folder/own.zip"]);
    }
    let folder = copy(&server, &storage, "folder", &rom()).await;
    assert_eq!(error_of(folder), ErrorCode::CloudProviderError);
    // The rest of the steps are not about the copy
    server.fail_next("MOVE", Fault::Refuse(403));
    let not_moved = copy(&server, &storage, "folder/own.zip", &rom()).await;
    assert_eq!(error_of(not_moved), ErrorCode::CloudPermissionDenied);
    assert_eq!(stored_files(&server), ["folder/own.zip"]);
}

#[tokio::test]
async fn test_a_file_that_changes_during_its_copy_is_not_used() {
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        server.write_dated("own.zip", b"one file", hours_ago(2));
        for replacement in [Some(b"new file"), None] {
            server.fail_next("COPY", Fault::AnswerLate(Duration::from_millis(300)));
            let change = async {
                sleep(Duration::from_millis(150)).await;
                match replacement {
                    Some(content) => server.write("own.zip", content),
                    None => server.remove("own.zip"),
                }
            };
            let target = rom();
            let (copied, ()) = tokio::join!(copy(&server, &storage, "own.zip", &target), change);
            let code = if replacement.is_some() { ErrorCode::CloudProviderError } else { ErrorCode::CloudFileNotFound };
            assert_eq!(error_of(copied), code, "{flavor:?}");
            assert_eq!(server.stored_files(), [""; 0], "{flavor:?}");
        }
    }
}

// Identity of the storage

#[tokio::test]
async fn test_the_storage_keeps_its_id() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        // The files of the user do not make it a storage in use
        server.write("Recompilerr/notes.txt", b"notes");
        let id = connect(&server, UNUSED).await.unwrap().id();
        assert_eq!(server.read(ID_FILE).unwrap(), id.to_string().as_bytes(), "{flavor:?}");
        assert_eq!(server.files().len(), 2, "{flavor:?}");

        // Another address, and what the options say does not matter if there is an ID
        let moved = server.start_for_same_files().await;
        for option in [UNUSED, MissingStorageId::StartNew, MissingStorageId::Restore(Uuid::new_v4())] {
            assert_eq!(connect(&moved, option).await.unwrap().id(), id, "{flavor:?}");
        }
    }
}

#[tokio::test]
async fn test_servers_that_start_at_once_get_the_same_id() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let storages = futures::future::join_all((0..8).map(|_| connect(&server, UNUSED))).await;
        let ids: Vec<_> = storages.into_iter().map(|storage| storage.unwrap().id()).collect();
        assert!(ids.iter().all(|id| *id == ids[0]), "{flavor:?}: {ids:?}");
        assert_eq!(server.files(), [ID_FILE], "{flavor:?}");
    }
}

/// On Apache, the ID of another server that starts at the same moment can replace the one just
/// created. The one to use is the one that stays.
#[tokio::test]
async fn test_an_id_that_another_server_replaces_at_once_is_not_used() {
    const OTHER: &str = "6f2c1b0e-8d5a-4c3b-9e7f-1a2b3c4d5e6f";
    let server = FakeWebdavServer::start(Flavor::ModDav).await;
    server.fail_next("MOVE", Fault::ReplaceLater(Duration::from_millis(100), OTHER));
    let slow = WebdavTimeouts { retry: Duration::from_millis(500), ..timeouts() };
    let client = client_with(&server, slow);
    let storage = WebdavStorage::connect(client, root(), UNUSED).await.unwrap();
    assert_eq!(storage.id().to_string(), OTHER);
}

#[tokio::test]
async fn test_a_lost_id_is_never_replaced_without_asking() {
    for folder in ["roms", "builds", "downloads"] {
        let server = FakeWebdavServer::start(Flavor::ModDav).await;
        server.create_folder("Recompilerr");
        server.create_folder(&format!("Recompilerr/{folder}"));
        assert_eq!(error_of(connect(&server, UNUSED).await), ErrorCode::CloudStorageIdMissing, "{folder}");
        assert_eq!(server.files(), [""; 0]);
    }

    // A disk that is not mounted leaves an empty folder
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    let known = storage.id();
    server.unmount();
    let result = connect(&server, MissingStorageId::CreateIfUnused { known: Some(known) }).await;
    assert_eq!(error_of(result), ErrorCode::CloudStorageIdMissing);
    assert_eq!(server.files(), [""; 0]);

    let restored = connect(&server, MissingStorageId::Restore(known)).await.unwrap();
    assert_eq!(restored.id(), known);
    server.remove(ID_FILE);
    let new = connect(&server, MissingStorageId::StartNew).await.unwrap();
    assert_ne!(new.id(), known);
}

#[tokio::test]
async fn test_an_id_that_is_not_valid_is_never_replaced() {
    let long = "x".repeat(100_000);
    for content in ["", "not an id", "00000000-0000-0000-0000-000000000000", &long] {
        let server = FakeWebdavServer::start(Flavor::Rclone).await;
        server.write(ID_FILE, content.as_bytes());
        let result = connect(&server, MissingStorageId::StartNew).await;
        assert_eq!(error_of(result), ErrorCode::CloudStorageIdInvalid);
        assert_eq!(server.read(ID_FILE).unwrap(), content.as_bytes());
    }
}

#[tokio::test]
async fn test_an_unavailable_server_is_not_a_storage_without_id() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    server.write(ROM, b"rom");
    // One more than the times that a read is repeated
    for _ in 0..3 {
        server.fail_next("GET", Fault::Refuse(503));
    }
    assert_eq!(error_of(connect(&server, UNUSED).await), ErrorCode::CloudUnreachable);
    server.reject_everyone();
    assert_eq!(error_of(connect(&server, UNUSED).await), ErrorCode::CloudCredentialsRejected);
    assert_eq!(server.files(), [ROM]);
}

#[tokio::test]
async fn test_nothing_is_written_or_forgotten_without_the_storage() {
    let file = local_file(b"synthetic rom");
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    storage.publish(file.path(), &rom()).await.unwrap();
    server.unmount();
    let missing = ErrorCode::CloudStorageIdMissing;
    let other = stored("roms/game-2_Other.zip");
    assert_eq!(error_of(storage.publish(file.path(), &other).await), missing);
    // The file is not deleted: its disk is not there
    assert_eq!(error_of(storage.delete_file(&rom(), TrashUse::Keep).await), missing);
    assert_eq!(error_of(storage.download(&rom()).await), missing);
    assert!(server.files().is_empty() && !server.has_folder("Recompilerr"));

    // The same address with another storage
    connect(&server, UNUSED).await.unwrap();
    let mismatch = ErrorCode::CloudStorageMismatch;
    assert_eq!(error_of(storage.publish(file.path(), &other).await), mismatch);
    assert_eq!(error_of(storage.delete_file(&rom(), TrashUse::Keep).await), mismatch);
    // Nor its file with the same path
    server.write(ROM, b"rom of the other storage");
    assert_eq!(error_of(storage.delete_file(&rom(), TrashUse::Keep).await), mismatch);
    assert_eq!(server.files(), [ID_FILE, ROM]);
}

#[tokio::test]
async fn test_a_reference_is_only_good_for_its_storage() {
    let (_server, storage) = new_storage(Flavor::Nextcloud).await;
    let reference = storage.reference(&rom());
    assert_eq!(storage.resolve(&reference).unwrap(), rom());

    let (_other_server, other) = new_storage(Flavor::Nextcloud).await;
    assert_eq!(error_of(other.resolve(&reference)), ErrorCode::CloudStorageMismatch);
    for reference in ["", "roms/file.zip", "/roms/file.zip"] {
        assert_eq!(error_of(storage.resolve(reference)), ErrorCode::CloudStorageMismatch, "{reference}");
    }
    // Nothing outside the folders for files, not even the ID
    let id = storage.id();
    for path in ["", "/", "roms", "roms/", ".recompilerr/storage-id", "own.zip", "../own.zip", "roms/../../own.zip"] {
        let result = storage.resolve(&format!("{id}/{path}"));
        assert_eq!(error_of(result), ErrorCode::InvalidRequest, "{path}");
    }
}

// Deletion

#[tokio::test]
async fn test_delete_only_accepts_a_file() {
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        server.write("Recompilerr/builds/game-1/build-1/build.zip", b"build");
        let folder = storage.resolve(&format!("{}/builds/game-1", storage.id())).unwrap();
        assert_eq!(error_of(storage.delete_file(&folder, TrashUse::Keep).await), ErrorCode::CloudProviderError);
        assert!(!server.take_requests().iter().any(|request| request.starts_with("DELETE")));
        assert_eq!(stored_files(&server).len(), 1, "{flavor:?}");

        let build = root().build("game-1", "build-1", "build.zip");
        storage.delete_file(&build, TrashUse::Keep).await.unwrap();
        assert_eq!(stored_files(&server), [""; 0], "{flavor:?}");
        // Already done
        storage.delete_file(&build, TrashUse::Keep).await.unwrap();
    }
}

/// The fake server rejects the header of Nextcloud in the others.
#[tokio::test]
async fn test_only_files_of_the_library_go_to_the_trash() {
    let file = local_file(b"synthetic rom");
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        server.fail_next("PUT", Fault::Truncate(5));
        assert_eq!(error_of(storage.publish(file.path(), &rom()).await), ErrorCode::CloudProviderError);
        server.write_dated("Recompilerr/.recompilerr/tmp/old", b"old", hours_ago(25));
        let old = storage.old_temporary_files().await.unwrap();
        storage.remove_leftovers(old, &[]).await;
        storage.publish(file.path(), &rom()).await.unwrap();
        storage.delete_file(&rom(), TrashUse::Skip).await.unwrap();
        assert_eq!(stored_files(&server), [""; 0], "{flavor:?}");
        assert_eq!(server.trash(), [""; 0], "{flavor:?}");

        storage.publish(file.path(), &rom()).await.unwrap();
        server.take_requests();
        storage.delete_file(&rom(), TrashUse::Keep).await.unwrap();
        assert_eq!(server.take_requests().len(), 3, "each one can take half a second");
        assert_eq!(server.trash().len(), usize::from(flavor == Flavor::Nextcloud));
    }
}

#[tokio::test]
async fn test_a_deletion_without_an_answer_looks_at_the_file() {
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    for fault in [Fault::LoseAnswer, Fault::AnswerAfterWork(500)] {
        server.write(ROM, b"rom");
        server.fail_next("DELETE", fault);
        storage.delete_file(&rom(), TrashUse::Keep).await.unwrap();
    }
    for (status, code) in [(503, ErrorCode::CloudUnreachable), (423, ErrorCode::CloudFileLocked)] {
        server.write(ROM, b"rom");
        server.fail_next("DELETE", Fault::Refuse(status));
        assert_eq!(error_of(storage.delete_file(&rom(), TrashUse::Keep).await), code);
        assert!(server.read(ROM).is_some());
    }
}

// Redirects, secrets and errors

/// A redirect could take the password, a file or a deletion to another server.
#[tokio::test]
async fn test_no_request_follows_a_redirect() {
    let file = local_file(b"synthetic rom");
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.write(ROM, b"rom");
    server.write("own.zip", b"own file");
    let refused = ErrorCode::CloudRedirectRefused;
    for status in [301, 302, 307, 308] {
        for method in ["PUT", "MOVE", "MKCOL"] {
            server.fail_next(method, Fault::Refuse(status));
            assert_eq!(error_of(storage.publish(file.path(), &rom()).await), refused, "{method}");
        }
        server.fail_next("COPY", Fault::Refuse(status));
        assert_eq!(error_of(copy(&server, &storage, "own.zip", &rom()).await), refused);
        server.fail_next("DELETE", Fault::Refuse(status));
        assert_eq!(error_of(storage.delete_file(&rom(), TrashUse::Keep).await), refused);
        server.fail_next("GET", Fault::Refuse(status));
        assert_eq!(error_of(storage.download(&rom()).await), refused);
        server.fail_next("PROPFIND", Fault::Refuse(status));
        assert_eq!(error_of(client(&server).list(&path("/")).await), refused);
    }
    // The answers sent it to the address of the account
    let requests = server.take_requests();
    assert!(requests.iter().all(|r| !r.ends_with(' ') || r.starts_with("PROPFIND")), "{requests:?}");
    assert_eq!(server.read(ROM).unwrap(), b"rom");
}

#[test]
fn test_the_address_must_be_plain_http() {
    let new = |url: &str| WebdavCredentials::new(url, USERNAME, Secret::new(PASSWORD), None);
    for url in [
        "", "cloud.example.com", "ftp://cloud.example.com", "file:///etc/passwd",
        "https://user@cloud.example.com/dav", "https://user:sample-webdav-password@cloud.example.com/dav",
        "https://cloud.example.com/dav?token=sample-webdav-password", "https://cloud.example.com/#files",
    ] {
        assert_eq!(error_of(new(url)), ErrorCode::CloudUrlInvalid, "{url}");
    }
    for url in ["https://cloud.example.com/remote.php/dav/files/user/", " http://192.0.2.10:8080 "] {
        let text = format!("{:?}", new(url).unwrap());
        assert!(!text.contains(PASSWORD) && text.contains("[REDACTED]"), "{text}");
    }
}

#[test]
fn test_a_certificate_must_be_pem() {
    for text in ["", "not a certificate", "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----"] {
        let credentials = WebdavCredentials::new(
            "https://cloud.example.com", USERNAME, Secret::new(PASSWORD), Some(text.to_string()),
        );
        let result = WebdavClient::new(credentials.unwrap(), timeouts());
        assert_eq!(error_of(result), ErrorCode::InvalidRequest, "{text}");
    }
}

#[tokio::test]
async fn test_a_server_that_is_off_is_unreachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/{USERNAME}/", listener.local_addr().unwrap());
    drop(listener);
    let credentials = WebdavCredentials::new(&url, USERNAME, Secret::new(PASSWORD), None).unwrap();
    let client = WebdavClient::new(credentials, timeouts()).unwrap();
    let result = WebdavStorage::connect(client, root(), UNUSED).await;
    assert_eq!(error_of(result), ErrorCode::CloudUnreachable);
}

// Listing

#[tokio::test]
async fn test_list_and_stat_describe_the_files_of_the_account() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let date = hours_ago(48);
        server.write_dated("ROMs/Pokémon & más [0100] 100%25 #1+2.zip", b"12345", date);
        server.write("ROMs/ROMs/ROMs.zip", b"nested");
        let client = client(&server);

        let mut entries = client.list(&path("/ROMs")).await.unwrap().unwrap();
        entries.sort_by_key(|entry| entry.is_folder);
        let [file, folder] = entries.as_slice() else { panic!("{flavor:?}: {entries:?}") };
        assert_eq!(file.path.to_string(), "/ROMs/Pokémon & más [0100] 100%25 #1+2.zip", "{flavor:?}");
        assert_eq!((file.is_folder, file.size_bytes), (false, Some(5)));
        assert_eq!(file.modified_at.unwrap().timestamp(), date.timestamp());
        assert_eq!((folder.path.to_string().as_str(), folder.size_bytes), ("/ROMs/ROMs", None));
        assert!(folder.is_folder);
        // What a list says is good for the next request
        assert_eq!(client.stat(&file.path).await.unwrap().as_ref(), Some(file), "{flavor:?}");
        assert!(client.stat(&folder.path).await.unwrap().unwrap().is_folder, "{flavor:?}");

        assert_eq!(client.list(&path("/")).await.unwrap().unwrap().len(), 1, "{flavor:?}");
        assert_eq!(client.list(&path("/none")).await.unwrap(), None);
        assert_eq!(client.stat(&path("/none")).await.unwrap(), None);
    }
}

/// The answer comes from outside, so it cannot break the server or name a file of another folder.
#[tokio::test]
async fn test_a_list_that_is_not_valid_is_an_error() {
    let server = FakeWebdavServer::start(Flavor::Rclone).await;
    server.create_folder("ROMs");
    let client = client(&server);
    let deep = format!(r#"<multistatus xmlns="DAV:">{}"#, "<a>".repeat(300_000));
    let deep_and_closed = format!("{deep}{}</multistatus>", "</a>".repeat(300_000));
    for text in [
        "",
        "<html><body>Sign in</body></html>",
        r#"<multistatus xmlns="other:"></multistatus>"#,
        r#"<multistatus xmlns="DAV:"></multistatus>"#,
        r#"<!DOCTYPE m [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;">]><multistatus xmlns="DAV:">&b;</multistatus>"#,
        r#"<!DOCTYPE m [<!ENTITY a SYSTEM "file:///etc/passwd">]><multistatus xmlns="DAV:">&a;</multistatus>"#,
        deep.leak(),
        deep_and_closed.leak(),
    ] {
        server.fail_next("PROPFIND", Fault::List(text));
        let result = client.list(&path("ROMs")).await;
        assert_eq!(error_of(result), ErrorCode::CloudServerUnsupported, "{:.80}", text);
    }

    let entry = |href: &str| {
        format!(
            "<response><href>{href}</href><propstat><prop><resourcetype/></prop>\
             <status>HTTP/1.1 200 OK</status></propstat></response>"
        )
    };
    let entries: String = [
        "http://other-name.example.com/ROMs/a.zip", "/ROMs/..", "/ROMs/%2e%2e", "/ROMs/..%2Fb.zip", "/ROMs/%ff.zip",
        "/ROMs/deeper/c.zip", "/ROMs/d%252e.zip",
    ]
    .map(entry)
    .concat();
    let folder = entry("/ROMs/").replace("<resourcetype/>", "<resourcetype><collection/></resourcetype>");
    let text = format!(r#"<multistatus xmlns="DAV:">{folder}{entries}</multistatus>"#);
    server.fail_next("PROPFIND", Fault::List(text.leak()));
    let entries = client.list(&path("ROMs")).await.unwrap().unwrap();
    let paths: Vec<_> = entries.iter().map(|entry| entry.path.to_string()).collect();
    assert_eq!(paths, ["/ROMs/a.zip", "/ROMs/d%2e.zip"]);

    // The page of a web server that does not know WebDAV
    server.fail_next("PROPFIND", Fault::AnswerAfterWork(200));
    let error = client.list(&path("ROMs")).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::CloudServerUnsupported);
    assert_eq!(serde_json::to_value(&error.params).unwrap()["step"], "PROPFIND");
}

#[tokio::test]
async fn test_a_read_is_repeated_after_a_failure() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    server.write("own.zip", b"own file");
    for fault in [Fault::LoseAnswer, Fault::Refuse(502), Fault::Cut(20), Fault::Refuse(429)] {
        server.fail_next("PROPFIND", fault);
        assert!(client(&server).stat(&path("own.zip")).await.unwrap().is_some(), "{fault:?}");
    }
}

#[test]
fn test_a_path_cannot_leave_its_folder() {
    for raw in ["..", "/ROMs/../..", "/ROMs/./file.zip", "/ROMs/a\nb.zip", "/ROMs/\0"] {
        assert_eq!(error_of(AccountPath::parse(raw)), ErrorCode::InvalidRequest, "{raw:?}");
    }
    assert_eq!(path("//ROMs///My game.zip/"), path("ROMs/My game.zip"));
    assert_eq!(path("/").to_string(), "/");
}

#[test]
fn test_the_names_of_the_storage_are_good_for_every_server() {
    let long = "x".repeat(500);
    for (name, expected) in [
        ("Mario Kart: 8/Deluxe?.ZIP", "Mario_Kart_8_Deluxe.zip"),
        ("Pokémon.zip.part", "Pok_mon.zip.part.zip"),
        ("ポケモン.zip", "file.zip"),
        ("..", "file.zip"),
        (".htaccess", "htaccess.zip"),
        ("", "file.zip"),
        (long.as_str(), &format!("{}.zip", "x".repeat(120))),
    ] {
        let export = root().export("export-1", name);
        assert_eq!(export.relative(), format!("downloads/export-1/{expected}"), "{name}");
    }
    let long = "x".repeat(300);
    for (game, name, start) in [("../id", "../../a.zip", "roms/id_a-"), (&long, &long, "roms/xxx")] {
        let rom = root().new_rom(game, name).relative();
        assert!(rom.starts_with(start) && rom.ends_with(".zip") && rom.len() < 260, "{rom}");
        assert_ne!(rom, root().new_rom(game, name).relative(), "a name is never used twice");
    }
}

// Download

#[tokio::test]
async fn test_a_download_goes_on_after_a_cut() {
    let content = sample_content();
    for flavor in Flavor::ALL {
        let (server, storage) = new_storage(flavor).await;
        server.write(ROM, &content);
        for fault in [Fault::Cut(5_000_000), Fault::Freeze(100_000), Fault::Cut(0), Fault::Refuse(503)] {
            server.fail_next("GET", fault);
        }
        assert!(read_all(&storage, &rom()).await.unwrap() == content, "{flavor:?}");
    }
}

/// The parts of two files are never joined, and a part is never taken for the whole file.
#[tokio::test]
async fn test_a_download_that_cannot_go_on_ends_with_an_error() {
    let content = sample_content();
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.write(ROM, &content);
    server.fail_next("GET", Fault::Cut(5_000_000));
    let mut stream = storage.download(&rom()).await.unwrap().into_stream();
    stream.next().await.unwrap().unwrap();
    server.write(ROM, &content);
    let error = error_of_download(stream).await;
    assert!(error.contains("changed"), "{error}");

    server.disable_ranges();
    server.fail_next("GET", Fault::Cut(5_000_000));
    assert!(read_all(&storage, &rom()).await.is_err());
    assert!(read_all(&storage, &rom()).await.unwrap() == content);
}

/// The same size does not say that it is the same file.
#[tokio::test]
async fn test_a_download_without_etag_goes_on_only_with_the_same_date() {
    let content = sample_content();
    let other = vec![7; content.len()];
    let (server, storage) = new_storage(Flavor::Nextcloud).await;
    server.disable_etags();
    server.write_dated(ROM, &content, hours_ago(2));
    server.fail_next("GET", Fault::Cut(5_000_000));
    assert!(read_all(&storage, &rom()).await.unwrap() == content);

    server.fail_next("GET", Fault::Cut(5_000_000));
    let mut stream = storage.download(&rom()).await.unwrap().into_stream();
    stream.next().await.unwrap().unwrap();
    server.write_dated(ROM, &other, hours_ago(1));
    let error = error_of_download(stream).await;
    assert!(error.contains("changed"), "{error}");

    server.disable_dates();
    server.fail_next("GET", Fault::Cut(5_000_000));
    let stream = storage.download(&rom()).await.unwrap().into_stream();
    let error = error_of_download(stream).await;
    assert!(error.contains("ETag"), "{error}");
    // Without a cut there are no parts to join
    assert!(read_all(&storage, &rom()).await.unwrap() == other);
}

// ZIP

fn zip(files: usize, size: usize, password: Option<&str>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    if let Some(password) = password {
        options = options.with_aes_encryption(AesMode::Aes256, password);
    }
    for i in 0..files {
        zip.start_file(format!("folder/Sample Game [0100000000010000] {i:05}.bin"), options).unwrap();
        zip.write_all(&vec![7; size]).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[tokio::test]
async fn test_a_zip_is_inspected_with_a_few_small_reads() {
    const ZIP_PASSWORD: &str = "SampleZip99!";
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let client = client(&server);
        for (files, size, password, max_requests) in [
            (1, 20 << 20, None, 1),
            (3000, 1000, None, 3),
            (1, 20 << 20, Some(ZIP_PASSWORD), 3),
        ] {
            server.write("own.zip", &zip(files, size, password));
            let entry = client.stat(&path("own.zip")).await.unwrap().unwrap();
            server.take_requests();
            let secret = password.map(Secret::new);
            let summary = inspect_remote_zip(&client, &entry, secret).await.unwrap();
            assert_eq!(summary.entry_count, files);
            assert_eq!(summary.total_uncompressed_bytes, (files * size) as u64);
            assert_eq!(summary.encrypted, password.is_some());
            assert_eq!(summary.entry_names[0], "folder/Sample Game [0100000000010000] 00000.bin");
            let requests = server.take_requests().len();
            assert!(requests <= max_requests, "{flavor:?}: {requests} requests for {files} files");
        }
        let entry = client.stat(&path("own.zip")).await.unwrap().unwrap();
        for (password, code) in [
            (None, ErrorCode::ZipPasswordRequired),
            (Some("OtherZip99!"), ErrorCode::ZipPasswordIncorrect),
        ] {
            let result = inspect_remote_zip(&client, &entry, password.map(Secret::new)).await;
            assert_eq!(error_of(result), code);
        }
    }
}

#[tokio::test]
async fn test_a_zip_that_cannot_be_read_is_not_an_invalid_zip() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let client = client(&server);
    server.write("own.zip", &zip(1, 2 << 20, None));
    let entry = client.stat(&path("own.zip")).await.unwrap().unwrap();
    server.fail_next("GET", Fault::Refuse(403));
    assert_eq!(error_of(inspect_remote_zip(&client, &entry, None).await), ErrorCode::CloudPermissionDenied);
    // It changed after the list
    server.write("own.zip", &zip(1, 3 << 20, None));
    assert_eq!(error_of(inspect_remote_zip(&client, &entry, None).await), ErrorCode::CloudProviderError);

    // Without an ETag, the date says that it is the file of the list, and the size alone does not
    let entry = client.stat(&path("own.zip")).await.unwrap().unwrap();
    server.disable_etags();
    assert_eq!(inspect_remote_zip(&client, &entry, None).await.unwrap().entry_count, 1);
    server.disable_dates();
    assert_eq!(error_of(inspect_remote_zip(&client, &entry, None).await), ErrorCode::CloudServerUnsupported);

    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let client = self::client(&server);
    server.write("other.zip", &sample_content());
    let entry = client.stat(&path("other.zip")).await.unwrap().unwrap();
    assert_eq!(error_of(inspect_remote_zip(&client, &entry, None).await), ErrorCode::ZipInvalid);
    // Without parts, it would have to download it all
    server.disable_ranges();
    assert_eq!(error_of(inspect_remote_zip(&client, &entry, None).await), ErrorCode::CloudServerUnsupported);
}
