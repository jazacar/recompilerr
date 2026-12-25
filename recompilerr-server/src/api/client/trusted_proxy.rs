use std::net::IpAddr;

/// Bits before the IPv4 address in an IPv4-mapped IPv6 address (`::ffff:10.0.0.1`)
const MAPPED_PREFIX: u8 = 96;

/// A proxy whose `X-Real-IP` header is believed
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustedProxy {
    Network { address: IpAddr, prefix: u8 },
    /// Looked up when needed, because the address of a container changes
    Host(String),
}

impl TrustedProxy {
    /// Parses a comma-separated list of addresses, networks (`10.0.0.0/24`) and host names.
    pub fn parse_list(text: &str) -> Result<Vec<Self>, String> {
        text.split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(|item| Self::parse(item).ok_or_else(|| format!("invalid trusted proxy '{}'", item)))
            .collect()
    }

    fn parse(item: &str) -> Option<Self> {
        if let Some((address, prefix)) = item.split_once('/') {
            let address: IpAddr = address.parse().ok()?;
            let prefix: u8 = prefix.parse().ok()?;
            if prefix > max_prefix(address) {
                return None;
            }
            // Client addresses are compared in their canonical form
            return Some(match address.to_canonical() {
                IpAddr::V4(v4) if address.is_ipv6() && prefix >= MAPPED_PREFIX => {
                    Self::Network { address: v4.into(), prefix: prefix - MAPPED_PREFIX }
                }
                _ => Self::Network { address, prefix },
            });
        }
        if let Ok(address) = item.parse::<IpAddr>() {
            let address = address.to_canonical();
            return Some(Self::Network { address, prefix: max_prefix(address) });
        }
        let valid = item.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        // Without letters it is a mistyped address
        (valid && item.chars().any(|c| c.is_ascii_alphabetic()))
            .then(|| Self::Host(item.to_string()))
    }

    /// Whether this is a network that contains `ip`. Always `false` for host names.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self, ip) {
            (Self::Network { address: IpAddr::V4(net), prefix }, IpAddr::V4(ip)) => {
                let shift = 32 - u32::from(*prefix);
                (net.to_bits() ^ ip.to_bits()).checked_shr(shift).unwrap_or(0) == 0
            }
            (Self::Network { address: IpAddr::V6(net), prefix }, IpAddr::V6(ip)) => {
                let shift = 128 - u32::from(*prefix);
                (net.to_bits() ^ ip.to_bits()).checked_shr(shift).unwrap_or(0) == 0
            }
            _ => false,
        }
    }
}

fn max_prefix(address: IpAddr) -> u8 {
    if address.is_ipv4() { 32 } else { 128 }
}
