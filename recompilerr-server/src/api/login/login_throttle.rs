use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::api::login::login_attempt::LoginAttempt;
use crate::api::login::login_counter::LoginCounter;
use crate::api::login::login_limits::LoginLimits;
use crate::api::login::login_rejection::LoginRejection;
use crate::util::clock::Clock;

/// Usernames with their own counter in each address. The rest share one.
const MAX_USERNAMES: usize = 16;
/// Counters shared by the addresses that arrive when the table is full
const SHARED_SLOTS: u64 = 256;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(60);

/// Limits failed logins by address, and by address and username. It never blocks a username for
/// every address, because anyone could then lock out its owner.
///
/// The memory is bounded without evicting anything before it expires: otherwise, an attacker could
/// send other usernames or addresses to remove their own penalty.
pub struct LoginThrottle {
    limits: LoginLimits,
    clock: Arc<dyn Clock>,
    /// Random keys, so that nobody can choose names or addresses that share a counter
    hasher: RandomState,
    table: Mutex<Table>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum AddressSlot {
    Own(IpAddr),
    Shared(u64),
}

struct Table {
    addresses: HashMap<AddressSlot, AddressEntry>,
    last_cleanup: Instant,
}

struct AddressEntry {
    total: LoginCounter,
    /// By hash of the username. `None` is the counter shared by the usernames that do not fit.
    usernames: HashMap<Option<u64>, LoginCounter>,
}

impl LoginThrottle {
    pub fn new(limits: LoginLimits, clock: Arc<dyn Clock>) -> Self {
        let last_cleanup = clock.now();
        Self {
            limits,
            clock,
            hasher: RandomState::new(),
            table: Mutex::new(Table {
                addresses: HashMap::new(),
                last_cleanup,
            }),
        }
    }

    /// Admits or refuses a login. An admitted one counts as a failure from this moment, before its
    /// password is checked, so that parallel requests cannot pass the limit together.
    /// `username` must be the same text for every spelling that the database accepts.
    pub fn begin(&self, address: IpAddr, username: &str) -> Result<LoginAttempt, LoginRejection> {
        let now = self.clock.now();
        let reset_after = self.limits.reset_after;
        let mut table = self.lock();
        table.clean_up(now, reset_after);

        let slot = self.slot(&table, address);
        let entry = table.addresses.entry(slot).or_insert_with(|| AddressEntry {
            total: LoginCounter::new(now),
            usernames: HashMap::new(),
        });
        if entry.total.is_expired(now, reset_after) {
            entry.total = LoginCounter::new(now);
        }
        let hash = Some(self.hasher.hash_one(username));
        let has_own = entry.usernames.contains_key(&hash)
            || entry.usernames.keys().flatten().count() < MAX_USERNAMES;
        let key = if has_own { hash } else { None };
        if entry.usernames.get(&key).is_some_and(|c| c.is_expired(now, reset_after)) {
            entry.usernames.remove(&key);
        }

        let mut rejection: Option<LoginRejection> = None;
        for counter in [Some(&mut entry.total), entry.usernames.get_mut(&key)].into_iter().flatten()
        {
            if let Some(wait) = counter.wait(now) {
                let first = !std::mem::replace(&mut counter.reported, true);
                let previous = rejection.take();
                rejection = Some(LoginRejection {
                    retry_after: previous.as_ref().map_or(wait, |r| r.retry_after.max(wait)),
                    first: first || previous.is_some_and(|r| r.first),
                });
            }
        }
        if let Some(rejection) = rejection {
            return Err(rejection);
        }

        let counter = entry.usernames.entry(key).or_insert_with(|| LoginCounter::new(now));
        for (counter, max_failures) in [
            (&mut *counter, self.limits.max_failures),
            (&mut entry.total, self.limits.max_failures_per_address),
        ] {
            counter.failures = counter.failures.saturating_add(1);
            counter.block(now, self.limits.delay(max_failures, counter.failures));
        }
        Ok(LoginAttempt {
            address: slot,
            username: key,
            username_block: counter.blocked_until,
            address_block: entry.total.blocked_until,
        })
    }

    /// The password was right: forgets the failures of this username from this address. The failures
    /// of other usernames stay, so that having an account does not help to attack another one.
    pub fn succeed(&self, attempt: LoginAttempt) {
        self.forgive(attempt, true);
    }

    /// The password could not be checked: takes back this attempt only.
    pub fn abandon(&self, attempt: LoginAttempt) {
        self.forgive(attempt, false);
    }

    /// Addresses in memory, for tests
    pub fn tracked_addresses(&self) -> usize {
        self.lock().addresses.len()
    }

    fn forgive(&self, attempt: LoginAttempt, all_of_username: bool) {
        let mut table = self.lock();
        let Some(entry) = table.addresses.get_mut(&attempt.address) else {
            return;
        };
        let mut forgiven = 1;
        if let Some(counter) = entry.usernames.get_mut(&attempt.username) {
            // The shared counter also has the failures of other usernames
            if all_of_username && attempt.username.is_some() {
                forgiven = counter.failures;
            }
            counter.forgive(forgiven, attempt.username_block);
            if counter.failures == 0 {
                entry.usernames.remove(&attempt.username);
            }
        } else {
            // A parallel login of the same user already took back this attempt
            forgiven = 0;
        }
        entry.total.forgive(forgiven, attempt.address_block);
        if entry.total.failures == 0 && entry.usernames.is_empty() {
            table.addresses.remove(&attempt.address);
        }
    }

    fn slot(&self, table: &Table, address: IpAddr) -> AddressSlot {
        let address = client_network(address);
        let own = AddressSlot::Own(address);
        if table.addresses.contains_key(&own) || table.addresses.len() < self.limits.max_addresses {
            own
        } else {
            AddressSlot::Shared(self.hasher.hash_one(address) % SHARED_SLOTS)
        }
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Table {
    fn clean_up(&mut self, now: Instant, reset_after: Duration) {
        if now.saturating_duration_since(self.last_cleanup) < CLEANUP_INTERVAL {
            return;
        }
        self.last_cleanup = now;
        self.addresses.retain(|_, entry| {
            entry.usernames.retain(|_, c| !c.is_expired(now, reset_after));
            !entry.usernames.is_empty() || !entry.total.is_expired(now, reset_after)
        });
    }
}

/// The part of an address that identifies a client: one IPv6 client usually has a whole /64.
fn client_network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => Ipv6Addr::from_bits(v6.to_bits() & (u128::MAX << 64)).into(),
        v4 => v4,
    }
}
