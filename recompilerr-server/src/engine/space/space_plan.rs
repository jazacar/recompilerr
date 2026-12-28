use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::place_bytes::PlaceBytes;

/// What a task writes, in steps: files that only one step needs are gone when the next one starts.
/// So a disk needs its largest step, not the sum of all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpacePlan {
    steps: Vec<PlaceBytes>,
}

impl SpacePlan {
    pub fn single(bytes: PlaceBytes) -> Self {
        Self { steps: vec![bytes] }
    }

    pub fn in_steps(steps: Vec<PlaceBytes>) -> Self {
        Self { steps }
    }

    /// Bytes needed on the disk that holds these places.
    pub fn need_on(&self, places: &[DiskPlace]) -> u64 {
        self.steps.iter().map(|step| step.sum_on(places)).max().unwrap_or(0)
    }

    pub fn uses(&self, place: DiskPlace) -> bool {
        self.need_on(&[place]) > 0
    }

    /// The first step has ended. The last one stays until the task ends.
    pub fn finish_step(&mut self) {
        if self.steps.len() > 1 {
            self.steps.remove(0);
        }
    }
}
