use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Metadata for a single available interface language discovered from translation files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LanguageInfo {
    /// BCP 47-like language code matching the translation filename (e.g. `en`, `es`, `pt-BR`).
    pub code: String,
    /// Human-readable native display name (e.g. `English`, `Español`).
    pub name: String,
}
