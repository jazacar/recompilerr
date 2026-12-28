//! Title IDs in the header of a `.nup` file, alone and inside a `.zip`. All of them are made up.

#[allow(dead_code)]
mod fakes;

use std::cell::Cell;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::rc::Rc;

use recompilerr_server::util::nup_header::read_title_ids;
use recompilerr_server::util::zip_crypto::{inspect_zip_archive, read_nup_title_ids};
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

use fakes::sample_nup::{sample_nup, ADDON, BASE, SYSTEM, UPDATE};

const GAME: u64 = 0x0400_0000_DEAD_0000;
const PASSWORD: &str = "SampleZip99!";
const MAX_HEADER_BYTES: u64 = 129 * 1024;

fn title_ids(nup: &[u8]) -> Option<Vec<u64>> {
    read_title_ids(nup, nup.len() as u64).map(|ids| ids.into_iter().collect())
}

/// Counts the bytes that are read.
struct Counted<R>(R, Rc<Cell<u64>>);

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = self.0.read(buf)?;
        self.1.set(self.1.get() + len as u64);
        Ok(len)
    }
}

impl<R: Seek> Seek for Counted<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

fn zip_of(files: &[(&str, &[u8])], options: SimpleFileOptions) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn the_title_ids_of_a_game_its_updates_and_its_dlc() {
    let packages = [
        (GAME, BASE),
        (GAME + 0x800, UPDATE),
        (GAME, UPDATE),
        (GAME + 0x1001, ADDON),
        (0, ADDON),
        (0x0100_0000_0000_0809, SYSTEM),
    ];
    let nup = sample_nup(&packages, 100);
    assert_eq!(title_ids(&nup).unwrap(), [GAME, GAME + 0x800, GAME + 0x1001]);

    // A later version of the header can be larger
    let mut larger = nup.clone();
    larger.splice(0x80..0x80, [7; 16]);
    larger[0x04] = 0x90;
    larger[0x08] = 0x90;
    for offset in [0x38, 0x40] {
        let value = u64::from_le_bytes(larger[offset..offset + 8].try_into().unwrap()) + 16;
        larger[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    assert_eq!(title_ids(&larger), title_ids(&nup));
}

#[test]
fn a_header_that_breaks_the_format_has_no_title_ids() {
    let nup = sample_nup(&[(GAME, BASE)], 100);
    assert!(title_ids(&nup).is_some());
    for (what, offset, bytes) in [
        ("another format", 0x00, &b"PFS0"[..]),
        ("another version", 0x03, &[2]),
        ("a small header", 0x04, &[0x7F]),
        ("the TOC is not after the header", 0x08, &[0x90]),
        ("the TOC is too small", 0x10, &[0x6F]),
        ("the TOC does not end", 0x10, &[0xFF; 8]),
        ("the content is over the TOC", 0x38, &[0x80]),
        ("the content is not aligned", 0x38, &[0xF1]),
        ("the content is after the end", 0x38, &[0xF0, 0xFF]),
        ("another size", 0x40, &[0]),
        ("no packages", 0x48, &[0]),
        ("more packages than the TOC", 0x48, &[2]),
        ("too many packages", 0x48, &[0xFF; 4]),
        ("an unknown flag", 0x4C, &[1]),
        ("no TOC", 0x80, b"BAD!"),
        ("another number of packages in the TOC", 0x84, &[2]),
        ("an unknown kind of package", 0xB0 + 0x18, &[5]),
    ] {
        let mut broken = nup.clone();
        broken[offset..offset + bytes.len()].copy_from_slice(bytes);
        assert_eq!(title_ids(&broken), None, "{what}");
    }
    assert_eq!(read_title_ids(&nup[..], nup.len() as u64 + 1), None);
}

#[test]
fn a_hostile_header_does_not_panic_or_read_too_much() {
    let nup = sample_nup(&[(GAME, BASE), (GAME, UPDATE)], 0);
    for len in 0..nup.len() {
        assert_eq!(title_ids(&nup[..len]), None);
        assert_eq!(read_title_ids(&nup[..len], nup.len() as u64), None);
    }
    for offset in 0..nup.len() {
        for value in [0x00, 0x01, 0x7F, 0x80, 0xFF] {
            let mut changed = nup.clone();
            changed[offset] = value;
            title_ids(&changed);
            changed[offset..].fill(value);
            title_ids(&changed);
        }
    }

    let most = sample_nup(&vec![(GAME, BASE); 1024], 1 << 20);
    let read = Rc::new(Cell::new(0));
    assert!(read_title_ids(Counted(&most[..], Rc::clone(&read)), most.len() as u64).is_some());
    assert!(read.get() <= MAX_HEADER_BYTES, "{}", read.get());
    assert_eq!(title_ids(&sample_nup(&vec![(GAME, BASE); 1025], 0)), None);
}

#[test]
fn a_nup_is_read_inside_a_zip() {
    let nup = sample_nup(&[(GAME, BASE)], 1 << 20);
    let update = sample_nup(&[(GAME + 0x800, UPDATE)], 0);
    let files: [(&str, &[u8]); 5] = [
        ("readme.txt", b"synthetic"),
        ("Sample/game.NUP", &nup),
        ("broken.nup", b"synthetic"),
        ("empty.nup", b""),
        ("Sample/update.nup", &update),
    ];
    let options = SimpleFileOptions::default();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("dump.zip");
    for (options, password) in [
        (options.compression_method(CompressionMethod::Stored), None),
        (options.compression_method(CompressionMethod::Deflated), None),
        (options.with_aes_encryption(AesMode::Aes256, PASSWORD), Some(PASSWORD)),
    ] {
        std::fs::write(&path, zip_of(&files, options)).unwrap();
        let zip = inspect_zip_archive(&path, password).unwrap();
        assert_eq!(zip.nup_title_ids, ["04000000DEAD0000", "04000000DEAD0800"]);
        assert_eq!((zip.entry_count, zip.encrypted), (5, password.is_some()));
    }

    // Only the extension says what is a `.nup`
    std::fs::write(&path, zip_of(&[("game.bin", &nup), ("nup", &nup)], options)).unwrap();
    assert!(inspect_zip_archive(&path, None).unwrap().nup_title_ids.is_empty());
}

#[test]
fn an_archive_with_many_or_hostile_nups_is_not_read_whole() {
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let read_of = |zip: &[u8], names: &[String]| {
        let read = Rc::new(Cell::new(0));
        let ids = read_nup_title_ids(Counted(Cursor::new(zip), Rc::clone(&read)), names, None);
        (ids.len(), read.get())
    };

    let nups: Vec<(String, Vec<u8>)> = (0..40)
        .map(|n| (format!("{n}.nup"), sample_nup(&[(GAME + (n << 16), BASE)], 1 << 20)))
        .collect();
    let files: Vec<(&str, &[u8])> = nups.iter().map(|(name, nup)| (name.as_str(), &nup[..])).collect();
    let names: Vec<String> = nups.iter().map(|(name, _)| name.clone()).collect();
    let (ids, read) = read_of(&zip_of(&files, stored), &names);
    assert_eq!(ids, 16);
    assert!(read < 1 << 20, "{read}");

    // Compressed data that never gives a byte: empty blocks, in an entry marked as compressed
    let empty_blocks = [0x00, 0x00, 0x00, 0xFF, 0xFF].repeat(4 << 20);
    let mut zip = zip_of(&[("game.nup", &empty_blocks)], stored);
    let directory = zip.windows(4).rposition(|bytes| bytes == b"PK\x01\x02").unwrap();
    zip[8] = 8;
    zip[directory + 10] = 8;
    let (ids, read) = read_of(&zip, &["game.nup".to_string()]);
    assert_eq!(ids, 0);
    assert!((1 << 20..5 << 20).contains(&read), "{read}");
}
