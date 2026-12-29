use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::firmware_keys_status::FirmwareKeysStatus;

/// The firmware of a console compared with its keys. It has names of keys, never a value.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
pub struct FirmwareKeysCheck {
    pub status: FirmwareKeysStatus,
    /// Name of the key that the newest files of the firmware need, such as `master_key_0a`. Only if
    /// they do not match
    pub needed_key: Option<String>,
    /// Name of the newest key of that kind that is saved. Only if they do not match
    pub newest_key: Option<String>,
}
