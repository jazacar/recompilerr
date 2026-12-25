//! The only way out to the internet for builds: an HTTP proxy on a unix socket that refuses
//! everything that is not public. It resolves the names itself and connects to the address that
//! it checked, so a name cannot change its address in between.

use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, UnixListener};
use tokio::sync::Semaphore;
use tokio::time::{timeout, Instant};

use crate::api::client::host_resolver::HostResolver;
use crate::api::client::system_host_resolver::SystemHostResolver;
use crate::engine::worker::public_address::is_public_address;
use crate::util::app_logger;

pub const DEFAULT_EGRESS_SOCKET: &str = "/run/recompilerr-egress/proxy.sock";
const MAX_CONNECTIONS: usize = 256;
const MAX_HEAD_BYTES: usize = 16 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const RESOLVE_ATTEMPTS: usize = 3;
/// A git server can take minutes to prepare a big repository
const IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

pub struct EgressProxy {
    ports: Vec<u16>,
    resolver: Arc<dyn HostResolver>,
    is_allowed: fn(IpAddr) -> bool,
    idle_timeout: Duration,
}

/// What a client asked for, and the first bytes for the destination.
struct Request {
    host: String,
    port: u16,
    is_tunnel: bool,
    first_bytes: Vec<u8>,
}

struct Refusal {
    status: &'static str,
    reason: String,
}

fn refusal(status: &'static str, reason: impl Into<String>) -> Refusal {
    Refusal { status, reason: reason.into() }
}

impl EgressProxy {
    /// `is_allowed` and `idle_timeout` are only different in tests, which connect to this machine.
    pub fn new(
        ports: Vec<u16>,
        resolver: Arc<dyn HostResolver>,
        is_allowed: fn(IpAddr) -> bool,
        idle_timeout: Duration,
    ) -> Self {
        Self { ports, resolver, is_allowed, idle_timeout }
    }

    pub fn from_env() -> Self {
        let mut ports = vec![80, 443];
        let extra = std::env::var("RECOMPILERR_EGRESS_EXTRA_PORTS").unwrap_or_default();
        ports.extend(extra.split(',').filter_map(|port| port.trim().parse::<u16>().ok()));
        Self::new(ports, Arc::new(SystemHostResolver), is_public_address, IDLE_TIMEOUT)
    }

    /// The resolver gives up soon, and a lost packet must not make a long build fail.
    async fn resolve(&self, host: &str) -> Vec<IpAddr> {
        for _ in 0..RESOLVE_ATTEMPTS {
            let addresses = self.resolver.resolve(host).await;
            if !addresses.is_empty() {
                return addresses;
            }
        }
        Vec::new()
    }

    pub async fn serve(self: Arc<Self>, listener: UnixListener) {
        let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        loop {
            // Waiting here leaves new connections in the queue of the socket
            let Ok(slot) = Arc::clone(&slots).acquire_owned().await else {
                return;
            };
            let client = match listener.accept().await {
                Ok((client, _)) => client,
                Err(err) => {
                    app_logger::warn("EgressProxy::serve", &err.to_string());
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let proxy = Arc::clone(&self);
            tokio::spawn(async move {
                let _slot = slot;
                proxy.handle(client).await;
            });
        }
    }

    /// Public for the tests, which use other kinds of streams.
    pub async fn handle<S: AsyncRead + AsyncWrite + Unpin>(&self, mut client: S) {
        let opened = async {
            let request = timeout(HEAD_TIMEOUT, read_request(&mut client))
                .await
                .map_err(|_| refusal("408 Request Timeout", "no request received"))??;
            let server = self.connect(&request).await?;
            Ok::<_, Refusal>((request, server))
        };
        let (request, mut server) = match opened.await {
            Ok(opened) => opened,
            Err(Refusal { status, reason }) => {
                app_logger::warn("EgressProxy::handle", &format!("refused: {}", reason));
                let answer = format!(
                    "HTTP/1.1 {}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    reason.len(),
                    reason
                );
                let _ = client.write_all(answer.as_bytes()).await;
                let _ = client.shutdown().await;
                return;
            }
        };
        let started = if request.is_tunnel {
            client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await
        } else {
            Ok(())
        };
        if started.is_ok() && server.write_all(&request.first_bytes).await.is_ok() {
            relay(client, server, self.idle_timeout).await;
        }
    }

    async fn connect(&self, request: &Request) -> Result<TcpStream, Refusal> {
        let Request { host, port, .. } = request;
        if !self.ports.contains(port) {
            return Err(refusal("403 Forbidden", format!("port {} is not allowed", port)));
        }
        let addresses = match host.parse::<IpAddr>() {
            Ok(address) => vec![address],
            Err(_) => self.resolve(host).await,
        };
        if addresses.is_empty() {
            return Err(refusal("502 Bad Gateway", format!("{:?} was not found", host)));
        }
        // One private address is enough: the name was not made for the internet
        if !addresses.iter().all(|address| (self.is_allowed)(*address)) {
            return Err(refusal(
                "403 Forbidden",
                format!("{:?} is not a public internet address", host),
            ));
        }
        for address in addresses {
            let address = SocketAddr::new(address, *port);
            if let Ok(Ok(stream)) = timeout(CONNECT_TIMEOUT, TcpStream::connect(address)).await {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
        }
        Err(refusal("502 Bad Gateway", format!("cannot connect to {:?}", host)))
    }
}

async fn read_request<S: AsyncRead + Unpin>(client: &mut S) -> Result<Request, Refusal> {
    let bad = |why: &str| refusal("400 Bad Request", why);
    let mut received = Vec::new();
    let head_len = loop {
        if let Some(end) = received.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            break end + 4;
        }
        if received.len() > MAX_HEAD_BYTES {
            return Err(refusal("431 Request Header Fields Too Large", "the request is too long"));
        }
        let mut chunk = [0u8; 4096];
        match client.read(&mut chunk).await {
            Ok(n) if n > 0 => received.extend_from_slice(&chunk[..n]),
            _ => return Err(bad("incomplete request")),
        }
    };
    let after_head = received.split_off(head_len);
    let head = String::from_utf8(received).map_err(|_| bad("invalid request"))?;
    let mut lines = head.trim_end().split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (first.next(), first.next(), first.next(), first.next())
    else {
        return Err(bad("invalid request line"));
    };

    if method == "CONNECT" {
        let (host, port) = split_authority(target, None).ok_or_else(|| bad("invalid address"))?;
        return Ok(Request { host, port, is_tunnel: true, first_bytes: after_head });
    }

    let Some(address) = target.strip_prefix("http://") else {
        return Err(bad("only CONNECT and http:// addresses are supported"));
    };
    let path_start = address.find(['/', '?']).unwrap_or(address.len());
    let (authority, path) = address.split_at(path_start);
    let (host, port) = split_authority(authority, Some(80)).ok_or_else(|| bad("invalid address"))?;
    let slash = if path.starts_with('/') { "" } else { "/" };
    let mut forwarded = format!("{} {}{} {}\r\n", method, slash, path, version);
    for line in lines {
        let name = line.split(':').next().unwrap_or_default().to_ascii_lowercase();
        if !name.starts_with("proxy-") && name != "connection" {
            forwarded.push_str(line);
            forwarded.push_str("\r\n");
        }
    }
    // One request per connection: the next one could be for another host
    forwarded.push_str("Connection: close\r\n\r\n");
    let mut first_bytes = forwarded.into_bytes();
    first_bytes.extend(after_head);
    Ok(Request { host, port, is_tunnel: false, first_bytes })
}

/// `host:port`, with an IPv6 host in brackets.
fn split_authority(authority: &str, default_port: Option<u16>) -> Option<(String, u16)> {
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(port) => port.parse().ok()?,
            None if after.is_empty() => default_port?,
            None => return None,
        };
        (host, port)
    } else {
        match authority.split_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (authority, default_port?),
        }
    };
    let valid = !host.is_empty()
        && host.len() <= 253
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ':'));
    valid.then(|| (host.to_string(), port))
}

/// Copies in both directions until both end, or until nothing moves for `idle`.
async fn relay<A, B>(a: A, b: B, idle: Duration)
where
    A: AsyncRead + AsyncWrite,
    B: AsyncRead + AsyncWrite,
{
    let (a_read, a_write) = tokio::io::split(a);
    let (b_read, b_write) = tokio::io::split(b);
    let last_moved = Mutex::new(Instant::now());
    let watchdog = async {
        loop {
            let deadline = *last_moved.lock().unwrap() + idle;
            if Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep_until(deadline).await;
        }
    };
    tokio::select! {
        _ = async { tokio::join!(pump(a_read, b_write, &last_moved), pump(b_read, a_write, &last_moved)) } => {}
        _ = watchdog => {}
    }
}

async fn pump<R, W>(mut from: R, mut to: W, last_moved: &Mutex<Instant>)
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buffer = vec![0u8; 32 * 1024];
    while let Ok(n) = from.read(&mut buffer).await {
        if n == 0 || to.write_all(&buffer[..n]).await.is_err() {
            break;
        }
        *last_moved.lock().unwrap() = Instant::now();
    }
    let _ = to.shutdown().await;
}

/// Main function of the proxy container.
pub async fn run() -> Result<(), String> {
    let path = std::env::var("RECOMPILERR_EGRESS_SOCKET")
        .unwrap_or_else(|_| DEFAULT_EGRESS_SOCKET.to_string());
    let path = Path::new(&path);
    // Left by the previous run of the container
    let _ = std::fs::remove_file(path);
    let listener =
        UnixListener::bind(path).map_err(|e| format!("cannot listen on {:?}: {}", path, e))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666))
        .map_err(|e| format!("cannot open {:?} to the builds: {}", path, e))?;
    let proxy = Arc::new(EgressProxy::from_env());
    app_logger::info("egress_proxy::run", &format!("listening, ports {:?}", proxy.ports));
    proxy.serve(listener).await;
    Ok(())
}
