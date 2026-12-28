use crate::engine::space::disk_place::DiskPlace;

/// Bytes in each place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlaceBytes([u64; DiskPlace::ALL.len()]);

impl PlaceBytes {
    pub fn of(place: DiskPlace, bytes: u64) -> Self {
        Self::default().plus(place, bytes)
    }

    pub fn plus(mut self, place: DiskPlace, bytes: u64) -> Self {
        self.set(place, self.get(place).saturating_add(bytes));
        self
    }

    pub fn get(&self, place: DiskPlace) -> u64 {
        self.0[place as usize]
    }

    pub fn set(&mut self, place: DiskPlace, bytes: u64) {
        self.0[place as usize] = bytes;
    }

    pub fn sum_on(&self, places: &[DiskPlace]) -> u64 {
        places.iter().fold(0, |sum, place| sum.saturating_add(self.get(*place)))
    }

    pub fn total(&self) -> u64 {
        self.sum_on(&DiskPlace::ALL)
    }

    pub fn times(&self, factor: u64) -> Self {
        Self(self.0.map(|bytes| bytes.saturating_mul(factor)))
    }
}
