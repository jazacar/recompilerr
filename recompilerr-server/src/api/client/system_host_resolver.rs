use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;

use crate::api::client::host_resolver::HostResolver;

const TIMEOUT: Duration = Duration::from_secs(2);

pub struct SystemHostResolver;

#[async_trait]
impl HostResolver for SystemHostResolver {
    async fn resolve(&self, host: &str) -> Vec<IpAddr> {
        match tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((host, 0))).await {
            Ok(Ok(addresses)) => addresses.map(|a| a.ip()).collect(),
            _ => Vec::new(),
        }
    }
}
