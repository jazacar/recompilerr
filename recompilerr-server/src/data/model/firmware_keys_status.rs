use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Whether the saved keys of a console open its saved firmware
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareKeysStatus {
    Match,
    Mismatch,
    /// There is not enough to compare, or the format is not known. It is not an error
    #[default]
    Unknown,
}
