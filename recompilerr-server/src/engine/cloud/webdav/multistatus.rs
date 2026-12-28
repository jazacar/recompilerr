use chrono::{DateTime, Utc};
use percent_encoding::percent_decode_str;
use roxmltree::{Document, Node};

use crate::data::model::coded_error::CodedError;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::remote_entry::RemoteEntry;
use crate::engine::cloud::webdav::webdav_errors::unsupported;

const DAV: &str = "DAV:";

/// An entry of an answer to PROPFIND, with all the names of its address. The path of the entry is
/// empty, because only who made the request knows which part of the address is the account.
pub(super) type ListedEntry = (Vec<String>, RemoteEntry);

/// The space of a folder. A server can leave out any of the two, or answer a negative number:
/// Nextcloud says -3 if there is no limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Quota {
    pub used_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
}

impl Quota {
    /// `None` if there is no limit, or if it is not known.
    pub fn limit_bytes(&self) -> Option<u64> {
        self.used_bytes?.checked_add(self.available_bytes?)
    }
}

/// Reads the answer to a PROPFIND. The entries that the server could not describe are left out.
pub(super) fn parse_multistatus(body: &[u8]) -> Result<Vec<ListedEntry>, CodedError> {
    let document = parse_document(body)?;
    Ok(document.root_element().children().filter_map(entry_of).collect())
}

/// Reads the answer to a PROPFIND that asks for the quota of a single folder.
pub(super) fn parse_quota(body: &[u8]) -> Result<Quota, CodedError> {
    let document = parse_document(body)?;
    let number = |name: &str| {
        let node = document.descendants().find(|node| node.has_tag_name((DAV, name)))?;
        node.text()?.trim().parse().ok()
    };
    Ok(Quota {
        used_bytes: number("quota-used-bytes"),
        available_bytes: number("quota-available-bytes"),
    })
}

fn parse_document(body: &[u8]) -> Result<Document<'_>, CodedError> {
    let invalid =
        || unsupported("PROPFIND", "The WebDAV server gave a list of files that is not valid.");
    let text = std::str::from_utf8(body).map_err(|_| invalid())?;
    // It rejects document types, so an answer cannot make it expand entities or open files
    let document = Document::parse(text).map_err(|_| invalid())?;
    if !document.root_element().has_tag_name((DAV, "multistatus")) {
        return Err(invalid());
    }
    Ok(document)
}

/// Reads a date such as `Mon, 28 Dec 2026 00:50:00 GMT`.
pub(super) fn parse_http_date(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc2822(text.trim()).ok().map(|date| date.to_utc())
}

fn entry_of(response: Node) -> Option<ListedEntry> {
    if !response.has_tag_name((DAV, "response")) {
        return None;
    }
    let names = names_of(text_of(response, "href")?)?;
    // Each group of properties has its own status: the missing ones come with a 404
    let properties = response
        .children()
        .filter(|node| node.has_tag_name((DAV, "propstat")))
        .find(|group| text_of(*group, "status").is_some_and(is_ok))
        .and_then(|group| child(group, "prop"))?;
    let is_folder = child(properties, "resourcetype")
        .is_some_and(|kind| child(kind, "collection").is_some());
    let size_bytes = text_of(properties, "getcontentlength").and_then(|size| size.parse().ok());
    let entry = RemoteEntry {
        path: AccountPath::default(),
        is_folder,
        size_bytes: size_bytes.filter(|_| !is_folder),
        etag: text_of(properties, "getetag").map(String::from),
        modified_at: text_of(properties, "getlastmodified").and_then(parse_http_date),
    };
    Some((names, entry))
}

/// The decoded names of an address, which can be complete or only its path. `None` if a name is one
/// that a path cannot have.
fn names_of(href: &str) -> Option<Vec<String>> {
    let path = match href.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map_or("", |(_, path)| path),
        None => href,
    };
    let names = path.split('/').filter(|name| !name.is_empty());
    let decoded = names.map(|name| percent_decode_str(name).decode_utf8().ok());
    decoded.map(|name| name.filter(|name| !name.contains('/')).map(|name| name.into_owned())).collect()
}

/// Whether a status such as `HTTP/1.1 200 OK` is of properties that exist.
fn is_ok(status: &str) -> bool {
    status.split_whitespace().nth(1) == Some("200")
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|node| node.has_tag_name((DAV, name)))
}

fn text_of<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name)?.text().map(str::trim).filter(|text| !text.is_empty())
}
