use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;

use crate::api::client::host_resolver::HostResolver;
use crate::api::client::trusted_proxy::TrustedProxy;
use crate::util::app_logger;
use crate::util::clock::Clock;

const REAL_IP: &str = "x-real-ip";
const FORWARDED_FOR: &str = "x-forwarded-for";
/// A proxy container that is created again can have another address after this time.
const HOSTS_TTL: Duration = Duration::from_secs(10);
/// Enough to notice a missing proxy, without letting forged headers fill the log
const MAX_WARNINGS: usize = 16;

/// Finds the address of the client behind the configured proxies. Anyone who connects directly can
/// write the proxy headers, so they are ignored unless the connection comes from one of them.
pub struct TrustedProxies {
    proxies: Vec<TrustedProxy>,
    resolver: Arc<dyn HostResolver>,
    clock: Arc<dyn Clock>,
    hosts: tokio::sync::Mutex<Option<(Instant, HashSet<IpAddr>)>>,
    warned: Mutex<HashSet<IpAddr>>,
}

impl TrustedProxies {
    pub fn new(
        proxies: Vec<TrustedProxy>,
        resolver: Arc<dyn HostResolver>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            proxies,
            resolver,
            clock,
            hosts: tokio::sync::Mutex::new(None),
            warned: Mutex::new(HashSet::new()),
        }
    }

    pub async fn client_address(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let peer = peer.to_canonical();
        let Some(real_ip) = headers.get(REAL_IP) else {
            return peer;
        };
        if !self.is_trusted(peer).await {
            self.warn_once(peer);
            return peer;
        }
        let Some(mut client) = real_ip.to_str().ok().and_then(parse_address) else {
            return peer;
        };

        // With another proxy in front, `X-Real-IP` is the address of that proxy. If it is trusted
        // too, follow the hops back to the first address that is not.
        let hops = forwarded_hops(headers);
        if !self.is_trusted(client).await {
            if hops.len() > 1 {
                self.warn_once(client);
            }
            return client;
        }
        for hop in hops.iter().rev() {
            let Some(address) = parse_address(hop) else {
                break;
            };
            client = address;
            if !self.is_trusted(client).await {
                break;
            }
        }
        client
    }

    async fn is_trusted(&self, address: IpAddr) -> bool {
        self.proxies.iter().any(|p| p.contains(address)) || self.is_trusted_host(address).await
    }

    async fn is_trusted_host(&self, address: IpAddr) -> bool {
        let names = self.proxies.iter().filter_map(|p| match p {
            TrustedProxy::Host(name) => Some(name),
            TrustedProxy::Network { .. } => None,
        });
        let mut hosts = self.hosts.lock().await;
        let now = self.clock.now();
        if let Some((resolved_at, addresses)) = hosts.as_ref() {
            if now.saturating_duration_since(*resolved_at) < HOSTS_TTL {
                return addresses.contains(&address);
            }
        }
        let mut addresses = HashSet::new();
        for name in names {
            let resolved = self.resolver.resolve(name).await;
            addresses.extend(resolved.into_iter().map(|a| a.to_canonical()));
        }
        let trusted = addresses.contains(&address);
        *hosts = Some((now, addresses));
        trusted
    }

    fn warn_once(&self, address: IpAddr) {
        let mut warned = self.warned.lock().unwrap_or_else(PoisonError::into_inner);
        if warned.len() < MAX_WARNINGS && warned.insert(address) {
            app_logger::warn(
                "TrustedProxies::client_address",
                &format!(
                    "ignored the proxy headers from {}: it is not in RECOMPILERR_TRUSTED_PROXIES. If it is your reverse proxy, add it; until then, all its users share one login limit",
                    address
                ),
            );
        }
    }
}

fn forwarded_hops(headers: &HeaderMap) -> Vec<&str> {
    headers
        .get_all(FORWARDED_FOR)
        .iter()
        .flat_map(|value| value.to_str().unwrap_or("invalid").split(','))
        .collect()
}

/// Some proxies add the port to the address.
fn parse_address(text: &str) -> Option<IpAddr> {
    let text = text.trim();
    text.parse::<IpAddr>()
        .or_else(|_| text.parse::<SocketAddr>().map(|a| a.ip()))
        .ok()
        .map(|a| a.to_canonical())
}
