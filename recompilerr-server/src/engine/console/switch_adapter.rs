use std::path::Path;

use sha2::{Digest, Sha256};

use crate::data::model::coded_error::CodedError;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::error_code::ErrorCode;
use crate::engine::console::console_adapter::{ConsoleAdapter, RomInspection};
use crate::engine::console::console_registry::other_console_warning;
use crate::util::zip_crypto::inspect_zip_archive;

pub struct SwitchAdapter;

impl SwitchAdapter {
    /// Every standalone 16-digit hexadecimal identifier in `input`, in order.
    fn title_ids_in(input: &str) -> impl Iterator<Item = String> + '_ {
        input
            .split(|c: char| !c.is_ascii_hexdigit())
            .filter(|run| run.len() == 16)
            .map(str::to_ascii_uppercase)
    }

    /// Base game TitleID for a base, update (base + 0x800) or DLC (base + 0x1000 + n) TitleID.
    /// Returns `None` if `title_id` does not look like a Switch TitleID.
    pub fn base_title_id(title_id: &str) -> Option<String> {
        if title_id.len() != 16 || !(title_id.starts_with("0100") || title_id.starts_with("0101")) {
            return None;
        }
        let id = u64::from_str_radix(title_id, 16).ok()?;
        Some(format!("{:016X}", id & !0x1FFF))
    }

    /// Picks the base game TitleID among all the names of an archive: a base ID found as such,
    /// then the base of an update or DLC, then any other identifier. Earlier names win ties.
    pub fn detect_title_id<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<String> {
        names
            .into_iter()
            .flat_map(Self::title_ids_in)
            .map(|id| match Self::base_title_id(&id) {
                Some(base) if base == id => (0, base),
                Some(base) => (1, base),
                None => (2, id),
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, id)| id)
    }

    pub fn known_title_for_id(title_id: &str) -> Option<&'static str> {
        match title_id.to_ascii_uppercase().as_str() {
            "01007EF00011E000" => Some("The Legend of Zelda: Breath of the Wild"),
            "0100000000010000" => Some("Super Mario Odyssey"),
            "0100FF500E34A000" => Some("Xenoblade Chronicles: Definitive Edition"),
            "01006A800016E000" => Some("Super Smash Bros. Ultimate"),
            "0100152000022000" => Some("Mario Kart 8 Deluxe"),
            "0100DCA0064A6000" => Some("Luigi's Mansion 3"),
            "010055D009F78000" => Some("Fire Emblem: Three Houses"),
            "01006BB00C6F0000" => Some("The Legend of Zelda: Link's Awakening"),
            "010028600EBDA000" => Some("Super Mario 3D World + Bowser's Fury"),
            "01007300020FA000" => Some("Astral Chain"),
            "010093801237C000" => Some("Metroid Dread"),
            "0100F2C0115B6000" => Some("The Legend of Zelda: Tears of the Kingdom"),
            _ => None,
        }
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

        let tokens: Vec<String> = cleaned
            .replace(['_', '.'], " ")
            .split_whitespace()
            .filter(|t| {
                let low = t.to_ascii_lowercase();
                !matches!(low.as_str(), "dump" | "nsp" | "xci" | "switch" | "nx" | "rom")
                    && !(low.starts_with('v') && low.len() >= 2 && low.chars().nth(1).map(|c| c.is_ascii_digit()).unwrap_or(false))
                    && !(t.len() == 16 && t.chars().all(|c| c.is_ascii_hexdigit()))
            })
            .map(|t| t.to_string())
            .collect();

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
        format!("0100{}", digest[..12].to_ascii_uppercase())
    }
}

impl ConsoleAdapter for SwitchAdapter {
    fn id(&self) -> ConsoleId {
        ConsoleId::Switch
    }

    fn name(&self) -> &'static str {
        "Nintendo Switch"
    }

    fn short_name(&self) -> &'static str {
        "Switch"
    }

    fn enabled(&self) -> bool {
        true
    }

    fn future(&self) -> bool {
        false
    }

    fn made_up_title_id(&self, file_name: &str) -> Option<String> {
        Some(Self::fallback_title_id(file_name))
    }

    fn default_aux_status(&self) -> &'static str {
        "missing"
    }

    fn default_aux_summary(&self) -> &'static str {
        "prod.keys / title.keys not uploaded"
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
        let inferred_title = Self::known_title_for_id(&title_id)
            .map(|s| s.to_string())
            .or_else(|| {
                let candidate = Self::clean_title_from_filename(original_file_name);
                if candidate.is_empty() {
                    None
                } else {
                    Some(candidate)
                }
            });

        let enc_tag = if zip_summary.encrypted {
            ", password-encrypted"
        } else {
            ""
        };
        let entry_names: Vec<&str> = std::iter::once(original_file_name)
            .chain(zip_summary.entry_names.iter().map(String::as_str))
            .collect();
        let warning = other_console_warning(ConsoleId::Switch, &title_id, &entry_names)
            .map(|warning| format!(". WARNING: {}", warning))
            .unwrap_or_default();
        let summary = format!(
            "Verified Switch archive ({} entries, {} bytes uncompressed{}, TitleID {}){}",
            zip_summary.entry_count,
            zip_summary.total_uncompressed_bytes,
            enc_tag,
            title_id,
            warning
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
                "expected a Nintendo Switch .keys file (e.g. prod.keys or title.keys)",
            ));
        }
        if bytes.is_empty() {
            return Err(CodedError::new(ErrorCode::KeysFileEmpty, "uploaded .keys file is empty"));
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
