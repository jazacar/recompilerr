use std::sync::{Mutex, MutexGuard};

use chrono::Utc;
use tokio::sync::watch;
use uuid::Uuid;

use crate::data::model::cloud_export::CloudExport;
use crate::data::model::cloud_export_result::CloudExportResult;
use crate::data::model::cloud_import_status::CloudImportStatus;
use crate::data::model::coded_error::CodedError;
use crate::engine::storage::cloud_imports::RESULT_WAITS;
use crate::util::app_logger;

/// The ones that ended, besides those that are running
pub const KEPT_EXPORTS: usize = 50;

/// The exports of builds to the WebDAV storage, which go on without the request that started them. Only
/// in memory: after a restart, `CloudDeletions` deletes the files of the ones that did not end.
#[derive(Default)]
pub struct CloudExports {
    /// The oldest first
    exports: Mutex<Vec<watch::Sender<CloudExport>>>,
}

pub enum ExportStart {
    New(ExportRun),
    /// The same build is being exported, or was a moment ago and this user did not get the result
    Known(watch::Receiver<CloudExport>),
}

/// An export that is running. Whoever has it calls `finish`, also after a failure.
pub struct ExportRun(watch::Sender<CloudExport>);

impl CloudExports {
    /// A build is never exported twice at once with the same encryption. Once a client has the result,
    /// the same request is a new export, with another file.
    pub fn start(&self, export: CloudExport) -> ExportStart {
        let mut exports = self.lock();
        let known = exports.iter().rev().find(|known| {
            let known = known.borrow();
            let is_waiting = known.status == CloudImportStatus::Completed
                && !known.is_delivered
                && known.finished_at.is_some_and(|date| Utc::now() - date < RESULT_WAITS)
                && export.user_ids.iter().all(|id| known.user_ids.contains(id));
            known.is_same_file(&export) && (known.is_running() || is_waiting)
        });
        if let Some(known) = known {
            known.send_modify(|known| {
                for id in export.user_ids {
                    if !known.user_ids.contains(&id) {
                        known.user_ids.push(id);
                    }
                }
            });
            return ExportStart::Known(known.subscribe());
        }
        let ended = exports.iter().filter(|export| !export.borrow().is_running()).count();
        let mut extra = (ended + 1).saturating_sub(KEPT_EXPORTS);
        exports.retain(|export| {
            let is_kept = extra == 0 || export.borrow().is_running();
            extra -= usize::from(!is_kept);
            is_kept
        });
        let export = watch::Sender::new(export);
        exports.push(export.clone());
        ExportStart::New(ExportRun(export))
    }

    /// A client got the result of this export, or will look for it in the list.
    pub fn set_delivered(&self, id: &str) {
        if let Some(export) = self.lock().iter().find(|export| export.borrow().id == id) {
            export.send_modify(|export| export.is_delivered = true);
        }
    }

    /// The last exports to a storage, the newest first. With `user_id`, only the ones of that user.
    pub fn list(&self, storage_id: Uuid, user_id: Option<&str>) -> Vec<CloudExport> {
        let exports = self.lock();
        let exports = exports.iter().rev().map(|export| export.borrow().clone());
        exports
            .filter(|export| export.storage_id == storage_id)
            .filter(|export| user_id.is_none_or(|user| export.user_ids.iter().any(|id| id == user)))
            .collect()
    }

    fn lock(&self) -> MutexGuard<'_, Vec<watch::Sender<CloudExport>>> {
        self.exports.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl ExportRun {
    pub fn watch(&self) -> watch::Receiver<CloudExport> {
        self.0.subscribe()
    }

    pub fn update(&self, change: impl FnOnce(&mut CloudExport)) {
        self.0.send_modify(change);
    }

    pub fn finish(&self, result: Result<CloudExportResult, CodedError>) {
        if let Err(error) = &result {
            let what = format!("the export of {} failed: {error}", self.0.borrow().file_name);
            app_logger::warn("ExportRun::finish", &what);
        }
        self.update(|export| {
            export.finished_at = Some(Utc::now());
            export.status = match &result {
                Ok(_) => CloudImportStatus::Completed,
                Err(_) => CloudImportStatus::Failed,
            };
            match result {
                Ok(result) => export.result = Some(result),
                Err(error) => export.error = Some(error),
            }
        });
    }
}
