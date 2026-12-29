//! The firmware archive of each console, `<DATA_DIR>/firmware/<console>/firmware.zip`. The file is the
//! only record of it, so that nothing else can say something different.

use std::fs::File;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::data::model::coded_error::CodedError;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::firmware_keys_check::FirmwareKeysCheck;
use crate::data::model::firmware_summary::FirmwareSummary;
use crate::engine::console::console_adapter::ConsoleAdapter;
use crate::engine::console::firmware_archive::FirmwareArchive;
use crate::util::app_logger;

const FILE_NAME: &str = "firmware.zip";
const UNFINISHED: &str = "part";

#[derive(Debug, Clone)]
pub struct FirmwareStore {
    dir: PathBuf,
    /// Keys of each console
    keys_dir: PathBuf,
}

/// An archive that is arriving. It is deleted unless it is committed.
#[derive(Debug)]
pub struct FirmwareUpload {
    path: PathBuf,
    target: PathBuf,
}

fn io_error(action: &str, err: std::io::Error) -> CodedError {
    CodedError::internal(format!("cannot {} the firmware: {}", action, err))
}

impl FirmwareStore {
    pub fn new(dir: PathBuf, keys_dir: PathBuf) -> Self {
        Self { dir, keys_dir }
    }

    fn path(&self, console: ConsoleId) -> PathBuf {
        self.dir.join(console.as_str()).join(FILE_NAME)
    }

    /// The archive of a console and what it has. `None` if there is none that can be used.
    pub fn find(&self, adapter: &dyn ConsoleAdapter) -> Option<(PathBuf, FirmwareArchive)> {
        let path = self.path(adapter.id());
        if !path.is_file() {
            return None;
        }
        match FirmwareArchive::read(&path, adapter) {
            Ok(archive) => Some((path, archive)),
            Err(err) => {
                let msg = format!("the firmware of {} cannot be used: {}", adapter.id(), err.message);
                app_logger::warn("FirmwareStore::find", &msg);
                None
            }
        }
    }

    pub fn summary(&self, adapter: &dyn ConsoleAdapter) -> Option<FirmwareSummary> {
        let (path, archive) = self.find(adapter)?;
        let modified = std::fs::metadata(path).and_then(|meta| meta.modified()).ok()?;
        Some(FirmwareSummary {
            file_count: archive.file_count,
            size_bytes: archive.size_bytes,
            uploaded_at: DateTime::<Utc>::from(modified).to_rfc3339(),
        })
    }

    /// Whether the saved keys open the saved firmware. It is not stored, so that it is still right when
    /// one of the two changes.
    pub fn check_keys(&self, adapter: &dyn ConsoleAdapter) -> FirmwareKeysCheck {
        let console = adapter.id();
        adapter.check_firmware_keys(&self.path(console), &self.keys_dir.join(console.as_str()))
    }

    /// Size of the saved archive, or 0.
    pub fn size_bytes(&self, console: ConsoleId) -> u64 {
        std::fs::metadata(self.path(console)).map_or(0, |meta| meta.len())
    }

    pub fn start_upload(&self, console: ConsoleId) -> Result<FirmwareUpload, CodedError> {
        let target = self.path(console);
        let dir = target.parent().unwrap_or(&self.dir);
        std::fs::create_dir_all(dir).map_err(|e| io_error("save", e))?;
        let path = dir.join(format!("{}.{}", Uuid::new_v4().simple(), UNFINISHED));
        Ok(FirmwareUpload { path, target })
    }

    pub fn delete(&self, console: ConsoleId) -> Result<(), CodedError> {
        match std::fs::remove_file(self.path(console)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io_error("delete", e)),
            _ => Ok(()),
        }
    }

    /// Deletes what uploads left if the server stopped during them. Only before new ones can start.
    pub fn remove_unfinished(&self) {
        for console in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            for file in std::fs::read_dir(console.path()).into_iter().flatten().flatten() {
                if file.path().extension().is_some_and(|e| e == UNFINISHED) {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
    }
}

impl FirmwareUpload {
    /// Where to write the archive
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Checks the whole archive and puts it in the place of the earlier one, which stays if anything
    /// fails.
    pub fn commit(self, adapter: &dyn ConsoleAdapter) -> Result<FirmwareArchive, CodedError> {
        let archive = FirmwareArchive::verify(&self.path, adapter)?;
        File::open(&self.path).and_then(|f| f.sync_all()).map_err(|e| io_error("save", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Builds without a worker get this same file
            std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o440))
                .map_err(|e| io_error("save", e))?;
        }
        std::fs::rename(&self.path, &self.target).map_err(|e| io_error("save", e))?;
        Ok(archive)
    }
}

impl Drop for FirmwareUpload {
    fn drop(&mut self) {
        // After a commit there is nothing left at this path
        let _ = std::fs::remove_file(&self.path);
    }
}
