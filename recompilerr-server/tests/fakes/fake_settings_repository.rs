use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::repo::repo_error::RepoError;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;

pub struct FakeSettingsRepository {
    settings: Mutex<AppSettings>,
    aux: Mutex<HashMap<ConsoleId, (String, String)>>,
}

#[allow(dead_code)]
impl FakeSettingsRepository {
    pub fn new(initial: AppSettings) -> Self {
        Self {
            settings: Mutex::new(initial),
            aux: Mutex::new(HashMap::new()),
        }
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
        Ok(s)
    }

    async fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings, RepoError> {
        let mut s = settings.clone();
        s.refresh_masked_tokens();
        *self.settings.lock().unwrap() = s.clone();
        Ok(s)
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
