use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Ephemeral real-time CPU usage telemetry of a running build. Never persisted to SQLite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BuildMetrics {
    pub game_id: String,
    /// Percentage of the assigned CPU core budget currently in use (0.0..=100.0).
    pub cpu_percent: f32,
    /// Estimated number of CPU cores currently in use (0.0..=cpu_cores_assigned).
    pub cpu_cores_used: f32,
    /// Number of CPU cores assigned to this build.
    pub cpu_cores_assigned: u32,
}

impl BuildMetrics {
    /// Builds a validated, clamped `BuildMetrics` sample from a floating-point core count.
    /// Non-finite or negative values clamp safely to `0.0`; values above `cpu_cores_assigned`
    /// clamp to `cpu_cores_assigned`.
    pub fn from_cores(
        game_id: impl Into<String>,
        cpu_cores_used: f32,
        cpu_cores_assigned: u32,
    ) -> Self {
        let assigned = cpu_cores_assigned.max(1);
        let assigned_f = assigned as f32;
        let clamped = if cpu_cores_used.is_finite() {
            cpu_cores_used.clamp(0.0, assigned_f)
        } else {
            0.0
        };
        let cores_used = normalize_zero(((clamped * 100.0).round() / 100.0).clamp(0.0, assigned_f));
        let cpu_percent =
            normalize_zero((((clamped / assigned_f) * 100.0 * 10.0).round() / 10.0).clamp(0.0, 100.0));
        Self {
            game_id: game_id.into(),
            cpu_percent,
            cpu_cores_used: cores_used,
            cpu_cores_assigned: assigned,
        }
    }

    /// Builds a validated, clamped `BuildMetrics` sample from integer milli-cores (1000 = 1 core).
    pub fn from_milli_cores(
        game_id: impl Into<String>,
        cpu_milli_cores: u32,
        cpu_cores_assigned: u32,
    ) -> Self {
        let assigned = cpu_cores_assigned.max(1);
        let max_milli = assigned.saturating_mul(1000);
        let clamped_milli = cpu_milli_cores.min(max_milli);
        Self::from_cores(game_id, clamped_milli as f32 / 1000.0, assigned)
    }
}

fn normalize_zero(value: f32) -> f32 {
    if value == 0.0 { 0.0 } else { value }
}
