//! That no part of a key gets to the log. Keep only one test in this file, because the log is of the
//! whole process.

#[allow(dead_code)]
mod fakes;

use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use fakes::firmware_lab::{zip_with, FirmwareLab};
use fakes::sample_nca::{keys_up_to, master_key, sample_nca, HEADER_KEY};
use fakes::space_lab::GB;

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The text of every file in a folder.
fn texts_in(dir: &Path) -> String {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let text_of = |path: &Path| String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
    entries
        .map(|entry| entry.path())
        .map(|path| if path.is_dir() { texts_in(&path) } else { text_of(&path) })
        .collect()
}

#[tokio::test]
async fn no_key_is_in_the_logs() {
    let output = Output::default();
    let writer = output.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .init();
    let server = FirmwareLab::new(200 * GB).await;
    server.upload(&zip_with(&[("0a.nca", &sample_nca(2, 9)), ("0b.nca", b"x")]), None).await;
    let (_, console) = server.upload_keys("prod.keys", &keys_up_to(5)).await;
    assert_eq!(console["firmware_keys"]["status"], "mismatch");
    server.build("game").await;

    let log = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("updated keys for console=switch"), "{log}");
    let build_log = texts_in(&server.lab.state.config.logs_dir());
    assert!(build_log.contains("it needs master_key_08"), "{build_log}");
    let all = [log, build_log, server.lab.log_of("game").await, console.to_string()].concat();
    let header_key = hex::encode(*HEADER_KEY);
    for key in (1..=5).map(master_key).chain([header_key[..32].into(), header_key[32..].into()]) {
        assert!(!all.contains(&key[..12]), "a key is in the logs");
    }
}
