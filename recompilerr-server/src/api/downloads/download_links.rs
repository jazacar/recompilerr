use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rand::Rng;

use crate::api::downloads::download_target::DownloadTarget;
use crate::util::clock::Clock;

/// Only for the start of a download, which can then last as long as it needs.
pub const LINK_LIFETIME: Duration = Duration::from_secs(5 * 60);

const MAX_LINKS_PER_USER: usize = 100;

struct Link {
    user_id: String,
    target: DownloadTarget,
    expires_at: Instant,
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
        links.retain(|_, link| link.expires_at > now);
        let of_user = links.iter().filter(|(_, link)| link.user_id == user_id);
        if of_user.clone().count() >= MAX_LINKS_PER_USER {
            let oldest = of_user.min_by_key(|(_, link)| link.expires_at).map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                links.remove(&oldest);
            }
        }
        let link = Link { user_id: user_id.to_string(), target, expires_at: now + LINK_LIFETIME };
        links.insert(ticket.clone(), link);
        ticket
    }

    /// The user and the file of a ticket that has not expired.
    pub fn find(&self, ticket: &str) -> Option<(String, DownloadTarget)> {
        let now = self.clock.now();
        self.lock()
            .get(ticket)
            .filter(|link| link.expires_at > now)
            .map(|link| (link.user_id.clone(), link.target.clone()))
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Link>> {
        self.links.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
