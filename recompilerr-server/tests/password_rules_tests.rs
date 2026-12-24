use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::util::crypto::{hash_password, validate_new_password};
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Value,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {}", token))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[test]
fn test_new_password_minimum_counts_characters() {
    for c in ["a", "ñ", "😀"] {
        assert!(validate_new_password(&c.repeat(7)).is_err(), "7 x {}", c);
        assert!(validate_new_password(&c.repeat(8)).is_ok(), "8 x {}", c);
    }
}

#[tokio::test]
async fn test_password_minimum_applies_when_setting_a_password_but_not_at_login() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(cfg).await.unwrap();
    let app = build_router(state.clone());
    // 7 characters, but 14 bytes
    let short = "ñ".repeat(7);
    let valid = "ñ".repeat(8);

    // Initial setup
    let setup = |password: &str| json!({ "username": "admin", "password": password });
    let (st, body) = send(&app, Method::POST, "/api/v1/auth/setup", "", setup(&short)).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("at least 8 characters"));
    let (st, body) = send(&app, Method::POST, "/api/v1/auth/setup", "", setup(&valid)).await;
    assert_eq!(st, StatusCode::CREATED);
    let admin = body["token"].as_str().unwrap().to_string();

    // User creation
    let create = |password: &str| {
        json!({ "username": "player", "display_name": "", "password": password, "role": "USER" })
    };
    let (st, _) = send(&app, Method::POST, "/api/v1/users", &admin, create(&short)).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, player) = send(&app, Method::POST, "/api/v1/users", &admin, create(&valid)).await;
    assert_eq!(st, StatusCode::CREATED);
    let player_uri = format!("/api/v1/users/{}", player["id"].as_str().unwrap());

    // An account from before the minimum was raised can still log in and be edited
    let old = "a".repeat(6);
    let mut user = state.user_repo.find_by_username("player").await.unwrap().unwrap();
    user.password_hash = hash_password(&old).unwrap();
    state.user_repo.update(&user).await.unwrap();
    let credentials = json!({ "username": "player", "password": old });
    let (st, body) = send(&app, Method::POST, "/api/v1/auth/login", "", credentials).await;
    assert_eq!(st, StatusCode::OK);
    let token = body["token"].as_str().unwrap().to_string();
    let rename = json!({ "display_name": "Player" });
    let (st, _) = send(&app, Method::PATCH, &player_uri, &admin, rename).await;
    assert_eq!(st, StatusCode::OK);

    // Password change
    let uri = "/api/v1/auth/change-password";
    let change = |new: &str| json!({ "current_password": old, "new_password": new });
    let (st, _) = send(&app, Method::POST, uri, &token, change(&short)).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = send(&app, Method::POST, uri, &token, change(&valid)).await;
    assert_eq!(st, StatusCode::OK);

    // User update
    let (st, _) =
        send(&app, Method::PATCH, &player_uri, &admin, json!({ "password": short })).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) =
        send(&app, Method::PATCH, &player_uri, &admin, json!({ "password": valid })).await;
    assert_eq!(st, StatusCode::OK);
}
