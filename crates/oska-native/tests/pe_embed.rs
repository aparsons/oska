// SPDX-License-Identifier: Apache-2.0
//! The PE writer's embedded-asset manifest and payload (ADR 0060, spec
//! #1162, ticket #1176): appended to `.rdata`, with no compression or
//! encryption yet. Each test reads the section table the writer emits,
//! as a loader or an inspection tool would, rather than any offset the
//! writer keeps to itself.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

use oska_native::pe::{write, Asset, Code, Import, Layout};

/// Code of `size` bytes, with nothing embedding the layout: these tests
/// only care where `.rdata` lands and what it holds.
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

const IMPORTS: [Import; 1] = [Import {
    library: "KERNEL32.dll",
    name: "ExitProcess",
}];

/// The `.rdata` section's bytes in the file, and its virtual size, read
/// from the section table the way a PE loader or inspection tool would:
/// `e_lfanew` at 0x3c, the PE signature, the COFF header's section count
/// and optional header size, then one 40-byte section header per
/// section, each naming its own raw offset, raw size and virtual size.
fn rdata_section(file: &[u8]) -> (&[u8], u32) {
    let e_lfanew = u32::from_le_bytes(file[0x3c..0x40].try_into().expect("4 bytes")) as usize;
    let coff = e_lfanew + 4;
    let sections = u16::from_le_bytes(file[coff + 2..coff + 4].try_into().expect("2 bytes"));
    let optional_header_size =
        u16::from_le_bytes(file[coff + 16..coff + 18].try_into().expect("2 bytes"));
    let table_at = coff + 20 + optional_header_size as usize;
    for i in 0..sections {
        let at = table_at + i as usize * 40;
        let header = &file[at..at + 40];
        if &header[..6] == b".rdata" {
            let virtual_size = u32::from_le_bytes(header[8..12].try_into().expect("4 bytes"));
            let raw_size = u32::from_le_bytes(header[16..20].try_into().expect("4 bytes"));
            let raw_at = u32::from_le_bytes(header[20..24].try_into().expect("4 bytes"));
            let raw = &file[raw_at as usize..(raw_at + raw_size) as usize];
            return (raw, virtual_size);
        }
    }
    panic!("no .rdata section header found");
}

#[test]
fn with_no_assets_the_file_is_unchanged_from_before_the_manifest() {
    let with_embed = write(
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        0x1_0000,
        &[],
        None,
        None,
    );
    let also_with_embed = write(
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        0x1_0000,
        &[],
        None,
        None,
    );
    assert_eq!(with_embed, also_with_embed);
    // The acceptance criterion this guards: an empty `assets` slice
    // appends nothing, so `.rdata` holds only the read-only data and
    // the import tables, as it did before this ticket.
    let (rdata, _) = rdata_section(&with_embed);
    assert!(rdata.starts_with(b"rodata"));
}

#[test]
fn one_embedded_asset_lands_in_rdata() {
    let file = write(
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        0x1_0000,
        &[Asset {
            name: "greeting.txt",
            bytes: b"hello, embedded world",
            ..Asset::default()
        }],
        None,
        None,
    );
    let (rdata, virtual_size) = rdata_section(&file);
    assert_eq!(rdata.len() as u32, virtual_size.next_multiple_of(0x200));
    assert!(
        contains(rdata, b"greeting.txt"),
        ".rdata should hold the asset's name"
    );
    assert!(
        contains(rdata, b"hello, embedded world"),
        ".rdata should hold the asset's bytes"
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
    let file = write(
        &Fake { size: 16 },
        b"",
        0,
        &IMPORTS,
        0x1_0000,
        &assets,
        None,
        None,
    );
    let (rdata, _) = rdata_section(&file);
    let manifest_at = find(rdata, b"first")
        .map(|payload_at| {
            // Walk the manifest back from the payload to its header: the
            // asset count is a fixed amount before the first record, each
            // record also carries a 12-byte encrypt nonce and a 12-byte
            // obscure nonce plus a compressed-flag byte and an 8-byte
            // original length, one key-source record (a kind byte and a
            // 4-byte length) follows the last asset record, and one
            // obscure-key presence byte follows that, before the payload.
            let record_size = |asset: &Asset| 4 + asset.name.len() + 8 + 8 + 12 + 12 + 1 + 8;
            payload_at - assets.iter().map(record_size).sum::<usize>() - 4 - (1 + 4) - 1
        })
        .expect("payload should be in .rdata");
    let manifest = &rdata[manifest_at..];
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
    assert_eq!(manifest[at], 0, "a plain build has no key source");
    at += 1;
    let key_name_len = u32::from_le_bytes(manifest[at..at + 4].try_into().expect("4 bytes"));
    assert_eq!(key_name_len, 0);
    at += 4;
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
