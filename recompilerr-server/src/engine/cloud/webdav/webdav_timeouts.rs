use std::time::Duration;

/// How long to wait for a WebDAV server. The tests use shorter times.
#[derive(Debug, Clone)]
pub struct WebdavTimeouts {
    pub connect: Duration,
    /// For a request that moves no file
    pub metadata: Duration,
    /// Without a single byte sent or received during a transfer
    pub idle: Duration,
    /// For the server to finish with a file: the answer after the last byte of an upload, a copy, a
    /// move or a deletion. It grows with the size of the file, see `finish`. Nextcloud can copy a file
    /// to its trash, at the speed of its disk. A server that disappears is noticed long before: the
    /// keepalive probes of the connection fail within a minute.
    pub finish_base: Duration,
    pub finish_bytes_per_sec: u64,
    /// Before looking again at a file whose answer was lost
    pub poll: Duration,
    /// For a server that rejects the size of an upload before its content comes. One that accepts it
    /// says nothing
    pub announce: Duration,
    /// How long the request of a client waits for an import, which goes on after it. Many proxies
    /// close a request after 60 seconds
    pub client_wait: Duration,
    /// Before repeating a request that is harmless to repeat, and before reading a new `storage-id` back
    pub retry: Duration,
}

impl WebdavTimeouts {
    pub fn finish(&self, size_bytes: u64) -> Duration {
        self.finish_base + Duration::from_secs(size_bytes / self.finish_bytes_per_sec.max(1))
    }
}

impl Default for WebdavTimeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            metadata: Duration::from_secs(60),
            idle: Duration::from_secs(60),
            finish_base: Duration::from_secs(120),
            // 5 times slower than the slowest copy that was measured: 6.6 GB in 532 s. The larger the
            // file, the slower it was. `CloudDeletions` has times that must be longer than this limit
            finish_bytes_per_sec: 2_500_000,
            poll: Duration::from_secs(5),
            announce: Duration::from_secs(3),
            client_wait: Duration::from_secs(50),
            retry: Duration::from_secs(1),
        }
    }
}
