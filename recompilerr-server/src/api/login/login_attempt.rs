use std::time::Instant;

use crate::api::login::login_throttle::AddressSlot;

/// An admitted login, already counted as a failure. If it is dropped, it stays counted.
#[derive(Debug)]
#[must_use]
pub struct LoginAttempt {
    pub(super) address: AddressSlot,
    pub(super) username: Option<u64>,
    pub(super) address_block: Option<Instant>,
    pub(super) username_block: Option<Instant>,
}
