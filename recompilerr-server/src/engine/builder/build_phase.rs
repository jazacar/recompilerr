const PHASE_MARKER: &str = "RECOMPILERR_PHASE:";

/// Added to the prompt of the build agent. It must not contain a valid marker, because the agent
/// can print its own prompt.
pub const PHASE_MARKERS_PROMPT: &str = "\n\nPROGRESS MARKERS (mandatory):\n\
     - Just before you start each phase, print a line with `RECOMPILERR_PHASE:` followed by its name, and nothing else in that line.\n\
     - The names are: extract (game files and assets), generate (recompiled source code), compile, link, package (final files in the output folder).\n\
     - Print it with its own `echo` command, never in the same command as the work, because the output of a command is only shown when it ends.\n\
     - Skip the phases that this project does not need. If you go back to an earlier phase, print its marker again.";

/// What the build agent is doing, as it says with a marker line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildPhase {
    Extract,
    Generate,
    Compile,
    Link,
    Package,
}

impl BuildPhase {
    /// The line must be only the marker: the agent also prints the commands that it runs.
    pub fn from_line(line: &str) -> Option<Self> {
        let is_decoration = |c: char| c.is_whitespace() || matches!(c, '*' | '`' | '"' | '\'');
        let name = line.trim_matches(is_decoration).strip_prefix(PHASE_MARKER)?;
        match name.trim_matches(is_decoration).to_ascii_lowercase().as_str() {
            "extract" => Some(Self::Extract),
            "generate" => Some(Self::Generate),
            "compile" => Some(Self::Compile),
            "link" => Some(Self::Link),
            "package" => Some(Self::Package),
            _ => None,
        }
    }

    pub fn progress(self) -> u8 {
        match self {
            Self::Extract => 45,
            Self::Generate => 52,
            Self::Compile => 60,
            Self::Link => 80,
            Self::Package => 88,
        }
    }

    pub fn phase_index(self) -> u8 {
        match self {
            Self::Package => 4,
            _ => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Extract => "Extracting game files...",
            Self::Generate => "Generating source code...",
            Self::Compile => "Compiling...",
            Self::Link => "Linking...",
            Self::Package => "Preparing portable files...",
        }
    }
}
