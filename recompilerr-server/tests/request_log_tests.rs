//! What the log says about a request.
//!
//! Keep only one test in this file, because each file is a process of its own. `tracing` remembers for
//! the whole process whether a log point is used, and with one subscriber it asks the first thread that
//! gets there. A test without a subscriber, in another thread, could turn off the lines of this one.

#[allow(dead_code)]
mod fakes;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;

use fakes::download_lab::DownloadLab;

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

#[tokio::test]
async fn test_the_log_has_the_path_of_a_request_without_its_query() {
    let server = DownloadLab::new().await;
    let url = server.link("/api/v1/games/game/download?os=linux", &server.player).await;
    let (path, ticket) = url.split_once("?ticket=").unwrap();
    let output = Output::default();
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    assert_eq!(server.open(&url).await.0, StatusCode::OK);
    drop(guard);

    let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains(&format!("path=\"{}\"", path)), "{}", text);
    assert!(!text.contains(ticket), "{}", text);
}
