use serde::{Deserialize, Deserializer};

use crate::util::crypto::is_masked;

/// For the secrets that a client sends: `#[serde(default, deserialize_with = "typed_secret")]`.
/// The text that an answer shows for a saved secret means the same as no value: keep the saved one.
pub fn typed_secret<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.filter(|text| !is_masked(text)))
}
