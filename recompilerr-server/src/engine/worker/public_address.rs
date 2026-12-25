use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Whether an address belongs to the public internet. Builds can only connect to those: never to
/// this machine, the local network, a VPN or the metadata service of a cloud provider.
pub fn is_public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    let reserved = match (a, b, c) {
        (0 | 10 | 127, ..) => true,
        (100, 64..=127, _) => true, // carrier NAT, also used by VPNs such as Tailscale
        (169, 254, _) => true,      // link-local, with the metadata service of most clouds
        (172, 16..=31, _) => true,
        (192, 168, _) | (192, 0, 0 | 2) | (192, 88, 99) => true,
        (198, 18 | 19, _) | (198, 51, 100) | (203, 0, 113) => true,
        (224.., ..) => true, // multicast, reserved and broadcast
        _ => false,
    };
    // The internal service of Azure has a public address
    !reserved && address != Ipv4Addr::new(168, 63, 129, 16)
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let s = address.segments();
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        // NAT64: it leads to the IPv4 address at the end
        let [a, b] = s[6].to_be_bytes();
        let [c, d] = s[7].to_be_bytes();
        return is_public_v4(Ipv4Addr::new(a, b, c, d));
    }
    // Only this block is assigned to the internet. Loopback, link-local, private and mapped
    // addresses are outside of it.
    let global = s[0] & 0xe000 == 0x2000;
    let special = (s[0] == 0x2001 && s[1] < 0x200) // Teredo and other protocols
        || (s[0] == 0x2001 && s[1] == 0xdb8) // documentation
        || s[0] == 0x2002 // 6to4, which contains an IPv4 address
        || (s[0] == 0x3fff && s[1] < 0x1000); // documentation
    global && !special
}
