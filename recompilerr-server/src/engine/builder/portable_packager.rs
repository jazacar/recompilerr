use std::fs::File;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use chrono::Utc;
use uuid::Uuid;
use zip::write::{FileOptions, SimpleFileOptions};
use zip::{AesMode, CompressionMethod, ZipWriter};

use crate::data::model::game::Game;
use crate::data::model::target_os::TargetOs;
use crate::util::app_logger;
use crate::util::file_storage::sha256_file;

const PORTABLE_SAVES_DIR_NAME: &str = "recompilerr-saves";

#[derive(Debug, Clone)]
pub struct PackagedArtifact {
    /// Readable name offered to the user. Builds of the same commit share it.
    pub file_name: String,
    /// Location on disk, unique to each build.
    pub file_path: PathBuf,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Removes an unfinished archive on any early return. After the final rename there is nothing left
/// at this path, so dropping it is harmless.
struct PartialArchive(PathBuf);

impl Drop for PartialArchive {
    fn drop(&mut self) {
        match std::fs::remove_file(&self.0) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => app_logger::warn(
                "PartialArchive::drop",
                &format!("failed to remove {:?}: {}", self.0, e),
            ),
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn package_portable_zip(
    game_id: &str,
    game_title: &str,
    title_id: &str,
    version: &str,
    commit_hash: &str,
    target_os: TargetOs,
    staged_dir: Option<&Path>,
    builds_dir: &Path,
    allow_stub_fallback: bool,
    zip_password: Option<&str>,
) -> Result<PackagedArtifact, String> {
    let game_builds_dir = builds_dir.join(game_id);
    std::fs::create_dir_all(&game_builds_dir)
        .map_err(|e| format!("failed to create builds dir {:?}: {}", game_builds_dir, e))?;

    let slug = Game::slugify(game_title);
    let safe_commit: String = commit_hash
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(10)
        .collect();
    let commit_part = if safe_commit.is_empty() {
        "build".to_string()
    } else {
        safe_commit
    };

    let base_name = format!(
        "{}-Portable-{}-{}",
        slug,
        target_os.short_label(),
        commit_part
    );
    let file_name = format!("{}.zip", base_name);
    let file_path = game_builds_dir.join(format!("{}-{}.zip", base_name, Uuid::new_v4().simple()));

    // Declared before the writer so the file handle is closed before the guard removes the file.
    let partial = PartialArchive(file_path.with_extension("zip.part"));
    let file = File::create(&partial.0)
        .map_err(|e| format!("failed to create archive {:?}: {}", partial.0, e))?;
    let mut zip = ZipWriter::new(file);
    let mut options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    if let Some(pw) = zip_password.map(str::trim).filter(|s| !s.is_empty()) {
        options = options.with_aes_encryption(AesMode::Aes256, pw);
    }

    let mut wrote_from_staged = false;
    if let Some(dir) = staged_dir {
        if dir.exists() && dir.is_dir() {
            wrote_from_staged = write_dir_recursive(&mut zip, dir, dir, options)?;
        }
    }

    if !wrote_from_staged {
        if !allow_stub_fallback {
            return Err(
                "Build finished without producing any files in the portable output directory."
                    .to_string(),
            );
        }

        let exe_name = match target_os {
            TargetOs::Windows => format!("{}.exe", slug),
            TargetOs::Linux => format!("{}.sh", slug),
            TargetOs::Steamdeck => format!("{}-SteamDeck.sh", slug),
            TargetOs::Macos => format!("{}.command", slug),
        };

        let launcher_payload = match target_os {
            TargetOs::Windows => format!(
                "MZ-RECOMPILERR-PORTABLE-PACKAGE\r\nTitle: {}\r\nTitleID: {}\r\nVersion: {}\r\nCommit: {}\r\nTarget: Windows x64 Portable\r\n",
                game_title, title_id, version, commit_hash
            ),
            TargetOs::Steamdeck => format!(
                "#!/usr/bin/env bash\nset -euo pipefail\nSCRIPT_DIR=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\nmkdir -p \"$SCRIPT_DIR/recompilerr-saves/shaders\"\nexport XDG_DATA_HOME=\"$SCRIPT_DIR/recompilerr-saves\"\nexport XDG_CONFIG_HOME=\"$SCRIPT_DIR/recompilerr-saves\"\nexport XDG_CACHE_HOME=\"$SCRIPT_DIR/recompilerr-saves/shaders\"\necho \"Recompilerr Steam Deck Portable Build (Zen 2): {} ({}) [{} @ {}]\"\n",
                game_title, title_id, version, commit_hash
            ),
            TargetOs::Linux => format!(
                "#!/usr/bin/env bash\nset -euo pipefail\nSCRIPT_DIR=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\nmkdir -p \"$SCRIPT_DIR/recompilerr-saves\"\nexport XDG_DATA_HOME=\"$SCRIPT_DIR/recompilerr-saves\"\nexport XDG_CONFIG_HOME=\"$SCRIPT_DIR/recompilerr-saves\"\necho \"Recompilerr Linux x86_64 Portable Build: {} ({}) [{} @ {}]\"\n",
                game_title, title_id, version, commit_hash
            ),
            TargetOs::Macos => format!(
                "#!/usr/bin/env sh\necho \"Recompilerr Portable Build: {} ({}) [{} @ {}]\"\n",
                game_title, title_id, version, commit_hash
            ),
        };

        let launcher_opts = if target_os != TargetOs::Windows {
            options.unix_permissions(0o755)
        } else {
            options
        };

        zip.start_file(&exe_name, launcher_opts)
            .map_err(|e| format!("zip entry error: {}", e))?;
        zip.write_all(launcher_payload.as_bytes())
            .map_err(|e| format!("zip write error: {}", e))?;

        let readme = format!(
            "Recompilerr Portable Build\n\
             ==========================\n\
             Game: {}\n\
             TitleID: {}\n\
             Version: {}\n\
             Commit: {}\n\
             Target OS: {}\n\
             Built At (UTC): {}\n\n\
             Quick Start:\n\
             1. Extract all files from this .zip archive.\n\
             2. Launch {} directly. No installation required.\n\
             3. Saved games live in ./recompilerr-saves/ (safe when extracting updates on top).\n",
            game_title,
            title_id,
            version,
            commit_hash,
            target_os.as_str(),
            Utc::now().to_rfc3339(),
            exe_name
        );

        zip.start_file("README.txt", options)
            .map_err(|e| format!("zip entry error: {}", e))?;
        zip.write_all(readme.as_bytes())
            .map_err(|e| format!("zip write error: {}", e))?;

        let manifest = serde_json::json!({
            "generator": "recompilerr-server",
            "game_id": game_id,
            "title": game_title,
            "title_id": title_id,
            "version": version,
            "commit_hash": commit_hash,
            "target_os": target_os.as_str(),
            "portable": true,
            "executable": exe_name,
            "built_at": Utc::now().to_rfc3339(),
        });
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| format!("serialize manifest: {}", e))?;

        zip.start_file("recompilerr-manifest.json", options)
            .map_err(|e| format!("zip entry error: {}", e))?;
        zip.write_all(&manifest_bytes)
            .map_err(|e| format!("zip write error: {}", e))?;
    }

    let file = zip.finish().map_err(|e| format!("zip finish error: {}", e))?;
    file.sync_all()
        .map_err(|e| format!("failed to flush archive {:?}: {}", partial.0, e))?;
    drop(file);

    let meta = std::fs::metadata(&partial.0)
        .map_err(|e| format!("failed to stat {:?}: {}", partial.0, e))?;
    let sha256 = sha256_file(&partial.0)?;
    std::fs::rename(&partial.0, &file_path)
        .map_err(|e| format!("failed to move archive to {:?}: {}", file_path, e))?;

    Ok(PackagedArtifact {
        file_name,
        file_path,
        size_bytes: meta.len(),
        sha256,
    })
}

fn write_dir_recursive<'a>(
    zip: &mut ZipWriter<File>,
    root: &Path,
    current: &Path,
    options: FileOptions<'a, 'a, ()>,
) -> Result<bool, String> {
    let mut wrote_any = false;
    let entries = std::fs::read_dir(current)
        .map_err(|e| format!("failed to read staged dir {:?}: {}", current, e))?;

    for entry in entries.flatten() {
        let path = entry.path();
        if entry
            .file_name()
            .to_str()
            .map(|name| name.eq_ignore_ascii_case(PORTABLE_SAVES_DIR_NAME))
            .unwrap_or(false)
        {
            // Never package user save files inside the portable archive so extracting
            // a newer build over an existing game folder never overwrites saves.
            continue;
        }
        if path.is_dir() {
            if write_dir_recursive(zip, root, &path, options)? {
                wrote_any = true;
            }
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let entry_opts = resolve_entry_permissions(&path, options);
            zip.start_file(rel, entry_opts)
                .map_err(|e| format!("zip start_file error: {}", e))?;
            let mut src = File::open(&path)
                .map_err(|e| format!("failed to open staged file {:?}: {}", path, e))?;
            std::io::copy(&mut src, zip)
                .map_err(|e| format!("zip stream copy error for {:?}: {}", path, e))?;
            wrote_any = true;
        }
    }
    Ok(wrote_any)
}

fn is_elf_or_script(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("sh")
            || ext.eq_ignore_ascii_case("appimage")
            || ext.eq_ignore_ascii_case("command")
        {
            return true;
        }
    }
    let mut magic = [0u8; 4];
    if let Ok(mut f) = File::open(path) {
        if f.read_exact(&mut magic).is_ok() {
            return &magic == b"\x7fELF" || &magic[..2] == b"#!";
        }
    }
    false
}

fn resolve_entry_permissions<'a>(
    path: &Path,
    base: FileOptions<'a, 'a, ()>,
) -> FileOptions<'a, 'a, ()> {
    #[cfg(unix)]
    {
        if let Ok(meta) = std::fs::metadata(path) {
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o111 != 0 || is_elf_or_script(path) {
                return base.unix_permissions(mode | 0o755);
            }
            if mode != 0 {
                return base.unix_permissions(mode);
            }
        }
    }
    if is_elf_or_script(path) {
        base.unix_permissions(0o755)
    } else {
        base
    }
}
