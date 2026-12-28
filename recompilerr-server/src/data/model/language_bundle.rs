use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::data::model::language_info::LanguageInfo;

/// Full translation dictionary returned for a requested language code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LanguageBundle {
    pub code: String,
    pub name: String,
    /// Key-value map of translation strings (`key -> localized template`).
    pub messages: BTreeMap<String, String>,
}

impl LanguageBundle {
    pub fn info(&self) -> LanguageInfo {
        LanguageInfo {
            code: self.code.clone(),
            name: self.name.clone(),
        }
    }
}
