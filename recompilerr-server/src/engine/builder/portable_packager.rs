use std::fs::File;
use std::io::{Read, Seek, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use chrono::Utc;
use uuid::Uuid;
use zip::write::{FileOptions, SimpleFileOptions};
use zip::{AesMode, CompressionMethod, ZipWriter};

use crate::data::model::game::Game;
use crate::data::model::target_os::TargetOs;
use crate::engine::builder::staged_files::{describe_skipped, list_staged_files};
use crate::engine::builder::system_libraries::{
    keep_system_libraries, with_start_line, LibraryChanges, MAX_SCRIPT_BYTES,
};
use crate::util::app_logger;
use crate::util::file_progress::FileProgress;
use crate::util::file_storage::sha256_file;

#[derive(Debug, Clone)]
pub struct PackagedArtifact {
    /// Readable name offered to the user. Builds of the same commit share it.
    pub file_name: String,
    /// Location on disk, unique to each build.
    pub file_path: PathBuf,
    pub size_bytes: u64,
    pub sha256: String,
    /// Entries of the output folder left out, with the reason.
    pub skipped: Vec<String>,
    /// What changed in the libraries of a Linux package: level and text of each line for the log.
    pub library_notes: Vec<(&'static str, String)>,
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
    progress: &FileProgress,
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
    let mut skipped = Vec::new();
    let mut library_notes = Vec::new();
    if let Some(dir) = staged_dir {
        let mut staged = list_staged_files(dir)?;
        let changes = if target_os.is_linux_based() {
            keep_system_libraries(&mut staged)?
        } else {
            LibraryChanges::default()
        };
        for file in &staged.files {
            let copy_error = |e| format!("zip stream copy error for {:?}: {}", file.name, e);
            let mut src = file.open()?;
            let entry_opts =
                resolve_entry_permissions(&file.name, &mut src, options).map_err(copy_error)?;
            zip.start_file(file.name.as_str(), entry_opts)
                .map_err(|e| format!("zip start_file error: {}", e))?;
            if changes.is_start_script(&file.name) {
                let mut script = Vec::new();
                src.take(MAX_SCRIPT_BYTES).read_to_end(&mut script).map_err(copy_error)?;
                zip.write_all(&with_start_line(&script)).map_err(copy_error)?;
                continue;
            }
            progress.copy(&mut src, &mut zip, &partial.0).map_err(copy_error)?;
        }
        for (name, content) in &changes.added {
            zip.start_file(name.as_str(), options.unix_permissions(0o644))
                .map_err(|e| format!("zip entry error: {}", e))?;
            zip.write_all(content.as_bytes())
                .map_err(|e| format!("zip write error: {}", e))?;
        }
        library_notes = changes.notes;
        wrote_from_staged = !staged.files.is_empty();
        skipped = staged.skipped;
    }

    if !wrote_from_staged {
        if !allow_stub_fallback {
            let error = "Build finished without producing any files in the portable output directory.";
            return Err(match describe_skipped(&skipped) {
                Some(note) => format!("{} {}", error, note),
                None => error.to_string(),
            });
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
        skipped,
        library_notes,
    })
}

fn is_elf_or_script(name: &str, file: &mut File) -> std::io::Result<bool> {
    let extension = Path::new(name).extension().and_then(|e| e.to_str());
    if extension.is_some_and(|ext| {
        ["sh", "appimage", "command"]
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    }) {
        return Ok(true);
    }
    let mut magic = [0u8; 4];
    let read = file.read_exact(&mut magic);
    file.rewind()?;
    Ok(read.is_ok() && (&magic == b"\x7fELF" || &magic[..2] == b"#!"))
}

/// Unpacking restores these modes, so only the executable bit of the file is kept: the others
/// depend on the umask of the server and of the build.
fn resolve_entry_permissions<'a>(
    name: &str,
    file: &mut File,
    base: FileOptions<'a, 'a, ()>,
) -> std::io::Result<FileOptions<'a, 'a, ()>> {
    #[allow(unused_mut)]
    let mut executable = is_elf_or_script(name, file)?;
    #[cfg(unix)]
    {
        executable |= file.metadata()?.permissions().mode() & 0o111 != 0;
    }
    Ok(base.unix_permissions(if executable { 0o755 } else { 0o644 }))
}
