use sha2::{Digest, Sha256};

pub const BASE: u8 = 0;
pub const UPDATE: u8 = 1;
pub const ADDON: u8 = 2;
pub const SYSTEM: u8 = 4;

/// A `.nup` file as its specification says, with these packages (title ID and kind), no files and
/// `blob_bytes` of zeros as content.
pub fn sample_nup(packages: &[(u64, u8)], blob_bytes: usize) -> Vec<u8> {
    let count = u32::try_from(packages.len()).unwrap();
    let toc_size = 0x30 + packages.len() * 0x40;
    let blob_offset = (0x80 + toc_size).next_multiple_of(16);

    let mut toc = b"TOC\x01".to_vec();
    toc.extend(count.to_le_bytes());
    toc.extend([0; 16]); // Folders and files
    toc.extend((toc_size as u64).to_le_bytes()); // Names, which are empty
    toc.extend([0; 16]);
    for (title_id, kind) in packages {
        let mut package = [0; 0x40];
        package[..8].copy_from_slice(&title_id.to_le_bytes());
        package[0x0C..0x14].fill(0xFF); // Without folders
        package[0x14..0x18].copy_from_slice(&0x10000u32.to_le_bytes());
        package[0x18] = *kind;
        toc.extend(package);
    }

    let mut nup = b"NUP\x01".to_vec();
    nup.extend(0x80u16.to_le_bytes());
    nup.extend(1u16.to_le_bytes());
    nup.extend(0x80u64.to_le_bytes());
    nup.extend((toc_size as u64).to_le_bytes());
    nup.extend(Sha256::digest(&toc));
    nup.extend((blob_offset as u64).to_le_bytes());
    nup.extend(((blob_offset + blob_bytes) as u64).to_le_bytes());
    nup.extend(count.to_le_bytes());
    nup.extend([0; 0x34]); // Flags, UUID and reserved
    nup.extend(toc);
    nup.resize(blob_offset + blob_bytes, 0);
    nup
}
