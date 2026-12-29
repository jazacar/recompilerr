//! The copy of the keys of a console that a build gets. The files that the user uploaded never change.

use std::path::Path;

use crate::engine::console::console_adapter::ConsoleAdapter;

/// Copies the files of a folder to a new one, without the lines of the `.keys` files that no tool can
/// use: some tools stop at the first one. Returns the names of the keys that it leaves out.
pub fn copy_build_keys(
    from: &Path,
    to: &Path,
    adapter: &dyn ConsoleAdapter,
) -> Result<Vec<String>, String> {
    let error = |e: std::io::Error| format!("cannot copy the keys for the build: {}", e);
    std::fs::create_dir(to).map_err(error)?;
    let mut left_out = Vec::new();
    for entry in std::fs::read_dir(from).map_err(error)? {
        let entry = entry.map_err(error)?;
        if !entry.file_type().map_err(error)?.is_file() {
            continue;
        }
        let (source, copy) = (entry.path(), to.join(entry.file_name()));
        let mut content = std::fs::read(&source).map_err(error)?;
        if source.extension().is_some_and(|e| e.eq_ignore_ascii_case("keys")) {
            let mut kept = Vec::with_capacity(content.len());
            for line in content.split_inclusive(|byte| *byte == b'\n') {
                match adapter.unusable_key_name(&String::from_utf8_lossy(line)) {
                    Some(name) => left_out.push(name),
                    None => kept.extend_from_slice(line),
                }
            }
            content = kept;
        }
        std::fs::write(&copy, content).map_err(error)?;
        let permissions = entry.metadata().map_err(error)?.permissions();
        std::fs::set_permissions(&copy, permissions).map_err(error)?;
    }
    Ok(left_out)
}
