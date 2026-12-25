use std::net::IpAddr;
use std::sync::Mutex;

use async_trait::async_trait;
use recompilerr_server::api::client::host_resolver::HostResolver;

/// Knows one host, whose address can change.
pub struct FakeHostResolver {
    pub host: String,
    pub address: Mutex<IpAddr>,
}

#[async_trait]
impl HostResolver for FakeHostResolver {
    async fn resolve(&self, host: &str) -> Vec<IpAddr> {
        if host == self.host {
            vec![*self.address.lock().unwrap()]
        } else {
            Vec::new()
        }
    }
}
