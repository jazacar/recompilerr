use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::config::ServerConfig;
use crate::engine::builder::build_runner::BuildRunner;
use crate::engine::builder::work_cleaner::{is_plain_name, ROM_DIR};
use crate::engine::space::disk_meter::DiskMeter;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::place_bytes::PlaceBytes;

/// Size of the folder of each game between builds, in memory. Reading one takes long, because a
/// cache can have hundreds of thousands of files, so it is only read when a build changes it.
pub(super) struct CacheSizes {
    config: Arc<ServerConfig>,
    meter: Arc<dyn DiskMeter>,
    build_runner: Arc<dyn BuildRunner>,
    sizes: Mutex<HashMap<String, PlaceBytes>>,
    /// Two reads at once would only compete for the same disk
    reading: Arc<tokio::sync::Mutex<()>>,
}

impl CacheSizes {
    pub fn new(
        config: Arc<ServerConfig>,
        meter: Arc<dyn DiskMeter>,
        build_runner: Arc<dyn BuildRunner>,
    ) -> Self {
        Self { config, meter, build_runner, sizes: Mutex::default(), reading: Arc::default() }
    }

    fn sizes(&self) -> MutexGuard<'_, HashMap<String, PlaceBytes>> {
        self.sizes.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, game_id: &str) -> Option<PlaceBytes> {
        self.sizes().get(game_id).copied()
    }

    pub fn set(&self, game_id: &str, bytes: PlaceBytes) {
        self.sizes().insert(game_id.to_string(), bytes);
    }

    /// Keeps the size that a build may have left meanwhile.
    pub fn set_if_unknown(&self, game_id: &str, bytes: PlaceBytes) {
        self.sizes().entry(game_id.to_string()).or_insert(bytes);
    }

    pub fn forget(&self, game_id: &str) {
        self.sizes().remove(game_id);
    }

    pub fn total(&self) -> u64 {
        self.sizes().values().fold(0, |sum, bytes| sum.saturating_add(bytes.total()))
    }

    /// Where the folder of the builds of a game is.
    pub fn build_place(&self, game_id: &str) -> DiskPlace {
        match self.build_runner.own_build_dir(game_id) {
            Some(_) => DiskPlace::Worker,
            None => DiskPlace::Work,
        }
    }

    /// Reads the folders of a game, without the copies of its ROM. Waits for other reads.
    pub async fn read(&self, game_id: &str) -> PlaceBytes {
        let mut folders: Vec<(DiskPlace, PathBuf)> = Vec::new();
        if is_plain_name(game_id) {
            folders.push((DiskPlace::Work, self.config.work_dir.join(game_id)));
            let own = self.build_runner.own_build_dir(game_id);
            folders.extend(own.map(|dir| (DiskPlace::Worker, dir)));
        }
        let turn = Arc::clone(&self.reading).lock_owned().await;
        let meter = Arc::clone(&self.meter);
        let read = tokio::task::spawn_blocking(move || {
            let _turn = turn; // also if nobody waits for the result any more
            folders.iter().fold(PlaceBytes::default(), |sizes, (place, dir)| {
                sizes.plus(*place, meter.folder_bytes(dir, ROM_DIR))
            })
        });
        read.await.unwrap_or_default()
    }
}
