//! Login limits: which attempts are refused, for how long, and whose address they count for.

#[allow(dead_code)]
mod fakes;

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use recompilerr_server::api::client::trusted_proxies::TrustedProxies;
use recompilerr_server::api::client::trusted_proxy::TrustedProxy;
use recompilerr_server::api::login::login_limits::LoginLimits;
use recompilerr_server::api::login::login_throttle::LoginThrottle;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::util::password_worker::PasswordWorker;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

use fakes::fake_clock::FakeClock;
use fakes::fake_host_resolver::FakeHostResolver;

const PROXY: &str = "172.18.0.3";
const ALICE: &str = "192.168.1.10";
const BOB: &str = "192.168.1.11";

struct Server {
    app: Router,
    state: AppState,
    /// Password of `admin`
    password: String,
    clock: Arc<FakeClock>,
    _tmp: TempDir,
}

struct Reply {
    status: StatusCode,
    retry_after: Option<u64>,
    body: Value,
}

fn random_password() -> String {
    Uuid::new_v4().to_string()
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn proxies(list: &str, host_address: &str, clock: &Arc<FakeClock>) -> (TrustedProxies, Arc<FakeHostResolver>) {
    let resolver = Arc::new(FakeHostResolver {
        host: "recompilerr-web".to_string(),
        address: Mutex::new(ip(host_address)),
    });
    let list = TrustedProxy::parse_list(list).unwrap();
    (TrustedProxies::new(list, resolver.clone(), clock.clone()), resolver)
}

/// Server with an `admin` account and the web container as its trusted proxy.
async fn server() -> Server {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let clock = Arc::new(FakeClock::new());
    let mut state = AppState::from_config(config).await.unwrap();
    state.login_throttle = Arc::new(LoginThrottle::new(LoginLimits::default(), clock.clone()));
    state.trusted_proxies = Arc::new(proxies("recompilerr-web", PROXY, &clock).0);
    let app = build_router(state.clone());
    let server = Server { app, state, password: random_password(), clock, _tmp: tmp };
    let body = json!({ "username": "admin", "password": server.password });
    let setup = server.post("/api/v1/auth/setup", ALICE, None, body).await;
    assert_eq!(setup.status, StatusCode::CREATED);
    server
}

impl Server {
    async fn post(&self, uri: &str, peer: &str, real_ip: Option<&str>, body: Value) -> Reply {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header("content-type", "application/json");
        if let Some(address) = real_ip {
            request = request.header("x-real-ip", address);
        }
        let mut request = request.body(Body::from(body.to_string())).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip(peer), 40000)));
        let resp = self.app.clone().oneshot(request).await.unwrap();
        let status = resp.status();
        let retry_after =
            resp.headers().get("retry-after").map(|v| v.to_str().unwrap().parse().unwrap());
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        Reply { status, retry_after, body: serde_json::from_slice(&bytes).unwrap() }
    }

    async fn login(&self, peer: &str, real_ip: Option<&str>, username: &str, password: &str) -> Reply {
        let body = json!({ "username": username, "password": password });
        self.post("/api/v1/auth/login", peer, real_ip, body).await
    }

    async fn fail(&self, peer: &str, username: &str, times: usize) {
        for _ in 0..times {
            let reply = self.login(peer, None, username, &random_password()).await;
            assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        }
    }
}

#[tokio::test]
async fn test_repeated_failures_get_429_until_the_delay_expires() {
    let server = server().await;
    server.fail(ALICE, "admin", 5).await;

    // Not even the right password is checked
    let reply = server.login(ALICE, None, "admin", &server.password).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.retry_after, Some(5));
    assert_eq!(reply.body["code"], "too_many_login_attempts");
    assert!(reply.body["error"].as_str().unwrap().contains("5 seconds"));

    server.clock.advance(Duration::from_millis(4500));
    let reply = server.login(ALICE, None, "admin", &server.password).await;
    assert_eq!((reply.status, reply.retry_after), (StatusCode::TOO_MANY_REQUESTS, Some(1)));

    server.clock.advance(Duration::from_millis(500));
    assert_eq!(server.login(ALICE, None, "admin", &server.password).await.status, StatusCode::OK);
}

#[tokio::test]
async fn test_a_failure_of_the_server_does_not_count_as_a_failed_login() {
    let mut server = server().await;
    let worker = PasswordWorker::new();
    worker.close();
    server.state.password_worker = worker;
    let broken = Server { app: build_router(server.state.clone()), ..server };
    for _ in 0..10 {
        let reply = broken.login(ALICE, None, "admin", &broken.password).await;
        assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    }
    assert_eq!(broken.state.login_throttle.tracked_addresses(), 0);
}

#[tokio::test]
async fn test_failures_do_not_block_the_same_user_from_another_address() {
    let server = server().await;
    server.fail(ALICE, "admin", 5).await;
    assert_eq!(
        server.login(ALICE, None, "admin", &server.password).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(server.login(BOB, None, "admin", &server.password).await.status, StatusCode::OK);
}

#[tokio::test]
async fn test_successful_login_resets_the_counter() {
    let server = server().await;
    for _ in 0..2 {
        server.fail(ALICE, "admin", 4).await;
        assert_eq!(server.login(ALICE, None, "admin", &server.password).await.status, StatusCode::OK);
    }
}

#[tokio::test]
async fn test_forged_real_ip_does_not_bypass_the_limit() {
    let server = server().await;
    for n in 0..5 {
        let forged = format!("10.0.0.{}", n);
        let reply = server.login(ALICE, Some(&forged), "admin", &random_password()).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
    let reply = server.login(ALICE, Some("10.0.0.99"), "admin", &random_password()).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn test_users_behind_the_trusted_proxy_have_separate_limits() {
    let server = server().await;
    for _ in 0..5 {
        server.login(PROXY, Some(ALICE), "admin", &random_password()).await;
    }
    let alice = server.login(PROXY, Some(ALICE), "admin", &server.password).await;
    assert_eq!(alice.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(server.login(PROXY, Some(BOB), "admin", &server.password).await.status, StatusCode::OK);
}

#[tokio::test]
async fn test_responses_are_the_same_for_unknown_usernames_and_all_spellings() {
    let server = server().await;
    let mut replies = Vec::new();
    // Each spelling counts for the same account
    for names in [["admin", " ADMIN ", "Admin", "admin\0a", "admin", "aDmin"], ["nobody"; 6]] {
        let mut statuses = Vec::new();
        for name in names {
            let reply = server.login(ALICE, None, name, &random_password()).await;
            statuses.push((reply.status, reply.retry_after, reply.body));
        }
        assert_eq!(statuses[5].0, StatusCode::TOO_MANY_REQUESTS);
        replies.push(statuses);
    }
    assert_eq!(replies[0], replies[1]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_parallel_burst_does_not_pass_the_limit() {
    let server = server().await;
    let wrong = random_password();
    let burst = (0..30).map(|_| server.login(ALICE, None, "admin", &wrong));
    let replies = futures::future::join_all(burst).await;
    let checked = replies.iter().filter(|r| r.status == StatusCode::UNAUTHORIZED).count();
    assert_eq!(checked, 5);
}

#[tokio::test]
async fn test_openapi_documents_the_429_of_login() {
    let server = server().await;
    let request = Request::builder().uri("/api/v1/openapi.json").body(Body::empty()).unwrap();
    let resp = server.app.clone().oneshot(request).await.unwrap();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    let response = &doc["paths"]["/api/v1/auth/login"]["post"]["responses"]["429"];
    assert!(response["headers"]["Retry-After"].is_object());
    assert!(response["content"]["application/json"].to_string().contains("ErrorBody"));
}

fn throttle(limits: LoginLimits) -> (LoginThrottle, Arc<FakeClock>) {
    let clock = Arc::new(FakeClock::new());
    (LoginThrottle::new(limits, clock.clone()), clock)
}

/// Seconds to wait before the next attempt, without making one if it is admitted.
fn wait(throttle: &LoginThrottle, address: &str, username: &str) -> u64 {
    match throttle.begin(ip(address), username) {
        Ok(attempt) => {
            throttle.abandon(attempt);
            0
        }
        Err(rejection) => rejection.retry_after.as_secs(),
    }
}

/// Makes `times` failed attempts, waiting as long as needed before each one.
fn fail(throttle: &LoginThrottle, clock: &FakeClock, address: &str, username: &str, times: usize) {
    for _ in 0..times {
        clock.advance(secs(wait(throttle, address, username)));
        let _counted = throttle.begin(ip(address), username).unwrap();
    }
}

#[test]
fn test_delays_double_up_to_the_maximum_and_failures_expire() {
    let (throttle, clock) = throttle(LoginLimits::default());
    fail(&throttle, &clock, ALICE, "admin", 4);
    let mut waits = Vec::new();
    for _ in 0..10 {
        fail(&throttle, &clock, ALICE, "admin", 1);
        waits.push(wait(&throttle, ALICE, "admin"));
    }
    assert_eq!(waits, [5, 10, 20, 40, 80, 160, 320, 640, 900, 900]);

    // Refused attempts do not make the delay longer, and the failures outlive it
    clock.advance(secs(900 + 3599));
    fail(&throttle, &clock, ALICE, "admin", 1);
    assert_eq!(wait(&throttle, ALICE, "admin"), 900);
    clock.advance(secs(900 + 3600));
    assert_eq!(wait(&throttle, ALICE, "admin"), 0);
    assert_eq!(throttle.tracked_addresses(), 0);
}

#[test]
fn test_changing_username_does_not_avoid_the_address_limit() {
    let (throttle, clock) = throttle(LoginLimits::default());
    for n in 0..20 {
        let _counted = throttle.begin(ip(ALICE), &format!("user{}", n)).unwrap();
    }
    assert_eq!(wait(&throttle, ALICE, "another"), 5);
    assert_eq!(wait(&throttle, BOB, "another"), 0);
    clock.advance(secs(5));
    assert_eq!(wait(&throttle, ALICE, "another"), 0);
}

#[test]
fn test_success_also_takes_back_the_failures_of_the_address() {
    let (throttle, clock) = throttle(LoginLimits::default());
    // More failures in total than the address limit
    for _ in 0..6 {
        fail(&throttle, &clock, ALICE, "admin", 4);
        throttle.succeed(throttle.begin(ip(ALICE), "admin").unwrap());
    }
    assert_eq!(throttle.tracked_addresses(), 0);
}

#[test]
fn test_own_account_does_not_help_to_attack_another_one() {
    let (throttle, _clock) = throttle(LoginLimits::default());
    for n in 0..20 {
        let _counted = throttle.begin(ip(ALICE), &format!("victim{}", n % 5)).unwrap();
        if n < 19 {
            throttle.succeed(throttle.begin(ip(ALICE), "attacker").unwrap());
        }
    }
    assert!(wait(&throttle, ALICE, "victim9") > 0);
}

#[test]
fn test_random_usernames_do_not_remove_the_penalty_of_another_one() {
    // Without the address limit, to test only the table of usernames
    let limits = LoginLimits { max_failures_per_address: 0, ..LoginLimits::default() };
    let (throttle, clock) = throttle(limits);
    fail(&throttle, &clock, ALICE, "admin", 10);
    let mut refused = 0;
    for n in 0..1000 {
        refused += usize::from(throttle.begin(ip(ALICE), &format!("random{}", n)).is_err());
    }
    assert_eq!(wait(&throttle, ALICE, "admin"), 160);
    // 15 more names fit; the others share one counter
    assert_eq!(refused, 1000 - 15 - 5);
}

#[test]
fn test_full_table_keeps_the_penalties_and_still_limits_new_addresses() {
    let limits = LoginLimits { max_addresses: 100, ..LoginLimits::default() };
    let (throttle, clock) = throttle(limits);
    fail(&throttle, &clock, ALICE, "admin", 10);
    for n in 0..20_000u32 {
        let address = IpAddr::from((0x0a00_0000 + n).to_be_bytes());
        let _ = throttle.begin(address, "admin");
    }
    assert!(throttle.tracked_addresses() <= 100 + 256);
    assert_eq!(wait(&throttle, ALICE, "admin"), 160);
    // An address that does not fit is limited too, although others came in between
    assert!(wait(&throttle, "10.0.70.1", "admin") > 0);

    // The space comes back once the failures expire
    clock.advance(secs(2 * 3600));
    assert_eq!(wait(&throttle, BOB, "admin"), 0);
    assert_eq!(throttle.tracked_addresses(), 0);
}

#[test]
fn test_ipv6_network_and_mapped_ipv4_count_as_one_client() {
    let (throttle, clock) = throttle(LoginLimits::default());
    for n in 1..=5 {
        fail(&throttle, &clock, &format!("2001:db8:0:1::{}", n), "admin", 1);
        fail(&throttle, &clock, ALICE, "admin", 1);
    }
    assert!(wait(&throttle, "2001:db8:0:1:ffff::1", "admin") > 0);
    assert_eq!(wait(&throttle, "2001:db8:0:2::1", "admin"), 0);
    assert!(wait(&throttle, &format!("::ffff:{}", ALICE), "admin") > 0);
}

#[test]
fn test_only_the_first_refusal_of_a_delay_is_logged() {
    let (throttle, clock) = throttle(LoginLimits::default());
    fail(&throttle, &clock, ALICE, "admin", 5);
    let firsts: Vec<bool> =
        (0..3).map(|_| throttle.begin(ip(ALICE), "admin").unwrap_err().first).collect();
    assert_eq!(firsts, [true, false, false]);
}

#[test]
fn test_limits_can_be_disabled() {
    let limits =
        LoginLimits { max_failures: 0, max_failures_per_address: 0, ..LoginLimits::default() };
    let (throttle, _clock) = throttle(limits);
    for _ in 0..200 {
        let _counted = throttle.begin(ip(ALICE), "admin").unwrap();
    }
}

fn headers(real_ip: &str, forwarded_for: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("x-real-ip", HeaderValue::from_str(real_ip).unwrap());
    headers.insert("x-forwarded-for", HeaderValue::from_str(forwarded_for).unwrap());
    headers
}

#[tokio::test]
async fn test_proxy_host_name_follows_its_changing_address() {
    let clock = Arc::new(FakeClock::new());
    let (proxies, resolver) = proxies("recompilerr-web", PROXY, &clock);
    let sent = headers(ALICE, ALICE);
    assert_eq!(proxies.client_address(ip(PROXY), &sent).await, ip(ALICE));
    assert_eq!(proxies.client_address(ip("::ffff:172.18.0.3"), &sent).await, ip(ALICE));

    *resolver.address.lock().unwrap() = ip("172.18.0.9");
    clock.advance(secs(10));
    assert_eq!(proxies.client_address(ip("172.18.0.9"), &sent).await, ip(ALICE));
    // The old address may belong to another container now
    assert_eq!(proxies.client_address(ip(PROXY), &sent).await, ip(PROXY));
}

#[tokio::test]
async fn test_client_address_behind_two_proxies() {
    let clock = Arc::new(FakeClock::new());
    let outer = "192.168.1.5";
    let chain = format!("1.2.3.4, {}, {}", ALICE, outer);

    let (both, _) = proxies("recompilerr-web, 192.168.1.5", PROXY, &clock);
    // "1.2.3.4" was written by the client
    assert_eq!(both.client_address(ip(PROXY), &headers(outer, &chain)).await, ip(ALICE));
    let broken = format!("{}, unknown, {}", ALICE, outer);
    assert_eq!(both.client_address(ip(PROXY), &headers(outer, &broken)).await, ip(outer));

    let (inner_only, _) = proxies("recompilerr-web", PROXY, &clock);
    assert_eq!(inner_only.client_address(ip(PROXY), &headers(outer, &chain)).await, ip(outer));
}

#[tokio::test]
async fn test_invalid_or_missing_real_ip_uses_the_connection_address() {
    let clock = Arc::new(FakeClock::new());
    let (proxies, _) = proxies(PROXY, PROXY, &clock);
    assert_eq!(proxies.client_address(ip(PROXY), &headers("nonsense", ALICE)).await, ip(PROXY));
    assert_eq!(proxies.client_address(ip(PROXY), &HeaderMap::new()).await, ip(PROXY));
}

#[test]
fn test_trusted_proxy_list() {
    let list = TrustedProxy::parse_list(" 10.1.0.0/16, fd00::/8,192.168.1.5 , web ,").unwrap();
    assert_eq!(list.len(), 4);
    let trusted = |text: &str| list.iter().any(|p| p.contains(ip(text)));
    assert!(trusted("10.1.255.1") && trusted("fd12::1") && trusted("192.168.1.5"));
    assert!(!trusted("10.2.0.1") && !trusted("fe80::1") && !trusted("192.168.1.6"));

    let mapped = TrustedProxy::parse_list("::ffff:10.1.0.0/112").unwrap();
    assert_eq!(mapped, TrustedProxy::parse_list("10.1.0.0/16").unwrap());
    assert!(mapped[0].contains(ip("10.1.255.1")) && !mapped[0].contains(ip("10.2.0.1")));

    let everything = TrustedProxy::parse_list("0.0.0.0/0").unwrap();
    assert!(everything[0].contains(ip("8.8.8.8")) && !everything[0].contains(ip("::1")));
    assert!(TrustedProxy::parse_list("").unwrap().is_empty());
    for invalid in ["10.0.0.300", "10.0.0.0/33", "::ffff:10.0.0.0/129", "10.0.0.0/x", "web/24", "http://web", "a b"] {
        assert!(TrustedProxy::parse_list(invalid).is_err(), "{}", invalid);
    }
}

#[tokio::test]
async fn test_password_worker_checks_known_and_unknown_users() {
    let worker = PasswordWorker::new();
    let password = random_password();
    let hash = worker.hash(password.clone()).await.unwrap();
    assert!(worker.verify(password.clone(), Some(hash.clone())).await.unwrap());
    assert!(!worker.verify(random_password(), Some(hash)).await.unwrap());
    assert!(!worker.verify(password, None).await.unwrap());
}
