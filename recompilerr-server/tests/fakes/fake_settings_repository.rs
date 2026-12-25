use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::repo::repo_error::RepoError;
use recompilerr_server::data::repo::settings_repository::{SettingsChange, SettingsRepository};
use tokio::sync::Semaphore;

/// A read that already has its settings, but does not return them until it is released.
pub struct StalledRead {
    pub started: Semaphore,
    pub release: Semaphore,
}

pub struct FakeSettingsRepository {
    settings: Mutex<AppSettings>,
    aux: Mutex<HashMap<ConsoleId, (String, String)>>,
    stalled_read: Mutex<Option<Arc<StalledRead>>>,
}

#[allow(dead_code)]
impl FakeSettingsRepository {
    pub fn new(initial: AppSettings) -> Self {
        Self {
            settings: Mutex::new(initial),
            aux: Mutex::new(HashMap::new()),
            stalled_read: Mutex::new(None),
        }
    }

    /// Stalls only the next call to `get_settings`.
    pub fn stall_next_read(&self) -> Arc<StalledRead> {
        let read = Arc::new(StalledRead {
            started: Semaphore::new(0),
            release: Semaphore::new(0),
        });
        *self.stalled_read.lock().unwrap() = Some(Arc::clone(&read));
        read
    }
}

impl Default for FakeSettingsRepository {
    fn default() -> Self {
        Self::new(AppSettings::default())
    }
}

#[async_trait]
impl SettingsRepository for FakeSettingsRepository {
    async fn get_settings(&self) -> Result<AppSettings, RepoError> {
        let mut s = self.settings.lock().unwrap().clone();
        s.refresh_masked_tokens();
        let stalled = self.stalled_read.lock().unwrap().take();
        if let Some(read) = stalled {
            read.started.add_permits(1);
            read.release.acquire().await.unwrap().forget();
        }
        Ok(s)
    }

    async fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings, RepoError> {
        let mut s = settings.clone();
        s.refresh_masked_tokens();
        *self.settings.lock().unwrap() = s.clone();
        Ok(s)
    }

    async fn update_settings(
        &self,
        change: &mut SettingsChange<'_>,
    ) -> Result<AppSettings, RepoError> {
        let mut stored = self.settings.lock().unwrap();
        let mut settings = stored.clone();
        settings.refresh_masked_tokens();
        if change(&mut settings) {
            settings.refresh_masked_tokens();
            *stored = settings;
        }
        Ok(stored.clone())
    }

    async fn get_console_aux(
        &self,
        console_id: ConsoleId,
    ) -> Result<Option<(String, String)>, RepoError> {
        Ok(self.aux.lock().unwrap().get(&console_id).cloned())
    }

    async fn save_console_aux(
        &self,
        console_id: ConsoleId,
        aux_status: &str,
        aux_file_summary: &str,
    ) -> Result<(), RepoError> {
        self.aux
            .lock()
            .unwrap()
            .insert(console_id, (aux_status.to_string(), aux_file_summary.to_string()));
        Ok(())
    }
}
