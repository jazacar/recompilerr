use std::path::Path;
use std::sync::Arc;

use crate::data::model::console_id::ConsoleId;
use crate::data::model::console_info::ConsoleInfo;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::console::console_adapter::{ConsoleAdapter, RomInspection};
use crate::engine::console::switch_adapter::SwitchAdapter;

struct FutureConsoleAdapter {
    id: ConsoleId,
    name: &'static str,
    short_name: &'static str,
    aux_summary: &'static str,
}

impl ConsoleAdapter for FutureConsoleAdapter {
    fn id(&self) -> ConsoleId {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn short_name(&self) -> &'static str {
        self.short_name
    }

    fn enabled(&self) -> bool {
        false
    }

    fn future(&self) -> bool {
        true
    }

    fn default_aux_status(&self) -> &'static str {
        "pending"
    }

    fn default_aux_summary(&self) -> &'static str {
        self.aux_summary
    }

    fn inspect_rom_archive_with_password(
        &self,
        _zip_path: &Path,
        _name: &str,
        _password: Option<&str>,
    ) -> Result<RomInspection, String> {
        Err(format!("{} support is planned for a future release", self.name))
    }

    fn validate_aux_key_file(&self, _file_name: &str, _bytes: &[u8]) -> Result<String, String> {
        Err(format!("{} support is planned for a future release", self.name))
    }
}

pub struct ConsoleRegistry {
    adapters: Vec<Arc<dyn ConsoleAdapter>>,
}

impl ConsoleRegistry {
    pub fn new_default() -> Self {
        let adapters: Vec<Arc<dyn ConsoleAdapter>> = vec![
            Arc::new(SwitchAdapter),
            Arc::new(FutureConsoleAdapter {
                id: ConsoleId::N64,
                name: "Nintendo 64",
                short_name: "N64",
                aux_summary: "N64Recomp runtime",
            }),
            Arc::new(FutureConsoleAdapter {
                id: ConsoleId::Xbox360,
                name: "Xbox 360",
                short_name: "Xbox 360",
                aux_summary: "XenonRecomp toolchain",
            }),
        ];
        Self { adapters }
    }

    pub fn get(&self, id: ConsoleId) -> Option<Arc<dyn ConsoleAdapter>> {
        self.adapters.iter().find(|a| a.id() == id).cloned()
    }

    pub async fn list_console_infos(
        &self,
        game_repo: &dyn GameRepository,
        settings_repo: &dyn SettingsRepository,
    ) -> Vec<ConsoleInfo> {
        let mut out = Vec::with_capacity(self.adapters.len());
        for adapter in &self.adapters {
            let game_count = game_repo.count_by_console(adapter.id()).await.unwrap_or(0);
            let (aux_status, aux_file_summary) = match settings_repo
                .get_console_aux(adapter.id())
                .await
                .ok()
                .flatten()
            {
                Some((st, sum)) => (st, sum),
                None => (
                    adapter.default_aux_status().to_string(),
                    adapter.default_aux_summary().to_string(),
                ),
            };

            out.push(ConsoleInfo {
                id: adapter.id(),
                name: adapter.name().to_string(),
                short_name: adapter.short_name().to_string(),
                enabled: adapter.enabled(),
                future: adapter.future(),
                aux_status,
                aux_file_summary,
                game_count,
            });
        }
        out
    }

    pub async fn info_for(
        &self,
        id: ConsoleId,
        game_repo: &dyn GameRepository,
        settings_repo: &dyn SettingsRepository,
    ) -> Option<ConsoleInfo> {
        let infos = self.list_console_infos(game_repo, settings_repo).await;
        infos.into_iter().find(|c| c.id == id)
    }
}
