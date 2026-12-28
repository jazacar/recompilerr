use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{AesMode, ZipArchive, ZipWriter};

/// A valid ROM file with `payload` in it.
pub fn sample_rom(payload: &str, password: Option<&str>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    let options = match password {
        Some(password) => options.with_aes_encryption(AesMode::Aes256, password),
        None => options,
    };
    zip.start_file("010093801237C000/exefs/main.nso", options).unwrap();
    zip.write_all(payload.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

/// What `sample_rom` put in a file. `None` if it needs the ZIP password.
pub fn payload_of(rom: &[u8], password: Option<&str>) -> Option<String> {
    let mut zip = ZipArchive::new(Cursor::new(rom.to_vec())).unwrap();
    let mut file = match password {
        Some(password) => zip.by_index_decrypt(0, password.as_bytes()).unwrap(),
        None => zip.by_index(0).ok()?,
    };
    let mut payload = String::new();
    file.read_to_string(&mut payload).unwrap();
    Some(payload)
}

/// Whether the first file of a package can be read with this password, or without one.
pub fn opens(package: &[u8], password: Option<&str>) -> bool {
    let mut zip = ZipArchive::new(Cursor::new(package)).unwrap();
    let entry = match password {
        Some(password) => zip.by_index_decrypt(0, password.as_bytes()),
        None => zip.by_index(0),
    };
    entry.is_ok_and(|mut entry| entry.read_to_end(&mut Vec::new()).is_ok())
}
