//! The start of a made-up NCA, encrypted with made-up keys.

use std::sync::LazyLock;

use aes::cipher::{BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Block};

/// Another one in each process
pub static HEADER_KEY: LazyLock<[u8; 32]> = LazyLock::new(rand::random);
/// Of the header, which has two generations: the first consoles only knew the old one
pub const SYSTEM_AREA: u8 = 2;

pub fn sample_nca(old_generation: u8, generation: u8) -> Vec<u8> {
    nca_with(b"NCA3", old_generation, generation, SYSTEM_AREA)
}

pub fn nca_with(magic: &[u8; 4], old_generation: u8, generation: u8, key_area: u8) -> Vec<u8> {
    let mut nca = vec![0; 0x600];
    nca[0x200..0x204].copy_from_slice(magic);
    nca[0x206] = old_generation;
    nca[0x207] = key_area;
    nca[0x220] = generation;
    for (number, sector) in nca.chunks_mut(0x200).enumerate() {
        encrypt_sector(&HEADER_KEY, number as u8, sector);
    }
    nca
}

/// AES-128-XTS with the number of the sector in the last byte.
fn encrypt_sector(key: &[u8; 32], number: u8, data: &mut [u8]) {
    let cipher = |key: &[u8]| Aes128::new_from_slice(key).unwrap();
    let mut tweak = [0; 16];
    tweak[15] = number;
    let mut tweak = Block::from(tweak);
    cipher(&key[16..]).encrypt_block(&mut tweak);
    for chunk in data.chunks_mut(16) {
        let mix = |chunk: &mut [u8], tweak: &Block| {
            chunk.iter_mut().zip(tweak.iter()).for_each(|(byte, t)| *byte ^= t);
        };
        mix(chunk, &tweak);
        let mut block = Block::default();
        block.copy_from_slice(chunk);
        cipher(&key[..16]).encrypt_block(&mut block);
        chunk.copy_from_slice(&block);
        mix(chunk, &tweak);
        let mut carry = 0;
        for byte in tweak.iter_mut() {
            (*byte, carry) = ((*byte << 1) | carry, *byte >> 7);
        }
        tweak[0] ^= carry * 0x87;
    }
}

/// A keys file with a made-up value for each master key up to one.
pub fn keys_up_to(revision: u8) -> String {
    let mut text = format!("; made-up keys\nheader_key = {}\n", hex::encode(*HEADER_KEY));
    for number in 0..=revision {
        text += &format!("master_key_{number:02x} = {}\n", master_key(number));
    }
    text
}

pub fn master_key(revision: u8) -> String {
    format!("{revision:02x}").repeat(15) + "5a"
}
