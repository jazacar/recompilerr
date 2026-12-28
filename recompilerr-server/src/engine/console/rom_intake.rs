use std::sync::Arc;

use crate::data::model::coded_error::CodedError;
use crate::data::model::console_choice::ConsoleChoice;
use crate::data::model::console_detection::ConsoleDetection;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::detection_confidence::DetectionConfidence;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::job_log::JobLog;
use crate::engine::console::console_adapter::{ConsoleAdapter, RomInspection};
use crate::engine::console::console_detector::detect_console;
use crate::engine::console::console_registry::{other_console_warning, ConsoleRegistry};
use crate::util::zip_crypto::ZipInspectSummary;

const WARNING_PREFIX: &str = "[Ingest] WARNING: ";

/// A ROM that can be stored: its console, and what is known about it.
pub struct RomIntake {
    pub adapter: Arc<dyn ConsoleAdapter>,
    pub inspection: RomInspection,
    /// The first lines of the log of the game
    pub logs: Vec<JobLog>,
}

impl RomIntake {
    /// Decides whether an archive becomes a game, and of which console. Every way to add a ROM goes
    /// through here before it copies or stores the file.
    pub fn new(
        registry: &ConsoleRegistry,
        choice: ConsoleChoice,
        file_name: &str,
        zip: &ZipInspectSummary,
    ) -> Result<Self, CodedError> {
        // The title ID in the header of a `.nup` file counts as one in its name
        let names = || zip.entry_names.iter().chain(&zip.nup_title_ids).map(String::as_str);
        let detection = detect_console(file_name, names());
        if !detection.has_game {
            return Err(CodedError::new(
                ErrorCode::ZipWithoutGame,
                "the .zip archive has no game: it only has documents, pictures or similar files",
            ));
        }
        let (console_id, source) = match choice {
            ConsoleChoice::Console(id) => (id, "chosen in the request".to_string()),
            ConsoleChoice::Auto => (detected_console(&detection)?, source_of(&detection, zip)),
        };
        let adapter = registry.enabled(console_id)?;
        let inspection = adapter.describe_rom_archive(zip, file_name)?;
        let mut logs = vec![
            JobLog::now("ok", format!("[Ingest] {}", inspection.summary)),
            JobLog::now("info", format!("[Ingest] Console: {}, {source}.", adapter.name())),
        ];
        let files: Vec<&str> = std::iter::once(file_name).chain(names()).collect();
        if let Some(warning) = console_warning(console_id, &detection, &files) {
            logs.push(JobLog::now("warn", format!("{WARNING_PREFIX}{warning}")));
        }
        Ok(Self { adapter, inspection, logs })
    }

    /// Why the console of a new game can be wrong, if its ROM got a warning.
    pub fn warning_in(logs: &[JobLog]) -> Option<String> {
        logs.iter().find_map(|line| line.msg.strip_prefix(WARNING_PREFIX)).map(String::from)
    }
}

fn detected_console(detection: &ConsoleDetection) -> Result<ConsoleId, CodedError> {
    if let Some(format) = &detection.unsupported_format {
        let message = format!("a .{format} file is of a console that Recompilerr does not support");
        return Err(CodedError::new(ErrorCode::RomFormatUnsupported, message)
            .with("format", format.as_str()));
    }
    detection.console_id.ok_or_else(|| {
        CodedError::new(
            ErrorCode::ConsoleUndetermined,
            "the names in the .zip archive do not tell the console of the game: send the request again with its console_id",
        )
    })
}

fn source_of(detection: &ConsoleDetection, zip: &ZipInspectSummary) -> String {
    let signals: Vec<String> = detection
        .signals
        .iter()
        .map(|signal| format!("{} {}", signal.kind.as_str(), signal.value))
        .collect();
    let confidence = detection.confidence.as_str();
    let headers = if zip.nup_title_ids.is_empty() { "" } else { " and the headers of its .nup files" };
    format!("detected from the names in the archive{headers} ({confidence}: {})", signals.join(", "))
}

fn console_warning(chosen: ConsoleId, detection: &ConsoleDetection, files: &[&str]) -> Option<String> {
    let own = chosen.display_name();
    if let Some(format) = &detection.unsupported_format {
        return Some(format!(
            "the archive has a .{format} file, which is not a game for {own}. Recompilerr does not support its console."
        ));
    }
    match detection.console_id {
        Some(other @ (ConsoleId::N64 | ConsoleId::Xbox360))
            if detection.confidence == DetectionConfidence::Strong && other != chosen =>
        {
            let other = other.display_name();
            Some(format!("this looks like a {other} game, but it was added as {own}."))
        }
        _ => other_console_warning(chosen, "", files),
    }
}
