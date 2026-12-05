// SPDX-License-Identifier: Apache-2.0
//! The ELF writer's embedded-asset manifest and payload (ADR 0060, spec
//! #1162, ticket #1174): appended to the read-only `PT_LOAD` segment,
//! right after `rodata`, with no compression or encryption yet. Each
//! test reads the program header table the writer emits, as a loader or
//! an inspection tool would, rather than any offset the writer keeps to
//! itself.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

use oska_native::elf::{write, Asset, Code, Layout, Machine, EM_X86_64};

/// Code of `size` bytes, with nothing embedding the layout: these tests
/// only care where the read-only segment lands and what it holds.
struct Fake {
    size: u64,
}

impl Code for Fake {
    fn size(&self) -> u64 {
        self.size
    }
    fn entry(&self) -> u64 {
        0
    }
    fn link(&self, _layout: &Layout) -> Vec<u8> {
        vec![0xcc; self.size as usize]
    }
}

const MACHINE: Machine = Machine {
    e_machine: EM_X86_64,
    page: 0x1000,
};

/// The first `PT_LOAD` segment's bytes in the file and its memory size,
/// read from the program header table the way a loader or inspection
/// tool would: the ELF header names the program header table's offset,
/// entry size and count, and the first `PT_LOAD` entry (`p_type == 1`)
/// names its own file offset, file size and memory size.
fn read_only_segment(file: &[u8]) -> (&[u8], u64) {
    let phoff = u64::from_le_bytes(file[32..40].try_into().expect("8 bytes"));
    let phentsize = u16::from_le_bytes(file[54..56].try_into().expect("2 bytes")) as u64;
    let phnum = u16::from_le_bytes(file[56..58].try_into().expect("2 bytes")) as u64;
    for i in 0..phnum {
        let at = (phoff + i * phentsize) as usize;
        let header = &file[at..at + phentsize as usize];
        let p_type = u32::from_le_bytes(header[0..4].try_into().expect("4 bytes"));
        if p_type == 1 {
            let p_offset = u64::from_le_bytes(header[8..16].try_into().expect("8 bytes"));
            let p_filesz = u64::from_le_bytes(header[32..40].try_into().expect("8 bytes"));
            let p_memsz = u64::from_le_bytes(header[40..48].try_into().expect("8 bytes"));
            let raw = &file[p_offset as usize..(p_offset + p_filesz) as usize];
            return (raw, p_memsz);
        }
    }
    panic!("no PT_LOAD program header found");
}

#[test]
fn with_no_assets_the_file_is_unchanged_from_before_the_manifest() {
    let with_embed = write(&MACHINE, &Fake { size: 16 }, b"rodata", 0, &[], None, None);
    let also_with_embed = write(&MACHINE, &Fake { size: 16 }, b"rodata", 0, &[], None, None);
    assert_eq!(with_embed, also_with_embed);
    // The acceptance criterion this guards: an empty `assets` slice
    // appends nothing, so the read-only segment holds only the headers
    // and `rodata`, as it did before this ticket.
    let (segment, _) = read_only_segment(&with_embed);
    assert!(segment.ends_with(b"rodata"));
}

#[test]
fn one_embedded_asset_lands_in_the_read_only_segment() {
    let file = write(
        &MACHINE,
        &Fake { size: 16 },
        b"rodata",
        0,
        &[Asset {
            name: "greeting.txt",
            bytes: b"hello, embedded world",
            ..Asset::default()
        }],
        None,
        None,
    );
    let (segment, _) = read_only_segment(&file);
    assert!(
        contains(segment, b"greeting.txt"),
        "the read-only segment should hold the asset's name"
    );
    assert!(
        contains(segment, b"hello, embedded world"),
        "the read-only segment should hold the asset's bytes"
    );
}

#[test]
fn the_manifest_names_every_asset_with_its_offset_and_length() {
    let assets = [
        Asset {
            name: "a",
            bytes: b"first",
            ..Asset::default()
        },
        Asset {
            name: "bb",
            bytes: b"second-asset",
            ..Asset::default()
        },
    ];
    let file = write(&MACHINE, &Fake { size: 16 }, b"", 0, &assets, None, None);
    let (segment, _) = read_only_segment(&file);
    let payload_at = find(segment, b"first").expect("payload should be in the segment");
    // Walk the manifest back from the payload to its header: the asset
    // count is a fixed amount before the first record, each record also
    // carries a 12-byte encrypt nonce and a 12-byte obscure nonce (both
    // all zero for this plain build) and a compressed-flag byte plus an
    // 8-byte original length (0 and 0 for this plain build), one
    // key-source record (a kind byte and a 4-byte length, empty for a
    // plain build) follows the last asset record, and one obscure-key
    // presence byte (0, with no key) follows that, before the payload.
    let record_size = |asset: &Asset| 4 + asset.name.len() + 8 + 8 + 12 + 12 + 1 + 8;
    let manifest_at = payload_at - assets.iter().map(record_size).sum::<usize>() - 4 - (1 + 4) - 1;
    let manifest = &segment[manifest_at..];
    assert_eq!(
        u32::from_le_bytes(manifest[0..4].try_into().expect("4 bytes")),
        2,
        "the header names the asset count"
    );
    let mut at = 4;
    let mut offset = 0u64;
    for asset in &assets {
        let name_len = u32::from_le_bytes(manifest[at..at + 4].try_into().expect("4 bytes"));
        assert_eq!(name_len as usize, asset.name.len());
        at += 4;
        assert_eq!(&manifest[at..at + asset.name.len()], asset.name.as_bytes());
        at += asset.name.len();
        let record_offset = u64::from_le_bytes(manifest[at..at + 8].try_into().expect("8 bytes"));
        assert_eq!(record_offset, offset);
        at += 8;
        let record_len = u64::from_le_bytes(manifest[at..at + 8].try_into().expect("8 bytes"));
        assert_eq!(record_len, asset.bytes.len() as u64);
        at += 8;
        assert_eq!(
            &manifest[at..at + 12],
            &[0u8; 12],
            "a plain build's encrypt nonce is zero"
        );
        at += 12;
        assert_eq!(
            &manifest[at..at + 12],
            &[0u8; 12],
            "a plain build's obscure nonce is zero"
        );
        at += 12;
        assert_eq!(
            manifest[at], 0,
            "a plain build's asset is never marked compressed"
        );
        at += 1;
        at += 8;
        offset += asset.bytes.len() as u64;
    }
    // The key-source record follows the last asset record: a plain
    // build's kind is 0, with no name.
    assert_eq!(manifest[at], 0, "a plain build has no key source");
    at += 1;
    let key_name_len = u32::from_le_bytes(manifest[at..at + 4].try_into().expect("4 bytes"));
    assert_eq!(key_name_len, 0);
    at += 4;
    // The obscure-key record follows the key-source record: a plain
    // build has no obscure key either.
    assert_eq!(manifest[at], 0, "a plain build has no obscure key");
    at += 1;
    // The payload follows the obscure-key record, with every asset's
    // bytes concatenated in order, each at the offset its record named.
    let payload = &manifest[at..];
    let mut expected = Vec::new();
    for asset in &assets {
        expected.extend_from_slice(asset.bytes);
    }
    assert_eq!(&payload[..expected.len()], &expected[..]);
}

/// Whether `needle` occurs anywhere in `haystack`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    find(haystack, needle).is_some()
}

/// The first index in `haystack` where `needle` starts, if any.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
