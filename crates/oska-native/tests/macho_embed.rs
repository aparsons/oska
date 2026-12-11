// SPDX-License-Identifier: Apache-2.0
//! The Mach-O writer's embedded-asset manifest and payload (ADR 0060,
//! spec #1162, ticket #1175): appended to `__DATA_CONST`, right after
//! `__const`, with no compression or encryption yet. Each test reads
//! the load commands the writer emits, as a loader or an inspection
//! tool would, rather than any offset the writer keeps to itself.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_native::macho::{write, Asset, Code, Layout, Machine};

/// Code of `size` bytes, with nothing embedding the layout: these tests
/// only care where `__DATA_CONST` lands and what it holds.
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
    cputype: 0x0100_000c, // CPU_TYPE_ARM64
    cpusubtype: 0,
    page: 0x4000,
    minos: 0x000c_0000,
};

const IMPORTS: [&str; 1] = ["exit"];

/// One segment's load command, parsed from the file's load commands.
struct Segment {
    fileoff: u32,
    filesize: u32,
    sections: Vec<SectionRef>,
}

struct SectionRef {
    name: String,
    addr: u64,
    size: u64,
    offset: u32,
}

/// Every `LC_SEGMENT_64` the file's load commands name, read the way a
/// loader or inspection tool would: the Mach header names the load
/// command count and size, and each `LC_SEGMENT_64` (cmd == 0x19) names
/// its own file offset, file size and section count.
fn segments(file: &[u8]) -> Vec<Segment> {
    let ncmds = u32::from_le_bytes(file[16..20].try_into().expect("4 bytes"));
    let mut at = 32usize;
    let mut found = Vec::new();
    for _ in 0..ncmds {
        let cmd = u32::from_le_bytes(file[at..at + 4].try_into().expect("4 bytes"));
        let cmdsize = u32::from_le_bytes(file[at + 4..at + 8].try_into().expect("4 bytes"));
        if cmd == 0x19 {
            let fileoff = u32::from_le_bytes(file[at + 40..at + 44].try_into().expect("4 bytes"));
            let filesize = u32::from_le_bytes(file[at + 48..at + 52].try_into().expect("4 bytes"));
            let nsects = u32::from_le_bytes(file[at + 64..at + 68].try_into().expect("4 bytes"));
            let mut sections = Vec::new();
            for i in 0..nsects {
                let sect_at = at + 72 + i as usize * 80;
                let name = String::from_utf8_lossy(&file[sect_at..sect_at + 16])
                    .trim_end_matches('\0')
                    .to_string();
                let addr = u64::from_le_bytes(
                    file[sect_at + 32..sect_at + 40]
                        .try_into()
                        .expect("8 bytes"),
                );
                let size = u64::from_le_bytes(
                    file[sect_at + 40..sect_at + 48]
                        .try_into()
                        .expect("8 bytes"),
                );
                let offset = u32::from_le_bytes(
                    file[sect_at + 48..sect_at + 52]
                        .try_into()
                        .expect("4 bytes"),
                );
                sections.push(SectionRef {
                    name,
                    addr,
                    size,
                    offset,
                });
            }
            found.push(Segment {
                fileoff,
                filesize,
                sections,
            });
        }
        at += cmdsize as usize;
    }
    found
}

fn data_const(file: &[u8]) -> Segment {
    segments(file)
        .into_iter()
        .find(|segment| segment.sections.iter().any(|s| s.name == "__const"))
        .expect("__DATA_CONST should be present")
}

#[test]
fn with_no_assets_the_file_is_unchanged_from_before_the_manifest() {
    let with_embed = write(
        &MACHINE,
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        &[],
        None,
        None,
    );
    let also_with_embed = write(
        &MACHINE,
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        &[],
        None,
        None,
    );
    assert_eq!(with_embed, also_with_embed);
    // The acceptance criterion this guards: an empty `assets` slice
    // appends nothing, so `__DATA_CONST` holds only `__got` and
    // `__const`, as it did before this ticket.
    let data_const = data_const(&with_embed);
    assert_eq!(data_const.sections.len(), 2);
    assert!(data_const.sections.iter().all(|s| s.name != "__embed"));
}

#[test]
fn one_embedded_asset_lands_in_a_new_embed_section() {
    let file = write(
        &MACHINE,
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        &[Asset {
            name: "greeting.txt",
            bytes: b"hello, embedded world",
            ..Asset::default()
        }],
        None,
        None,
    );
    let data_const = data_const(&file);
    let embed = data_const
        .sections
        .iter()
        .find(|s| s.name == "__embed")
        .expect("an __embed section should be present");
    let bytes = &file[embed.offset as usize..(embed.offset as u64 + embed.size) as usize];
    assert!(contains(bytes, b"greeting.txt"));
    assert!(contains(bytes, b"hello, embedded world"));
    // `__embed` lies inside `__DATA_CONST`'s own file range.
    assert!(embed.offset >= data_const.fileoff);
    assert!(embed.offset as u64 + embed.size <= (data_const.fileoff + data_const.filesize) as u64);
}

#[test]
fn embedding_leaves_got_and_const_at_the_same_offset_and_size() {
    let without = write(
        &MACHINE,
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        &[],
        None,
        None,
    );
    let with = write(
        &MACHINE,
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        &[Asset {
            name: "x",
            bytes: b"some bytes",
            ..Asset::default()
        }],
        None,
        None,
    );
    let without_const = data_const(&without);
    let with_const = data_const(&with);
    for name in ["__got", "__const"] {
        let before = without_const
            .sections
            .iter()
            .find(|s| s.name == name)
            .expect("section should exist");
        let after = with_const
            .sections
            .iter()
            .find(|s| s.name == name)
            .expect("section should exist");
        assert_eq!(before.offset, after.offset, "{name}'s offset moved");
        assert_eq!(before.size, after.size, "{name}'s size changed");
        assert_eq!(before.addr, after.addr, "{name}'s address moved");
    }
}

#[test]
fn the_signature_is_recomputed_over_the_grown_file() {
    // The code signature's `CodeDirectory.codeLimit` names the number of
    // bytes it hashes, which must equal the signature's own offset in
    // the file: if embedding grew the file but the signature still
    // covered only the old length, this would catch it. `LC_CODE_SIGNATURE`
    // is the last load command; find it by its `cmd` (0x1d) and read the
    // signature blob's `dataoff`, then the `CodeDirectory`'s `codeLimit`
    // field (offset 8 in the blob after its 12-byte SuperBlob header and
    // one index entry of 8 bytes, i.e. at dataoff + 20 + 8).
    let file = write(
        &MACHINE,
        &Fake { size: 16 },
        b"rodata",
        0,
        &IMPORTS,
        &[Asset {
            name: "x",
            bytes: b"some bytes",
            ..Asset::default()
        }],
        None,
        None,
    );
    let ncmds = u32::from_le_bytes(file[16..20].try_into().expect("4 bytes"));
    let mut at = 32usize;
    let mut sig_dataoff = None;
    for _ in 0..ncmds {
        let cmd = u32::from_le_bytes(file[at..at + 4].try_into().expect("4 bytes"));
        let cmdsize = u32::from_le_bytes(file[at + 4..at + 8].try_into().expect("4 bytes"));
        if cmd == 0x1d {
            sig_dataoff = Some(u32::from_le_bytes(
                file[at + 8..at + 12].try_into().expect("4 bytes"),
            ));
        }
        at += cmdsize as usize;
    }
    let dataoff = sig_dataoff.expect("LC_CODE_SIGNATURE should be present") as usize;
    // SuperBlob header (12 bytes) + three BlobIndex entries (8 bytes
    // each: CodeDirectory, Requirements, SignatureSlot) = 36, then
    // CodeDirectory's magic+length+version+flags+hashOffset+identOffset
    // +nSpecialSlots+nCodeSlots (8 fields of 4 bytes) brings us to
    // codeLimit at +32 from the CodeDirectory's start.
    let code_directory_at = dataoff + 12 + 8 * 3;
    let code_limit_at = code_directory_at + 32;
    // The signature's own fields are big-endian (`put32be`/`put64be`),
    // unlike the rest of the file.
    let code_limit = u32::from_be_bytes(
        file[code_limit_at..code_limit_at + 4]
            .try_into()
            .expect("4 bytes"),
    );
    assert_eq!(
        code_limit as usize, dataoff,
        "the signature should cover every byte up to its own offset, in the grown file"
    );
}

/// Whether `needle` occurs anywhere in `haystack`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}
