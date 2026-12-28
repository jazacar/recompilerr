//! Disk space of the server and of the build worker. Everything that writes large files reserves
//! its space here first, so that two tasks never count on the same free bytes.
//!
//! `SpaceManager::reserve` gives a `DiskReservation`, which lasts until it is dropped: keep it until
//! the files are deleted or in their final place. Meanwhile, tell it what is already written with
//! `set_written` (or `start_file`, for a file that the watch can stop), and use `SpaceManager::resize` if the size changes. For a file that already exists
//! and waits for something, such as a finished package to upload, use `SpaceManager::hold_existing`:
//! builds then wait for it instead of failing.

pub mod build_estimate;
pub mod build_needs;
mod cache_sizes;
pub mod disk_meter;
pub mod disk_place;
mod disk_probe;
pub mod disk_reservation;
pub mod disk_state;
pub mod place_bytes;
pub mod space_holder;
mod space_ledger;
pub mod space_manager;
pub mod space_plan;
pub mod space_refusal;
pub mod space_request;
mod space_watch;
pub mod system_disk_meter;
pub mod unfinished_file;
pub mod unknown_disks;
pub mod upload_space;
