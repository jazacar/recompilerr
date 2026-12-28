use std::collections::{BTreeSet, HashSet};
use std::path::Path;

const REDACTED: &str = "[REDACTED]";
/// Shorter values would remove normal words from the logs
const MIN_TEXT_LEN: usize = 6;
/// Short values of a key file are flags or versions
const MIN_KEY_FILE_VALUE_LEN: usize = 16;
/// Console keys have at least 16 bytes
const MIN_KEY_DIGITS: usize = 32;
/// A part of a key with this many digits is hidden too: a tool can write one in several lines, and
/// a long line can be cut in the middle of one
const KEY_PART_DIGITS: usize = 16;
/// Parts with fewer different digits, such as padding, are also in normal text
const MIN_DIFFERENT_DIGITS: usize = 5;

/// Removes known tokens, passwords and console keys from text.
#[derive(Default)]
pub struct SecretRedactor {
    /// Longest first, because one can contain another
    texts: Vec<String>,
    /// Lowercase hexadecimal keys
    keys: HashSet<String>,
    key_lengths: BTreeSet<usize>,
    /// Every part of the keys, in lowercase
    key_parts: HashSet<[u8; KEY_PART_DIGITS]>,
}

impl SecretRedactor {
    pub fn new<'a>(secrets: impl IntoIterator<Item = Option<&'a str>>) -> Self {
        let mut redactor = Self::default();
        for secret in secrets.into_iter().flatten() {
            redactor.add(secret);
        }
        redactor
    }

    fn add(&mut self, secret: &str) {
        let secret = secret.trim();
        let is_hex = secret.bytes().all(|b| b.is_ascii_hexdigit());
        if is_hex && secret.len() >= MIN_KEY_DIGITS {
            self.key_lengths.insert(secret.len());
            self.keys.insert(secret.to_ascii_lowercase());
            self.add_key_parts(secret);
        } else if secret.len() >= MIN_TEXT_LEN {
            self.texts.push(secret.to_string());
            self.texts.sort_by_key(|t| std::cmp::Reverse(t.len()));
        }
    }

    fn add_key_parts(&mut self, digits: &str) {
        let digits = digits.to_ascii_lowercase();
        self.key_parts.extend(digits.as_bytes().windows(KEY_PART_DIGITS).filter_map(|part| {
            let different: HashSet<&u8> = part.iter().collect();
            let part = <[u8; KEY_PART_DIGITS]>::try_from(part).ok()?;
            (different.len() >= MIN_DIFFERENT_DIGITS).then_some(part)
        }));
    }

    /// Adds the values of the `name = value` (or `name, value`) files uploaded for every console.
    pub fn add_key_files(&mut self, keys_dir: &Path) {
        for console in std::fs::read_dir(keys_dir).into_iter().flatten().flatten() {
            for file in std::fs::read_dir(console.path()).into_iter().flatten().flatten() {
                let content = std::fs::read(file.path()).unwrap_or_default();
                for line in String::from_utf8_lossy(&content).lines() {
                    let value = line.split_once(['=', ',']).map_or("", |(_, value)| value.trim());
                    if value.len() >= MIN_KEY_FILE_VALUE_LEN {
                        self.add(value);
                        for digits in value.split(|c: char| !c.is_ascii_hexdigit()) {
                            self.add_key_parts(digits);
                        }
                    }
                }
            }
        }
    }

    pub fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        for secret in &self.texts {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), REDACTED);
            }
        }
        self.redact_keys(&out)
    }

    /// Also removes unknown keys, such as the ones that a tool derives, if the text talks about keys.
    fn redact_keys(&self, text: &str) -> String {
        let about_keys = text.to_ascii_lowercase().contains("key");
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find(|c: char| c.is_ascii_hexdigit()) {
            let (before, from_digits) = rest.split_at(start);
            let end = from_digits
                .find(|c: char| !c.is_ascii_hexdigit())
                .unwrap_or(from_digits.len());
            let (digits, after) = from_digits.split_at(end);
            out.push_str(before);
            let is_secret = digits.len() >= MIN_KEY_DIGITS
                && (about_keys || self.contains_key(digits))
                || self.contains_key_part(digits);
            out.push_str(if is_secret { REDACTED } else { digits });
            rest = after;
        }
        out.push_str(rest);
        out
    }

    fn contains_key_part(&self, digits: &str) -> bool {
        if digits.len() < KEY_PART_DIGITS || self.key_parts.is_empty() {
            return false;
        }
        let digits = digits.to_ascii_lowercase();
        digits.as_bytes().windows(KEY_PART_DIGITS).any(|part| self.key_parts.contains(part))
    }

    fn contains_key(&self, digits: &str) -> bool {
        let digits = digits.to_ascii_lowercase();
        self.key_lengths
            .iter()
            .take_while(|len| **len <= digits.len())
            .any(|len| (0..=digits.len() - len).any(|i| self.keys.contains(&digits[i..i + len])))
    }
}
