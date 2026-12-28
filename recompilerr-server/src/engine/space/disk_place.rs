/// A folder of the server that needs space. Several can be on the same disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiskPlace {
    /// Work folders of the games, uploads and packages for the cloud
    Work,
    Roms,
    Builds,
    /// The folder shared with the build worker
    Worker,
    /// Firmware of the consoles, next to the database
    Data,
}

impl DiskPlace {
    pub const ALL: [Self; 5] =
        [Self::Work, Self::Roms, Self::Builds, Self::Worker, Self::Data];

    /// For messages, which never show the paths of the server.
    pub fn name(self) -> &'static str {
        match self {
            Self::Work => "work folder",
            Self::Roms => "ROM folder",
            Self::Builds => "builds folder",
            Self::Worker => "folder of the build worker",
            Self::Data => "data folder",
        }
    }
}
