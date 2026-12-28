use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::data::model::cloud_config::CloudConfig;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::disk_reservation::DiskReservation;
use crate::engine::space::place_bytes::PlaceBytes;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::space_manager::SpaceManager;
use crate::engine::space::space_plan::SpacePlan;
use crate::engine::space::space_refusal::SpaceRefusal;
use crate::engine::space::space_request::SpaceRequest;

/// Where a file that arrives in the work folder goes at the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadTarget {
    /// The ROM folder, by moving the file
    MovedRom,
    /// The ROM folder, by copying the file because it is on another mount
    CopiedRom,
    /// The cloud, after encrypting it into a second file
    Cloud,
    /// The cloud, as it is
    PlainCloud,
}

impl UploadTarget {
    pub fn in_cloud(cloud: &CloudConfig) -> Self {
        if cloud.encrypts_files() { Self::Cloud } else { Self::PlainCloud }
    }

    pub fn plan(self, total_bytes: u64) -> SpacePlan {
        let work = PlaceBytes::of(DiskPlace::Work, total_bytes);
        SpacePlan::single(match self {
            Self::MovedRom | Self::PlainCloud => work,
            Self::CopiedRom => work.plus(DiskPlace::Roms, total_bytes),
            Self::Cloud => work.times(2),
        })
    }
}

/// Disk space of a file that arrives little by little.
#[derive(Debug)]
pub struct UploadSpace {
    manager: Arc<SpaceManager>,
    reservation: DiskReservation,
    target: Mutex<UploadTarget>,
    /// Size of the file that fits in the reservation
    reserved_bytes: AtomicU64,
}

impl UploadSpace {
    pub async fn reserve(
        manager: &Arc<SpaceManager>,
        holder: SpaceHolder,
        target: UploadTarget,
        total_bytes: u64,
    ) -> Result<Self, SpaceRefusal> {
        let plan = target.plan(total_bytes);
        let request = SpaceRequest { holder, known: plan.clone(), plan, build: None };
        Ok(Self {
            reservation: manager.reserve(request).await?,
            manager: Arc::clone(manager),
            target: Mutex::new(target),
            reserved_bytes: AtomicU64::new(total_bytes),
        })
    }

    /// Makes sure that a file of this size fits. It does nothing if its space is already reserved,
    /// so only a file that is bigger than announced, or that was released, can be refused.
    pub async fn ensure(&self, total_bytes: u64) -> Result<(), SpaceRefusal> {
        let target = *self.target();
        self.ensure_for(target, total_bytes).await
    }

    /// `ensure`, for a file that can go to another place than when its space was reserved.
    pub async fn ensure_for(&self, target: UploadTarget, total_bytes: u64) -> Result<(), SpaceRefusal> {
        let is_reserved = total_bytes <= self.reserved_bytes.load(Ordering::SeqCst);
        if is_reserved && target == *self.target() {
            return Ok(());
        }
        self.manager.resize(&self.reservation, target.plan(total_bytes)).await?;
        self.reserved_bytes.store(total_bytes, Ordering::SeqCst);
        *self.target() = target;
        Ok(())
    }

    fn target(&self) -> MutexGuard<'_, UploadTarget> {
        self.target.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_written(&self, bytes: u64) {
        self.reservation.set_written(DiskPlace::Work, bytes);
    }

    /// Keeps only the space of what has already arrived, for a client that may be gone. Do not call
    /// it while data is being written.
    pub async fn release_unwritten(&self, written_bytes: u64) {
        if self.reserved_bytes.swap(0, Ordering::SeqCst) == 0 {
            return;
        }
        let written = PlaceBytes::of(DiskPlace::Work, written_bytes);
        let _ = self.manager.resize(&self.reservation, SpacePlan::single(written)).await;
    }
}
