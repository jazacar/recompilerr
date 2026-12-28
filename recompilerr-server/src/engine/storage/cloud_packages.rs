use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use uuid::Uuid;

use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_package::CloudPackage;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::data::repo::artifact_repository::ArtifactRepository;
use crate::data::repo::cloud_package_repository::CloudPackageRepository;
use crate::data::repo::repo_error::RepoError;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::disk_reservation::DiskReservation;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::space_manager::SpaceManager;
use crate::engine::storage::cloud_builds::CloudBuilds;
use crate::engine::storage::cloud_deletions::{minutes_to_wait, CloudDeletions};
use crate::engine::storage::storage_scope::StorageScope;
use crate::util::app_logger;

/// How many times a finished upload is registered while the database is busy, once per second
const MAX_BUSY_ATTEMPTS: u32 = 30;

/// How the folders of the packages start, among the other files that are being uploaded
const FOLDER_PREFIX: &str = "pending_";

/// The packages of the builds between the end of the build and their place in the cloud. Each one is on
/// the disk of the server, with a row in the database, until its build is in the library: so a failure,
/// a restart or a locked database only repeat its upload, and never lose it.
pub struct CloudPackages {
    package_repo: Arc<dyn CloudPackageRepository>,
    artifact_repo: Arc<dyn ArtifactRepository>,
    cloud_builds: CloudBuilds,
    cloud_deletions: Arc<CloudDeletions>,
    space: Arc<SpaceManager>,
    /// Where the folder of each package is
    folder: PathBuf,
    /// The disk space of the packages that no job covers
    held: Mutex<HashMap<String, DiskReservation>>,
    uploading: Mutex<HashSet<String>>,
    /// The packages added since the server started that nobody has uploaded yet
    untried: Mutex<HashSet<String>>,
    /// Held to register a build, and to discard a package, so that only one of them happens
    changing: tokio::sync::Mutex<()>,
}

/// Ends the upload of a package, also if its task is cancelled.
struct Uploading<'a> {
    owner: &'a CloudPackages,
    id: String,
}

/// While it exists, no upload adds its build to the library.
pub struct HeldLibrary<'a> {
    packages: &'a CloudPackages,
    _changing: tokio::sync::MutexGuard<'a, ()>,
}

impl HeldLibrary<'_> {
    /// For a game that is being deleted. An upload that is running deletes what it stored when it ends.
    pub async fn discard_game(&self, game_id: &str) -> Result<(), RepoError> {
        for package in self.packages.of_game(game_id).await? {
            self.packages.discard_held(&package.build.id).await?;
        }
        Ok(())
    }

    /// For a build of the library that is being deleted, whose package could not be forgotten.
    pub async fn discard_build(&self, id: &str) -> Result<(), RepoError> {
        self.packages.discard_held(id).await.map(|_| ())
    }
}

impl Drop for Uploading<'_> {
    fn drop(&mut self) {
        self.owner.uploading.lock().unwrap().remove(&self.id);
    }
}

impl CloudPackages {
    pub fn new(
        package_repo: Arc<dyn CloudPackageRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        cloud_builds: CloudBuilds,
        cloud_deletions: Arc<CloudDeletions>,
        space: Arc<SpaceManager>,
        folder: PathBuf,
    ) -> Self {
        Self {
            package_repo,
            artifact_repo,
            cloud_builds,
            cloud_deletions,
            space,
            folder,
            held: Mutex::default(),
            uploading: Mutex::default(),
            untried: Mutex::default(),
            changing: tokio::sync::Mutex::default(),
        }
    }

    /// Where the package of a new build has to be, as `<file_name>`. Nothing else is in this folder.
    pub fn folder_of(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{FOLDER_PREFIX}{id}"))
    }

    /// Reserves the disk space of the packages that an earlier run left, and deletes the files without
    /// one. Call it before any build starts.
    pub async fn recover(&self) -> Result<(), RepoError> {
        let packages = self.package_repo.list().await?;
        for package in &packages {
            self.hold(package);
            let due = CloudPackage { next_attempt_at: Utc::now().min(package.next_attempt_at), ..package.clone() };
            self.package_repo.save_attempt(&due).await?;
        }
        for entry in std::fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_prefix(FOLDER_PREFIX)) else {
                continue;
            };
            if !packages.iter().any(|package| package.build.id == id) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        Ok(())
    }

    /// Takes a package that is in `folder_of`. An older one of the same platform is discarded: it would
    /// become the current build if it was stored later.
    pub async fn add(&self, build: &BuildArtifact, uri_prefix: String) -> Result<(), RepoError> {
        let package = CloudPackage {
            build: build.clone(),
            uri_prefix,
            attempts: 0,
            next_attempt_at: Utc::now(),
            last_error: None,
        };
        self.package_repo.add(&package).await?;
        self.untried.lock().unwrap().insert(build.id.clone());
        for old in self.package_repo.list().await? {
            let is_same = old.build.game_id == build.game_id && old.build.target_os == build.target_os;
            if is_same && old.build.id != build.id {
                self.discard(&old.build.id).await?;
            }
        }
        Ok(())
    }

    /// Uploads a package and adds its build to the library. `None` if somebody else is uploading it, or
    /// if it was discarded. After an error it waits for its next attempt.
    pub async fn store(
        self: &Arc<Self>,
        id: &str,
        cloud: &CloudConfig,
    ) -> Result<Option<BuildArtifact>, CodedError> {
        if !self.uploading.lock().unwrap().insert(id.to_string()) {
            return Ok(None);
        }
        let _uploading = Uploading { owner: self, id: id.to_string() };
        let Some(package) = self.find(id).await? else {
            return Ok(None);
        };
        match self.try_store(&package, cloud).await {
            Ok(build) => Ok(build),
            Err(error) => {
                self.postpone(package, &error).await;
                Err(error)
            }
        }
    }

    async fn try_store(
        self: &Arc<Self>,
        package: &CloudPackage,
        cloud: &CloudConfig,
    ) -> Result<Option<BuildArtifact>, CodedError> {
        let id = &package.build.id;
        // Registered, but the server stopped or the database was busy before the package was forgotten
        if let Some(build) = self.artifact_repo.find_by_id(id).await? {
            self.forget(id).await;
            return Ok(Some(build));
        }
        if StorageScope::connected(cloud).uri_prefix().as_ref() != Some(&package.uri_prefix) {
            return Err(CodedError::new(
                ErrorCode::CloudNotConnected,
                "The storage of the build is not connected.",
            ));
        }
        let (game_id, file_name) = (&package.build.game_id, &package.build.file_name);
        let file = self.folder_of(id).join(file_name);
        if !file.is_file() {
            self.discard(id).await?;
            return Err(CodedError::new(
                ErrorCode::BuildFileMissing,
                format!("The file of {file_name} is no longer on the server. Build the game again."),
            ));
        }
        // After the first attempt, a new folder each time: what the earlier ones left can be deleted at
        // any moment
        let is_first = self.untried.lock().unwrap().remove(id);
        let attempt = if is_first { id.clone() } else { format!("art-{}", Uuid::new_v4().simple()) };
        let uri = self.cloud_builds.publish(cloud, game_id, &attempt, &file, file_name).await?;

        // In its own task, so that it ends even if the job is cancelled now
        let build = BuildArtifact { file_path: uri, ..package.build.clone() };
        let (owner, cloud) = (Arc::clone(self), cloud.clone());
        tokio::spawn(async move { owner.finish(build, &cloud).await })
            .await
            .map_err(|err| CodedError::internal(err.to_string()))?
    }

    /// Adds an uploaded build to the library, unless its package was discarded meanwhile.
    async fn finish(
        &self,
        build: BuildArtifact,
        cloud: &CloudConfig,
    ) -> Result<Option<BuildArtifact>, CodedError> {
        let _changing = self.changing.lock().await;
        let (id, uri) = (&build.id, &build.file_path);
        let is_stored = match self.find(id).await {
            Ok(None) => Ok(false),
            // If the database is busy, registering it waits
            Ok(Some(_)) | Err(_) => self.register(&build).await.map(|()| true),
        };
        if !matches!(is_stored, Ok(true)) {
            self.cloud_deletions.delete(uri, TrashUse::Skip, cloud).await;
            return Ok(is_stored.map(|_| None)?);
        }
        self.cloud_deletions.keep(uri).await;
        self.forget(id).await;
        Ok(Some(build))
    }

    async fn register(&self, build: &BuildArtifact) -> Result<(), RepoError> {
        let mut attempt = 1;
        loop {
            let Err(error) = self.artifact_repo.insert_and_mark_current(build).await else {
                return Ok(());
            };
            // It can be there although its answer was an error
            if let Ok(Some(_)) = self.artifact_repo.find_by_id(&build.id).await {
                return Ok(());
            }
            if !matches!(error, RepoError::Busy(_)) || attempt >= MAX_BUSY_ATTEMPTS {
                return Err(error);
            }
            attempt += 1;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn postpone(&self, package: CloudPackage, error: &CodedError) {
        let attempts = package.attempts + 1;
        let wait = minutes_to_wait(attempts);
        let what = format!("{} not stored, next attempt in {wait} min: {error}", package.build.file_name);
        app_logger::warn("CloudPackages::postpone", &what);
        let package = CloudPackage {
            attempts,
            next_attempt_at: Utc::now() + TimeDelta::minutes(wait),
            last_error: Some(error.message.clone()),
            ..package
        };
        // Without this it is tried again too, only sooner
        if let Err(err) = self.package_repo.save_attempt(&package).await {
            app_logger::warn("CloudPackages::postpone", &format!("{}: {err}", package.build.id));
        }
        let _changing = self.changing.lock().await;
        // Not if it was discarded meanwhile
        if !matches!(self.find(&package.build.id).await, Ok(None)) {
            self.hold(&package);
        }
    }

    /// Deletes a package that is not stored yet. Its upload, if there is one, leaves nothing. False if
    /// there was none, or if its build is already in the library, where it stays.
    pub async fn discard(&self, id: &str) -> Result<bool, RepoError> {
        let _changing = self.changing.lock().await;
        self.discard_held(id).await
    }

    /// Needs `changing`.
    async fn discard_held(&self, id: &str) -> Result<bool, RepoError> {
        let is_waiting = self.find(id).await?.is_some() && self.artifact_repo.find_by_id(id).await?.is_none();
        self.package_repo.remove(id).await?;
        self.delete_file(id);
        Ok(is_waiting)
    }

    /// Hold it to read the builds of a game and delete them: one that is added in between would leave
    /// its file in the cloud.
    pub async fn hold_library(&self) -> HeldLibrary<'_> {
        HeldLibrary { packages: self, _changing: self.changing.lock().await }
    }

    /// Makes the packages of a game due.
    pub async fn retry_now(&self, game_id: &str) -> Result<usize, RepoError> {
        let packages = self.of_game(game_id).await?;
        for package in &packages {
            let package = CloudPackage { next_attempt_at: Utc::now(), ..package.clone() };
            self.package_repo.save_attempt(&package).await?;
        }
        Ok(packages.len())
    }

    pub async fn of_game(&self, game_id: &str) -> Result<Vec<CloudPackage>, RepoError> {
        let mut packages = self.package_repo.list().await?;
        packages.retain(|package| package.build.game_id == game_id);
        Ok(packages)
    }

    /// The packages of the connected storage whose time has come.
    pub async fn due(&self, cloud: &CloudConfig, now: DateTime<Utc>) -> Result<Vec<CloudPackage>, RepoError> {
        let Some(prefix) = StorageScope::connected(cloud).uri_prefix() else {
            return Ok(Vec::new());
        };
        let mut packages = self.package_repo.list().await?;
        packages.retain(|package| package.uri_prefix == prefix && package.next_attempt_at <= now);
        Ok(packages)
    }

    async fn find(&self, id: &str) -> Result<Option<CloudPackage>, RepoError> {
        Ok(self.package_repo.list().await?.into_iter().find(|package| package.build.id == id))
    }

    /// Its build is in the library.
    async fn forget(&self, id: &str) {
        if let Err(err) = self.package_repo.remove(id).await {
            // The next attempt finds the build, and only does this
            app_logger::warn("CloudPackages::forget", &format!("{id} is still written down: {err}"));
        }
        self.delete_file(id);
    }

    fn delete_file(&self, id: &str) {
        let folder = self.folder_of(id);
        if let Err(err) = std::fs::remove_dir_all(&folder) {
            if err.kind() != std::io::ErrorKind::NotFound {
                app_logger::warn("CloudPackages::delete_file", &format!("{}: {err}", folder.display()));
            }
        }
        self.held.lock().unwrap().remove(id);
        self.untried.lock().unwrap().remove(id);
    }

    fn hold(&self, package: &CloudPackage) {
        let build = &package.build;
        let hold = || {
            let holder = SpaceHolder::Package { file_name: build.file_name.clone() };
            self.space.hold_existing(holder, DiskPlace::Work, build.size_bytes)
        };
        self.held.lock().unwrap().entry(build.id.clone()).or_insert_with(hold);
    }
}
