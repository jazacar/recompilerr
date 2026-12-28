//! What the texts of a repository tell about the console of the game it is for.

use crate::data::model::console_id::ConsoleId;

/// The result of `console_evidence`, from the strongest signals to the weakest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleEvidence {
    /// It is for the console of the game.
    Right,
    /// It is for another console. Says which one, and the text that tells it.
    Other(String),
    /// It names the console of the game but also needs the files of another one, or only has a hint.
    Unsure,
    /// The texts do not name any console.
    Unknown,
}

struct ConsoleSigns {
    /// `None` for a console that the server does not know
    console: Option<ConsoleId>,
    label: &'static str,
    /// Enough in the name, description, topics or first lines of the README. A README can name
    /// other consoles further down for many reasons (controllers, credits, other projects).
    names: &'static [&'static str],
    /// Clear enough anywhere in the README
    clear_names: &'static [&'static str],
    /// Dump files, and tools that only exist to work with them
    files: &'static [&'static str],
}

const SIGNS: &[ConsoleSigns] = &[
    ConsoleSigns {
        console: Some(ConsoleId::Switch),
        label: "Nintendo Switch",
        names: &["switch", "ryujinx", "yuzu", "libnx"],
        clear_names: &["switch 1", "switch1", "original switch"],
        files: &[".nsp", ".xci", ".nsz", ".xcz", ".nca", ".nso", "prod.keys", "title.keys"],
    },
    ConsoleSigns {
        console: Some(ConsoleId::Switch2),
        label: "Nintendo Switch 2",
        names: &[],
        clear_names: &[
            "switch 2",
            "switch2",
            "switch-2",
            "switch_2",
            "switch 1 & 2",
            "switch 1 and 2",
            "switch 1/2",
            "ns2",
            "sw2",
            "nx2",
        ],
        files: &["switch2.keys"],
    },
    ConsoleSigns {
        console: None,
        label: "Nintendo 3DS",
        names: &["3ds", "n3ds"],
        clear_names: &[],
        files: &[".3ds", "code.bin", "ctrtool", "n3dsdisasm", "armcc", "rvct"],
    },
    ConsoleSigns {
        console: Some(ConsoleId::N64),
        label: "Nintendo 64",
        names: &["nintendo 64", "n64"],
        clear_names: &[],
        files: &[".z64", ".n64", ".v64", "mips-linux-gnu", "libultra"],
    },
    ConsoleSigns {
        console: None,
        label: "Wii U",
        names: &["wii u", "wiiu"],
        clear_names: &[],
        files: &[".wux", ".wud", ".rpx"],
    },
    ConsoleSigns {
        console: None,
        label: "GameCube / Wii",
        names: &["gamecube", "game cube", "wii"],
        clear_names: &[],
        files: &["main.dol", ".gcm", ".rvz", ".wbfs", "mwcceppc"],
    },
    ConsoleSigns {
        console: None,
        label: "Nintendo DS",
        names: &["nintendo ds", "nds"],
        clear_names: &[],
        files: &[".nds", "mwccarm"],
    },
    ConsoleSigns {
        console: None,
        label: "Game Boy",
        names: &["game boy", "gameboy", "gba", "gbc"],
        clear_names: &[],
        files: &[".gba", ".gbc", "agbcc", "rgbds"],
    },
    // Not "PlayStation" or "Xbox" alone: PC ports name them for their controllers
    ConsoleSigns {
        console: None,
        label: "PlayStation",
        names: &["ps1", "psx", "ps2", "ps3", "psp", "playstation 1", "playstation 2", "playstation 3"],
        clear_names: &[],
        files: &["psyq"],
    },
    ConsoleSigns {
        console: Some(ConsoleId::Xbox360),
        label: "Xbox 360",
        names: &["xbox 360", "xbox360"],
        clear_names: &[],
        files: &[".xex"],
    },
];

/// Names of the Switch in the middle of a README, where the word alone can mean anything.
const SWITCH_IN_PROSE: &[&str] = &[
    "nintendo switch",
    "switch game",
    "switch version",
    "switch port",
    "switch rom",
    "switch dump",
    "switch console",
    "switch title",
    "switch executable",
    "switch binary",
    "on switch",
    "ryujinx",
    "yuzu",
];

/// Names of files that Switch 2 games can have. The first Switch also has `.nup` files, and the
/// others are not confirmed, so they never decide or reject a console.
const SWITCH2_HINTS: &[&str] = &[".nup", ".nsp2", ".xci2"];

/// `identity` is what presents the project: its name, description, topics and the first lines of
/// its README. The title ID of the game decides first, then its console in `identity`, then the dump
/// files of another console or its name in `identity`, and then what the rest of the README names.
pub fn console_evidence(
    console_id: ConsoleId,
    title_id: &str,
    identity: &str,
    readme: &str,
) -> ConsoleEvidence {
    let Some(own) = SIGNS.iter().find(|s| s.console == Some(console_id)) else {
        return ConsoleEvidence::Unknown;
    };
    let identity = identity.to_ascii_lowercase();
    let everything = format!("{}\n{}", identity, readme.to_ascii_lowercase());
    let title_id = title_id.trim().to_ascii_lowercase();
    if title_id.len() >= 8 && everything.contains(&title_id) {
        return ConsoleEvidence::Right;
    }

    let is_presented = find_term(&identity, own.names).is_some()
        || find_term(&everything, own.clear_names).is_some();
    let has_own_files = find_term(&everything, own.files).is_some();
    let has_own_hint =
        console_id == ConsoleId::Switch2 && find_term(&everything, SWITCH2_HINTS).is_some();
    let others = || SIGNS.iter().filter(|s| s.console != Some(console_id));
    let describe = |signs: &ConsoleSigns, term: &str| format!("{} (\"{}\")", signs.label, term);

    let other_files = others().find_map(|s| find_term(&everything, s.files).map(|t| (s, t)));
    if let Some((signs, term)) = other_files.filter(|_| !has_own_files) {
        // A Switch 2 port can explain how it differs from the decompilation of an older version
        return match is_presented {
            true if console_id == ConsoleId::Switch2 => ConsoleEvidence::Right,
            true => ConsoleEvidence::Unsure,
            // Both consoles have files such as `.nsp`
            false if has_own_hint && signs.console == Some(ConsoleId::Switch) => {
                ConsoleEvidence::Unsure
            }
            false => ConsoleEvidence::Other(describe(signs, term)),
        };
    }
    if is_presented {
        return ConsoleEvidence::Right;
    }
    let other_named_in = |text: &str, names: fn(&ConsoleSigns) -> &'static [&'static str]| {
        others().find_map(|s| find_term(text, names(s)).map(|term| describe(s, term)))
    };
    let presented_other = other_named_in(&identity, |s| s.names)
        .or_else(|| other_named_in(&identity, |s| s.clear_names));
    if let Some(other) = presented_other {
        return ConsoleEvidence::Other(other);
    }
    if console_id == ConsoleId::Switch && find_term(&everything, SWITCH_IN_PROSE).is_some() {
        return ConsoleEvidence::Right;
    }
    if let Some(other) = other_named_in(&everything, |s| s.clear_names) {
        return ConsoleEvidence::Other(other);
    }
    if has_own_files {
        return ConsoleEvidence::Right;
    }
    if has_own_hint {
        return ConsoleEvidence::Unsure;
    }
    ConsoleEvidence::Unknown
}

fn find_term(hay_low: &str, terms: &[&'static str]) -> Option<&'static str> {
    terms.iter().copied().find(|term| has_term(hay_low, term))
}

/// True if `term` is in the text as whole words, and names a console and not its controller.
fn has_term(hay_low: &str, term: &str) -> bool {
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    hay_low.match_indices(term).any(|(start, _)| {
        let before = &hay_low[..start];
        let after = &hay_low[start + term.len()..];
        if (is_word(term.chars().next()) && is_word(before.chars().next_back()))
            || is_word(after.chars().next())
        {
            return false;
        }
        let next = after.trim_start_matches([' ', '-', '_']);
        // "Switch 2" does not name the first Switch
        let is_switch_2 = term.ends_with("switch")
            && next.starts_with('2')
            && !is_word(next.chars().nth(1));
        let is_controller = ["controller", "gamepad", "adapter", "joystick"]
            .iter()
            .any(|word| next.starts_with(word));
        !is_switch_2 && !is_controller
    })
}
