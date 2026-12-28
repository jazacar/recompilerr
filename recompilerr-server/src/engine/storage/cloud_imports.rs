use std::collections::HashMap;
use std::sync::Arc;

use chrono::{TimeDelta, Utc};
use tokio::sync::{watch, Mutex};
use uuid::Uuid;

use crate::data::model::cloud_import::CloudImport;
use crate::data::model::cloud_import_status::CloudImportStatus;
use crate::data::model::coded_error::CodedError;
use crate::data::repo::cloud_import_repository::CloudImportRepository;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::engine::storage::cloud_deletions::CloudDeletions;
use crate::util::app_logger;

/// How long a game or an exported file waits for a client that repeats its request, because the first
/// one was closed before the end
pub(super) const RESULT_WAITS: TimeDelta = TimeDelta::hours(1);

/// The storage and the path of the source file in the account
type ImportSource = (Uuid, String);

/// The imports from the WebDAV account. They go on without the request that started them, so this
/// knows which ones are running, and what became of the last ones, also after a restart.
pub struct CloudImports {
    import_repo: Arc<dyn CloudImportRepository>,
    game_repo: Arc<dyn GameRepository>,
    cloud_deletions: Arc<CloudDeletions>,
    running: Mutex<HashMap<ImportSource, watch::Receiver<CloudImport>>>,
}

pub enum ImportStart {
    New(ImportRun),
    /// The same file is being imported, or was a moment ago and nobody got the game
    Known(watch::Receiver<CloudImport>),
}

/// An import that is running. Whoever has it calls `finish`, also after a failure.
pub struct ImportRun {
    owner: Arc<CloudImports>,
    import: watch::Sender<CloudImport>,
}

impl CloudImports {
    pub fn new(
        import_repo: Arc<dyn CloudImportRepository>,
        game_repo: Arc<dyn GameRepository>,
        cloud_deletions: Arc<CloudDeletions>,
    ) -> Self {
        Self { import_repo, game_repo, cloud_deletions, running: Mutex::default() }
    }

    /// A file is never imported twice at once in the same storage, whatever name the game gets.
    pub async fn start(self: &Arc<Self>, import: CloudImport) -> Result<ImportStart, RepoError> {
        let source = (import.storage_id, import.file_id.clone());
        // Until the end, so that two requests at once do not start two
        let mut running = self.running.lock().await;
        if let Some(import) = running.get(&source) {
            return Ok(ImportStart::Known(import.clone()));
        }
        if let Some(import) = self.unclaimed(&source).await? {
            return Ok(ImportStart::Known(watch::channel(import).1));
        }
        self.import_repo.save(&import).await?;
        let (import, watched) = watch::channel(import);
        running.insert(source, watched);
        Ok(ImportStart::New(ImportRun { owner: Arc::clone(self), import }))
    }

    /// The last import of this file, if its game is still there and no client got it.
    async fn unclaimed(&self, source: &ImportSource) -> Result<Option<CloudImport>, RepoError> {
        let imports = self.import_repo.list().await?;
        let last = imports.into_iter().find(|i| i.storage_id == source.0 && i.file_id == source.1);
        let Some(import) = last.filter(|import| {
            let is_recent = import.finished_at.is_some_and(|date| Utc::now() - date < RESULT_WAITS);
            is_recent && !import.is_delivered
        }) else {
            return Ok(None);
        };
        let Some(game_id) = &import.game_id else { return Ok(None) };
        Ok(self.game_repo.find_by_id(game_id).await?.map(|_| import))
    }

    /// A client got the game of this import. From now, the same request imports the file again.
    pub async fn set_delivered(&self, import: CloudImport) {
        self.save(&CloudImport { is_delivered: true, ..import }).await;
    }

    /// The last imports of a storage, the newest first.
    pub async fn list(&self, storage_id: Uuid) -> Result<Vec<CloudImport>, RepoError> {
        let waiting = self.cloud_deletions.pending().await?;
        let mut imports = self.import_repo.list().await?;
        imports.retain(|import| import.storage_id == storage_id);
        for import in &mut imports {
            let has_no_game =
                matches!(import.status, CloudImportStatus::Failed | CloudImportStatus::Interrupted);
            import.cleanup_pending = has_no_game
                && waiting.iter().any(|file| import.rom_path.as_ref() == Some(&file.uri));
        }
        Ok(imports)
    }

    /// Settles the imports that were running when the server stopped. Call it before anything can
    /// start one. `CloudDeletions` deletes their files.
    pub async fn recover(&self) -> Result<(), RepoError> {
        for mut import in self.import_repo.list().await? {
            if import.status != CloudImportStatus::Running {
                continue;
            }
            self.settle(&mut import, CloudImportStatus::Interrupted).await?;
            self.import_repo.save(&import).await?;
            app_logger::warn(
                "CloudImports::recover",
                &format!("the server stopped during the import of {}: {}", import.file_id, import.status.as_str()),
            );
        }
        Ok(())
    }

    /// Ends an import that did not reach its end. If its game was saved, it is complete.
    async fn settle(&self, import: &mut CloudImport, otherwise: CloudImportStatus) -> Result<(), RepoError> {
        import.finished_at = Some(Utc::now());
        import.status = otherwise;
        if let Some(rom_path) = &import.rom_path {
            let games = self.game_repo.list(None, None, None, None).await?;
            if let Some(game) = games.into_iter().find(|game| game.rom_path.as_ref() == Some(rom_path)) {
                import.game_id = Some(game.id);
                import.status = CloudImportStatus::Completed;
            }
        }
        Ok(())
    }

    /// The import itself does not depend on it.
    async fn save(&self, import: &CloudImport) {
        if let Err(err) = self.import_repo.save(import).await {
            let what = format!("could not save the state of the import of {}: {err}", import.file_id);
            app_logger::warn("CloudImports::save", &what);
        }
    }
}

impl ImportRun {
    pub fn watch(&self) -> watch::Receiver<CloudImport> {
        self.import.subscribe()
    }

    pub async fn update(&self, change: impl FnOnce(&mut CloudImport)) {
        let mut import = self.import.borrow().clone();
        change(&mut import);
        self.replace(import).await;
    }

    /// `result` is the ID of the new game.
    pub async fn finish(&self, result: Result<String, CodedError>) {
        let mut import = self.import.borrow().clone();
        match result {
            Ok(game_id) => {
                import.finished_at = Some(Utc::now());
                import.status = CloudImportStatus::Completed;
                import.game_id = Some(game_id);
            }
            Err(error) => {
                app_logger::warn(
                    "ImportRun::finish",
                    &format!("the import of {} failed: {error}", import.file_id),
                );
                // Without an answer of the database there is no game to show either
                let _ = self.owner.settle(&mut import, CloudImportStatus::Failed).await;
                import.error = (import.status == CloudImportStatus::Failed).then_some(error);
            }
        }
        let source = (import.storage_id, import.file_id.clone());
        self.replace(import).await;
        self.owner.running.lock().await.remove(&source);
    }

    /// Saves it before anybody sees it, so that nothing that they save about it is lost.
    async fn replace(&self, import: CloudImport) {
        self.owner.save(&import).await;
        self.import.send_replace(import);
    }
}
