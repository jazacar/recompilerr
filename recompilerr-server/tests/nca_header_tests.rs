//! Which key an NCA needs. The headers are made up.

#[allow(dead_code)]
mod fakes;

use fakes::sample_nca::{nca_with, sample_nca, HEADER_KEY};
use recompilerr_server::util::nca_header::{decrypt_xts, NcaHeader};

fn read(nca: &[u8]) -> Option<(u8, u8)> {
    let header = NcaHeader::read(nca.first_chunk().unwrap(), &HEADER_KEY)?;
    Some((header.key_revision, header.key_area))
}

/// Vectors 1 and 2 of XTS-AES-128 in IEEE 1619, which have a little-endian sector.
#[test]
fn the_decryption_is_the_standard_one() {
    let two_keys = [[0x11; 16], [0x22; 16]].concat();
    for (key, sector, plain, encrypted) in [
        ([0; 32], 0u128, [0; 32], "917cf69ebd68b2ec9b9fe9a3eadda692cd43d2f59598ed858c02c2652fbf922e"),
        (
            *two_keys.first_chunk().unwrap(),
            0x33_3333_3333,
            [0x44; 32],
            "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0",
        ),
    ] {
        let mut data = hex::decode(encrypted).unwrap();
        decrypt_xts(&key, sector.to_le_bytes(), &mut data);
        assert_eq!(data, plain);
    }
}

#[test]
fn the_newest_of_the_two_generations_says_the_key() {
    for (old_generation, generation, revision) in
        [(0, 0, 0), (1, 0, 0), (0, 1, 0), (2, 0, 1), (2, 3, 2), (2, 0x16, 0x15), (2, 0x17, 0x16)]
    {
        assert_eq!(read(&sample_nca(old_generation, generation)), Some((revision, 2)));
    }
    assert_eq!(read(&nca_with(b"NCA3", 0, 4, 0)), Some((3, 0)));
}

#[test]
fn what_is_not_a_known_header_says_nothing() {
    assert_eq!(read(&[0; 0x400]), None);
    assert_eq!(read(&nca_with(b"NCA2", 0, 4, 2)), None);
    assert_eq!(read(&nca_with(b"NCA3", 0, 0xff, 2)), None);
    assert_eq!(read(&nca_with(b"NCA3", 0, 4, 3)), None);
    let nca = sample_nca(2, 4);
    assert!(NcaHeader::read(nca.first_chunk().unwrap(), &[7; 32]).is_none());
}
