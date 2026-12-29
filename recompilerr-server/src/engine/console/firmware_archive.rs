//! A `.zip` with the firmware of a console. Projects unpack it, so nothing in it is trusted: neither
//! its names, nor its links, nor the sizes that it declares.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use zip::ZipArchive;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::builder::staged_files::list_staged_files;
use crate::engine::console::console_adapter::ConsoleAdapter;
use crate::util::limited_reader::{LimitedReader, ReadBudget};

const GIB: u64 = 1024 * 1024 * 1024;
/// Several times the largest firmware
pub const MAX_FIRMWARE_BYTES: u64 = 4 * GIB;
pub const MAX_UNPACKED_BYTES: u64 = 8 * GIB;
pub const MAX_FIRMWARE_ENTRIES: usize = 10_000;
/// Enough for the list of files of that many entries. A larger one could fill the memory.
const MAX_LIST_BYTES: u64 = 8 * 1024 * 1024;
/// Several times what the starts of the files of the largest firmware need
const MAX_STARTS_BYTES: u64 = 32 * 1024 * 1024;
/// The settings screen waits for it
const MAX_STARTS_TIME: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct FirmwareArchive {
    pub size_bytes: u64,
    /// Checksums of the system files, by their size
    system_files: HashMap<u64, HashSet<u32>>,
    pub file_count: usize,
}

fn unsafe_archive(message: impl Into<String>) -> CodedError {
    CodedError::new(ErrorCode::FirmwareUnsafe, message)
}

fn invalid_zip(err: impl std::fmt::Display) -> CodedError {
    CodedError::new(ErrorCode::ZipInvalid, format!("invalid firmware archive: {}", err))
}

fn cannot_read(err: std::io::Error) -> CodedError {
    CodedError::internal(format!("cannot read the firmware archive: {}", err))
}

impl FirmwareArchive {
    /// Reads only the list of files, and checks it.
    pub fn read(path: &Path, adapter: &dyn ConsoleAdapter) -> Result<Self, CodedError> {
        let size_bytes = std::fs::metadata(path).map_err(cannot_read)?.len();
        let archive = open_list(path, list_budget()).map_err(invalid_zip)?;
        if archive.len() > MAX_FIRMWARE_ENTRIES || archive.has_duplicate_names() {
            return Err(unsafe_archive(format!(
                "the firmware archive has repeated names or more than {} files",
                MAX_FIRMWARE_ENTRIES
            )));
        }

        let mut unpacked_bytes = 0u64;
        let mut found = Self { size_bytes, system_files: HashMap::new(), file_count: 0 };
        for i in 0..archive.len() {
            let entry = archive.by_index_data(i).map_err(invalid_zip)?;
            let name = entry.name().map_err(invalid_zip)?;
            if entry.encrypted() {
                return Err(CodedError::new(
                    ErrorCode::FirmwareEncrypted,
                    "the firmware archive has a password: upload it without one",
                ));
            }
            // Other special files too, such as devices
            let is_special =
                entry.unix_mode().is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o100000 | 0o040000));
            if entry.is_symlink() || is_special || !is_safe_name(&name) {
                return Err(unsafe_archive(
                    "the firmware archive has links or names that lead outside of its folder",
                ));
            }
            unpacked_bytes = unpacked_bytes.saturating_add(entry.size());
            if !entry.is_dir() && entry.size() > 0 && adapter.is_firmware_file(&name) {
                found.system_files.entry(entry.size()).or_default().insert(entry.crc32());
                found.file_count += 1;
            }
        }
        if unpacked_bytes > MAX_UNPACKED_BYTES {
            return Err(too_big_unpacked());
        }
        if found.file_count == 0 {
            let message = format!("there are no {} system files in the archive", adapter.name());
            return Err(CodedError::new(ErrorCode::FirmwareInvalid, message)
                .with("console", adapter.name()));
        }
        Ok(found)
    }

    /// `read`, and also unpacks everything without storing it: it finds damaged files, and the ones
    /// that are larger than they say.
    pub fn verify(path: &Path, adapter: &dyn ConsoleAdapter) -> Result<Self, CodedError> {
        let found = Self::read(path, adapter)?;
        let mut archive =
            ZipArchive::new(File::open(path).map_err(cannot_read)?).map_err(invalid_zip)?;
        let mut left = MAX_UNPACKED_BYTES;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(invalid_zip)?;
            let declared = entry.size();
            let mut content = Read::by_ref(&mut entry).take(left.min(declared) + 1);
            let read = std::io::copy(&mut content, &mut std::io::sink()).map_err(invalid_zip)?;
            if read > left {
                return Err(too_big_unpacked());
            }
            if read != declared {
                return Err(invalid_zip("a file does not have the size that it says"));
            }
            left -= read;
        }
        Ok(found)
    }

    /// The name of a file in the output of a build that is the archive or one of its system files,
    /// as they are. What a project extracts from them is different.
    pub fn find_raw_copy(&self, staged_dir: &Path) -> Result<Option<String>, String> {
        for staged in list_staged_files(staged_dir)?.files {
            let mut file = staged.open()?;
            let error = |e| format!("failed to read staged file {:?}: {}", staged.name, e);
            let size = file.metadata().map_err(error)?.len();
            let is_copy = if size == self.size_bytes {
                let mut magic = [0u8; 4];
                file.read_exact(&mut magic).map_err(error)?;
                &magic == b"PK\x03\x04"
            } else if let Some(checksums) = self.system_files.get(&size) {
                checksums.contains(&crc32(&mut file).map_err(error)?)
            } else {
                false
            };
            if is_copy {
                return Ok(Some(staged.name));
            }
        }
        Ok(None)
    }
}

fn too_big_unpacked() -> CodedError {
    unsafe_archive(format!(
        "the firmware archive has more than {} GiB when it is unpacked",
        MAX_UNPACKED_BYTES / GIB
    ))
}

fn is_safe_name(name: &str) -> bool {
    !name.starts_with('/')
        && !name.contains(|c: char| c.is_control() || matches!(c, '\\' | ':'))
        && name.split('/').all(|part| part != "..")
}

fn crc32(file: &mut File) -> std::io::Result<u32> {
    let mut hasher = crc32fast::Hasher::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hasher.finalize()),
            read => hasher.update(&buffer[..read]),
        }
    }
}

fn list_budget() -> ReadBudget {
    Rc::new(Cell::new(MAX_LIST_BYTES))
}

/// Opens an archive without reading more than the list of files of a normal one.
fn open_list(path: &Path, budget: ReadBudget) -> Result<ZipArchive<LimitedReader<File>>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    ZipArchive::new(LimitedReader::new(file, budget)).map_err(|e| e.to_string())
}

/// Whether a file is an archive with files that `is_wanted` accepts by their name.
pub fn is_archive_with(path: &Path, is_wanted: impl Fn(&str) -> bool) -> bool {
    open_list(path, list_budget()).is_ok_and(|archive| {
        let mut names = archive.file_names();
        names.any(|name| name.is_ok_and(|name| is_wanted(&name)))
    })
}

/// Gives the first `N` bytes of each file that `is_wanted` accepts by its path, and `None` for one that
/// cannot be read. After too many bytes or too much time it gives a last `None`.
pub fn read_file_starts<const N: usize>(
    path: &Path,
    is_wanted: impl Fn(&str) -> bool,
    mut each: impl FnMut(Option<&[u8; N]>),
) {
    let deadline = Instant::now() + MAX_STARTS_TIME;
    let budget = list_budget();
    let Ok(mut archive) = open_list(path, Rc::clone(&budget)) else {
        return each(None);
    };
    budget.set(MAX_STARTS_BYTES);
    for i in 0..archive.len() {
        if budget.get() == 0 || Instant::now() >= deadline {
            return each(None);
        }
        let is_file = archive.by_index_data(i).is_ok_and(|entry| {
            entry.size() > 0 && !entry.is_dir() && entry.name().is_ok_and(|name| is_wanted(&name))
        });
        if is_file {
            let mut start = [0; N];
            let read = archive.by_index(i).is_ok_and(|mut e| e.read_exact(&mut start).is_ok());
            each(read.then_some(&start));
        }
    }
}
