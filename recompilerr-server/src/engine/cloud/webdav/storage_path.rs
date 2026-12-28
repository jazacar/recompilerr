use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::cloud::webdav::account_path::AccountPath;

/// Folders whose presence means that the storage has files of Recompilerr.
pub(super) const CONTENT_FOLDERS: [&str; 3] = ["roms", "builds", "downloads"];
const OWN_FOLDER: &str = ".recompilerr";
/// Some file systems accept 255 bytes, and the name can also have the ID of a game and a suffix
const MAX_NAME_LEN: usize = 120;

/// The folder of Recompilerr in the WebDAV account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageRoot(AccountPath);

/// A file or folder inside the folder of Recompilerr, never that folder itself. The client only
/// writes, moves and deletes what has this type. Outside this module, it can only be a file in one of
/// the folders for ROMs, builds and exports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoragePath {
    root: AccountPath,
    names: Vec<String>,
}

impl StorageRoot {
    pub fn new(folder: AccountPath) -> Self {
        Self(folder)
    }

    pub fn account_path(&self) -> &AccountPath {
        &self.0
    }

    /// Reads a path below this folder, as the references of the database have it.
    pub fn resolve(&self, relative: &str) -> Result<StoragePath, CodedError> {
        // Same rules for the names, and it leaves out the empty ones
        let relative = AccountPath::parse(relative)?.to_string();
        let names: Vec<_> = relative.split('/').filter(|name| !name.is_empty()).collect();
        // The other files there, such as the ID of the storage, are never of a game
        let is_content = names.len() > 1 && CONTENT_FOLDERS.contains(&names[0]);
        if !is_content {
            return Err(CodedError::new(
                ErrorCode::InvalidRequest,
                "The path is not of a file that the server keeps in the WebDAV storage.",
            ));
        }
        Ok(self.path(&names))
    }

    pub(super) fn storage_id(&self) -> StoragePath {
        self.path(&[OWN_FOLDER, "storage-id"])
    }

    pub(super) fn roms_folder(&self) -> StoragePath {
        self.path(&["roms"])
    }

    pub(super) fn temporary_folder(&self) -> StoragePath {
        self.path(&[OWN_FOLDER, "tmp"])
    }

    /// A new name each time. It has no extension because Nextcloud reserves some, such as `.part`.
    pub(super) fn new_temporary_file(&self) -> StoragePath {
        self.temporary_folder().child(&Uuid::new_v4().to_string())
    }

    /// Where `file` can be until it is complete: one for each attempt to upload it. A file that is new
    /// each time has new ones too.
    pub(super) fn temporaries_of(&self, file: &StoragePath) -> [StoragePath; 2] {
        let name = hex::encode(Sha256::digest(file.relative()));
        [self.temporary_folder().child(&name), self.temporary_folder().child(&format!("{name}-2"))]
    }

    /// The file of a new ROM, with a name that nobody has used: a deletion that waits for the server
    /// can never be about it, and it never replaces another file.
    pub fn new_rom(&self, game_id: &str, file_name: &str) -> StoragePath {
        let suffix = &Uuid::new_v4().simple().to_string()[..8];
        let name = format!("{}_{}-{suffix}.zip", safe_name(game_id), zip_stem(file_name));
        self.path(&["roms", &name])
    }

    pub fn build(&self, game_id: &str, build_id: &str, file_name: &str) -> StoragePath {
        self.path(&["builds", &safe_name(game_id), &safe_name(build_id), &zip_name(file_name)])
    }

    /// The folder that only this build or this export has, or `None` for any other file.
    pub(super) fn own_folder_of(&self, file: &StoragePath) -> Option<StoragePath> {
        let has_own_folder = matches!((file.names[0].as_str(), file.names.len()), ("builds", 4) | ("downloads", 3));
        self.parent_of(file).filter(|_| has_own_folder)
    }

    /// The file of an export. `export_id` must be a new one.
    pub fn export(&self, export_id: &str, file_name: &str) -> StoragePath {
        self.path(&["downloads", &safe_name(export_id), &zip_name(file_name)])
    }

    /// A new name each time, for the files of a connection test.
    pub(super) fn new_test_folder(&self) -> StoragePath {
        self.path(&[&format!(".recompilerr-test-{}", Uuid::new_v4().simple())])
    }

    /// The folder of a file, or `None` if it is this one.
    pub(super) fn parent_of(&self, file: &StoragePath) -> Option<StoragePath> {
        let (_, folders) = file.names.split_last()?;
        let has_folder = !folders.is_empty();
        has_folder.then(|| StoragePath { root: self.0.clone(), names: folders.to_vec() })
    }

    fn path(&self, names: &[&str]) -> StoragePath {
        StoragePath {
            root: self.0.clone(),
            names: names.iter().map(|name| name.to_string()).collect(),
        }
    }
}

impl StoragePath {
    /// The path below the folder of Recompilerr, such as `roms/game_file.zip`.
    pub fn relative(&self) -> String {
        self.names.join("/")
    }

    pub fn account_path(&self) -> AccountPath {
        self.root.join(&self.names)
    }

    pub(super) fn child(&self, name: &str) -> Self {
        let mut path = self.clone();
        path.names.push(name.to_string());
        path
    }
}

/// A name that every server accepts: without the characters that some file systems reject, and
/// always `.zip`, because some servers reserve other extensions.
fn zip_name(file_name: &str) -> String {
    format!("{}.zip", zip_stem(file_name))
}

fn zip_stem(file_name: &str) -> String {
    safe_name(match file_name.rsplit_once('.') {
        Some((stem, extension)) if extension.eq_ignore_ascii_case("zip") => stem,
        _ => file_name,
    })
}

fn safe_name(raw: &str) -> String {
    let mut name = String::new();
    for c in raw.chars() {
        let c = if c.is_ascii_alphanumeric() || matches!(c, '-' | '.') { c } else { '_' };
        if name.len() < MAX_NAME_LEN && !(c == '_' && name.ends_with('_')) {
            name.push(c);
        }
    }
    // A name of dots is another folder, and one that starts with a dot is hidden
    match name.trim_matches(['.', '_']) {
        "" => "file".to_string(),
        name => name.to_string(),
    }
}
