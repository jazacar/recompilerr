/// What happens to a deleted file on a server with a trash. Google Drive deletes files for good in both
/// cases, and so do the WebDAV servers without a trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashUse {
    /// The trash is the last chance to recover a file of the library.
    Keep,
    /// For a file that never was in the library, such as an upload that failed.
    Skip,
}
