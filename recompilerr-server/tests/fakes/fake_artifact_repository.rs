use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::gpu_vendor::GpuVendor;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::repo_error::RepoError;
use tokio::sync::Semaphore;

#[derive(Default)]
pub struct FakeArtifactRepository {
    artifacts: Mutex<Vec<BuildArtifact>>,
    /// When set, each new build waits for one permit before it is recorded
    pub insert_gate: Mutex<Option<Arc<Semaphore>>>,
    /// Inserts that reached the gate
    pub paused_inserts: AtomicUsize,
    pub failing_inserts: AtomicBool,
    pub failing_lookups: AtomicBool,
}

#[allow(dead_code)]
impl FakeArtifactRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl ArtifactRepository for FakeArtifactRepository {
    async fn list_by_game(&self, game_id: &str) -> Result<Vec<BuildArtifact>, RepoError> {
        let mut items: Vec<BuildArtifact> = self
            .artifacts
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.game_id == game_id)
            .cloned()
            .collect();
        items.sort_by(|a, b| {
            b.is_current
                .cmp(&a.is_current)
                .then_with(|| b.created_at.cmp(&a.created_at))
        });
        Ok(items)
    }

    async fn find_by_id(&self, id: &str) -> Result<Option<BuildArtifact>, RepoError> {
        if self.failing_lookups.load(Ordering::SeqCst) {
            return Err(RepoError::Database("simulated failed lookup".to_string()));
        }
        Ok(self
            .artifacts
            .lock()
            .unwrap()
            .iter()
            .find(|a| a.id == id)
            .cloned())
    }

    async fn find_current_for_game_os(
        &self,
        game_id: &str,
        target_os: TargetOs,
    ) -> Result<Option<BuildArtifact>, RepoError> {
        Ok(self
            .artifacts
            .lock()
            .unwrap()
            .iter()
            .find(|a| a.game_id == game_id && a.target_os == target_os && a.is_current)
            .cloned())
    }

    async fn find_current_for_game_os_gpu(
        &self,
        game_id: &str,
        target_os: TargetOs,
        gpu_vendor: Option<GpuVendor>,
    ) -> Result<Option<BuildArtifact>, RepoError> {
        Ok(self
            .artifacts
            .lock()
            .unwrap()
            .iter()
            .find(|a| {
                a.game_id == game_id
                    && a.target_os == target_os
                    && a.gpu_vendor == gpu_vendor
                    && a.is_current
            })
            .cloned())
    }

    async fn insert_and_mark_current(
        &self,
        artifact: &BuildArtifact,
    ) -> Result<BuildArtifact, RepoError> {
        let gate = self.insert_gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            self.paused_inserts.fetch_add(1, Ordering::SeqCst);
            gate.acquire().await.unwrap().forget();
        }
        if self.failing_inserts.load(Ordering::SeqCst) {
            return Err(RepoError::Database("simulated failed insert".to_string()));
        }
        let mut list = self.artifacts.lock().unwrap();
        for existing in list.iter_mut() {
            if existing.game_id == artifact.game_id
                && existing.target_os == artifact.target_os
                && existing.gpu_vendor == artifact.gpu_vendor
            {
                existing.is_current = false;
            }
        }
        let mut inserted = artifact.clone();
        inserted.is_current = true;
        list.push(inserted.clone());
        Ok(inserted)
    }

    async fn insert_raw(&self, artifact: &BuildArtifact) -> Result<BuildArtifact, RepoError> {
        self.artifacts.lock().unwrap().push(artifact.clone());
        Ok(artifact.clone())
    }

    async fn enforce_retention(
        &self,
        game_id: &str,
        retention: &str,
    ) -> Result<Vec<BuildArtifact>, RepoError> {
        let keep: usize = match retention {
            "last1" => 1,
            "last2" => 2,
            "last3" => 3,
            "all" => return Ok(Vec::new()),
            _ => 2,
        };
        let mut list = self.artifacts.lock().unwrap();
        let mut matching_indices: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|(_, a)| a.game_id == game_id)
            .map(|(i, _)| i)
            .collect();
        matching_indices.sort_by(|&a, &b| {
            list[b]
                .is_current
                .cmp(&list[a].is_current)
                .then_with(|| list[b].created_at.cmp(&list[a].created_at))
        });

        let mut per_slot_counts: HashMap<(TargetOs, Option<GpuVendor>), usize> = HashMap::new();
        let mut to_remove: Vec<usize> = Vec::new();
        for idx in matching_indices {
            let slot = (list[idx].target_os, list[idx].gpu_vendor);
            let count = per_slot_counts.entry(slot).or_insert(0);
            *count += 1;
            if *count > keep {
                to_remove.push(idx);
            }
        }
        if to_remove.is_empty() {
            return Ok(Vec::new());
        }
        to_remove.sort_unstable_by(|a, b| b.cmp(a));
        let mut pruned = Vec::new();
        for idx in to_remove {
            pruned.push(list.remove(idx));
        }
        Ok(pruned)
    }

    async fn delete_by_game(&self, game_id: &str) -> Result<Vec<BuildArtifact>, RepoError> {
        let mut list = self.artifacts.lock().unwrap();
        let (removed, kept): (Vec<_>, Vec<_>) =
            list.drain(..).partition(|a| a.game_id == game_id);
        *list = kept;
        Ok(removed)
    }

    async fn uses_file(&self, file_path: &str) -> Result<bool, RepoError> {
        Ok(self.artifacts.lock().unwrap().iter().any(|a| a.file_path == file_path))
    }
}
