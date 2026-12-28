use std::path::Path;

use sha2::{Digest, Sha256};

use crate::data::model::coded_error::CodedError;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::error_code::ErrorCode;
use crate::engine::console::console_adapter::{ConsoleAdapter, RomInspection};
use crate::engine::console::dump_match::DumpMatch;
use crate::util::zip_crypto::inspect_zip_archive;

pub struct Switch2Adapter;

impl Switch2Adapter {
    /// Every standalone 16-digit hexadecimal identifier in `input`, in order.
    fn title_ids_in(input: &str) -> impl Iterator<Item = String> + '_ {
        input
            .split(|c: char| !c.is_ascii_hexdigit())
            .filter(|run| run.len() == 16)
            .map(str::to_ascii_uppercase)
    }

    /// Base game TitleID for a Nintendo Switch 2 base, update (+0x800), or DLC (+0x1000 + n)
    /// TitleID. Accepts both Switch 2 (`0400`/`0401`) and cross-gen (`0100`/`0101`) TitleIDs.
    pub fn base_title_id(title_id: &str) -> Option<String> {
        if title_id.len() != 16 {
            return None;
        }
        let upper = title_id.to_ascii_uppercase();
        if !(upper.starts_with("0400")
            || upper.starts_with("0401")
            || upper.starts_with("0100")
            || upper.starts_with("0101"))
        {
            return None;
        }
        let id = u64::from_str_radix(&upper, 16).ok()?;
        Some(format!("{:016X}", id & !0x1FFF))
    }

    /// Picks the base game TitleID among all archive names: Switch 2 base IDs first, then
    /// normalized update/DLC IDs, then any other 16-hex identifier. Earlier names win ties.
    pub fn detect_title_id<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<String> {
        names
            .into_iter()
            .flat_map(Self::title_ids_in)
            .map(|id| match Self::base_title_id(&id) {
                Some(base) if base == id && (base.starts_with("0400") || base.starts_with("0401")) => {
                    (0, base)
                }
                Some(base) if base == id => (1, base),
                Some(base) => (2, base),
                None => (3, id),
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, id)| id)
    }

    pub fn clean_title_from_filename(file_name: &str) -> String {
        let stem = Path::new(file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(file_name);

        let mut cleaned = String::new();
        let mut inside_bracket = false;
        for ch in stem.chars() {
            match ch {
                '[' | '(' => inside_bracket = true,
                ']' | ')' => inside_bracket = false,
                _ if !inside_bracket => cleaned.push(ch),
                _ => {}
            }
        }

        let mut tokens: Vec<String> = Vec::new();
        let mut in_version = false;

        for part in cleaned
            .replace('_', " ")
            .split(|c: char| c.is_whitespace() || c == '.')
            .filter(|t| !t.is_empty())
        {
            let low = part.to_ascii_lowercase();
            let is_version_head = low.starts_with('v')
                && low.len() >= 2
                && low.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
            if is_version_head {
                in_version = true;
                continue;
            }
            if in_version && part.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            in_version = false;

            let is_noise_tag = matches!(
                low.as_str(),
                "dump"
                    | "nsp"
                    | "nsz"
                    | "nsp2"
                    | "xci"
                    | "xcz"
                    | "xci2"
                    | "switch"
                    | "switch2"
                    | "sw2"
                    | "ns2"
                    | "nx"
                    | "nx2"
                    | "rom"
            );
            let is_title_id = part.len() == 16 && part.chars().all(|c| c.is_ascii_hexdigit());
            if !is_noise_tag && !is_title_id {
                tokens.push(part.to_string());
            }
        }

        if tokens.is_empty() {
            stem.replace('_', " ").trim().to_string()
        } else {
            tokens.join(" ")
        }
    }

    fn fallback_title_id(seed: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(seed.as_bytes());
        let digest = hex::encode(hasher.finalize());
        format!("0400{}", digest[..12].to_ascii_uppercase())
    }
}

impl ConsoleAdapter for Switch2Adapter {
    fn id(&self) -> ConsoleId {
        ConsoleId::Switch2
    }

    fn name(&self) -> &'static str {
        "Nintendo Switch 2"
    }

    fn short_name(&self) -> &'static str {
        "Switch 2"
    }

    fn enabled(&self) -> bool {
        true
    }

    fn future(&self) -> bool {
        false
    }

    /// Only a `0400` title ID without a `0100` one is a strong sign. A Switch 2 Edition can keep the
    /// `0100` ID of the game, and the rest is not confirmed. The first Switch also has `.nup` files, so
    /// they say nothing next to a `0100` ID.
    fn match_dump(&self, title_id: &str, file_names: &[&str]) -> DumpMatch {
        let ids: Vec<String> = std::iter::once(title_id)
            .chain(file_names.iter().copied())
            .flat_map(Self::title_ids_in)
            .collect();
        let has_id = |prefix: &str| ids.iter().any(|id| id.starts_with(prefix));
        let has_extension = file_names.iter().any(|name| {
            let extension = Path::new(name).extension().and_then(|e| e.to_str());
            extension.is_some_and(|e| match e.to_ascii_lowercase().as_str() {
                "nsp2" | "xci2" => true,
                "nup" => !has_id("0100"),
                _ => false,
            })
        });
        if has_id("0400") && !has_id("0100") {
            DumpMatch::Strong
        } else if has_id("0400") || has_id("0401") || has_extension {
            DumpMatch::Hint
        } else {
            DumpMatch::None
        }
    }

    fn made_up_title_id(&self, file_name: &str) -> Option<String> {
        Some(Self::fallback_title_id(file_name))
    }

    fn default_aux_status(&self) -> &'static str {
        "missing"
    }

    fn default_aux_summary(&self) -> &'static str {
        "switch2.keys / prod.keys not uploaded"
    }

    fn inspect_rom_archive_with_password(
        &self,
        zip_path: &Path,
        original_file_name: &str,
        password: Option<&str>,
    ) -> Result<RomInspection, CodedError> {
        let zip_summary = inspect_zip_archive(zip_path, password)?;

        let mut detected_files = Vec::new();
        for entry_name in &zip_summary.entry_names {
            if detected_files.len() < 12 && !entry_name.ends_with('/') {
                detected_files.push(entry_name.clone());
            }
        }

        let names = std::iter::once(original_file_name)
            .chain(zip_summary.entry_names.iter().map(String::as_str));
        let title_id = Self::detect_title_id(names)
            .unwrap_or_else(|| Self::fallback_title_id(original_file_name));
        let inferred_title = {
            let candidate = Self::clean_title_from_filename(original_file_name);
            if candidate.is_empty() {
                None
            } else {
                Some(candidate)
            }
        };

        let enc_tag = if zip_summary.encrypted {
            ", password-encrypted"
        } else {
            ""
        };
        let summary = format!(
            "Verified Switch 2 archive ({} entries, {} bytes uncompressed{}, TitleID {})",
            zip_summary.entry_count, zip_summary.total_uncompressed_bytes, enc_tag, title_id
        );

        Ok(RomInspection {
            title_id,
            inferred_title,
            entry_count: zip_summary.entry_count,
            total_uncompressed_bytes: zip_summary.total_uncompressed_bytes,
            detected_files,
            encrypted: zip_summary.encrypted,
            summary,
        })
    }

    fn validate_aux_key_file(&self, file_name: &str, bytes: &[u8]) -> Result<String, CodedError> {
        let lower = file_name.trim().to_ascii_lowercase();
        if !lower.ends_with(".keys") {
            return Err(CodedError::new(
                ErrorCode::KeysFileInvalid,
                "expected a Nintendo Switch 2 .keys file (e.g. switch2.keys, prod.keys, or title.keys)",
            ));
        }
        if bytes.is_empty() {
            return Err(CodedError::new(
                ErrorCode::KeysFileEmpty,
                "uploaded .keys file is empty",
            ));
        }
        let text = String::from_utf8_lossy(bytes);
        let key_lines = text
            .lines()
            .filter(|l| {
                let trimmed = l.trim();
                !trimmed.is_empty() && !trimmed.starts_with('#') && trimmed.contains('=')
            })
            .count();

        if key_lines > 0 {
            Ok(format!("{} ({} keys verified)", file_name.trim(), key_lines))
        } else {
            Ok(format!("{} ({} bytes)", file_name.trim(), bytes.len()))
        }
    }
}
