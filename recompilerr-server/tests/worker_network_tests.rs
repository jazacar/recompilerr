//! The two ways out of an isolated build: the egress proxy and the model gateway.
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Router;
use recompilerr_server::api::client::host_resolver::HostResolver;
use recompilerr_server::engine::ai::opencode_fallback::allowed_job_models;
use recompilerr_server::engine::worker::build_job::opencode_config;
use recompilerr_server::engine::worker::egress_proxy::EgressProxy;
use recompilerr_server::engine::worker::message_io::{read_message, MAX_MESSAGE_BYTES};
use recompilerr_server::engine::worker::model_gateway::ModelGateway;
use recompilerr_server::engine::worker::public_address::is_public_address;
use recompilerr_server::engine::worker::server_message::ServerMessage;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, UnixStream};

#[test]
fn only_addresses_of_the_internet_are_public() {
    let public = ["1.1.1.1", "140.82.121.3", "172.32.0.1", "100.128.0.1", "2606:4700::1111", "64:ff9b::101:101"];
    let private = [
        "0.0.0.0", "10.1.2.3", "100.64.0.1", "100.100.100.200", "127.0.0.1", "127.9.9.9", "168.63.129.16",
        "169.254.169.254", "172.16.0.1", "172.31.255.255", "192.0.0.1", "192.0.2.1", "192.168.1.1",
        "198.18.0.1", "198.51.100.1", "203.0.113.1", "224.0.0.1", "240.0.0.1", "255.255.255.255",
        "::", "::1", "::ffff:127.0.0.1", "::ffff:1.1.1.1", "::7f00:1", "fe80::1", "fc00::1", "fd00:ec2::254",
        "ff02::1", "2001:db8::1", "2001::1", "2002:7f00:1::", "3fff::1", "64:ff9b::7f00:1", "64:ff9b::a00:1",
        "64:ff9b:1::101:101",
    ];
    for address in public {
        assert!(is_public_address(address.parse().unwrap()), "{address}");
    }
    for address in private {
        assert!(!is_public_address(address.parse().unwrap()), "{address}");
    }
}

struct FakeResolver(HashMap<&'static str, Vec<&'static str>>);

#[async_trait]
impl HostResolver for FakeResolver {
    async fn resolve(&self, host: &str) -> Vec<IpAddr> {
        let found = self.0.get(host).cloned().unwrap_or_default();
        found.iter().map(|address| address.parse().unwrap()).collect()
    }
}

fn proxy(ports: Vec<u16>, is_allowed: fn(IpAddr) -> bool, idle: Duration) -> EgressProxy {
    let names = HashMap::from([
        ("local.test", vec!["127.0.0.1"]),
        ("mixed.test", vec!["1.1.1.1", "192.168.1.1"]),
    ]);
    EgressProxy::new(ports, Arc::new(FakeResolver(names)), is_allowed, idle)
}

/// Sends a request to the proxy and returns all that comes back.
async fn ask(proxy: EgressProxy, request: &str) -> String {
    let (mut client, server) = tokio::io::duplex(64 * 1024);
    let task = tokio::spawn(async move { proxy.handle(server).await });
    client.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    tokio::time::timeout(Duration::from_secs(20), client.read_to_string(&mut answer))
        .await
        .unwrap()
        .unwrap();
    task.await.unwrap();
    answer
}

#[tokio::test]
async fn the_proxy_refuses_what_is_not_public() {
    for target in [
        "127.0.0.1:443", "[::1]:443", "local.test:443", "mixed.test:443", "169.254.169.254:80", "1.1.1.1:22",
    ] {
        let proxy = proxy(vec![80, 443], is_public_address, Duration::from_secs(1));
        let answer = ask(proxy, &format!("CONNECT {target} HTTP/1.1\r\n\r\n")).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{target}: {answer}");
    }
    for (request, status) in [
        ("GET http://local.test/x HTTP/1.1\r\n\r\n", "403"),
        ("GET /x HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT unknown.test:443 HTTP/1.1\r\n\r\n", "502"),
        ("CONNECT a@b:443 HTTP/1.1\r\n\r\n", "400"),
        ("CONNECT a:b:443 HTTP/1.1\r\n\r\n", "400"),
        (&format!("GET http://a/ HTTP/1.1\r\nx: {}", "x".repeat(17 * 1024)), "431"),
    ] {
        let proxy = proxy(vec![80, 443], is_public_address, Duration::from_secs(1));
        let answer = ask(proxy, request).await;
        assert!(answer.starts_with(&format!("HTTP/1.1 {status}")), "{request:.60}: {answer}");
    }
}

/// Answers each connection with what it received.
async fn echo_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = [0u8; 4096];
                let n = stream.read(&mut buffer).await.unwrap();
                stream.write_all(b"echo:").await.unwrap();
                stream.write_all(&buffer[..n]).await.unwrap();
                // Stays open: only the proxy can end the connection
                std::future::pending::<()>().await;
            });
        }
    });
    port
}

#[tokio::test]
async fn the_proxy_connects_and_ends_idle_connections() {
    let port = echo_server().await;
    let idle = Duration::from_millis(300);
    let request = format!("CONNECT local.test:{port} HTTP/1.1\r\nHost: x\r\n\r\nhello");
    let answer = ask(proxy(vec![port], |_| true, idle), &request).await;
    assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with("echo:hello"), "{answer}");

    let request = format!(
        "GET http://local.test:{port}?a=1 HTTP/1.1\r\nHost: local.test\r\nProxy-Authorization: x\r\nConnection: keep-alive\r\n\r\n"
    );
    let answer = ask(proxy(vec![port], |_| true, idle), &request).await;
    assert_eq!(
        answer,
        "echo:GET /?a=1 HTTP/1.1\r\nHost: local.test\r\nConnection: close\r\n\r\n"
    );
}

const TOKEN: &str = "real-token";

struct GatewayLab {
    _tmp: TempDir,
    socket: PathBuf,
    /// Path and headers of what reached the model service
    seen: Arc<Mutex<Vec<(String, String)>>>,
    gateway: ModelGateway,
}

impl GatewayLab {
    async fn new() -> Self {
        Self::with_models(vec![
            "opencode/big-pickle".to_string(),
            "opencode-go/claude".to_string(),
            "opencode-go/gemini-1".to_string(),
        ])
        .await
    }

    async fn with_models(models: Vec<String>) -> Self {
        let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let record = Arc::clone(&seen);
        let upstream = Router::new().fallback(move |request: Request| {
            let record = Arc::clone(&record);
            async move {
                let uri = request.uri().to_string();
                let headers = format!("{:?}", request.headers());
                record.lock().unwrap().push((uri, headers));
                if request.headers().get("accept").is_some_and(|v| v == "redirect") {
                    return (StatusCode::FOUND, [("location", "http://127.0.0.1:1/")]).into_response();
                }
                ([("set-cookie", "a=b"), ("content-type", "text/event-stream")], "answer").into_response()
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, upstream).await });
        let tmp = TempDir::new().unwrap();
        let socket = tmp.path().join("model.sock");
        let group = std::os::unix::fs::MetadataExt::gid(&std::fs::metadata(tmp.path()).unwrap());
        let gateway = ModelGateway::start(&socket, group, &url, TOKEN, models).unwrap();
        Self { _tmp: tmp, socket, seen, gateway }
    }

    async fn post(&self, path: &str, headers: &str, body: &str) -> String {
        self.send(&format!(
            "POST {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            body.len()
        ))
        .await
    }

    async fn send(&self, request: &str) -> String {
        let mut stream = UnixStream::connect(&self.socket).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer).await;
        answer
    }
}

#[tokio::test]
async fn the_gateway_adds_the_token_for_each_api() {
    let lab = GatewayLab::new().await;
    let placeholder = "Authorization: Bearer fake\r\nx-api-key: fake\r\nCookie: c=1\r\nX-Other: fake\r\n\
        x-opencode-session: ses_1\r\nx-opencode-project: p1\r\nx-session-affinity: ses_1\r\n";
    for (path, model, expected, header) in [
        ("/zen/chat/completions", "big-pickle", "/openai/v1/chat/completions", "\"Bearer real-token\""),
        ("/zen/responses?a=1", "big-pickle", "/openai/v1/responses", "\"Bearer real-token\""),
        ("/go/messages", "claude", "/go/anthropic/v1/messages", "\"x-api-key\": \"real-token\""),
        (
            "/go/models/gemini-1:streamGenerateContent?alt=sse&key=x",
            "",
            "/go/google/v1beta/models/gemini-1:streamGenerateContent?alt=sse",
            "\"x-goog-api-key\": \"real-token\"",
        ),
    ] {
        let answer = lab.post(path, placeholder, &format!("{{\"model\":\"{model}\"}}")).await;
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("answer"), "{path}: {answer}");
        assert!(!answer.contains("set-cookie") && !answer.contains(TOKEN));
        let (uri, headers) = lab.seen.lock().unwrap().pop().unwrap();
        assert_eq!(uri, expected);
        assert!(headers.contains(header), "{headers}");
        // The real service rejects requests without them
        for expected in ["\"x-opencode-session\": \"ses_1\"", "\"x-opencode-project\"", "\"x-session-affinity\""] {
            assert!(headers.contains(expected), "{headers}");
        }
        assert!(!headers.contains("fake") && !headers.contains("cookie"), "{headers}");
    }
}

#[tokio::test]
async fn the_gateway_only_accepts_the_models_of_the_job() {
    let lab = GatewayLab::new().await;
    for (path, body, status) in [
        ("/zen/chat/completions", r#"{"model":"other"}"#, "403"),
        ("/go/chat/completions", r#"{"model":"big-pickle"}"#, "403"),
        ("/zen/chat/completions", r#"{"model":"other","model":"big-pickle"}"#, "400"),
        ("/zen/chat/completions", "not json", "400"),
        ("/go/models/other:generateContent", "{}", "403"),
        ("/go/models/gemini-1:delete", "{}", "404"),
        ("/go/models/..%2f..%2fusage:generateContent", "{}", "404"),
        ("/zen/../usage", "{}", "404"),
        ("/zen/embeddings", r#"{"model":"big-pickle"}"#, "404"),
        ("/usage", "{}", "404"),
    ] {
        let answer = lab.post(path, "", body).await;
        assert!(answer.starts_with(&format!("HTTP/1.1 {status}")), "{path} {body}: {answer}");
    }
    let answer = lab.send("GET /zen/responses HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await;
    assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
    let too_long = format!(
        "POST /zen/responses HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        40 * 1024 * 1024
    );
    assert!(lab.send(&too_long).await.starts_with("HTTP/1.1 413"));
    assert!(lab.seen.lock().unwrap().is_empty());
    let usage = lab.gateway.usage();
    assert_eq!((usage.answered, usage.failed, usage.refused, usage.reasons.len()), (0, 0, 12, 5));
    assert_eq!(usage.reasons[0], "403 /zen/chat/completions: This model is not the one of the build.");
}

#[tokio::test]
async fn the_gateway_honors_disabled_and_custom_fallback_models() {
    // Fallback disabled ("none"): only the main model is accepted; the automatic fallback is refused.
    let disabled_lab =
        GatewayLab::with_models(allowed_job_models("opencode/big-pickle", "none")).await;
    let ok = disabled_lab
        .post("/zen/chat/completions", "", r#"{"model":"big-pickle"}"#)
        .await;
    assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
    let refused = disabled_lab
        .post("/go/chat/completions", "", r#"{"model":"deepseek-v4.1-flash"}"#)
        .await;
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");

    // Custom fallback model: both main and custom fallback are accepted; automatic fallback is refused.
    let custom_lab = GatewayLab::with_models(allowed_job_models(
        "opencode/big-pickle",
        "opencode-go/deepseek-v4-pro",
    ))
    .await;
    let main_ok = custom_lab
        .post("/zen/chat/completions", "", r#"{"model":"big-pickle"}"#)
        .await;
    assert!(main_ok.starts_with("HTTP/1.1 200"), "{main_ok}");
    let custom_ok = custom_lab
        .post("/go/chat/completions", "", r#"{"model":"deepseek-v4-pro"}"#)
        .await;
    assert!(custom_ok.starts_with("HTTP/1.1 200"), "{custom_ok}");
    let auto_refused = custom_lab
        .post("/go/chat/completions", "", r#"{"model":"deepseek-v4.1-flash"}"#)
        .await;
    assert!(auto_refused.starts_with("HTTP/1.1 403"), "{auto_refused}");
}

#[tokio::test]
async fn the_gateway_does_not_follow_redirects() {
    let lab = GatewayLab::new().await;
    let body = r#"{"model":"big-pickle"}"#;
    let answer = lab.post("/zen/responses", "Accept: redirect\r\n", body).await;
    assert!(answer.starts_with("HTTP/1.1 502"), "{answer}");
    assert!(!answer.contains(TOKEN) && !answer.contains("127.0.0.1"));
    assert_eq!(lab.seen.lock().unwrap().len(), 1);
    assert_eq!(lab.gateway.usage().failed, 1);
}

#[test]
fn opencode_uses_the_gateway_for_every_provider_and_model() {
    let config: serde_json::Value =
        serde_json::from_str(&opencode_config(4000, "opencode-go/claude")).unwrap();
    assert_eq!(config["provider"]["opencode"]["options"]["baseURL"], "http://127.0.0.1:4000/zen");
    assert_eq!(config["provider"]["opencode-go"]["options"]["baseURL"], "http://127.0.0.1:4000/go");
    assert_eq!(config["small_model"], "opencode-go/claude");
}

#[tokio::test]
async fn messages_have_a_size_limit() {
    let long = format!("\"{}\"\n", "x".repeat(MAX_MESSAGE_BYTES as usize));
    let mut reader = BufReader::new(long.as_bytes());
    assert!(read_message::<_, String>(&mut reader).await.unwrap().is_err());
    let mut reader = BufReader::new(&b"\"ping\"\n\"stop\"\n{\"other\":1}\n"[..]);
    assert!(matches!(read_message(&mut reader).await, Some(Ok(ServerMessage::Ping))));
    assert!(matches!(read_message(&mut reader).await, Some(Ok(ServerMessage::Stop))));
    assert!(matches!(read_message::<_, ServerMessage>(&mut reader).await, Some(Err(_))));
    assert!(read_message::<_, ServerMessage>(&mut reader).await.is_none());
}
