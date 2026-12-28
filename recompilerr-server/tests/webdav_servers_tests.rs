//! The WebDAV client against a real server. `tests/webdav/run.py` starts Nextcloud, Apache and rclone,
//! and runs this for each one. CI does not: it needs Docker images that nothing else uses.

use std::io::{Cursor, Write};

use futures::StreamExt;
use recompilerr_server::data::model::coded_error::CodedError;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::engine::cloud::webdav::account_path::AccountPath;
use recompilerr_server::engine::cloud::webdav::remote_zip::inspect_remote_zip;
use recompilerr_server::engine::cloud::webdav::storage_path::StorageRoot;
use recompilerr_server::engine::cloud::webdav::webdav_client::WebdavClient;
use recompilerr_server::engine::cloud::webdav::webdav_credentials::WebdavCredentials;
use recompilerr_server::engine::cloud::webdav::webdav_storage::{MissingStorageId, WebdavStorage};
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use recompilerr_server::util::secret::Secret;
use tempfile::NamedTempFile;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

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

#[tokio::test]
#[ignore = "needs the servers of tests/webdav/run.py"]
async fn test_a_real_server() {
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
    // With 4 at once, Apache almost never shows the problem that this looks for
    for i in 0..3 {
        let root = StorageRoot::new(path(&format!("Backups/Several {i}")));
        let connect = || WebdavStorage::connect(client.clone(), root.clone(), UNUSED);
        let storages = futures::future::join_all((0..24).map(|_| connect())).await;
        let ids: Vec<_> = storages.into_iter().map(|storage| storage.unwrap().id()).collect();
        let last = connect().await.unwrap().id();
        assert!(ids.iter().all(|id| *id == last), "{i}: {ids:?}, and then {last}");
    }
    let storage = WebdavStorage::connect(client.clone(), root.clone(), UNUSED).await.unwrap();

    println!("- upload, download and names");
    let content = sample_zip(None);
    let file = local_file(&content);
    let target = root.build("game-1", "build-1", "Pokémon: sample.zip");
    let first = storage.publish(file.path(), &target).await.unwrap();
    assert_eq!(first.path, target);
    let second = storage.publish(file.path(), &target).await.unwrap();
    assert_ne!(second.path, first.path);
    let mut stream = storage.download(&first.path).await.unwrap().into_stream();
    let mut received = Vec::new();
    while let Some(block) = stream.next().await {
        received.extend_from_slice(&block.unwrap());
    }
    assert!(received == content);

    println!("- a file of the user, outside the folder of Recompilerr");
    let own = path("Own files/Sample & más [0100] 100%.zip");
    let before = client.stat(&own).await.unwrap().expect("run.py creates it");
    let listed = client.list(&path("Own files")).await.unwrap().unwrap();
    assert!(listed.iter().any(|entry| entry.path == own && entry.size_bytes == before.size_bytes));
    let summary = inspect_remote_zip(&client, &before, None).await.unwrap();
    assert_eq!((summary.entry_count, summary.encrypted), (1, false));
    let copy = storage.publish_copy(&own, &root.rom("game-1", "own.zip")).await.unwrap();
    assert_eq!(Some(copy.size_bytes), before.size_bytes);
    let after = client.stat(&own).await.unwrap().unwrap();
    assert_eq!((after.size_bytes, after.modified_at), (before.size_bytes, before.modified_at));

    println!("- an encrypted zip");
    let encrypted = local_file(&sample_zip(Some(ZIP_PASSWORD)));
    let stored = storage.publish(encrypted.path(), &root.rom("game-2", "encrypted.zip")).await.unwrap();
    let entry = client.stat(&stored.path.account_path()).await.unwrap().unwrap();
    let summary = inspect_remote_zip(&client, &entry, Some(Secret::new(ZIP_PASSWORD))).await.unwrap();
    assert!(summary.encrypted);
    let wrong = inspect_remote_zip(&client, &entry, Some(Secret::new("OtherZip99!"))).await;
    assert_eq!(code_of(wrong), ErrorCode::ZipPasswordIncorrect);

    println!("- a copy larger than the limit of an upload");
    let large = path("Own files/large.zip");
    let started = std::time::Instant::now();
    let copy = storage.publish_copy(&large, &root.rom("game-3", "large.zip")).await.unwrap();
    println!("  {} MiB in {:.1} s", copy.size_bytes >> 20, started.elapsed().as_secs_f32());
    assert!(copy.size_bytes > 1 << 30);

    println!("- a large upload");
    let rom = root.rom("game-4", "upload.zip");
    if variable("WEBDAV_HAS_UPLOAD_LIMIT").is_some() {
        let result = storage.publish(sparse_file(LARGE_BYTES).path(), &rom).await;
        assert_eq!(code_of(result), ErrorCode::CloudFileTooLarge);
    } else {
        let before = peak_memory();
        let started = std::time::Instant::now();
        let large = storage.publish(sparse_file(5 << 30).path(), &rom).await.unwrap();
        let growth = peak_memory() - before;
        println!("  5 GiB in {:.1} s, {} MiB more of memory", started.elapsed().as_secs_f32(), growth >> 20);
        assert!(growth < MAX_GROWTH_BYTES);
        storage.delete_file(&large.path).await.unwrap();
    }

    println!("- deletion");
    let folder = storage.resolve(&format!("{}/builds/game-1", storage.id())).unwrap();
    assert_eq!(code_of(storage.delete_file(&folder).await), ErrorCode::CloudProviderError);
    for file in [first.path, second.path, stored.path, copy.path] {
        storage.delete_file(&file).await.unwrap();
        assert_eq!(client.stat(&file.account_path()).await.unwrap(), None);
        storage.delete_file(&file).await.unwrap();
    }
    storage.remove_leftovers().await.unwrap();
    let leftovers = client.list(&path("Backups/Recompilerr/.recompilerr/tmp")).await.unwrap();
    assert_eq!(leftovers.unwrap(), [], "an upload left its temporary file");
}
