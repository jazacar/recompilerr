use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::config::ServerConfig;
use crate::engine::space::disk_meter::DiskMeter;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::disk_state::DiskState;
use crate::util::app_logger;
use crate::util::file_storage::DiskVolume;

/// A network disk that does not answer can block a read forever.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Reads the disks of the server without blocking async threads. A place that cannot be measured
/// is left out, so that it never stops anything.
pub(super) struct DiskProbe {
    meter: Arc<dyn DiskMeter>,
    places: Vec<ProbedPlace>,
    /// One caller at a time, or the others would take a disk that is being read for a dead one
    turn: tokio::sync::Mutex<()>,
}

struct ProbedPlace {
    place: DiskPlace,
    path: PathBuf,
    /// A read that did not end in time. No other one starts, so a dead disk blocks a single thread.
    is_reading: Arc<AtomicBool>,
    is_warned: AtomicBool,
}

impl DiskProbe {
    pub fn new(meter: Arc<dyn DiskMeter>, config: &ServerConfig) -> Self {
        let place = |place, path: &Path| ProbedPlace {
            place,
            path: path.to_path_buf(),
            is_reading: Arc::default(),
            is_warned: AtomicBool::new(false),
        };
        let mut places = vec![
            place(DiskPlace::Work, &config.work_dir),
            place(DiskPlace::Roms, &config.roms_dir),
            place(DiskPlace::Builds, &config.builds_dir),
            place(DiskPlace::Data, &config.data_dir),
        ];
        places.extend(config.effective_worker_dir().map(|dir| place(DiskPlace::Worker, dir)));
        Self { meter, places, turn: Default::default() }
    }

    pub async fn disks(&self) -> Vec<DiskState> {
        let _turn = self.turn.lock().await;
        let mut volumes = Vec::new();
        for probed in &self.places {
            volumes.push((probed.place, self.volume(probed).await));
        }
        DiskState::group(&volumes)
    }

    async fn volume(&self, probed: &ProbedPlace) -> Option<DiskVolume> {
        let volume = if probed.is_reading.swap(true, Ordering::SeqCst) {
            None
        } else {
            let (meter, path) = (Arc::clone(&self.meter), probed.path.clone());
            let is_reading = Arc::clone(&probed.is_reading);
            let read = tokio::task::spawn_blocking(move || {
                let volume = meter.volume(&path);
                is_reading.store(false, Ordering::SeqCst);
                volume
            });
            tokio::time::timeout(TIMEOUT, read).await.ok().and_then(|read| read.ok()).flatten()
        };
        if volume.is_none() && !probed.is_warned.swap(true, Ordering::SeqCst) {
            app_logger::warn(
                "DiskProbe::volume",
                &format!(
                    "the free space of the {} cannot be measured, so builds and uploads do not check it",
                    probed.place.name()
                ),
            );
        }
        volume
    }
}
