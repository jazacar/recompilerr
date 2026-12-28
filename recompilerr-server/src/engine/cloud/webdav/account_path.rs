use std::fmt;

use reqwest::Url;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;

/// A file or folder of the WebDAV account, as the names below its address, without encoding. It can
/// be one of the user, outside the folder of Recompilerr, so this type only allows to read it and to
/// copy from it. See `StoragePath` for what the server can change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountPath(Vec<String>);

impl AccountPath {
    /// Reads a path such as `/Games/My game.zip`. `/` is the account itself.
    pub fn parse(raw: &str) -> Result<Self, CodedError> {
        let names: Vec<String> =
            raw.split('/').filter(|name| !name.is_empty()).map(String::from).collect();
        let is_valid = |name: &String| {
            name != "." && name != ".." && !name.chars().any(char::is_control)
        };
        if !names.iter().all(is_valid) {
            return Err(CodedError::new(
                ErrorCode::InvalidRequest,
                "The path of the WebDAV account is not valid.",
            ));
        }
        Ok(Self(names))
    }

    /// `None` for the account itself.
    pub fn name(&self) -> Option<&str> {
        self.0.last().map(String::as_str)
    }

    /// `None` for the account itself.
    pub fn parent(&self) -> Option<Self> {
        let (_, parents) = self.0.split_last()?;
        Some(Self(parents.to_vec()))
    }

    /// Number of names in the path.
    pub(super) fn depth(&self) -> usize {
        self.0.len()
    }

    pub(super) fn join(&self, names: &[String]) -> Self {
        Self([self.0.as_slice(), names].concat())
    }

    pub(super) fn file_url(&self, base_url: &Url) -> Url {
        self.url(base_url, false)
    }

    /// With the final slash that some servers require, and answer with a redirect without it.
    pub(super) fn folder_url(&self, base_url: &Url) -> Url {
        self.url(base_url, true)
    }

    fn url(&self, base_url: &Url, is_folder: bool) -> Url {
        let mut url = base_url.clone();
        // `WebdavCredentials` only accepts http and https, whose addresses always have a path
        if let Ok(mut names) = url.path_segments_mut() {
            names.pop_if_empty().extend(&self.0);
            if is_folder {
                names.push("");
            }
        }
        url
    }
}

impl fmt::Display for AccountPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "/{}", self.0.join("/"))
    }
}
