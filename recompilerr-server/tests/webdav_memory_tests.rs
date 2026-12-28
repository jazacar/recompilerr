//! A file is never in memory, whatever its size. This is alone in its file because it measures the
//! whole process.
#![cfg(target_os = "linux")]

#[allow(dead_code)]
mod fakes;

use futures::StreamExt;
use recompilerr_server::engine::cloud::webdav::account_path::AccountPath;
use recompilerr_server::engine::cloud::webdav::storage_path::StorageRoot;
use recompilerr_server::engine::cloud::webdav::webdav_client::WebdavClient;
use recompilerr_server::engine::cloud::webdav::webdav_credentials::WebdavCredentials;
use recompilerr_server::engine::cloud::webdav::webdav_storage::{MissingStorageId, WebdavStorage};
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use recompilerr_server::util::secret::Secret;

use fakes::fake_webdav_server::{FakeWebdavServer, Flavor, PASSWORD, USERNAME};

const FILE_BYTES: u64 = 1 << 30;
const MAX_GROWTH_BYTES: u64 = 64 << 20;

/// The most memory that this process has used.
fn peak_memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:")).unwrap();
    line.trim().trim_end_matches(" kB").parse::<u64>().unwrap() * 1024
}

#[tokio::test]
async fn test_a_large_file_is_never_in_memory() {
    // In a single request, and in parts
    for flavor in [Flavor::ModDav, Flavor::Nextcloud] {
        upload_and_download(flavor).await;
    }
}

async fn upload_and_download(flavor: Flavor) {
    let server = FakeWebdavServer::start(flavor).await;
    let credentials = WebdavCredentials::new(&server.url, USERNAME, Secret::new(PASSWORD), None);
    let client = WebdavClient::new(credentials.unwrap(), WebdavTimeouts::default()).unwrap();
    let root = StorageRoot::new(AccountPath::parse("Recompilerr").unwrap());
    let target = root.new_rom("game-1", "Large.zip");
    let unused = MissingStorageId::CreateIfUnused { known: None };
    let storage = WebdavStorage::connect(client, root, unused).await.unwrap();
    // It has the size, but it takes no space in the disk
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(FILE_BYTES).unwrap();

    let before = peak_memory();
    let stored = storage.publish(file.path(), &target).await.unwrap();
    assert_eq!(stored.size_bytes, FILE_BYTES);
    let parts = server.take_requests().iter().filter(|r| r.starts_with("parts:PUT")).count();
    assert_eq!(parts, if flavor == Flavor::Nextcloud { 11 } else { 0 });
    let mut stream = storage.download(&target).await.unwrap().into_stream();
    let mut received = 0;
    while let Some(block) = stream.next().await {
        received += block.unwrap().len() as u64;
    }
    assert_eq!(received, FILE_BYTES);
    let growth = peak_memory() - before;
    assert!(growth < MAX_GROWTH_BYTES, "it used {} MiB more", growth >> 20);
}
