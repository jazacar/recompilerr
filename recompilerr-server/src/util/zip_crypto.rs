use std::fs::File;
use std::io::Read;
use std::path::Path;

use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Clone)]
pub struct ZipInspectSummary {
    pub entry_count: usize,
    pub total_uncompressed_bytes: u64,
    pub encrypted: bool,
    pub entry_names: Vec<String>,
}

/// Inspects a `.zip` archive supporting both plain and password-encrypted archives
/// (both WinZip AES-256 and legacy ZipCrypto). When encrypted, validates that `password`
/// actually decrypts the first file entry.
pub fn inspect_zip_archive(
    zip_path: &Path,
    password: Option<&str>,
) -> Result<ZipInspectSummary, String> {
    let file = File::open(zip_path)
        .map_err(|e| format!("unable to open zip archive {:?}: {}", zip_path, e))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("invalid .zip archive: {}", e))?;

    if archive.is_empty() {
        return Err("uploaded .zip archive is empty".to_string());
    }

    let mut total_uncompressed = 0u64;
    let mut encrypted = false;
    let mut validated_decrypt = false;
    let mut entry_names = Vec::with_capacity(archive.len());

    for i in 0..archive.len() {
        let plain_meta = match archive.by_index(i) {
            Ok(entry) => Some((entry.name().to_string(), entry.size())),
            Err(ZipError::UnsupportedArchive(msg))
                if msg.to_ascii_lowercase().contains("password") =>
            {
                None
            }
            Err(e) => return Err(format!("corrupt zip entry #{}: {}", i, e)),
        };

        let (name, size) = if let Some(m) = plain_meta {
            m
        } else {
            encrypted = true;
            let pw = password.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
                "El archivo .zip está protegido con contraseña. Configura la contraseña ZIP en Ajustes → Nube y Drive."
                    .to_string()
            })?;
            let mut entry = archive.by_index_decrypt(i, pw.as_bytes()).map_err(|_| {
                "Contraseña ZIP incorrecta para abrir el archivo cifrado. Verifica la contraseña en Ajustes → Nube y Drive."
                    .to_string()
            })?;
            let name = entry.name().to_string();
            let size = entry.size();
            let is_dir = entry.is_dir();
            if !is_dir && !validated_decrypt {
                let mut probe = [0u8; 256];
                let _ = entry.read(&mut probe).map_err(|_| {
                    "Contraseña ZIP incorrecta o archivo cifrado corrupto.".to_string()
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
        entry_names,
    })
}

/// Checks whether a `.zip` archive contains any password-protected entries.
pub fn is_zip_encrypted(zip_path: &Path) -> Result<bool, String> {
    let file = File::open(zip_path)
        .map_err(|e| format!("unable to open zip archive {:?}: {}", zip_path, e))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("invalid .zip archive: {}", e))?;

    for i in 0..archive.len() {
        match archive.by_index(i) {
            Ok(_) => {}
            Err(ZipError::UnsupportedArchive(msg))
                if msg.to_ascii_lowercase().contains("password") =>
            {
                return Ok(true);
            }
            Err(e) => return Err(format!("corrupt zip entry #{}: {}", i, e)),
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
) -> Result<(), String> {
    let dst_pw = dst_password.trim();
    if dst_pw.is_empty() {
        return Err(
            "Debes definir una contraseña ZIP en Ajustes → Nube y Drive antes de subir archivos a la nube."
                .to_string(),
        );
    }

    // Fast path: already encrypted and verified with the target password -> copy directly
    if is_zip_encrypted(src_zip)? && inspect_zip_archive(src_zip, Some(dst_pw)).is_ok() {
        if src_zip != dst_zip {
            if let Some(parent) = dst_zip.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::copy(src_zip, dst_zip)
                .map_err(|e| format!("failed copying encrypted zip: {}", e))?;
        }
        return Ok(());
    }

    if let Some(parent) = dst_zip.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let in_file = File::open(src_zip)
        .map_err(|e| format!("unable to open source zip {:?}: {}", src_zip, e))?;
    let mut in_archive =
        ZipArchive::new(in_file).map_err(|e| format!("invalid source zip: {}", e))?;

    let out_file = File::create(dst_zip)
        .map_err(|e| format!("unable to create encrypted zip {:?}: {}", dst_zip, e))?;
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
            Err(ZipError::UnsupportedArchive(msg))
                if msg.to_ascii_lowercase().contains("password") =>
            {
                true
            }
            Err(e) => return Err(format!("zip read error on entry #{}: {}", i, e)),
        };

        let mut entry = if needs_decrypt {
            in_archive
                .by_index_decrypt(i, read_pw.as_bytes())
                .map_err(|_| {
                    "Contraseña ZIP incorrecta al descifrar el archivo de origen.".to_string()
                })?
        } else {
            in_archive
                .by_index(i)
                .map_err(|e| format!("zip read error on entry #{}: {}", i, e))?
        };

        let name = entry.name().to_string();
        if entry.is_dir() {
            out_zip
                .add_directory(&name, enc_opts)
                .map_err(|e| format!("zip add_directory error: {}", e))?;
        } else {
            out_zip
                .start_file(&name, enc_opts)
                .map_err(|e| format!("zip start_file error: {}", e))?;
            std::io::copy(&mut entry, &mut out_zip)
                .map_err(|e| format!("zip stream encrypt copy error: {}", e))?;
        }
    }

    out_zip
        .finish()
        .map_err(|e| format!("failed finalizing AES-256 zip: {}", e))?;
    Ok(())
}

/// Decrypts an encrypted `.zip` archive into a temporary plain `.zip` (streaming, constant RAM)
/// so external build tools (`unzip`, OpenCode scripts) can consume it during compilation.
pub fn decrypt_zip_to_plain_streaming(
    src_zip: &Path,
    dst_zip: &Path,
    password: &str,
) -> Result<(), String> {
    let pw = password.trim();
    if pw.is_empty() {
        return Err(
            "Se requiere la contraseña ZIP de Ajustes para descifrar esta ROM durante la compilación."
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
            Err(ZipError::UnsupportedArchive(msg))
                if msg.to_ascii_lowercase().contains("password") =>
            {
                true
            }
            Err(e) => return Err(format!("zip decrypt read error on entry #{}: {}", i, e)),
        };

        let mut entry = if needs_decrypt {
            in_archive.by_index_decrypt(i, pw.as_bytes()).map_err(|_| {
                "Contraseña ZIP incorrecta al descifrar la ROM para compilar.".to_string()
            })?
        } else {
            in_archive
                .by_index(i)
                .map_err(|e| format!("zip decrypt read error on entry #{}: {}", i, e))?
        };

        let name = entry.name().to_string();
        if entry.is_dir() {
            out_zip
                .add_directory(&name, plain_opts)
                .map_err(|e| format!("zip add_directory error: {}", e))?;
        } else {
            out_zip
                .start_file(&name, plain_opts)
                .map_err(|e| format!("zip start_file error: {}", e))?;
            std::io::copy(&mut entry, &mut out_zip)
                .map_err(|e| format!("zip stream decrypt copy error: {}", e))?;
        }
    }

    out_zip
        .finish()
        .map_err(|e| format!("failed finalizing decrypted temp zip: {}", e))?;
    Ok(())
}
