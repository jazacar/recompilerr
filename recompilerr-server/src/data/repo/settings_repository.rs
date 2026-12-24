use async_trait::async_trait;

use crate::data::model::app_settings::AppSettings;
use crate::data::model::console_id::ConsoleId;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait SettingsRepository: Send + Sync {
    async fn get_settings(&self) -> Result<AppSettings, RepoError>;
    async fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings, RepoError>;
    async fn get_console_aux(&self, console_id: ConsoleId) -> Result<Option<(String, String)>, RepoError>;
    async fn save_console_aux(
        &self,
        console_id: ConsoleId,
        aux_status: &str,
        aux_file_summary: &str,
    ) -> Result<(), RepoError>;
}
