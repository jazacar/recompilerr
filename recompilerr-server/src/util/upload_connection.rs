use std::time::Duration;

use reqwest::ClientBuilder;

/// How long a server can take nothing of an upload before it counts as gone. One that is alive also
/// stops reading while it waits for its disk, and a busy disk can need minutes.
pub const STALLED_UPLOAD_LIMIT: Duration = Duration::from_secs(300);

/// Changes how long the kernel waits for a server that takes nothing (`TCP_USER_TIMEOUT`, only in
/// Linux). `reqwest` sets 30 seconds, which also cuts a server that is alive and answers that it cannot
/// take more now. `None` is for a client that has its own limit for each request: then the keepalive
/// probes find a server that is gone while nothing is being sent, after one minute.
pub fn with_send_limit(client: ClientBuilder, limit: Option<Duration>) -> ClientBuilder {
    #[cfg(target_os = "linux")]
    return client.tcp_user_timeout(limit);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = limit;
        client
    }
}
