use async_trait::async_trait;
use chrono::Utc;
use sqlx::{Row, SqlitePool};
use tokio::sync::Mutex;

use crate::data::local::old_content::SecretChange;
use crate::data::model::ai_config::AiConfig;
use crate::data::model::ai_config_mode::AiConfigMode;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::app_settings::{
    AppSettings, DEFAULT_OPENCODE_FALLBACK_MODEL, DEFAULT_OPENCODE_MODEL,
};
use crate::engine::ai::opencode_fallback::normalize_fallback_setting;
use crate::data::model::blackout_window::BlackoutWindow;
use crate::data::model::build_cache_mode::BuildCacheMode;
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::settings_repository::{SettingsChange, SettingsRepository};
use crate::util::app_logger;
use crate::util::secret::Secret;

const KEY_APP_SETTINGS: &str = "app_settings";
const KEY_OPENCODE_TOKEN: &str = "opencode_token";
const KEY_GITHUB_TOKEN: &str = "github_token";
const KEY_CLOUD_CLIENT_SECRET: &str = "cloud_client_secret";
const KEY_CLOUD_REFRESH_TOKEN: &str = "cloud_refresh_token";
const KEY_CLOUD_ZIP_PASSWORD: &str = "cloud_zip_password";
const KEY_CLOUD_WEBDAV_PASSWORD: &str = "cloud_webdav_password";

pub struct SettingsRepositoryImpl {
    pool: SqlitePool,
    default_opencode_model: String,
    default_opencode_fallback_model: String,
    /// Held while the settings are saved.
    saving: Mutex<()>,
}

impl SettingsRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self::with_defaults(
            pool,
            DEFAULT_OPENCODE_MODEL.to_string(),
            DEFAULT_OPENCODE_FALLBACK_MODEL.to_string(),
        )
    }

    pub fn with_defaults(
        pool: SqlitePool,
        default_opencode_model: String,
        default_opencode_fallback_model: String,
    ) -> Self {
        let model = if default_opencode_model.trim().is_empty() {
            DEFAULT_OPENCODE_MODEL.to_string()
        } else {
            default_opencode_model.trim().to_string()
        };
        let fallback = normalize_fallback_setting(&default_opencode_fallback_model)
            .unwrap_or_else(|_| DEFAULT_OPENCODE_FALLBACK_MODEL.to_string());
        Self {
            pool,
            default_opencode_model: model,
            default_opencode_fallback_model: fallback,
            saving: Mutex::new(()),
        }
    }

    async fn get_raw(&self, key: &str) -> Result<Option<String>, RepoError> {
        let row = sqlx::query("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get("value")))
    }

    async fn set_raw(&self, key: &str, value: &str) -> Result<(), RepoError> {
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn delete_raw(&self, key: &str) -> Result<(), RepoError> {
        sqlx::query("DELETE FROM settings WHERE key = ?")
            .bind(key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Needs `saving`.
    async fn store(&self, settings: &AppSettings) -> Result<AppSettings, RepoError> {
        app_logger::debug("SettingsRepositoryImpl::store", "persisting app settings");
        let mut updated = settings.clone();
        updated.refresh_masked_tokens();

        let mut cloud = updated.cloud.clone();
        let is_webdav_active = cloud.active_provider == CloudProviderId::Webdav;
        if is_webdav_active {
            cloud.activate(CloudProviderId::GoogleDrive);
        }
        let persisted = PersistedSettings {
            opencode_connected: updated.opencode_connected,
            opencode_model: Some(if updated.opencode_model.trim().is_empty() {
                self.default_opencode_model.clone()
            } else {
                updated.opencode_model.clone()
            }),
            opencode_fallback_model: Some(
                normalize_fallback_setting(&updated.opencode_fallback_model)
                    .unwrap_or_else(|_| self.default_opencode_fallback_model.clone()),
            ),
            cpu_assigned: updated.cpu_assigned,
            concurrency: updated.concurrency,
            check_frequency: updated.check_frequency.clone(),
            auto_recompile: updated.auto_recompile,
            retention: updated.retention.clone(),
            build_cache_mode: updated.build_cache_mode,
            quiet_enabled: updated.quiet_enabled,
            quiet_rules: updated.quiet_rules.clone(),
            target_os: updated.target_os.clone(),
            ai: Some(updated.ai.clone()),
            ai_config_mode: updated.ai_config_mode,
            cloud,
            is_webdav_active,
            api_auth_required: updated.api_auth_required,
            api_unauthenticated_admin_user_id: updated.api_unauthenticated_admin_user_id.clone(),
        };
        let json = serde_json::to_string(&persisted)
            .map_err(|e| RepoError::Database(format!("serialize settings: {}", e)))?;
        let change = SecretChange::begin(&self.pool);
        self.set_raw(KEY_APP_SETTINGS, &json).await?;

        match &updated.opencode_token_raw {
            Some(tok) if !tok.trim().is_empty() => self.set_raw(KEY_OPENCODE_TOKEN, tok).await?,
            _ => self.delete_raw(KEY_OPENCODE_TOKEN).await?,
        }
        for pid in AiProviderId::ALL {
            if pid == AiProviderId::Opencode {
                continue;
            }
            match updated.ai.provider_keys_raw.get(&pid) {
                Some(tok) if !tok.trim().is_empty() => {
                    self.set_raw(pid.secret_storage_key(), tok).await?
                }
                _ => self.delete_raw(pid.secret_storage_key()).await?,
            }
        }
        match &updated.github_token_raw {
            Some(tok) if !tok.trim().is_empty() => self.set_raw(KEY_GITHUB_TOKEN, tok).await?,
            _ => self.delete_raw(KEY_GITHUB_TOKEN).await?,
        }
        match &updated.cloud.client_secret_raw {
            Some(sec) if !sec.trim().is_empty() => {
                self.set_raw(KEY_CLOUD_CLIENT_SECRET, sec).await?
            }
            _ => self.delete_raw(KEY_CLOUD_CLIENT_SECRET).await?,
        }
        match &updated.cloud.refresh_token_raw {
            Some(tok) if !tok.trim().is_empty() => {
                self.set_raw(KEY_CLOUD_REFRESH_TOKEN, tok).await?
            }
            _ => self.delete_raw(KEY_CLOUD_REFRESH_TOKEN).await?,
        }
        match &updated.cloud.zip_password_raw {
            Some(pw) if !pw.trim().is_empty() => {
                self.set_raw(KEY_CLOUD_ZIP_PASSWORD, pw).await?
            }
            _ => self.delete_raw(KEY_CLOUD_ZIP_PASSWORD).await?,
        }
        match updated.cloud.webdav.as_ref().and_then(|webdav| webdav.password.as_ref()) {
            Some(password) => self.set_raw(KEY_CLOUD_WEBDAV_PASSWORD, password.expose()).await?,
            None => self.delete_raw(KEY_CLOUD_WEBDAV_PASSWORD).await?,
        }
        change.finish().await;

        Ok(updated)
    }
}

fn default_api_auth_required() -> bool {
    true
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PersistedSettings {
    opencode_connected: bool,
    #[serde(default)]
    opencode_model: Option<String>,
    #[serde(default)]
    opencode_fallback_model: Option<String>,
    cpu_assigned: u32,
    concurrency: u32,
    check_frequency: String,
    auto_recompile: bool,
    retention: String,
    #[serde(default)]
    build_cache_mode: BuildCacheMode,
    quiet_enabled: bool,
    quiet_rules: Vec<BlackoutWindow>,
    target_os: TargetOsFlags,
    #[serde(default)]
    ai: Option<AiConfig>,
    #[serde(default)]
    ai_config_mode: AiConfigMode,
    #[serde(default)]
    cloud: CloudConfig,
    /// Here and not in `cloud`: an earlier version cannot read that provider, and it would replace all
    /// the settings with the default ones
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_webdav_active: bool,
    #[serde(default = "default_api_auth_required")]
    api_auth_required: bool,
    #[serde(default)]
    api_unauthenticated_admin_user_id: Option<String>,
}

#[async_trait]
impl SettingsRepository for SettingsRepositoryImpl {
    async fn get_settings(&self) -> Result<AppSettings, RepoError> {
        let default_settings = || {
            let mut s = AppSettings {
                opencode_model: self.default_opencode_model.clone(),
                opencode_fallback_model: self.default_opencode_fallback_model.clone(),
                ..AppSettings::default()
            };
            s.ai.model = self.default_opencode_model.clone();
            s.ai.provider_models.insert(
                AiProviderId::Opencode.as_str().to_string(),
                self.default_opencode_model.clone(),
            );
            s
        };

        let mut is_webdav_active = false;
        let mut settings = match self.get_raw(KEY_APP_SETTINGS).await? {
            Some(json) => match serde_json::from_str::<PersistedSettings>(&json) {
                Ok(p) => {
                    is_webdav_active = p.is_webdav_active;
                    let opencode_model = p
                        .opencode_model
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| self.default_opencode_model.clone());
                    let ai = p.ai.unwrap_or_else(|| AiConfig {
                        provider: AiProviderId::Opencode,
                        transport: AiTransportMode::Cli,
                        model: opencode_model.clone(),
                        connected: p.opencode_connected,
                        ..AiConfig::default()
                    });
                    AppSettings {
                        opencode_connected: p.opencode_connected,
                        opencode_model,
                        opencode_fallback_model: p
                            .opencode_fallback_model
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .and_then(|raw| normalize_fallback_setting(raw).ok())
                            .unwrap_or_else(|| self.default_opencode_fallback_model.clone()),
                        opencode_token_masked: None,
                        opencode_token_set: false,
                        github_token_masked: None,
                        github_token_set: false,
                        cpu_assigned: p.cpu_assigned,
                        concurrency: p.concurrency,
                        check_frequency: p.check_frequency,
                        auto_recompile: p.auto_recompile,
                        retention: p.retention,
                        build_cache_mode: p.build_cache_mode,
                        quiet_enabled: p.quiet_enabled,
                        quiet_rules: p.quiet_rules,
                        target_os: p.target_os,
                        ai,
                        ai_config_mode: p.ai_config_mode,
                        cloud: p.cloud,
                        api_auth_required: p.api_auth_required,
                        api_unauthenticated_admin_user_id: p.api_unauthenticated_admin_user_id,
                        api_unauthenticated_admin_username: None,
                        api_auth_forced_by_env: false,
                        opencode_token_raw: None,
                        github_token_raw: None,
                    }
                }
                Err(_) => default_settings(),
            },
            None => default_settings(),
        };

        settings.opencode_token_raw = self.get_raw(KEY_OPENCODE_TOKEN).await?;
        for pid in AiProviderId::ALL {
            if pid == AiProviderId::Opencode {
                if let Some(ref tok) = settings.opencode_token_raw {
                    if !tok.trim().is_empty() {
                        settings.ai.provider_keys_raw.insert(pid, tok.clone());
                    }
                }
            } else if let Some(tok) = self.get_raw(pid.secret_storage_key()).await? {
                if !tok.trim().is_empty() {
                    settings.ai.provider_keys_raw.insert(pid, tok);
                }
            }
        }
        settings.github_token_raw = self.get_raw(KEY_GITHUB_TOKEN).await?;
        settings.cloud.client_secret_raw = self.get_raw(KEY_CLOUD_CLIENT_SECRET).await?;
        settings.cloud.refresh_token_raw = self.get_raw(KEY_CLOUD_REFRESH_TOKEN).await?;
        settings.cloud.zip_password_raw = self.get_raw(KEY_CLOUD_ZIP_PASSWORD).await?;
        if let Some(webdav) = &mut settings.cloud.webdav {
            webdav.password = self.get_raw(KEY_CLOUD_WEBDAV_PASSWORD).await?.map(Secret::new);
        }
        if is_webdav_active {
            settings.cloud.activate(CloudProviderId::Webdav);
        }
        settings.refresh_masked_tokens();
        Ok(settings)
    }

    async fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings, RepoError> {
        let _saving = self.saving.lock().await;
        self.store(settings).await
    }

    async fn update_settings(
        &self,
        change: &mut SettingsChange<'_>,
    ) -> Result<AppSettings, RepoError> {
        let _saving = self.saving.lock().await;
        let mut settings = self.get_settings().await?;
        if !change(&mut settings) {
            return self.get_settings().await;
        }
        self.store(&settings).await
    }

    async fn get_console_aux(
        &self,
        console_id: ConsoleId,
    ) -> Result<Option<(String, String)>, RepoError> {
        let row = sqlx::query(
            "SELECT aux_status, aux_file_summary FROM console_aux_files WHERE console_id = ?",
        )
        .bind(console_id.as_str())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| (r.get("aux_status"), r.get("aux_file_summary"))))
    }

    async fn save_console_aux(
        &self,
        console_id: ConsoleId,
        aux_status: &str,
        aux_file_summary: &str,
    ) -> Result<(), RepoError> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO console_aux_files (console_id, aux_status, aux_file_summary, updated_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(console_id) DO UPDATE
             SET aux_status = excluded.aux_status,
                 aux_file_summary = excluded.aux_file_summary,
                 updated_at = excluded.updated_at",
        )
        .bind(console_id.as_str())
        .bind(aux_status)
        .bind(aux_file_summary)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
