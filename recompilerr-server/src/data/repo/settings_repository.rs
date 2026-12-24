use async_trait::async_trait;

use crate::data::model::app_settings::AppSettings;
use crate::data::model::console_id::ConsoleId;
use crate::data::repo::repo_error::RepoError;

/// Changes the settings, and returns false to save nothing.
pub type SettingsChange<'a> = dyn FnMut(&mut AppSettings) -> bool + Send + 'a;

#[async_trait]
pub trait SettingsRepository: Send + Sync {
    async fn get_settings(&self) -> Result<AppSettings, RepoError>;
    /// Stores all the settings. Use `update_settings` to change them, or this would undo what others
    /// changed since they were read, such as the storage mode.
    async fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings, RepoError>;
    /// Runs `change` on the stored settings and saves the result, with no other write in between.
    /// Returns the stored settings.
    async fn update_settings(
        &self,
        change: &mut SettingsChange<'_>,
    ) -> Result<AppSettings, RepoError>;
    async fn get_console_aux(&self, console_id: ConsoleId) -> Result<Option<(String, String)>, RepoError>;
    async fn save_console_aux(
        &self,
        console_id: ConsoleId,
        aux_status: &str,
        aux_file_summary: &str,
    ) -> Result<(), RepoError>;
}
