//! Libraries of a Linux package that the system loads too, such as `libstdc++`: its graphics drivers
//! run inside the process of the game, and a process has only one library with each name. An older
//! copy in the package makes every driver of a newer distribution fail, whether the game finds it
//! with `LD_LIBRARY_PATH` or with an RPATH. So these copies go to `recompilerr-fallback/`, and the
//! start script uses one only where the system has none or an older one than the game needs.
//!
//! This only changes what goes into the package. The output folder of the build stays as it is.

use std::collections::HashSet;
use std::io::Read;

use crate::engine::builder::staged_files::{StagedFile, StagedFiles};

pub const FALLBACK_DIR: &str = "recompilerr-fallback";
/// Run at the start of the start script, by any POSIX shell.
const USE_LIBRARIES: &str = include_str!("use-libraries.sh");
const START_LINE: &str = "RECOMPILERR_PACKAGE=\"$(dirname \"$(readlink -f \"$0\")\")\"; \
if [ -r \"$RECOMPILERR_PACKAGE/recompilerr-fallback/use-libraries.sh\" ]; then \
. \"$RECOMPILERR_PACKAGE/recompilerr-fallback/use-libraries.sh\"; fi # Added by Recompilerr\n";
/// A longer script is something else, such as an installer with its files inside.
pub const MAX_SCRIPT_BYTES: u64 = 1024 * 1024;

/// What graphics drivers, window systems and sound servers load in current distributions, by the
/// name before `.so.`. A `*` at the end stands for any text. Only libraries that keep their
/// interface go here, because the start script cannot tell a changed copy from the original.
const SHARED_WITH_SYSTEM: [&str; 75] = [
    // Compilers
    "libstdc++", "libgcc_s", "libatomic", "libgomp",
    // Graphics
    "libGL*", "libEGL*", "libOpenGL", "libvulkan", "libgbm", "libglapi", "libdrm*", "libpciaccess",
    "libva", "libva-*", "libvdpau",
    // Used by the graphics drivers
    "libz", "libzstd", "liblzma", "libelf", "libexpat", "libffi", "libxml2", "libsensors",
    "libtinfo", "libedit", "libbsd", "libmd", "libz3",
    // Windows
    "libX*", "libxcb*", "libxshmfence", "libxkbcommon*", "libwayland-*", "libdecor-0",
    // Window borders and text, for the plugins of libdecor
    "libglib-2.0", "libgobject-2.0", "libgio-2.0", "libgmodule-2.0", "libgthread-2.0", "libpcre2-8",
    "libmount", "libblkid", "libselinux", "libcairo*", "libpango*", "libgdk_pixbuf-2.0",
    "libpixman-1", "libfontconfig", "libfreetype", "libharfbuzz*", "libfribidi", "libgraphite2",
    "libpng16", "libbrotli*", "libthai", "libdatrie",
    // Sound and devices
    "libasound", "libpulse*", "libpipewire-0.3", "libjack", "libasyncns", "libsndfile", "libFLAC",
    "libogg", "libvorbis*", "libopus", "libmpg123", "libmp3lame", "libdbus-1", "libudev",
    "libsystemd", "libcap", "libgcrypt", "libgpg-error", "liblz4",
];

/// Parts of the C library. They only work with the loader of the same build, which is always the one
/// of the system.
const C_LIBRARY: [&str; 16] = [
    "ld-linux-x86-64.so.2",
    "libBrokenLocale.so.1",
    "libanl.so.1",
    "libc.so.6",
    "libc_malloc_debug.so.0",
    "libdl.so.2",
    "libm.so.6",
    "libmvec.so.1",
    "libnss_compat.so.2",
    "libnss_dns.so.2",
    "libnss_files.so.2",
    "libpthread.so.0",
    "libresolv.so.2",
    "librt.so.1",
    "libthread_db.so.1",
    "libutil.so.1",
];

/// What `keep_system_libraries` changed.
#[derive(Debug, Default)]
pub struct LibraryChanges {
    /// Start scripts that need `with_start_line`
    start_scripts: HashSet<String>,
    /// New files of the package: name and content
    pub added: Vec<(String, String)>,
    /// Level and text of each line for the log of the job
    pub notes: Vec<(&'static str, String)>,
}

impl LibraryChanges {
    pub fn is_start_script(&self, name: &str) -> bool {
        self.start_scripts.contains(name)
    }
}

/// Moves the libraries that the system has to provide, and leaves out the ones of the C library.
pub fn keep_system_libraries(staged: &mut StagedFiles) -> Result<LibraryChanges, String> {
    let mut changes = LibraryChanges::default();
    // The same copy goes to the package whatever the order in which the folder was read
    staged.files.sort_by_cached_key(|file| (file.name.matches('/').count(), file.name.clone()));

    let mut elf_names = HashSet::new();
    let mut start_scripts = HashSet::new();
    let mut names_loader = false;
    for file in &staged.files {
        let mut start = Vec::new();
        read_up_to(file, 20, &mut start)?;
        if is_x86_64_elf(&start) {
            elf_names.insert(file.name.clone());
        } else if start.starts_with(b"#!") {
            let mut content = Vec::new();
            read_up_to(file, MAX_SCRIPT_BYTES + 1, &mut content)?;
            if content.len() as u64 <= MAX_SCRIPT_BYTES {
                names_loader |= contains(&content, b"ld-linux");
                let is_root = !file.name.contains('/');
                if is_root && is_shell_script(&content) && keeps_library_path(&content) {
                    start_scripts.insert(file.name.clone());
                }
            }
        }
    }
    let is_library = |file: &StagedFile, wanted: fn(&str) -> bool| {
        elf_names.contains(&file.name) && wanted(base_name(&file.name))
    };
    if !staged
        .files
        .iter()
        .any(|file| is_library(file, is_shared_with_system) || is_library(file, is_c_library))
    {
        return Ok(changes);
    }

    let has_loader = staged.files.iter().any(|file| base_name(&file.name).starts_with("ld-linux"));
    if has_loader && names_loader {
        changes.notes.push((
            "warn",
            "The game starts with its own C library, so its libraries stay as they are. It may not find the graphics drivers of the system."
                .to_string(),
        ));
        return Ok(changes);
    }

    let mut moved = Vec::new();
    let mut left_out = Vec::new();
    let mut files = Vec::with_capacity(staged.files.len());
    for mut file in std::mem::take(&mut staged.files) {
        if file.name.split('/').next() == Some(FALLBACK_DIR) {
            continue; // the name is taken
        }
        if is_library(&file, is_c_library) {
            left_out.push(file.name);
            continue;
        }
        if is_library(&file, is_shared_with_system) {
            let library = base_name(&file.name).to_string();
            if moved.contains(&library) {
                continue; // another copy, often through a link
            }
            file.name = format!("{FALLBACK_DIR}/{library}/{library}");
            moved.push(library);
        }
        files.push(file);
    }
    staged.files = files;

    if !left_out.is_empty() {
        changes.notes.push((
            "info",
            format!(
                "Left out, because only the C library of the system works: {}.",
                left_out.join(", ")
            ),
        ));
    }
    if moved.is_empty() {
        return Ok(changes);
    }
    let programs: String = staged
        .files
        .iter()
        .map(|file| &file.name)
        .filter(|name| elf_names.contains(*name) && !name.contains(['\n', '\r']))
        .map(|name| format!("{name}\n"))
        .collect();
    changes.added = vec![
        (format!("{FALLBACK_DIR}/programs.txt"), programs),
        (format!("{FALLBACK_DIR}/use-libraries.sh"), USE_LIBRARIES.to_string()),
    ];
    changes.start_scripts = start_scripts;
    changes.notes.push((
        "info",
        format!(
            "Moved to {FALLBACK_DIR}/, to use the copy of the system if it is recent enough: {}.",
            moved.join(", ")
        ),
    ));
    if changes.start_scripts.is_empty() {
        changes.notes.push((
            "warn",
            format!(
                "No start script can use {FALLBACK_DIR}/, so the game only starts where the system has these libraries."
            ),
        ));
    }
    Ok(changes)
}

/// The start script, with a line that chooses the libraries before anything else runs.
pub fn with_start_line(script: &[u8]) -> Vec<u8> {
    let (first, rest) = match script.iter().position(|&byte| byte == b'\n') {
        Some(end) => script.split_at(end + 1),
        None => (script, &[][..]),
    };
    let mut out = first.to_vec();
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    out.extend_from_slice(START_LINE.as_bytes());
    out.extend_from_slice(rest);
    out
}

fn base_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

fn is_c_library(file_name: &str) -> bool {
    C_LIBRARY.contains(&file_name)
}

/// Only the name that programs ask for (`libz.so.1`): nothing loads `libz.so.1.2.13` by its name.
fn is_shared_with_system(file_name: &str) -> bool {
    let Some((name, version)) = file_name.split_once(".so.") else {
        return false;
    };
    !version.is_empty()
        && version.bytes().all(|byte| byte.is_ascii_digit())
        && SHARED_WITH_SYSTEM.iter().any(|known| match known.strip_suffix('*') {
            Some(start) => name.starts_with(start),
            None => name == *known,
        })
}

fn is_x86_64_elf(start: &[u8]) -> bool {
    start.len() >= 20 && start.starts_with(b"\x7fELF\x02") && start[18..20] == [0x3e, 0]
}

fn is_shell_script(content: &[u8]) -> bool {
    let first = content.split(|&byte| byte == b'\n').next().unwrap_or_default();
    String::from_utf8_lossy(first)
        .trim_start_matches("#!")
        .split_whitespace()
        .any(|word| matches!(base_name(word), "sh" | "bash" | "dash"))
}

/// A script that replaces `LD_LIBRARY_PATH` would lose the folders of the start line.
fn keeps_library_path(content: &[u8]) -> bool {
    !contains(content, b"LD_LIBRARY_PATH=")
        || contains(content, b"$LD_LIBRARY_PATH")
        || contains(content, b"${LD_LIBRARY_PATH")
}

fn contains(content: &[u8], text: &[u8]) -> bool {
    content.windows(text.len()).any(|part| part == text)
}

fn read_up_to(file: &StagedFile, limit: u64, content: &mut Vec<u8>) -> Result<(), String> {
    file.open()?
        .take(limit)
        .read_to_end(content)
        .map(|_| ())
        .map_err(|e| format!("failed to read staged file {:?}: {}", file.name, e))
}
