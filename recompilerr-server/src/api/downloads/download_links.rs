use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rand::Rng;

use crate::api::downloads::download_target::DownloadTarget;
use crate::util::clock::Clock;

/// To start a download, and to repeat its end if the last bytes did not arrive.
pub const LINK_LIFETIME: Duration = Duration::from_secs(5 * 60);
/// To go on with a download that was cut, since its last connection ended. A night with the computer off.
pub const RESUME_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);
/// Since the link was created, in any case. A connection that is open then goes on.
pub const MAX_LINK_LIFETIME: Duration = Duration::from_secs(3 * 24 * 60 * 60);

const MAX_LINKS_PER_USER: usize = 100;

struct Link {
    user_id: String,
    target: DownloadTarget,
    created_at: Instant,
    /// Without connections. While there is one, only the maximum time counts
    expires_at: Instant,
    connections: usize,
    started: Option<StartedDownload>,
}

/// The content that a link sent first.
struct StartedDownload {
    etag: Option<String>,
    /// The bytes that were sent, in order and without overlaps
    sent: Vec<Range<u64>>,
}

impl Link {
    fn ends_at(&self) -> Instant {
        let latest = self.created_at + MAX_LINK_LIFETIME;
        if self.connections > 0 { latest } else { self.expires_at.min(latest) }
    }
}

/// Tickets of the download links, in memory: a restart of the server ends them. A ticket can be used
/// several times, because browsers and download managers repeat or split the request.
pub struct DownloadLinks {
    links: Mutex<HashMap<String, Link>>,
    clock: Arc<dyn Clock>,
}

impl DownloadLinks {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self { links: Mutex::default(), clock }
    }

    /// Returns the ticket of a new link.
    pub fn create(&self, user_id: &str, target: DownloadTarget) -> String {
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        let ticket = hex::encode(bytes);

        let now = self.clock.now();
        let mut links = self.lock();
        links.retain(|_, link| link.ends_at() > now);
        let of_user = links.iter().filter(|(_, link)| link.user_id == user_id);
        if of_user.clone().count() >= MAX_LINKS_PER_USER {
            // The ones that did not start end first
            let oldest = of_user.min_by_key(|(_, link)| link.ends_at()).map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                links.remove(&oldest);
            }
        }
        let link = Link {
            user_id: user_id.to_string(),
            target,
            created_at: now,
            expires_at: now + LINK_LIFETIME,
            connections: 0,
            started: None,
        };
        links.insert(ticket.clone(), link);
        ticket
    }

    /// The user and the file of a ticket that has not expired.
    pub fn find(&self, ticket: &str) -> Option<(String, DownloadTarget)> {
        let now = self.clock.now();
        self.lock()
            .get(ticket)
            .filter(|link| link.ends_at() > now)
            .map(|link| (link.user_id.clone(), link.target.clone()))
    }

    /// Whether everything that this link sent before is of the content with this ETag.
    pub fn has_only_sent(&self, ticket: &str, etag: &str) -> bool {
        let links = self.lock();
        let started = links.get(ticket).and_then(|link| link.started.as_ref());
        started.is_none_or(|started| started.etag.as_deref() == Some(etag))
    }

    /// Call it when the content starts to be sent. The link can then go on with this download until all
    /// of it was sent. `size` is the one of the whole file, and `first_byte` where this connection starts.
    pub fn start(
        self: &Arc<Self>,
        ticket: &str,
        etag: Option<&str>,
        size: Option<u64>,
        first_byte: u64,
    ) -> LinkConnection {
        if let Some(link) = self.lock().get_mut(ticket) {
            link.connections += 1;
            link.started.get_or_insert_with(|| StartedDownload {
                etag: etag.map(String::from),
                sent: Vec::new(),
            });
        }
        LinkConnection {
            links: Arc::clone(self),
            ticket: ticket.to_string(),
            etag: etag.map(String::from),
            size,
            sent: first_byte..first_byte,
        }
    }

    fn end(&self, connection: &LinkConnection) {
        let now = self.clock.now();
        let mut links = self.lock();
        let Some(link) = links.get_mut(&connection.ticket) else { return };
        link.connections = link.connections.saturating_sub(1);
        let Some(started) = &mut link.started else { return };
        if started.etag == connection.etag {
            add_range(&mut started.sent, connection.sent.clone());
        }
        // The parts of a download manager can end in any order, so it counts all of them together
        let is_complete = match started.sent.as_slice() {
            [sent] => sent.start == 0 && connection.size == Some(sent.end),
            _ => false,
        };
        let more_time = if is_complete { LINK_LIFETIME } else { RESUME_LIFETIME };
        link.expires_at = now + more_time;
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Link>> {
        self.links.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// An open connection of a link. It ends when this is dropped, also after a cut.
pub struct LinkConnection {
    links: Arc<DownloadLinks>,
    ticket: String,
    etag: Option<String>,
    size: Option<u64>,
    sent: Range<u64>,
}

impl LinkConnection {
    pub fn add_sent(&mut self, bytes: usize) {
        self.sent.end += bytes as u64;
    }
}

impl Drop for LinkConnection {
    fn drop(&mut self) {
        self.links.end(self);
    }
}

fn add_range(ranges: &mut Vec<Range<u64>>, new: Range<u64>) {
    if new.is_empty() {
        return;
    }
    ranges.push(new);
    ranges.sort_by_key(|range| range.start);
    ranges.dedup_by(|next, range| {
        let touches = next.start <= range.end;
        if touches {
            range.end = range.end.max(next.end);
        }
        touches
    });
}
