//! Disk space of the builds: what a job needs, and what is shown while it waits.

use std::collections::HashSet;
use std::path::PathBuf;

use crate::data::model::app_settings::AppSettings;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::engine::cloud::cloud_path::parse_cloud_uri;
use crate::engine::scheduler::job_game::JobGame;
use crate::engine::scheduler::recomp_scheduler::{job_targets, QueuedJob, RecompScheduler};
use crate::engine::scheduler::work_locks::WorkLock;
use crate::engine::space::build_estimate::BuildEstimate;
use crate::engine::space::build_needs::BuildNeeds;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::disk_reservation::DiskReservation;
use crate::engine::space::place_bytes::PlaceBytes;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::space_plan::SpacePlan;
use crate::engine::space::space_refusal::SpaceRefusal;
use crate::engine::space::space_request::{BuildDetails, SpaceRequest};
use crate::engine::storage::storage_scope::StorageScope;
use crate::util::app_logger;
use crate::util::zip_crypto::is_zip_encrypted;

/// The web knows a waiting game by this label, and shows the note that the log has about it.
pub const WAITING_FOR_SPACE: &str = "Waiting for disk space";

/// A job without space, with what it asked for.
pub(super) struct RefusedJob {
    pub game: Game,
    pub refusal: SpaceRefusal,
    pub plan: SpacePlan,
}

impl RecompScheduler {
    /// Reserves the disk space of a job. `ahead` are the games that wait for space before it.
    pub(super) async fn reserve_space(
        &self,
        job: &QueuedJob,
        lock: &WorkLock,
        ahead: &HashSet<String>,
    ) -> Result<DiskReservation, Box<RefusedJob>> {
        let settings = self.settings_repo.get_settings().await.unwrap_or_default();
        let Ok(Some(game)) = self.game_repo.find_by_id(&job.game_id).await else {
            // The job ends as soon as it starts
            let holder = SpaceHolder::Build { title: job.game_id.clone() };
            return Ok(self.space.hold_existing(holder, DiskPlace::Work, 0));
        };
        let needs = self.build_needs(&game, job, &settings).await;
        let plan = needs.plan();
        let request = SpaceRequest {
            holder: SpaceHolder::Build { title: game.title.clone() },
            plan: plan.clone(),
            known: needs.known(),
            build: Some(BuildDetails {
                game_id: &game.id,
                lock,
                place: needs.build_place,
                ahead,
                plan_without_cache: needs.plan_without_cache(),
                known_without_cache: needs.known_without_cache(),
            }),
        };
        match self.space.reserve(request).await {
            Ok(reservation) => Ok(reservation),
            Err(refusal) => Err(Box::new(RefusedJob { game, refusal, plan })),
        }
    }

    async fn build_needs(&self, game: &Game, job: &QueuedJob, settings: &AppSettings) -> BuildNeeds {
        let rom_path = game.rom_path.as_deref().map(str::trim).filter(|path| !path.is_empty());
        let is_cloud_rom = rom_path.is_some_and(|path| parse_cloud_uri(path).is_some());
        let local_rom = rom_path.filter(|_| !is_cloud_rom).map(PathBuf::from);
        let is_encrypted = match local_rom.clone() {
            Some(path) => {
                tokio::task::spawn_blocking(move || is_zip_encrypted(&path).unwrap_or(false))
                    .await
                    .unwrap_or(false)
            }
            None => is_cloud_rom && game.rom_encrypted,
        };
        let rom_bytes = if rom_path.is_some() { game.rom_size_bytes } else { 0 };
        let copy_if = |is_copied: bool| if is_copied { rom_bytes } else { 0 };

        let is_simulated = self.config.simulate_pipeline;
        let build_place = self.space.build_place(&game.id);
        let estimate = if is_simulated {
            BuildEstimate::nothing()
        } else {
            let usage = self.space.usage(&game.id).await;
            BuildEstimate::new(usage.as_ref(), rom_bytes, self.config.build_size_bytes)
        };
        let input_bytes = if build_place == DiskPlace::Worker {
            rom_bytes.saturating_add(self.config.firmware().size_bytes(game.console_id))
        } else {
            0
        };
        BuildNeeds {
            download_bytes: copy_if(is_cloud_rom),
            decrypted_bytes: copy_if(is_encrypted),
            input_bytes,
            build_place,
            packages: self.package_bytes(game, job, settings, rom_bytes).await,
            estimate,
            cache_bytes: self.space.cache_size(&game.id).await.get(build_place),
            is_simulated,
        }
    }

    /// Size of the packages of a job: the ones of the last builds or, if there is none, the ROM.
    async fn package_bytes(
        &self,
        game: &Game,
        job: &QueuedJob,
        settings: &AppSettings,
        rom_bytes: u64,
    ) -> PlaceBytes {
        let builds = self.artifact_repo.list_by_game(&game.id).await.unwrap_or_default();
        let targets = job_targets(&settings.target_os, job.targets.as_deref());
        let sizes = targets.iter().map(|target| {
            let builds = builds.iter().filter(|build| build.target_os == *target);
            let last = builds.max_by(|a, b| a.created_at.cmp(&b.created_at));
            last.map_or(rom_bytes, |build| build.size_bytes)
        });
        // The ones for the cloud are uploaded and deleted one by one
        if StorageScope::of(game).cloud_provider().is_some() {
            PlaceBytes::of(DiskPlace::Work, sizes.max().unwrap_or(0))
        } else {
            PlaceBytes::of(DiskPlace::Builds, sizes.fold(0, u64::saturating_add))
        }
    }

    /// Shows that a queued job waits for space, and logs why each time that the reason changes.
    /// Returns false if the job was cancelled or requested again meanwhile: it does not wait for this.
    pub(super) async fn show_waiting_for_space(&self, job: &QueuedJob, refused: RefusedJob) -> bool {
        let game_id = refused.game.id.as_str();
        // Held until the end, so that a job that is cancelled or starts is not shown as waiting
        let queue = self.queue.lock().await;
        if !queue.iter().any(|queued| queued.revision == job.revision) {
            return false;
        }
        let is_new_reason = self.space.set_waiting(&refused.game, refused.plan, &refused.refusal);
        let note = format!("[Scheduler] {}", refused.refusal.waiting_note());
        if is_new_reason {
            app_logger::info(
                "RecompScheduler::show_waiting_for_space",
                &format!("game={} {}", game_id, note),
            );
        }
        let mut has_changed = false;
        let saved = self
            .game_repo
            .update(game_id, &mut |game| {
                has_changed = false;
                if game.status != GameStatus::Queued {
                    return false;
                }
                if game.progress_label.as_deref() != Some(WAITING_FOR_SPACE) {
                    game.progress_label = Some(WAITING_FOR_SPACE.to_string());
                    has_changed = true;
                }
                if is_new_reason {
                    JobLog::append_capped(&mut game.logs, [JobLog::now("warn", note.clone())]);
                    has_changed = true;
                }
                has_changed
            })
            .await;
        if let (Ok(Some(game)), true) = (saved, has_changed) {
            let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(game)));
        }
        true
    }

    /// Call it when the job starts: it has its space, but it can still wait for the runner.
    pub(super) async fn clear_waiting_for_space(&self, game: &mut JobGame) {
        if game.progress_label.as_deref() == Some(WAITING_FOR_SPACE) {
            game.progress_label = None;
            self.save_build_state(game).await;
        }
    }
}
