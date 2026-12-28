use std::mem::size_of;
use std::os::fd::RawFd;
use std::time::Duration;

/// How long the kernel lets the server of `url` take nothing before it cuts each connection that this
/// process has open to it. Zero is no limit.
pub fn send_limits_to(url: &str) -> Vec<Duration> {
    let address = url.split('/').nth(2).unwrap();
    let port: u16 = address.rsplit(':').next().unwrap().parse().unwrap();
    let names = std::fs::read_dir("/proc/self/fd").unwrap().map(|entry| entry.unwrap().file_name());
    let sockets: Vec<RawFd> = names.map(|name| name.to_str().unwrap().parse().unwrap()).collect();
    // The end of the server has another port on its other side
    sockets.into_iter().filter(|socket| port_of_peer(*socket) == Some(port)).map(send_limit_of).collect()
}

/// `None` for what is not a connection over IPv4.
fn port_of_peer(socket: RawFd) -> Option<u16> {
    let mut peer = libc::sockaddr_in {
        sin_family: 0,
        sin_port: 0,
        sin_addr: libc::in_addr { s_addr: 0 },
        sin_zero: [0; 8],
    };
    let mut len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
    // SAFETY: `len` is the size of `peer`, and the kernel never writes more
    let result = unsafe { libc::getpeername(socket, (&raw mut peer).cast(), &mut len) };
    let is_ipv4 = result == 0 && i32::from(peer.sin_family) == libc::AF_INET;
    is_ipv4.then(|| u16::from_be(peer.sin_port))
}

fn send_limit_of(socket: RawFd) -> Duration {
    let mut millis: libc::c_uint = 0;
    let mut len = size_of::<libc::c_uint>() as libc::socklen_t;
    let (level, option) = (libc::IPPROTO_TCP, libc::TCP_USER_TIMEOUT);
    // SAFETY: `len` is the size of `millis`, and the kernel never writes more
    let result = unsafe { libc::getsockopt(socket, level, option, (&raw mut millis).cast(), &mut len) };
    assert_eq!(result, 0, "{}", std::io::Error::last_os_error());
    Duration::from_millis(millis.into())
}
