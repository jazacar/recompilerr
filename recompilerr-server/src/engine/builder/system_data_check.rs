//! What the build agent says about the data of the console that the game needs, as its last answer.
//! The server cannot find it out, so it says so when the agent does not answer.

use uuid::Uuid;

use crate::data::model::job_log::JobLog;

/// The game works without some data of the console, but not completely
pub const SYSTEM_DATA_MISSING_MARKER: &str = "SYSTEM_DATA_MISSING:";
/// The game needs no more data of the console. Followed by the code of the build.
const SYSTEM_DATA_NONE_MARKER: &str = "SYSTEM_DATA_NONE:";

/// Takes a line that starts with one of the markers, without its Markdown. Not the text of the
/// prompt, which the agent can print.
pub fn system_data_line(line: &str) -> Option<&str> {
    let is_markdown = |c: char| c.is_whitespace() || matches!(c, '*' | '`');
    let line = line.trim_matches(is_markdown);
    let text = [SYSTEM_DATA_MISSING_MARKER, SYSTEM_DATA_NONE_MARKER]
        .iter()
        .find_map(|marker| line.strip_prefix(marker))?;
    (!text.trim_start_matches(is_markdown).starts_with('<')).then_some(line)
}

/// One per build.
pub struct SystemDataCheck {
    /// Only this build has it, so that "nothing is missing" in a file that the agent prints does not
    /// count as its answer
    code: String,
}

impl Default for SystemDataCheck {
    fn default() -> Self {
        let mut code = Uuid::new_v4().simple().to_string();
        code.truncate(8);
        Self { code }
    }
}

impl SystemDataCheck {
    /// Goes after the other tasks of the agent. No line of it may start with a marker.
    pub fn prompt(&self, has_firmware: bool) -> String {
        let (task, reason) = if has_firmware {
            (
                "- A firmware is configured. If the project can use system data and you did not try to extract it from there, do it now, before you answer.\n",
                "The reason must also say that a firmware is configured and what happened when you tried to use it:\n\
                 \x20 - The keys do not open it: the prod.keys and the firmware must be of matching versions, and the user has to upload both from the same console in Settings -> Consoles & Target OS.\n\
                 \x20 - The firmware does not have that data: which data (name and title ID) is not there.\n\
                 \x20 - Anything else (the project advises against that data, the game does not work with it, no tool could extract it): what it was.",
            )
        } else {
            (
                "",
                "The reason must also say which data is needed, and that the user can upload the firmware dumped from their own console in Settings -> Consoles & Target OS.",
            )
        };
        format!(
            "\n\nLAST ANSWER (mandatory, for every package that you finish):\n\
             {task}\
             - Say whether something in the finished game does not work, or works in another way, because it does not have data of the console's own system. Look at what you found for CONSOLE SYSTEM DATA, at the setup scripts and the launcher of the project, and at the log of the start check if you could start the game. A mode without that data counts as missing data, also if you, a launcher or a build option chose it.\n\
             - Your final message must have exactly ONE of these two answers, once, as plain text in a line of its own:\n\
             - If something is missing: `{SYSTEM_DATA_MISSING_MARKER} <what will not work, and why>`, in at most 350 characters that a user without technical knowledge understands. If you are not sure, use this one and say what you do not know. {reason}\n\
             - If the game needs no more data of the console: `{SYSTEM_DATA_NONE_MARKER} {code}`. Copy that code as it is, and never write this answer to a file.",
            code = self.code,
        )
    }

    /// Forgets what an agent said before it failed: the next one answers for the finished game.
    pub fn forget_answers(&self, logs: &mut Vec<JobLog>) {
        logs.retain(|log| system_data_line(&log.msg).is_none());
    }

    /// The line for the log of a finished build. `None` if the agent already said what is missing.
    pub fn report(&self, logs: &[JobLog], agent_ran: bool, has_firmware: bool) -> Option<JobLog> {
        let answers = || logs.iter().filter_map(|log| system_data_line(&log.msg));
        if answers().any(|line| line.starts_with(SYSTEM_DATA_MISSING_MARKER)) {
            return None;
        }
        let is_none = |line: &str| {
            line.strip_prefix(SYSTEM_DATA_NONE_MARKER)
                .and_then(|text| text.split(|c: char| !c.is_ascii_alphanumeric()).find(|w| !w.is_empty()))
                == Some(self.code.as_str())
        };
        if answers().any(is_none) {
            let msg = "[Build] The agent says that the game needs no more data of the console.";
            return Some(JobLog::now("info", msg));
        }
        let unknown = if agent_ran {
            "[Build] The agent did not say whether the game needs more data of the console."
        } else {
            "[Build] No agent checked whether the game needs data of the console."
        };
        // With a firmware too: the keys may be of another version, and only the agent could see it
        let risk = if has_firmware {
            "If the keys do not open the configured firmware, some features may not work."
        } else {
            "No firmware is configured, so some features may not work."
        };
        Some(JobLog::now("warn", format!("{unknown} {risk}")))
    }
}
