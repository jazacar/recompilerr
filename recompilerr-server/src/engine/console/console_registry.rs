use std::sync::Arc;

use crate::data::model::coded_error::CodedError;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::console_info::ConsoleInfo;
use crate::data::model::error_code::ErrorCode;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::console::console_adapter::{ConsoleAdapter, RomInspection};
use crate::engine::console::dump_match::DumpMatch;
use crate::engine::console::firmware_store::FirmwareStore;
use crate::engine::console::switch2_adapter::Switch2Adapter;
use crate::engine::console::switch_adapter::SwitchAdapter;
use crate::engine::storage::active_games::ActiveGames;
use crate::util::zip_crypto::ZipInspectSummary;

struct FutureConsoleAdapter {
    id: ConsoleId,
    name: &'static str,
    short_name: &'static str,
    aux_summary: &'static str,
}

impl FutureConsoleAdapter {
    fn not_enabled(&self) -> CodedError {
        let message = format!("{} support is planned for a future release", self.name);
        CodedError::new(ErrorCode::ConsoleNotEnabled, message).with("console", self.name)
    }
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

    fn describe_rom_archive(
        &self,
        _zip: &ZipInspectSummary,
        _name: &str,
    ) -> Result<RomInspection, CodedError> {
        Err(self.not_enabled())
    }

    fn validate_aux_key_file(&self, _file_name: &str, _bytes: &[u8]) -> Result<String, CodedError> {
        Err(self.not_enabled())
    }
}

/// A warning if a dump that was added as `selected` is, or could be, for another console. Only for a
/// Switch 2 dump added as Switch: no sign tells a dump of the first Switch from a Switch 2 one.
pub fn other_console_warning(
    selected: ConsoleId,
    title_id: &str,
    file_names: &[&str],
) -> Option<String> {
    let adapters: [&dyn ConsoleAdapter; 2] = [&SwitchAdapter, &Switch2Adapter];
    let own = adapters.iter().find(|a| a.id() == selected)?;
    let (other, dump_match) = adapters
        .iter()
        .filter(|a| a.id() != selected)
        .map(|a| (a, a.match_dump(title_id, file_names)))
        .find(|(_, dump_match)| *dump_match != DumpMatch::None)?;
    let (own, other) = (own.name(), other.name());
    Some(if dump_match == DumpMatch::Strong {
        format!(
            "this looks like a {other} dump, but it was added as {own}. Projects for {own} cannot use it: change the console of the game to {other}."
        )
    } else {
        format!(
            "this could be a {other} dump, but it was added as {own}. If it is for {other}, change the console of the game."
        )
    })
}

pub struct ConsoleRegistry {
    adapters: Vec<Arc<dyn ConsoleAdapter>>,
}

impl ConsoleRegistry {
    pub fn new_default() -> Self {
        let adapters: Vec<Arc<dyn ConsoleAdapter>> = vec![
            Arc::new(SwitchAdapter),
            Arc::new(Switch2Adapter),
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

    /// The adapter of a console that games can be for.
    pub fn enabled(&self, id: ConsoleId) -> Result<Arc<dyn ConsoleAdapter>, CodedError> {
        let adapter = self.get(id).ok_or_else(|| {
            CodedError::new(ErrorCode::ConsoleUnsupported, format!("unsupported console {id}"))
        })?;
        if !adapter.enabled() {
            let message = format!("{} is not enabled yet", adapter.name());
            return Err(CodedError::new(ErrorCode::ConsoleNotEnabled, message)
                .with("console", adapter.name()));
        }
        Ok(adapter)
    }

    /// The consoles that a game can be for.
    pub fn enabled_ids(&self) -> Vec<ConsoleId> {
        self.adapters.iter().filter(|a| a.enabled()).map(|a| a.id()).collect()
    }

    pub async fn list_console_infos(
        &self,
        active_games: &ActiveGames,
        settings_repo: &dyn SettingsRepository,
        firmware: &FirmwareStore,
    ) -> Result<Vec<ConsoleInfo>, RepoError> {
        let games = active_games.list(None, None, None, None).await?;
        let mut out = Vec::with_capacity(self.adapters.len());
        for adapter in &self.adapters {
            let game_count = games.iter().filter(|g| g.console_id == adapter.id()).count();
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

            let (store, reader) = (firmware.clone(), Arc::clone(adapter));
            let (firmware_summary, firmware_keys) = tokio::task::spawn_blocking(move || {
                (store.summary(reader.as_ref()), store.check_keys(reader.as_ref()))
            })
                .await
                .unwrap_or_default();
            let firmware_status = match &firmware_summary {
                _ if adapter.future() => "pending",
                Some(_) => "configured",
                None => "missing",
            };

            out.push(ConsoleInfo {
                id: adapter.id(),
                name: adapter.name().to_string(),
                short_name: adapter.short_name().to_string(),
                enabled: adapter.enabled(),
                future: adapter.future(),
                aux_status,
                aux_file_summary,
                firmware_status: firmware_status.to_string(),
                firmware_summary,
                firmware_keys,
                game_count,
            });
        }
        Ok(out)
    }

    pub async fn info_for(
        &self,
        id: ConsoleId,
        active_games: &ActiveGames,
        settings_repo: &dyn SettingsRepository,
        firmware: &FirmwareStore,
    ) -> Result<Option<ConsoleInfo>, RepoError> {
        let infos = self.list_console_infos(active_games, settings_repo, firmware).await?;
        Ok(infos.into_iter().find(|c| c.id == id))
    }
}
