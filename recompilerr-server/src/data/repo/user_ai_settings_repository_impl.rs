use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use chrono::Utc;
use sqlx::{Row, SqlitePool};

use crate::data::local::old_content::SecretChange;
use crate::data::model::ai_config::AiConfig;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::app_settings::DEFAULT_OPENCODE_MODEL;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::user_ai_settings_repository::UserAiSettingsRepository;

pub struct UserAiSettingsRepositoryImpl {
    pool: SqlitePool,
}

impl UserAiSettingsRepositoryImpl {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    fn row_to_config(row: &sqlx::sqlite::SqliteRow) -> AiConfig {
        let provider_raw: String = row.get("provider");
        let transport_raw: String = row.get("transport");
        let model_raw: String = row.get("model");
        let connected: i64 = row.get("connected");
        let models_json: String = row.get("provider_models_json");
        let keys_json: String = row.get("provider_keys_json");

        let provider =
            AiProviderId::from_storage_value(&provider_raw).unwrap_or(AiProviderId::Opencode);
        let transport =
            AiTransportMode::from_storage_value(&transport_raw).unwrap_or(AiTransportMode::Cli);
        let model = if model_raw.trim().is_empty() {
            DEFAULT_OPENCODE_MODEL.to_string()
        } else {
            model_raw
        };
        let provider_models: HashMap<String, String> =
            serde_json::from_str(&models_json).unwrap_or_default();
        let raw_keys_str_map: HashMap<String, String> =
            serde_json::from_str(&keys_json).unwrap_or_default();
        let mut provider_keys_raw: HashMap<AiProviderId, String> = HashMap::new();
        for (k, v) in raw_keys_str_map {
            if let Some(pid) = AiProviderId::from_storage_value(&k) {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    provider_keys_raw.insert(pid, trimmed.to_string());
                }
            }
        }

        let mut cfg = AiConfig {
            provider,
            transport,
            model,
            connected: connected != 0,
            api_key_masked: None,
            api_key_set: false,
            provider_keys_set: HashMap::new(),
            provider_models,
            api_key_raw: None,
            provider_keys_raw,
        };
        cfg.refresh_masked_keys();
        cfg
    }
}

#[async_trait]
impl UserAiSettingsRepository for UserAiSettingsRepositoryImpl {
    async fn get(&self, user_id: &str) -> Result<Option<AiConfig>, RepoError> {
        let row = sqlx::query(
            "SELECT provider, transport, model, connected, provider_models_json, provider_keys_json
             FROM user_ai_settings WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(Self::row_to_config))
    }

    async fn save(&self, user_id: &str, ai: &AiConfig) -> Result<AiConfig, RepoError> {
        let mut normalized = ai.clone();
        normalized.refresh_masked_keys();

        let models_json = serde_json::to_string(&normalized.provider_models)
            .map_err(|e| RepoError::Database(format!("serialize provider_models: {}", e)))?;
        let keys_map: HashMap<&str, &str> = normalized
            .provider_keys_raw
            .iter()
            .filter_map(|(pid, v)| {
                let trimmed = v.trim();
                (!trimmed.is_empty()).then_some((pid.as_str(), trimmed))
            })
            .collect();
        let keys_json = serde_json::to_string(&keys_map)
            .map_err(|e| RepoError::Database(format!("serialize provider_keys: {}", e)))?;
        let now = Utc::now().to_rfc3339();

        let change = SecretChange::begin(&self.pool);
        sqlx::query(
            "INSERT INTO user_ai_settings (
                user_id, provider, transport, model, connected,
                provider_models_json, provider_keys_json, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(user_id) DO UPDATE SET
                provider = excluded.provider,
                transport = excluded.transport,
                model = excluded.model,
                connected = excluded.connected,
                provider_models_json = excluded.provider_models_json,
                provider_keys_json = excluded.provider_keys_json,
                updated_at = excluded.updated_at",
        )
        .bind(user_id)
        .bind(normalized.provider.as_str())
        .bind(normalized.transport.as_str())
        .bind(&normalized.model)
        .bind(if normalized.connected { 1i64 } else { 0i64 })
        .bind(&models_json)
        .bind(&keys_json)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        change.finish().await;

        Ok(normalized)
    }

    async fn delete(&self, user_id: &str) -> Result<bool, RepoError> {
        let change = SecretChange::begin(&self.pool);
        let res = sqlx::query("DELETE FROM user_ai_settings WHERE user_id = ?")
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        change.finish().await;
        Ok(res.rows_affected() > 0)
    }

    async fn list_configured_user_ids(&self) -> Result<HashSet<String>, RepoError> {
        let rows = sqlx::query(
            "SELECT user_id, provider, transport, model, connected, provider_models_json, provider_keys_json
             FROM user_ai_settings",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = HashSet::new();
        for row in &rows {
            let uid: String = row.get("user_id");
            let cfg = Self::row_to_config(row);
            if cfg.is_configured_for_jobs() {
                out.insert(uid);
            }
        }
        Ok(out)
    }
}
