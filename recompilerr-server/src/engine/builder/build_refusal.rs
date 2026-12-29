//! Why the build agent refuses to build a project. It prints a line that starts with one of the
//! prefixes, which becomes the error of the build.

pub const BUILD_BLOCKED_PREFIX: &str = "BUILD_BLOCKED:";
/// After `BUILD_BLOCKED:`. The user can solve it, so the project is right and stays.
const SYSTEM_DATA_PREFIX: &str = "SYSTEM_DATA:";
/// After `BUILD_BLOCKED:`. The game was built, but it cannot work on any computer.
const DOES_NOT_START_PREFIX: &str = "DOES_NOT_START:";
pub const WRONG_PROJECT_PREFIX: &str = "INCOMPATIBLE:";
pub const WRONG_DUMP_PREFIX: &str = "WRONG_DUMP:";

/// Shared by the build prompts of every platform.
pub const REFUSAL_RULE: &str = "If you cannot build the game, print ONE line with a concise explanation that starts with the prefix of the case, \
and exit with non-zero status (`exit 1`): \
`INCOMPATIBLE:` ONLY if the repository is the wrong project: it is for another game, or it does not support this game's console at all. \
`WRONG_DUMP:` if it is the right project for this game and console, but the user's dump is not the version, region or update that it needs, or files are missing in it. Name the exact version or files that it needs. \
`BUILD_BLOCKED:` if it is the right project, but it cannot be built for this platform in this container (for example, Windows-only MSVC or a proprietary SDK).";

/// Each case has the reason of the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildRefusal {
    /// This platform cannot build the project here. Another project may work.
    Blocked(String),
    /// The game cannot start without data of the console that is missing or cannot be read. An
    /// administrator can upload it.
    MissingSystemData(String),
    /// The finished game has a fault that the agent could not correct. Another project may work.
    DoesNotStart(String),
    /// The project is for another game or console. Another project may work.
    WrongProject(String),
    /// The project needs another version of the dump, and so may any other project.
    WrongDump(String),
}

impl BuildRefusal {
    /// `None` for cancellations and for builds that failed in any other way.
    pub fn from_error(err: &str) -> Option<Self> {
        let content = strip_leading_tags(err);
        let reason_after = |prefix: &str, default: &str| {
            let reason = content.strip_prefix(prefix)?.trim();
            Some(if reason.is_empty() { default } else { reason }.to_string())
        };
        let blocked = content.strip_prefix(BUILD_BLOCKED_PREFIX).unwrap_or_default().trim_start();
        if let Some(reason) = blocked.strip_prefix(SYSTEM_DATA_PREFIX) {
            let reason = Some(reason.trim()).filter(|reason| !reason.is_empty());
            return Some(Self::MissingSystemData(
                reason.unwrap_or("It needs the firmware of the console.").to_string(),
            ));
        }
        if let Some(reason) = blocked.strip_prefix(DOES_NOT_START_PREFIX) {
            let reason = Some(reason.trim()).filter(|reason| !reason.is_empty());
            return Some(Self::DoesNotStart(
                reason.unwrap_or("The finished game does not start.").to_string(),
            ));
        }
        reason_after(BUILD_BLOCKED_PREFIX, "Build blocked in this server container.")
            .map(Self::Blocked)
            .or_else(|| {
                reason_after(WRONG_PROJECT_PREFIX, "It is not a project for this game and console.")
                    .map(Self::WrongProject)
            })
            .or_else(|| {
                reason_after(WRONG_DUMP_PREFIX, "It needs another version of the game.")
                    .map(Self::WrongDump)
            })
    }

    pub fn reason(&self) -> &str {
        match self {
            Self::Blocked(reason)
            | Self::MissingSystemData(reason)
            | Self::DoesNotStart(reason)
            | Self::WrongProject(reason)
            | Self::WrongDump(reason) => reason,
        }
    }

    /// The same project would be refused for every platform.
    pub fn is_for_every_platform(&self) -> bool {
        !matches!(self, Self::Blocked(_) | Self::DoesNotStart(_))
    }

    /// Says that the game does not work, which counts more than a package that looks right.
    pub fn is_about_the_finished_game(&self) -> bool {
        matches!(self, Self::MissingSystemData(_) | Self::DoesNotStart(_))
    }
}

/// Strips leading bracketed log tags such as `[OpenCode] ` or `[Worker] ` before matching the
/// prefixes, so that prose in the middle of a line never counts as a refusal.
pub fn strip_leading_tags(mut s: &str) -> &str {
    loop {
        let trimmed = s.trim_start();
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                s = &rest[end + 1..];
                continue;
            }
        }
        return trimmed;
    }
}
