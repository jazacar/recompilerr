use std::collections::BTreeSet;

use crate::data::model::console_detection::ConsoleDetection;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::detection_confidence::DetectionConfidence;
use crate::data::model::detection_signal::DetectionSignal;
use crate::data::model::detection_signal_kind::DetectionSignalKind;

/// Folders with the files of the game itself, whose names say nothing about the archive. A collection
/// of classic games has files of other consoles there.
const GAME_CONTENT_FOLDERS: [&str; 2] = ["romfs", "exefs"];
/// Folders and file of a path that are read, for a game without those folders
const MAX_PARTS: usize = 4;
const MAX_SIGNALS: usize = 8;

const SWITCH_FORMATS: [&str; 4] = ["nsp", "nsz", "xci", "xcz"];
const SWITCH2_FORMATS: [&str; 3] = ["nsp2", "xci2", "nx2"];
/// A container of decrypted games of both consoles
const SHARED_FORMAT: &str = "nup";
const SWITCH2_TAGS: [&str; 5] = ["switch2", "sw2", "ns2", "nx2", "nsw2"];
const N64_FORMATS: [&str; 3] = ["z64", "n64", "v64"];
const XBOX360_FORMAT: &str = "xex";
const UNSUPPORTED_FORMATS: [&str; 6] = ["3ds", "cia", "nds", "gba", "rvz", "wbfs"];

/// Files that are never a game, nor a part of one outside the folders of its content
const OTHER_FORMATS: [&str; 41] = [
    "txt", "nfo", "diz", "md", "rtf", "pdf", "doc", "docx", "odt", "xls", "xlsx", "csv", "htm", "html",
    "url", "webloc", "lnk", "log", "sfv", "md5", "sha1", "sha256", "torrent", "jpg", "jpeg", "png", "gif",
    "webp", "bmp", "svg", "heic", "tif", "tiff", "mp3", "flac", "ogg", "wav", "mp4", "mkv", "avi", "mov",
];
/// Files that an operating system adds to a folder or an archive
const SYSTEM_FILES: [&str; 3] = [".ds_store", "thumbs.db", "desktop.ini"];
const MAC_FOLDER: &str = "__MACOSX";

/// Deduces the console of a `.zip` from its name and the names of its files.
pub fn detect_console<'a>(
    file_name: &'a str,
    entry_names: impl IntoIterator<Item = &'a str>,
) -> ConsoleDetection {
    let mut evidence = Evidence::default();
    let file_name = file_name.trim();
    let stem_len = file_name.len().saturating_sub(4);
    let is_zip = file_name.get(stem_len..).is_some_and(|end| end.eq_ignore_ascii_case(".zip"));
    evidence.read_path(if is_zip { &file_name[..stem_len] } else { file_name });
    let mut has_entries = false;
    let mut has_game = false;
    for name in entry_names {
        evidence.read_path(name);
        has_entries = true;
        has_game = has_game || can_be_of_a_game(name);
    }
    ConsoleDetection { has_game: has_game || !has_entries, ..evidence.decide() }
}

#[derive(Default)]
struct Evidence {
    /// TitleIDs that start with 0100, of Switch 1 games and of the Switch 2 Edition of those games
    switch_ids: BTreeSet<u64>,
    /// TitleIDs that start with 0400, only of programs for Switch 2
    switch2_ids: BTreeSet<u64>,
    has_switch_hint: bool,
    has_switch2_hint: bool,
    has_shared_format: bool,
    other_console: Option<ConsoleId>,
    unsupported_format: Option<String>,
    signals: Vec<DetectionSignal>,
}

impl Evidence {
    fn read_path(&mut self, path: &str) {
        let mut parts = path.split(['/', '\\']).filter(|part| !part.is_empty()).peekable();
        for _ in 0..MAX_PARTS {
            let Some(part) = parts.next() else { return };
            if GAME_CONTENT_FOLDERS.iter().any(|folder| part.eq_ignore_ascii_case(folder)) {
                return;
            }
            self.read_title_ids(part);
            // With its extension, because the end of `Switch 2.0` looks like one
            if let Some(tag) = switch2_tag(part) {
                self.has_switch2_hint = true;
                self.add_signal(DetectionSignalKind::Tag, tag);
            }
            let is_file = parts.peek().is_none() && !path.ends_with(['/', '\\']);
            if let Some((_, format)) = part.rsplit_once('.').filter(|_| is_file) {
                self.read_format(&format.to_ascii_lowercase());
            }
        }
    }

    fn read_title_ids(&mut self, part: &str) {
        let runs = part.split(|c: char| !c.is_ascii_hexdigit()).filter(|run| run.len() == 16);
        for run in runs {
            let Ok(id) = u64::from_str_radix(run, 16) else { continue };
            match id >> 48 {
                0x0100 => _ = self.switch_ids.insert(id),
                0x0400 => _ = self.switch2_ids.insert(id),
                // No known game has these, so they are only hints
                0x0101 => self.has_switch_hint = true,
                0x0401 => self.has_switch2_hint = true,
                _ => continue,
            }
            self.add_signal(DetectionSignalKind::TitleId, &run.to_ascii_uppercase());
        }
    }

    fn read_format(&mut self, format: &str) {
        if SWITCH_FORMATS.contains(&format) {
            self.has_switch_hint = true;
        } else if SWITCH2_FORMATS.contains(&format) {
            self.has_switch2_hint = true;
        } else if format == SHARED_FORMAT {
            self.has_shared_format = true;
        } else if N64_FORMATS.contains(&format) {
            self.other_console.get_or_insert(ConsoleId::N64);
        } else if format == XBOX360_FORMAT {
            self.other_console.get_or_insert(ConsoleId::Xbox360);
        } else if UNSUPPORTED_FORMATS.contains(&format) {
            self.unsupported_format.get_or_insert_with(|| format.to_string());
        } else {
            return;
        }
        self.add_signal(DetectionSignalKind::Format, format);
    }

    fn add_signal(&mut self, kind: DetectionSignalKind, value: &str) {
        let is_known = self.signals.iter().any(|signal| signal.kind == kind && signal.value == value);
        if !is_known && self.signals.len() < MAX_SIGNALS {
            self.signals.push(DetectionSignal { kind, value: value.to_string() });
        }
    }

    fn decide(self) -> ConsoleDetection {
        use ConsoleId::{Switch, Switch2};
        use DetectionConfidence::{Likely, None as Unknown, Strong};

        let undetermined = (None, Unknown, vec![Switch, Switch2]);
        let likely_switch = (Some(Switch), Likely, vec![Switch2]);
        let likely_switch2 = (Some(Switch2), Likely, vec![Switch]);
        let mut unsupported_format = None;

        let (console_id, confidence, alternatives) =
            match (self.switch_ids.is_empty(), self.switch2_ids.is_empty()) {
                (true, false) => (Some(Switch2), Strong, Vec::new()),
                (false, false) if self.has_switch2_edition() => likely_switch2,
                // A Switch 1 game with its Switch 2 update, or two games
                (false, false) => undetermined,
                (false, true) if self.has_switch2_hint => likely_switch2,
                (false, true) if self.has_shared_format => undetermined,
                (false, true) => likely_switch,
                (true, true) if self.has_switch2_hint => likely_switch2,
                (true, true) if self.has_switch_hint => likely_switch,
                (true, true) if self.has_shared_format => likely_switch2,
                (true, true) => match (self.other_console, self.unsupported_format) {
                    (Some(console), None) => (Some(console), Strong, Vec::new()),
                    (None, format) => {
                        unsupported_format = format;
                        (None, Unknown, Vec::new())
                    }
                    (Some(_), Some(_)) => (None, Unknown, Vec::new()),
                },
            };
        ConsoleDetection {
            console_id,
            confidence,
            signals: self.signals,
            alternatives,
            unsupported_format,
            has_game: true,
        }
    }

    /// Whether the archive has the program of a Switch 2 Edition. It is the second program of a
    /// Switch 1 game, so it has the ID of that game with 04 and a program index.
    fn has_switch2_edition(&self) -> bool {
        let games: BTreeSet<u64> = self.switch_ids.iter().copied().map(game_number).collect();
        self.switch2_ids.iter().all(|id| games.contains(&game_number(*id)))
            && self.switch2_ids.iter().copied().any(has_program_index)
    }
}

/// Any file that is not certainly something else, because a dump can have unusual names.
fn can_be_of_a_game(path: &str) -> bool {
    if path.ends_with(['/', '\\']) {
        return false;
    }
    let mut parts: Vec<&str> = path.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
    let Some(file) = parts.pop() else { return false };
    if parts.contains(&MAC_FOLDER) || SYSTEM_FILES.iter().any(|name| file.eq_ignore_ascii_case(name)) {
        return false;
    }
    let is_content = |part: &&str| GAME_CONTENT_FOLDERS.iter().any(|name| part.eq_ignore_ascii_case(name));
    if parts.iter().any(is_content) {
        return true;
    }
    let format = file.rsplit_once('.').map(|(_, format)| format);
    !format.is_some_and(|format| OTHER_FORMATS.iter().any(|other| format.eq_ignore_ascii_case(other)))
}

/// What the IDs of a game, its updates and its DLC share in both consoles.
fn game_number(title_id: u64) -> u64 {
    title_id & 0x0000_FFFF_FFFF_E000
}

/// Whether it is of a program other than the first one of a game, or of an update (+0x800) of it.
fn has_program_index(title_id: u64) -> bool {
    (1..=0xF).contains(&(title_id & 0x17FF))
}

/// A name of the Switch 2 as separate words. `Switch 2.0` is a version.
fn switch2_tag(part: &str) -> Option<&'static str> {
    let lower = part.to_lowercase();
    let is_word = |word: &str| lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == word);
    if let Some(tag) = SWITCH2_TAGS.into_iter().find(|tag| is_word(tag)) {
        return Some(tag);
    }
    lower.match_indices("switch").find_map(|(start, word)| {
        let is_start = !lower[..start].ends_with(char::is_alphanumeric);
        let rest = lower[start + word.len()..].strip_prefix([' ', '_', '-', '.'])?.strip_prefix('2')?;
        let mut next = rest.chars();
        let is_end = match next.next() {
            Some('.') => !next.next().is_some_and(|c| c.is_ascii_digit()),
            Some(c) => !c.is_alphanumeric(),
            None => true,
        };
        (is_start && is_end).then_some("switch 2")
    })
}
