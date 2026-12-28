use crate::engine::space::disk_place::DiskPlace;
use crate::util::file_storage::DiskVolume;

/// A disk with the places that it holds, as it was when it was measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskState {
    pub places: Vec<DiskPlace>,
    pub free_bytes: u64,
}

impl DiskState {
    /// Places on the same disk share its free space. The ones without a measure are left out, so
    /// they never stop anything.
    pub fn group(volumes: &[(DiskPlace, Option<DiskVolume>)]) -> Vec<Self> {
        let mut disks: Vec<(&DiskVolume, Self)> = Vec::new();
        for (place, volume) in volumes {
            let Some(volume) = volume else {
                continue;
            };
            match disks.iter_mut().find(|(known, _)| known.same_disk(volume)) {
                Some((_, disk)) => disk.places.push(*place),
                None => {
                    disks.push((volume, Self { places: vec![*place], free_bytes: volume.free_bytes }))
                }
            }
        }
        disks.into_iter().map(|(_, disk)| disk).collect()
    }
}
