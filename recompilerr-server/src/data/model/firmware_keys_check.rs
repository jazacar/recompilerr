use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::firmware_keys_status::FirmwareKeysStatus;

/// The firmware of a console compared with its keys. It has names of keys, never a value.
/// It only checks that the keys are there, not that their values are right.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
pub struct FirmwareKeysCheck {
    pub status: FirmwareKeysStatus,
    /// Name of the newest key that the firmware needs and is missing, such as `master_key_0a`. Only if
    /// they do not match
    pub needed_key: Option<String>,
    /// Name of the newest master key that is saved. Only if they do not match and it is older than
    /// `needed_key`: if not, the keys are not just old
    pub newest_key: Option<String>,
}
