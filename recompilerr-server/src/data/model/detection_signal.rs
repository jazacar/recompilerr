use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::detection_signal_kind::DetectionSignalKind;

/// Something in the names of an archive that tells its console
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DetectionSignal {
    pub kind: DetectionSignalKind,
    pub value: String,
}
