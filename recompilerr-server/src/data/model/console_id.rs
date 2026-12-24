use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleId {
    Switch,
    N64,
    Xbox360,
}

impl ConsoleId {
    pub fn as_str(&self) -> &'static str {
        match self {
            ConsoleId::Switch => "switch",
            ConsoleId::N64 => "n64",
            ConsoleId::Xbox360 => "xbox360",
        }
    }

    pub fn from_storage_value(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "switch" => Some(ConsoleId::Switch),
            "n64" => Some(ConsoleId::N64),
            "xbox360" => Some(ConsoleId::Xbox360),
            _ => None,
        }
    }
}

impl fmt::Display for ConsoleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ConsoleId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_storage_value(s).ok_or_else(|| format!("unknown console_id: {}", s))
    }
}
