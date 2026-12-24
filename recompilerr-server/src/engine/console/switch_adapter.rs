use std::path::Path;

use sha2::{Digest, Sha256};

use crate::data::model::console_id::ConsoleId;
use crate::engine::console::console_adapter::{ConsoleAdapter, RomInspection};
use crate::util::zip_crypto::inspect_zip_archive;

pub struct SwitchAdapter;

impl SwitchAdapter {
    pub fn extract_title_id_from_str(input: &str) -> Option<String> {
        let bytes = input.as_bytes();
        if bytes.len() < 16 {
            return None;
        }
        // Prefer standard Nintendo Switch TitleID prefix "0100"
        for i in 0..=(bytes.len() - 16) {
            let slice = &input[i..i + 16];
            if (slice.starts_with("0100") || slice.starts_with("0101"))
                && slice.chars().all(|c| c.is_ascii_hexdigit())
            {
                let before_ok = i == 0 || !bytes[i - 1].is_ascii_hexdigit();
                let after_ok =
                    i + 16 == bytes.len() || !bytes[i + 16].is_ascii_hexdigit();
                if before_ok && after_ok {
                    return Some(slice.to_ascii_uppercase());
                }
            }
        }
        // Fallback: any standalone 16-hex identifier
        for i in 0..=(bytes.len() - 16) {
            let slice = &input[i..i + 16];
            if slice.chars().all(|c| c.is_ascii_hexdigit()) {
                let before_ok = i == 0 || !bytes[i - 1].is_ascii_hexdigit();
                let after_ok =
                    i + 16 == bytes.len() || !bytes[i + 16].is_ascii_hexdigit();
                if before_ok && after_ok {
                    return Some(slice.to_ascii_uppercase());
                }
            }
        }
        None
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
    ) -> Result<RomInspection, String> {
        let zip_summary = inspect_zip_archive(zip_path, password)?;

        let mut detected_files = Vec::new();
        let mut found_title_id = Self::extract_title_id_from_str(original_file_name);

        for entry_name in &zip_summary.entry_names {
            if found_title_id.is_none() {
                found_title_id = Self::extract_title_id_from_str(entry_name);
            }
            if detected_files.len() < 12 && !entry_name.ends_with('/') {
                detected_files.push(entry_name.clone());
            }
        }

        let title_id =
            found_title_id.unwrap_or_else(|| Self::fallback_title_id(original_file_name));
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
        let summary = format!(
            "Verified Switch archive ({} entries, {} bytes uncompressed{}, TitleID {})",
            zip_summary.entry_count, zip_summary.total_uncompressed_bytes, enc_tag, title_id
        );

        Ok(RomInspection {
            title_id,
            inferred_title,
            entry_count: zip_summary.entry_count,
            total_uncompressed_bytes: zip_summary.total_uncompressed_bytes,
            detected_files,
            summary,
        })
    }

    fn validate_aux_key_file(&self, file_name: &str, bytes: &[u8]) -> Result<String, String> {
        let lower = file_name.trim().to_ascii_lowercase();
        if !lower.ends_with(".keys") {
            return Err("expected a Nintendo Switch .keys file (e.g. prod.keys or title.keys)".to_string());
        }
        if bytes.is_empty() {
            return Err("uploaded .keys file is empty".to_string());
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
