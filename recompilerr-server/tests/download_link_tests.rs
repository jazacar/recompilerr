//! Links to download builds and logs without the session: file, user, time and what is written about them.

#[allow(dead_code)]
mod fakes;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use http_body_util::BodyExt;
use recompilerr_server::api::downloads::download_links::{DownloadLinks, LINK_LIFETIME};
use recompilerr_server::api::downloads::download_target::DownloadTarget;
use recompilerr_server::data::model::user_role::UserRole;
use serde_json::{json, Value};

use fakes::download_lab::{DownloadLab, LOG};
use fakes::fake_clock::FakeClock;

#[tokio::test]
async fn test_a_link_downloads_its_build_as_many_times_as_needed() {
    let server = DownloadLab::new().await;
    let (status, headers, text) =
        server.send(Method::POST, "/api/v1/games/game/download?os=linux", &server.player, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["cache-control"], "no-store");
    let link: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(link["expires_in_secs"], 300);
    let url = link["url"].as_str().unwrap();
    assert!(url.starts_with("/api/v1/games/game/download?ticket="), "{}", url);

    // A download manager asks first with HEAD, and opens several connections
    let (status, headers, body) = server.send(Method::HEAD, url, "", Value::Null).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, ""));
    assert_eq!(headers["content-length"], "10");
    for _ in 0..3 {
        assert_eq!(server.open(url).await, (StatusCode::OK, "game-linux".to_string()));
    }

    let url = server.link("/api/v1/games/game/download?artifact_id=game-windows", &server.player).await;
    assert_eq!(server.open(&url).await.1, "game-windows");
}

#[tokio::test]
async fn test_a_link_is_only_for_its_file() {
    let server = DownloadLab::new().await;
    let build = server.link("/api/v1/games/game/download?os=linux", &server.admin).await;
    let log = server.link(LOG, &server.admin).await;
    let (_, build_ticket) = build.split_once("ticket=").unwrap();
    let (_, log_ticket) = log.split_once("ticket=").unwrap();

    // The file is the one of the link, whatever else the address says
    let (_, text) = server.open(&format!("{}&os=windows&artifact_id=game-windows", build)).await;
    assert_eq!(text, "game-linux");
    server.assert_refused(&format!("/api/v1/games/other/download?ticket={}", build_ticket)).await;
    server.assert_refused(&format!("{}?ticket={}", LOG, build_ticket)).await;
    server.assert_refused(&format!("/api/v1/games/game/download?ticket={}", log_ticket)).await;
    server.assert_refused(&format!("/api/v1/games/game/build-logs/another?ticket={}", log_ticket)).await;
    server.assert_refused("/api/v1/games/game/download?ticket=").await;
    server.assert_refused("/api/v1/games/game/download?ticket=unknown").await;
    // And nothing else of the API
    for uri in ["/api/v1/games", "/api/v1/games/game/build-logs"] {
        let (status, _) = server.open(&format!("{}?ticket={}", uri, build_ticket)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{}", uri);
    }
}

#[tokio::test]
async fn test_a_link_that_did_not_start_ends_in_minutes() {
    let server = DownloadLab::new().await;
    let url = server.link("/api/v1/games/game/download?os=linux", &server.player).await;
    let log = server.link(LOG, &server.admin).await;
    // None of these sends the file
    let outside = [("range", "bytes=500-")];
    assert_eq!(server.ask(Method::HEAD, &url, &[]).await.status(), StatusCode::OK);
    assert_eq!(server.get(&url, &outside).await.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(server.get(&url, &[("if-match", "\"other\"")]).await.status(), StatusCode::PRECONDITION_FAILED);
    // A log is small, so its link never lasts more
    let open_log = server.get(&log, &[]).await;

    server.clock.advance(LINK_LIFETIME - Duration::from_secs(1));
    assert_eq!(server.ask(Method::HEAD, &url, &[]).await.status(), StatusCode::OK);
    server.clock.advance(Duration::from_secs(1));
    server.assert_refused(&url).await;
    server.assert_refused(&log).await;
    assert_eq!(open_log.into_body().collect().await.unwrap().to_bytes(), "sample log");
}

#[tokio::test]
async fn test_the_user_is_checked_again_when_the_link_is_used() {
    let server = DownloadLab::new().await;
    let player = server.state.user_repo.find_by_username("player").await.unwrap().unwrap();
    let uri = format!("/api/v1/users/{}", player.id);

    // An administrator that is no longer one keeps the builds, and loses the logs
    server.json(Method::PATCH, &uri, &server.admin, json!({ "role": UserRole::Admin })).await;
    let build = server.link("/api/v1/games/game/download?os=linux", &server.player).await;
    let log = server.link(LOG, &server.player).await;
    assert_eq!(server.open(&log).await, (StatusCode::OK, "sample log".to_string()));
    server.json(Method::PATCH, &uri, &server.admin, json!({ "role": UserRole::User })).await;
    assert_eq!(server.open(&log).await.0, StatusCode::FORBIDDEN);
    assert_eq!(server.open(&build).await.0, StatusCode::OK);

    server.json(Method::PATCH, &uri, &server.admin, json!({ "active": false })).await;
    server.assert_refused(&build).await;
    server.json(Method::PATCH, &uri, &server.admin, json!({ "active": true })).await;
    assert_eq!(server.open(&build).await.0, StatusCode::OK);
    server.json(Method::DELETE, &uri, &server.admin, Value::Null).await;
    server.assert_refused(&build).await;
}

#[tokio::test]
async fn test_only_who_can_download_a_file_gets_its_link() {
    let server = DownloadLab::new().await;
    let build = "/api/v1/games/game/download";
    for (uri, token, status) in [
        (build, "", StatusCode::UNAUTHORIZED),
        (LOG, "", StatusCode::UNAUTHORIZED),
        (LOG, server.player.as_str(), StatusCode::FORBIDDEN),
        ("/api/v1/games/unknown/download", &server.player, StatusCode::NOT_FOUND),
        ("/api/v1/games/game/download?os=macos", &server.player, StatusCode::NOT_FOUND),
        ("/api/v1/games/game/download?artifact_id=other-linux", &server.player, StatusCode::NOT_FOUND),
        ("/api/v1/games/game/build-logs/unknown", &server.admin, StatusCode::NOT_FOUND),
    ] {
        assert_eq!(server.send(Method::POST, uri, token, Value::Null).await.0, status, "{}", uri);
    }
    // A link does not create others
    let url = server.link(build, &server.player).await;
    assert_eq!(server.send(Method::POST, &url, "", Value::Null).await.0, StatusCode::UNAUTHORIZED);
}

#[test]
fn test_each_user_has_a_limited_number_of_links() {
    let clock = Arc::new(FakeClock::new());
    let links = DownloadLinks::new(clock.clone());
    let target = |n: usize| DownloadTarget::Build { game_id: "game".to_string(), artifact_id: n.to_string() };
    let other = links.create("other", target(0));
    let mut tickets = Vec::new();
    for n in 0..101 {
        tickets.push(links.create("user", target(n)));
        clock.advance(Duration::from_secs(1));
    }
    assert!(links.find(&tickets[0]).is_none());
    assert_eq!(links.find(&tickets[1]), Some(("user".to_string(), target(1))));
    assert_eq!(links.find(&tickets[100]), Some(("user".to_string(), target(100))));
    assert!(links.find(&other).is_some());
}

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
