use std::net::IpAddr;

use async_trait::async_trait;

#[async_trait]
pub trait HostResolver: Send + Sync {
    /// Current addresses of a host name. Empty if it does not exist.
    async fn resolve(&self, host: &str) -> Vec<IpAddr>;
}
