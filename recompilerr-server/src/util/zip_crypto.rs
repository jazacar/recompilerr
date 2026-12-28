use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;
use std::rc::Rc;

use zip::read::ZipFile;
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipArchive, ZipWriter};

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::util::file_progress::FileProgress;
use crate::util::limited_reader::LimitedReader;
use crate::util::nup_header;

const NUP_EXTENSION: &str = ".nup";
/// The `.nup` files of an archive whose headers are read
const MAX_NUP_HEADERS: usize = 16;
/// What all those headers can take from the archive. Each one is at most 129 KiB if it is not compressed.
const MAX_NUP_READ_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ZipInspectSummary {
    pub entry_count: usize,
    pub total_uncompressed_bytes: u64,
    pub encrypted: bool,
    pub entry_names: Vec<String>,
    /// The title IDs in the headers of its `.nup` files, not in their names. See `read_nup_title_ids`.
    pub nup_title_ids: Vec<String>,
}

fn invalid_zip(message: String) -> CodedError {
    CodedError::new(ErrorCode::ZipInvalid, message)
}

fn password_required() -> CodedError {
    CodedError::new(
        ErrorCode::ZipPasswordRequired,
        "The .zip file is password-protected. Configure the ZIP password in Settings → Storage.",
    )
}

fn cannot_decrypt(message: &str) -> CodedError {
    CodedError::new(ErrorCode::ZipPasswordIncorrect, message)
}

fn entry_name<R: Read>(entry: &ZipFile<'_, R>) -> Result<String, CodedError> {
    entry
        .name()
        .map(|name| name.into_owned())
        .map_err(|e| invalid_zip(format!("invalid zip entry name: {}", e)))
}

/// Inspects a `.zip` archive supporting both plain and password-encrypted archives
/// (both WinZip AES-256 and legacy ZipCrypto). When encrypted, validates that `password`
/// actually decrypts the first file entry.
pub fn inspect_zip_archive(
    zip_path: &Path,
    password: Option<&str>,
) -> Result<ZipInspectSummary, CodedError> {
    let file = File::open(zip_path)
        .map_err(|e| CodedError::internal(format!("unable to open zip archive {:?}: {}", zip_path, e)))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| invalid_zip(format!("invalid .zip archive: {}", e)))?;

    if archive.is_empty() {
        return Err(CodedError::new(ErrorCode::ZipEmpty, "uploaded .zip archive is empty"));
    }

    let mut total_uncompressed = 0u64;
    let mut encrypted = false;
    let mut validated_decrypt = false;
    let mut entry_names = Vec::with_capacity(archive.len());

    for i in 0..archive.len() {
        let plain_meta = match archive.by_index(i) {
            Ok(entry) => Some((entry_name(&entry)?, entry.size())),
            Err(ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED)) => {
                None
            }
            Err(e) => return Err(invalid_zip(format!("corrupt zip entry #{}: {}", i, e))),
        };

        let (name, size) = if let Some(m) = plain_meta {
            m
        } else {
            encrypted = true;
            let pw =
                password.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(password_required)?;
            let mut entry = archive.by_index_decrypt(i, pw.as_bytes()).map_err(|_| {
                cannot_decrypt(
                    "Incorrect ZIP password for the encrypted file. Check the password in Settings → Storage.",
                )
            })?;
            let name = entry_name(&entry)?;
            let size = entry.size();
            let is_dir = entry.is_dir();
            if !is_dir && !validated_decrypt {
                let mut probe = [0u8; 256];
                let _ = entry.read(&mut probe).map_err(|_| {
                    cannot_decrypt("Incorrect ZIP password or corrupted encrypted file.")
                })?;
                validated_decrypt = true;
            }
            (name, size)
        };

        total_uncompressed = total_uncompressed.saturating_add(size);
        entry_names.push(name);
    }

    Ok(ZipInspectSummary {
        entry_count: archive.len(),
        total_uncompressed_bytes: total_uncompressed,
        encrypted,
        nup_title_ids: File::open(zip_path)
            .map(|file| read_nup_title_ids(file, &entry_names, password))
            .unwrap_or_default(),
        entry_names,
    })
}

/// Like `inspect_zip_archive`, but it only reads the list of files at the end of the archive and, if
/// it is encrypted, the start of one file. For an archive where each read is a request to a server.
/// It does not find damage in the files themselves, and leaves `nup_title_ids` empty.
pub fn inspect_zip_directory<R: Read + Seek>(
    reader: R,
    password: Option<&str>,
) -> Result<ZipInspectSummary, CodedError> {
    let mut archive =
        ZipArchive::new(reader).map_err(|e| invalid_zip(format!("invalid .zip archive: {}", e)))?;
    if archive.is_empty() {
        return Err(CodedError::new(ErrorCode::ZipEmpty, "the .zip archive is empty"));
    }

    let mut total_uncompressed = 0u64;
    let mut encrypted_file = None;
    let mut encrypted = false;
    let mut entry_names = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive
            .by_index_data(i)
            .map_err(|e| invalid_zip(format!("corrupt zip entry #{}: {}", i, e)))?;
        let name = entry
            .name()
            .map_err(|e| invalid_zip(format!("invalid zip entry name: {}", e)))?
            .into_owned();
        if entry.encrypted() {
            encrypted = true;
            if encrypted_file.is_none() && !entry.is_dir() {
                encrypted_file = Some(i);
            }
        }
        total_uncompressed = total_uncompressed.saturating_add(entry.size());
        entry_names.push(name);
    }

    if encrypted {
        let password = password.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(password_required)?;
        if let Some(i) = encrypted_file {
            let incorrect =
                || cannot_decrypt("Incorrect ZIP password or corrupted encrypted file.");
            let mut entry =
                archive.by_index_decrypt(i, password.as_bytes()).map_err(|_| incorrect())?;
            let mut probe = [0u8; 256];
            entry.read(&mut probe).map_err(|_| incorrect())?;
        }
    }

    Ok(ZipInspectSummary {
        entry_count: archive.len(),
        total_uncompressed_bytes: total_uncompressed,
        encrypted,
        entry_names,
        nup_title_ids: Vec::new(),
    })
}

/// The title IDs in the headers of the `.nup` files of an archive, whose names are `entry_names`. It
/// only reads the start of those files. A header that cannot be read has no IDs, and is not an error.
pub fn read_nup_title_ids<R: Read + Seek>(
    reader: R,
    entry_names: &[String],
    password: Option<&str>,
) -> Vec<String> {
    let is_nup = |name: &str| {
        let start = name.len().saturating_sub(NUP_EXTENSION.len());
        name.get(start..).is_some_and(|end| end.eq_ignore_ascii_case(NUP_EXTENSION))
    };
    let nups = entry_names.iter().enumerate().filter(|(_, name)| is_nup(name)).map(|(i, _)| i);
    let nups: Vec<usize> = nups.take(MAX_NUP_HEADERS).collect();
    if nups.is_empty() {
        return Vec::new();
    }
    // The list of files was read before, so it has no limit
    let budget = Rc::new(Cell::new(u64::MAX));
    let Ok(mut archive) = ZipArchive::new(LimitedReader::new(reader, Rc::clone(&budget))) else {
        return Vec::new();
    };
    budget.set(MAX_NUP_READ_BYTES);
    let password = password.map(str::trim).unwrap_or_default();
    let mut title_ids = BTreeSet::new();
    for i in nups {
        let is_encrypted = archive.by_index_data(i).is_ok_and(|entry| entry.encrypted());
        let entry = if is_encrypted {
            archive.by_index_decrypt(i, password.as_bytes())
        } else {
            archive.by_index(i)
        };
        let Ok(entry) = entry else { continue };
        let size = entry.size();
        title_ids.extend(nup_header::read_title_ids(entry, size).unwrap_or_default());
    }
    title_ids.into_iter().map(|id| format!("{id:016X}")).collect()
}

/// Checks whether a `.zip` archive contains any password-protected entries.
pub fn is_zip_encrypted(zip_path: &Path) -> Result<bool, CodedError> {
    let file = File::open(zip_path)
        .map_err(|e| CodedError::internal(format!("unable to open zip archive {:?}: {}", zip_path, e)))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| invalid_zip(format!("invalid .zip archive: {}", e)))?;

    for i in 0..archive.len() {
        match archive.by_index(i) {
            Ok(_) => {}
            Err(ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED)) => {
                return Ok(true);
            }
            Err(e) => return Err(invalid_zip(format!("corrupt zip entry #{}: {}", i, e))),
        }
    }
    Ok(false)
}

/// Ensures `dst_zip` is a password-protected AES-256 `.zip` archive containing all entries of
/// `src_zip`. If `src_zip` is already encrypted and decrypts cleanly with `dst_password`, copies
/// it directly without expensive re-compression.
pub fn encrypt_zip_aes256_streaming(
    src_zip: &Path,
    dst_zip: &Path,
    src_password: Option<&str>,
    dst_password: &str,
) -> Result<(), CodedError> {
    let dst_pw = dst_password.trim();
    if dst_pw.is_empty() {
        return Err(CodedError::new(
            ErrorCode::CloudZipPasswordMissing,
            "You must set a ZIP password in Settings → Storage before uploading files to the cloud.",
        ));
    }

    // Fast path: already encrypted and verified with the target password -> copy directly
    if is_zip_encrypted(src_zip)? && inspect_zip_archive(src_zip, Some(dst_pw)).is_ok() {
        if src_zip != dst_zip {
            if let Some(parent) = dst_zip.parent() {
                std::fs::create_dir_all(parent).map_err(|e| CodedError::internal(e.to_string()))?;
            }
            std::fs::copy(src_zip, dst_zip)
                .map_err(|e| CodedError::internal(format!("failed copying encrypted zip: {}", e)))?;
        }
        return Ok(());
    }

    if let Some(parent) = dst_zip.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CodedError::internal(e.to_string()))?;
    }

    let in_file = File::open(src_zip)
        .map_err(|e| CodedError::internal(format!("unable to open source zip {:?}: {}", src_zip, e)))?;
    let mut in_archive =
        ZipArchive::new(in_file).map_err(|e| invalid_zip(format!("invalid source zip: {}", e)))?;

    let out_file = File::create(dst_zip)
        .map_err(|e| CodedError::internal(format!("unable to create encrypted zip {:?}: {}", dst_zip, e)))?;
    let mut out_zip = ZipWriter::new(out_file);

    let enc_opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .with_aes_encryption(AesMode::Aes256, dst_pw)
        .large_file(true);

    let read_pw = src_password
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(dst_pw);

    for i in 0..in_archive.len() {
        let needs_decrypt = match in_archive.by_index(i) {
            Ok(_) => false,
            Err(ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED)) => {
                true
            }
            Err(e) => return Err(invalid_zip(format!("zip read error on entry #{}: {}", i, e))),
        };

        let mut entry = if needs_decrypt {
            in_archive
                .by_index_decrypt(i, read_pw.as_bytes())
                .map_err(|_| {
                    cannot_decrypt("Incorrect ZIP password while decrypting the source file.")
                })?
        } else {
            in_archive
                .by_index(i)
                .map_err(|e| invalid_zip(format!("zip read error on entry #{}: {}", i, e)))?
        };

        let name = entry_name(&entry)?;
        if entry.is_dir() {
            out_zip
                .add_directory(&name, enc_opts)
                .map_err(|e| CodedError::internal(format!("zip add_directory error: {}", e)))?;
        } else {
            out_zip
                .start_file(&name, enc_opts)
                .map_err(|e| CodedError::internal(format!("zip start_file error: {}", e)))?;
            std::io::copy(&mut entry, &mut out_zip)
                .map_err(|e| {
                    let message = format!("zip stream encrypt copy error: {}", e);
                    // Without a system error, what is wrong is the data of the entry
                    if e.raw_os_error().is_some() {
                        CodedError::internal(message)
                    } else {
                        invalid_zip(message)
                    }
                })?;
        }
    }

    out_zip
        .finish()
        .map_err(|e| CodedError::internal(format!("failed finalizing AES-256 zip: {}", e)))?;
    Ok(())
}

/// Decrypts an encrypted `.zip` archive into a temporary plain `.zip` (streaming, constant RAM)
/// so external build tools (`unzip`, OpenCode scripts) can consume it during compilation.
pub fn decrypt_zip_to_plain_streaming(
    src_zip: &Path,
    dst_zip: &Path,
    password: &str,
    progress: &FileProgress,
) -> Result<(), String> {
    let pw = password.trim();
    if pw.is_empty() {
        return Err(
            "The ZIP password from Settings is required to decrypt this ROM during the build."
                .to_string(),
        );
    }

    if let Some(parent) = dst_zip.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let in_file = File::open(src_zip)
        .map_err(|e| format!("unable to open encrypted zip {:?}: {}", src_zip, e))?;
    let mut in_archive =
        ZipArchive::new(in_file).map_err(|e| format!("invalid encrypted zip: {}", e))?;

    let out_file = File::create(dst_zip)
        .map_err(|e| format!("unable to create temporary plain zip {:?}: {}", dst_zip, e))?;
    let mut out_zip = ZipWriter::new(out_file);

    let plain_opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);

    for i in 0..in_archive.len() {
        let needs_decrypt = match in_archive.by_index(i) {
            Ok(_) => false,
            Err(ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED)) => {
                true
            }
            Err(e) => return Err(format!("zip decrypt read error on entry #{}: {}", i, e)),
        };

        let mut entry = if needs_decrypt {
            in_archive.by_index_decrypt(i, pw.as_bytes()).map_err(|_| {
                "Incorrect ZIP password while decrypting the ROM for the build.".to_string()
            })?
        } else {
            in_archive
                .by_index(i)
                .map_err(|e| format!("zip decrypt read error on entry #{}: {}", i, e))?
        };

        let name = entry_name(&entry)?;
        if entry.is_dir() {
            out_zip
                .add_directory(&name, plain_opts)
                .map_err(|e| format!("zip add_directory error: {}", e))?;
        } else {
            out_zip
                .start_file(&name, plain_opts)
                .map_err(|e| format!("zip start_file error: {}", e))?;
            progress
                .copy(&mut entry, &mut out_zip, dst_zip)
                .map_err(|e| format!("zip stream decrypt copy error: {}", e))?;
        }
    }

    out_zip
        .finish()
        .map_err(|e| format!("failed finalizing decrypted temp zip: {}", e))?;
    Ok(())
}
