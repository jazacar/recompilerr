use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::user_role::UserRole;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct User {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub initials: String,
    pub role: UserRole,
    pub active: bool,
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub password_hash: String,
    pub last_login_at: Option<String>,
    pub created_at: String,
    /// Read-only indicator for admins showing whether the user has configured a personal AI agent.
    /// Never exposes any API key or secret.
    #[serde(default)]
    pub ai_configured: bool,
}

impl User {
    pub fn compute_initials(display_name: &str, username: &str) -> String {
        let source = if display_name.trim().is_empty() {
            username.trim()
        } else {
            display_name.trim()
        };
        let parts: Vec<&str> = source.split_whitespace().collect();
        if parts.len() >= 2 {
            let a = parts[0].chars().next().unwrap_or('U');
            let b = parts[1].chars().next().unwrap_or('S');
            format!("{}{}", a, b).to_uppercase()
        } else {
            let mut chars = source.chars();
            let a = chars.next().unwrap_or('U');
            let b = chars.next().unwrap_or('S');
            format!("{}{}", a, b).to_uppercase()
        }
    }
}
