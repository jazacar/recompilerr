use reqwest::Url;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::util::secret::Secret;

/// A WebDAV account and the address of its files.
#[derive(Debug, Clone)]
pub struct WebdavCredentials {
    url: Url,
    username: String,
    password: Secret,
    /// PEM text of a certificate authority that the server trusts for this account, besides the
    /// public ones
    ca_certificate: Option<String>,
}

impl WebdavCredentials {
    /// The errors never repeat the address, because it could have a password in it.
    pub fn new(
        url: &str,
        username: &str,
        password: Secret,
        ca_certificate: Option<String>,
    ) -> Result<Self, CodedError> {
        let invalid = |message: &str| CodedError::new(ErrorCode::CloudUrlInvalid, message);
        let url = Url::parse(url.trim())
            .map_err(|_| invalid("The address of the WebDAV server is not a valid URL."))?;
        if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
            return Err(invalid("The address of the WebDAV server must start with https:// or http://."));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(invalid(
                "Write the user and the password in their own fields, not in the address of the WebDAV server.",
            ));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(invalid("The address of the WebDAV server cannot have a \"?\" or a \"#\"."));
        }
        Ok(Self { url, username: username.to_string(), password, ca_certificate })
    }

    pub fn url(&self) -> &Url {
        &self.url
    }

    pub fn username(&self) -> &str {
        &self.username
    }

    pub fn password(&self) -> &Secret {
        &self.password
    }

    pub fn ca_certificate(&self) -> Option<&str> {
        self.ca_certificate.as_deref()
    }
}
