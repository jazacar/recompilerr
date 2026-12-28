use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::data::model::cloud_deletion::CloudDeletion;
use crate::data::repo::cloud_deletion_repository::CloudDeletionRepository;
use crate::data::repo::repo_error::RepoError;

/// Used by `AppState::from_parts` and tests.
#[derive(Default)]
pub struct InMemoryCloudDeletionRepository {
    entries: Mutex<BTreeMap<String, CloudDeletion>>,
}

/// As in the database, which stores the dates with milliseconds.
fn order_of(entry: &CloudDeletion) -> (i64, String) {
    (entry.next_attempt_at.timestamp_millis(), entry.uri.clone())
}

#[async_trait]
impl CloudDeletionRepository for InMemoryCloudDeletionRepository {
    async fn save(&self, deletion: &CloudDeletion) -> Result<(), RepoError> {
        self.entries.lock().unwrap().insert(deletion.uri.clone(), deletion.clone());
        Ok(())
    }

    async fn take_due(
        &self,
        uri_prefix: &str,
        now: DateTime<Utc>,
        busy_until: DateTime<Utc>,
    ) -> Result<Option<CloudDeletion>, RepoError> {
        let mut entries = self.entries.lock().unwrap();
        let due = entries
            .values_mut()
            .filter(|entry| entry.next_attempt_at <= now && entry.uri.starts_with(uri_prefix))
            .min_by_key(|entry| order_of(entry));
        Ok(due.map(|entry| {
            entry.next_attempt_at = busy_until;
            entry.clone()
        }))
    }

    async fn make_all_due(&self, now: DateTime<Utc>) -> Result<(), RepoError> {
        for entry in self.entries.lock().unwrap().values_mut() {
            entry.next_attempt_at = entry.next_attempt_at.min(now);
        }
        Ok(())
    }

    async fn remove(&self, uri: &str) -> Result<(), RepoError> {
        self.entries.lock().unwrap().remove(uri);
        Ok(())
    }

    async fn list(&self) -> Result<Vec<CloudDeletion>, RepoError> {
        let mut list: Vec<_> = self.entries.lock().unwrap().values().cloned().collect();
        list.sort_by_key(order_of);
        Ok(list)
    }
}
