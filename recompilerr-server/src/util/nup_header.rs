//! The header of a `.nup` file, a container of decrypted games of both Switch consoles. The format is
//! NUP v1, from <https://github.com/a55uka/nup/blob/a4840f06c94ddeb414eea5b33c9704ffe995f11c/SPEC.md>.

use std::collections::BTreeSet;
use std::io::{self, Read};

const MAGIC: &[u8] = b"NUP\x01";
const TOC_MAGIC: &[u8] = b"TOC\x01";
const SUPERBLOCK_BYTES: usize = 0x80;
const TOC_HEAD_BYTES: usize = 0x30;
const PACKAGE_BYTES: usize = 0x40;
const BLOB_ALIGNMENT: u64 = 16;
/// A game, its updates and its DLC. The records of more packages would be too much to read.
const MAX_PACKAGES: u32 = 1024;
/// The game itself, an update or a DLC. The next ones, up to `KINDS`, are not of a game.
const GAME_KINDS: u8 = 3;
const KINDS: u8 = 5;

/// The title IDs of the packages in a `.nup` file of `size` bytes, or `None` if its header is not
/// valid. It reads at most 129 KiB from the start of the file, whatever the file says.
///
/// It does not check the hash of the table of contents, because that needs all of it, with a record
/// for each file of the game. So an ID is as reliable as one in the name of a file, not more.
pub fn read_title_ids(mut file: impl Read, size: u64) -> Option<BTreeSet<u64>> {
    let superblock: [u8; SUPERBLOCK_BYTES] = read_block(&mut file)?;
    let header_size = u64::from(u16_at(&superblock, 0x04)?);
    let toc_offset = u64_at(&superblock, 0x08)?;
    let toc_size = u64_at(&superblock, 0x10)?;
    let blob_offset = u64_at(&superblock, 0x38)?;
    let package_count = u32_at(&superblock, 0x48)?;
    let flags = u32_at(&superblock, 0x4C)?;
    let records_size = TOC_HEAD_BYTES as u64 + u64::from(package_count) * PACKAGE_BYTES as u64;
    let is_valid = superblock.starts_with(MAGIC)
        && header_size >= SUPERBLOCK_BYTES as u64
        && toc_offset == header_size
        && toc_size >= records_size
        && toc_offset.checked_add(toc_size).is_some_and(|toc_end| toc_end <= blob_offset)
        && blob_offset % BLOB_ALIGNMENT == 0
        && blob_offset <= size
        && u64_at(&superblock, 0x40)? == size
        && (1..=MAX_PACKAGES).contains(&package_count)
        && flags == 0;
    if !is_valid {
        return None;
    }

    // Fields of a later version of the header, less than 64 KiB
    let extra = header_size - SUPERBLOCK_BYTES as u64;
    if io::copy(&mut file.by_ref().take(extra), &mut io::sink()).ok()? != extra {
        return None;
    }
    let toc: [u8; TOC_HEAD_BYTES] = read_block(&mut file)?;
    if !toc.starts_with(TOC_MAGIC) || u32_at(&toc, 0x04)? != package_count {
        return None;
    }
    let mut title_ids = BTreeSet::new();
    for _ in 0..package_count {
        let package: [u8; PACKAGE_BYTES] = read_block(&mut file)?;
        let title_id = u64_at(&package, 0x00)?;
        let kind = package[0x18];
        if kind >= KINDS {
            return None;
        }
        if kind < GAME_KINDS && title_id != 0 {
            title_ids.insert(title_id);
        }
    }
    Some(title_ids)
}

fn read_block<const N: usize>(file: &mut impl Read) -> Option<[u8; N]> {
    let mut block = [0; N];
    file.read_exact(&mut block).ok()?;
    Some(block)
}

fn u16_at(block: &[u8], offset: usize) -> Option<u16> {
    block.get(offset..)?.first_chunk().copied().map(u16::from_le_bytes)
}

fn u32_at(block: &[u8], offset: usize) -> Option<u32> {
    block.get(offset..)?.first_chunk().copied().map(u32::from_le_bytes)
}

fn u64_at(block: &[u8], offset: usize) -> Option<u64> {
    block.get(offset..)?.first_chunk().copied().map(u64::from_le_bytes)
}
