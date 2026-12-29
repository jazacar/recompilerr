//! The header of an NCA, the format of the system files of the first Switch. The fields are from
//! <https://switchbrew.org/wiki/NCA>, and hactool reads them in the same way.

use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Block};

/// What has to be read of a file: two signatures, which are not used, and the fields.
pub const NCA_START_BYTES: usize = 0x400;
const SECTOR_BYTES: usize = 0x200;
const MAGIC: &[u8] = b"NCA3";
/// Offsets in the second sector
const OLD_GENERATION: usize = 0x06;
const KEY_AREA: usize = 0x07;
const GENERATION: usize = 0x20;
const INVALID_GENERATION: u8 = 0xff;
const KEY_AREAS: u8 = 3;

/// Which key opens an NCA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NcaHeader {
    /// The number of its `master_key_XX`
    pub key_revision: u8,
    /// 0 is application, 1 is ocean and 2 is system
    pub key_area: u8,
}

impl NcaHeader {
    /// `None` if it is not an NCA, or `header_key` does not open it.
    pub fn read(start: &[u8; NCA_START_BYTES], header_key: &[u8; 32]) -> Option<Self> {
        let mut fields = [0; SECTOR_BYTES];
        fields.copy_from_slice(&start[SECTOR_BYTES..]);
        // The number of the sector is big-endian here, unlike in the standard
        decrypt_xts(header_key, 1u128.to_be_bytes(), &mut fields);
        let generation = fields[OLD_GENERATION].max(fields[GENERATION]);
        let key_area = fields[KEY_AREA];
        if !fields.starts_with(MAGIC) || generation == INVALID_GENERATION || key_area >= KEY_AREAS {
            return None;
        }
        // Generations 0 and 1 have the same key
        Some(Self { key_revision: generation.saturating_sub(1), key_area })
    }
}

/// AES-128-XTS (IEEE 1619) of one sector of whole blocks. `key` has the key of the data and then the
/// key of the tweak.
pub fn decrypt_xts(key: &[u8; 32], sector: [u8; 16], data: &mut [u8]) {
    let mut keys = [[0; 16]; 2];
    keys[0].copy_from_slice(&key[..16]);
    keys[1].copy_from_slice(&key[16..]);
    let [data_cipher, tweak_cipher] = keys.map(|key| Aes128::new(&key.into()));
    let mut tweak = Block::from(sector);
    tweak_cipher.encrypt_block(&mut tweak);
    let mut tweak = u128::from_le_bytes(tweak.into());
    for chunk in data.as_chunks_mut::<16>().0 {
        let mut block = Block::from((u128::from_le_bytes(*chunk) ^ tweak).to_le_bytes());
        data_cipher.decrypt_block(&mut block);
        *chunk = (u128::from_le_bytes(block.into()) ^ tweak).to_le_bytes();
        // Multiplies by x in GF(2^128)
        tweak = (tweak << 1) ^ ((tweak >> 127) * 0x87);
    }
}
