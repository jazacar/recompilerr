use std::collections::HashSet;

use crate::engine::scheduler::work_locks::WorkLock;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::place_bytes::PlaceBytes;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::space_plan::SpacePlan;

/// A request for space.
pub struct SpaceRequest<'a> {
    pub holder: SpaceHolder,
    /// What to reserve
    pub plan: SpacePlan,
    /// The part of `plan` that is not a guess. The request is refused for good only if this cannot
    /// fit.
    pub known: SpacePlan,
    pub build: Option<BuildDetails<'a>>,
}

/// Only for builds, which have a cache and a place in the queue.
pub struct BuildDetails<'a> {
    pub game_id: &'a str,
    /// Of this game. Needed to delete its cache.
    pub lock: &'a WorkLock,
    /// Where its folder is
    pub place: DiskPlace,
    /// Copy of the ROM for the build worker
    pub input_bytes: u64,
    /// Games before this one in the queue that wait for space
    pub ahead: &'a HashSet<String>,
    /// `plan` and `known` if the cache of the game is deleted first
    pub plan_without_cache: SpacePlan,
    pub known_without_cache: SpacePlan,
}

impl SpaceRequest<'_> {
    /// For a file of a known size that is deleted at the end.
    pub fn temporary(holder: SpaceHolder, place: DiskPlace, bytes: u64) -> Self {
        let plan = SpacePlan::single(PlaceBytes::of(place, bytes));
        Self { holder, known: plan.clone(), plan, build: None }
    }
}
