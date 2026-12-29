//! What the saved `.keys` files of a Switch can open. Only the names of the keys leave this file,
//! except for the one of the headers.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::engine::console::switch_key_lines::without_comment;
use crate::util::nca_header::NcaHeader;
use crate::util::secret::Secret;

/// Far more than a file with the keys of thousands of games
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_FILES: usize = 16;
/// By their number in the header of an NCA
const KEY_AREA_PREFIXES: [&str; 3] =
    ["key_area_key_application_", "key_area_key_ocean_", "key_area_key_system_"];
const MASTER_PREFIX: &str = "master_key_";

#[derive(Debug, Default)]
pub struct SwitchKeys {
    header_key: Option<Secret>,
    master_keys: BTreeSet<u8>,
    /// Area and revision
    key_area_keys: BTreeSet<(u8, u8)>,
}

impl SwitchKeys {
    /// All the `.keys` files of a folder together, because a build gets all of them.
    pub fn read(dir: &Path) -> Self {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("keys")))
            .filter_map(|path| {
                let meta = std::fs::metadata(&path).ok().filter(|meta| meta.is_file())?;
                Some((meta.modified().ok(), path))
            })
            .collect();
        // The newest one first
        files.sort_by(|a, b| b.cmp(a));
        let mut keys = Self::default();
        for (_, path) in files.into_iter().take(MAX_FILES) {
            let mut content = Vec::new();
            let file = File::open(path).map(|file| file.take(MAX_FILE_BYTES));
            if file.and_then(|mut file| file.read_to_end(&mut content)).is_ok() {
                keys.add(&String::from_utf8_lossy(&content));
            }
        }
        keys
    }

    fn add(&mut self, text: &str) {
        for (name, value) in text.lines().filter_map(|line| line.split_once(['=', ','])) {
            let (name, value) = (name.trim().to_ascii_lowercase(), without_comment(value).trim());
            let is_key = |digits| value.len() == digits && value.bytes().all(|b| b.is_ascii_hexdigit());
            if name == "header_key" {
                if is_key(64) && self.header_key.is_none() {
                    self.header_key = Some(Secret::new(value));
                }
            } else if !is_key(32) {
                continue;
            } else if let Some(revision) = revision_after(&name, MASTER_PREFIX) {
                self.master_keys.insert(revision);
            } else {
                for (area, prefix) in (0..).zip(KEY_AREA_PREFIXES) {
                    if let Some(revision) = revision_after(&name, prefix) {
                        self.key_area_keys.insert((area, revision));
                    }
                }
            }
        }
    }

    /// The key that opens the headers.
    pub fn header_key(&self) -> Option<[u8; 32]> {
        let mut key = [0; 32];
        hex::decode_to_slice(self.header_key.as_ref()?.expose(), &mut key).ok()?;
        Some(key)
    }

    pub fn open(&self, header: NcaHeader) -> bool {
        self.master_keys.contains(&header.key_revision)
            || self.key_area_keys.contains(&(header.key_area, header.key_revision))
    }

    /// Whether there is any key that `open` uses.
    pub fn has_revisions(&self) -> bool {
        !self.master_keys.is_empty() || !self.key_area_keys.is_empty()
    }

    /// The highest revision with a master key.
    pub fn newest_master_key(&self) -> Option<u8> {
        self.master_keys.last().copied()
    }
}

/// Files name the revisions with two hexadecimal digits.
pub fn master_key_name(revision: u8) -> String {
    format!("{MASTER_PREFIX}{revision:02x}")
}

fn revision_after(name: &str, prefix: &str) -> Option<u8> {
    let digits = name.strip_prefix(prefix)?;
    let is_revision = digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    is_revision.then(|| u8::from_str_radix(digits, 16).ok()).flatten()
}
