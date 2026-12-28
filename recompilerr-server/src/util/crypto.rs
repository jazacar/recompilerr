use std::path::Path;
use std::sync::LazyLock;

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use chrono::{Duration, Utc};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::user::User;
use crate::data::model::user_role::UserRole;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JwtClaims {
    pub sub: String,
    pub username: String,
    pub role: UserRole,
    pub iat: usize,
    pub exp: usize,
}

const MIN_PASSWORD_CHARS: usize = 8;

/// Rule for passwords being set or changed. Never apply it at login: older accounts may have
/// shorter passwords.
pub fn validate_new_password(password: &str) -> Result<(), CodedError> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(CodedError::new(
            ErrorCode::PasswordTooShort,
            format!("password must be at least {} characters", MIN_PASSWORD_CHARS),
        )
        .with("min", MIN_PASSWORD_CHARS));
    }
    Ok(())
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = Argon2::default();
    argon2
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("password hashing failed: {}", e))
}

/// Hash of a random password, with the same cost as real ones. Verifying against it when a username
/// does not exist keeps the response time similar.
pub fn decoy_password_hash() -> &'static str {
    static DECOY: LazyLock<String> =
        LazyLock::new(|| hash_password(&uuid::Uuid::new_v4().to_string()).unwrap_or_default());
    &DECOY
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let parsed = match PasswordHash::new(hash) {
        Ok(p) => p,
        Err(_) => return false,
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn sign_jwt(user: &User, secret: &str, remember: bool) -> Result<String, String> {
    let now = Utc::now();
    let ttl = if remember {
        Duration::days(30)
    } else {
        Duration::hours(24)
    };
    let claims = JwtClaims {
        sub: user.id.clone(),
        username: user.username.clone(),
        role: user.role,
        iat: now.timestamp() as usize,
        exp: (now + ttl).timestamp() as usize,
    };
    EncodingKey::from_secret(secret.as_bytes())
        .and_then(|key| encode(&Header::default(), &claims, &key))
        .map_err(|e| format!("jwt signing failed: {}", e))
}

pub fn verify_jwt(token: &str, secret: &str) -> Result<JwtClaims, String> {
    let validation = Validation::default();
    DecodingKey::from_secret(secret.as_bytes())
        .and_then(|key| decode::<JwtClaims>(token, &key, &validation))
        .map(|data| data.claims)
        .map_err(|e| format!("invalid token: {}", e))
}

pub const API_TOKEN_PREFIX: &str = "rcp_";

/// Generates a high-entropy `rcp_`-prefixed API token, returning `(raw_token, display_prefix, sha256_hex)`.
/// The display prefix reveals only `rcp_` plus the first 4 hex characters and never includes trailing secret bytes.
pub fn generate_api_token() -> (String, String, String) {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let raw = format!("{}{}", API_TOKEN_PREFIX, hex::encode(bytes));
    let prefix = format!("{}••••", &raw[..8]);
    let hash = hash_api_token(&raw);
    (raw, prefix, hash)
}

pub fn hash_api_token(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    hex::encode(hasher.finalize())
}

const DOTS: &str = "••••••••";
/// Every version uses at least this in the text of a saved secret
const FEWEST_DOTS: &str = "••••";
const KEY_HINT_CHARS: usize = 4;
/// Shorter keys have no hint
const MIN_CHARS_WITH_HINT: usize = 20;

/// Text for a saved password: always the same. `None` if there is none.
pub fn mask_password(raw: Option<&str>) -> Option<String> {
    raw.filter(|s| !s.trim().is_empty()).map(|_| DOTS.to_string())
}

/// Text for a saved key or token of another service, with a short hint of which one it is. For what a
/// person chooses, use `mask_password`.
pub fn mask_key(raw: Option<&str>) -> Option<String> {
    let mut text = mask_password(raw)?;
    let key: Vec<char> = raw?.trim().chars().collect();
    if key.len() >= MIN_CHARS_WITH_HINT {
        text.extend(&key[key.len() - KEY_HINT_CHARS..]);
    }
    Some(text)
}

/// Whether a text is the one of a saved secret, and not a new secret.
pub fn is_masked(text: &str) -> bool {
    text.contains(FEWEST_DOTS)
}

pub fn load_or_create_jwt_secret(
    env_secret: Option<String>,
    data_dir: &Path,
) -> Result<String, String> {
    if let Some(secret) = env_secret.filter(|s| !s.trim().is_empty()) {
        return Ok(secret);
    }

    let secret_path = data_dir.join("jwt.secret");
    if secret_path.exists() {
        let contents = std::fs::read_to_string(&secret_path)
            .map_err(|e| format!("failed to read {:?}: {}", secret_path, e))?;
        let trimmed = contents.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }

    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let generated = hex::encode(bytes);

    std::fs::write(&secret_path, format!("{}\n", generated))
        .map_err(|e| format!("failed to write {:?}: {}", secret_path, e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o600));
    }

    Ok(generated)
}
