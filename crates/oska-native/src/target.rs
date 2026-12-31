// SPDX-License-Identifier: Apache-2.0
//! Target platforms: what an executable is built for, and the code
//! generator and file each one gets.
//!
//! A target platform is named as release assets name `oskac` builds,
//! such as `linux-aarch64` (GLOSSARY: Supported platform, Target
//! platform). The backend takes the target as an input and never reads
//! the host, so every host writes the same bytes for the same program
//! and target.
//!
//! The backend's code (`ir.rs`) is the same for every target. A target
//! adds a code generator, which turns a module into [`Code`], and a file
//! format, which lays the code out and asks it to [`Code::link`] itself
//! there. To add a target: a variant of [`Target`], its row in
//! [`PLATFORMS`], its code generator, its [`Platform`] (system-call
//! numbers, and its table in `std.rt`), and its arms in the methods of
//! [`Target`]; no other target's code changes.

use oska_syntax::Diagnostic;

use crate::intrinsics::{self, Platform};
use crate::ir::{Module, Symbol};
use crate::{aarch64, codes, elf, macho, pe, x86_64, NOWHERE};

/// One asset the build embeds (ADR 0060, ticket #1178): the name
/// `std.embedded.asset` names it by, and its bytes: the plaintext, or,
/// when the build is compressed (`--embed-compress`, ticket #1180),
/// obscured (`--embed-obscure`, ticket #1182), encrypted
/// (`--embed-encrypt`, ticket #1181), or any combination, the result of
/// applying whichever of those apply, in that order (compress first,
/// the innermost layer, cheapest to run on raw data; obscure next, so
/// its key, compiled into the binary, is the inner layer of the two
/// AES-128-GCM ones; encrypt last, so its externally supplied key is
/// the outer one `std.embedded.read` must undo first). `obscure_nonce`
/// and `encrypt_nonce` are each `None` when their flag was not given,
/// and `Some` with the nonce `seal` used for this asset otherwise, every
/// asset's own (ADR 0060: a key and a nonce must never repeat).
/// `compressed` is `true` only for an asset `std.block.compress` could
/// actually shrink; `original_len` is this asset's length before
/// compression, which `std.embedded.read` gives `std.block.decompress`
/// as its bound (meaningless, and always written as `bytes.len()` by
/// convention, when `compressed` is `false`). Shared by every target's
/// file format ([`elf::write`], [`macho::write`] and [`pe::write`] each
/// take this same shape).
#[derive(Debug, Clone, Copy, Default)]
pub struct Asset<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
    /// The 12-byte nonce `seal` used to obscure this asset with the
    /// key compiled into the binary (`--embed-obscure`), when the build
    /// gave that flag.
    pub obscure_nonce: Option<[u8; 12]>,
    /// The 12-byte nonce `seal` used to encrypt this asset with
    /// `key_source`'s key (`--embed-encrypt`), when the build gave that
    /// flag.
    pub encrypt_nonce: Option<[u8; 12]>,
    /// Whether `bytes` (before any obscuring or encrypting) is this
    /// asset's `std.block` block, rather than its plaintext
    /// (`--embed-compress`, ticket #1180): `false` when the build did
    /// not give the flag, or when `std.block.compress` could not shrink
    /// this particular asset, in which case `bytes` carries the
    /// original bytes unchanged, still a valid, readable asset.
    pub compressed: bool,
    /// This asset's length before compression: `std.embedded.read`'s
    /// bound for `std.block.decompress`, meaningful only when
    /// `compressed` is `true`.
    pub original_len: u64,
}

/// Where an encrypted build's key comes from at run time (ADR 0060,
/// ticket #1181): recorded in the manifest so `std.embedded.read` can
/// read the same key again, through a capability confined to exactly
/// this one name or path. The key's own bytes are never recorded: only
/// which environment variable or file names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource<'a> {
    /// `env:<VAR>`: the one named environment variable.
    Env(&'a str),
    /// `file:<path>`: the one named file.
    File(&'a str),
}

/// The embedded-asset manifest and payload appended to the read-only
/// region, right after the ordinary read-only data: empty when `assets`
/// is empty, so a build with none appends nothing and the file is
/// unchanged (tickets #1174-#1176's acceptance criterion).
///
/// The layout every platform's writer and `std.rt`'s `embedded_read`
/// share: a 4-byte little-endian asset count, then, for each asset in
/// order, its name's length (4 bytes), the name's UTF-8 bytes (no NUL),
/// its offset into the payload (8 bytes), its length (8 bytes), its
/// 12-byte encrypt nonce and its 12-byte obscure nonce (all zero for a
/// build that gave the matching flag's opposite), a compressed-flag byte
/// (`--embed-compress`, ticket #1180: 0 when this asset's stored bytes
/// are not a `std.block` block, 1 when they are), and its 8-byte
/// original length (meaningless, but still written, when the flag is
/// 0); then one key-source record, for the whole build, never per
/// asset: a kind byte (0 for a plain build, 1 for `env:<VAR>`, 2 for
/// `file:<path>`), the name's or path's length (4 bytes) and its UTF-8
/// bytes; then one obscure-key record, also for the whole build: a
/// presence byte (0 when the build did not give `--embed-obscure`, 1
/// otherwise), and, only when it is 1, the 16-byte key `--embed-obscure`
/// compiled into the binary (ADR 0060, ticket #1182: there is no
/// external source to record, unlike `--embed-encrypt`'s key source, so
/// the key itself is what the manifest carries); then the payload,
/// every asset's bytes concatenated in the same order, each at the
/// offset its record names. Every integer is fixed-width little-endian;
/// there is no padding between fields or records.
pub(crate) fn encode_manifest(
    assets: &[Asset],
    key_source: Option<KeySource>,
    obscure_key: Option<&[u8; 16]>,
) -> Vec<u8> {
    if assets.is_empty() {
        return Vec::new();
    }
    let mut manifest = Vec::new();
    manifest.extend_from_slice(&(assets.len() as u32).to_le_bytes());
    let mut offset = 0u64;
    for asset in assets {
        manifest.extend_from_slice(&(asset.name.len() as u32).to_le_bytes());
        manifest.extend_from_slice(asset.name.as_bytes());
        manifest.extend_from_slice(&offset.to_le_bytes());
        manifest.extend_from_slice(&(asset.bytes.len() as u64).to_le_bytes());
        manifest.extend_from_slice(&asset.encrypt_nonce.unwrap_or([0; 12]));
        manifest.extend_from_slice(&asset.obscure_nonce.unwrap_or([0; 12]));
        manifest.push(u8::from(asset.compressed));
        manifest.extend_from_slice(&asset.original_len.to_le_bytes());
        offset += asset.bytes.len() as u64;
    }
    let (kind, name): (u8, &str) = match key_source {
        None => (0, ""),
        Some(KeySource::Env(name)) => (1, name),
        Some(KeySource::File(name)) => (2, name),
    };
    manifest.push(kind);
    manifest.extend_from_slice(&(name.len() as u32).to_le_bytes());
    manifest.extend_from_slice(name.as_bytes());
    match obscure_key {
        None => manifest.push(0),
        Some(key) => {
            manifest.push(1);
            manifest.extend_from_slice(key);
        }
    }
    for asset in assets {
        manifest.extend_from_slice(asset.bytes);
    }
    manifest
}

/// A target platform the backend compiles for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// Linux on aarch64: a static ELF that makes system calls directly.
    LinuxAarch64,
    /// Linux on x86_64: the same, with x86_64's instructions, system-call
    /// numbers and `std.rt` table.
    LinuxX86_64,
    /// macOS on aarch64 (Apple silicon): a Mach-O that `dyld` loads,
    /// calling the system through `libSystem`, ad-hoc signed.
    MacosAarch64,
    /// macOS on x86_64 (Intel): the same, with x86_64's instructions.
    MacosX86_64,
    /// Windows on x86_64: a PE32+ that the Windows loader loads, calling
    /// the system through `kernel32.dll` (ADR 0020).
    WindowsX86_64,
}

/// Every supported platform, by name, in the order messages list them:
/// its target, or the release that adds its backend.
const PLATFORMS: [(&str, Result<Target, &str>); 5] = [
    ("linux-aarch64", Ok(Target::LinuxAarch64)),
    ("linux-x86_64", Ok(Target::LinuxX86_64)),
    ("macos-aarch64", Ok(Target::MacosAarch64)),
    ("macos-x86_64", Ok(Target::MacosX86_64)),
    ("windows-x86_64", Ok(Target::WindowsX86_64)),
];

impl Target {
    /// Every target the backend compiles for, in the order `oskac build
    /// --target all` builds them.
    pub const ALL: [Target; 5] = [
        Target::LinuxAarch64,
        Target::LinuxX86_64,
        Target::MacosAarch64,
        Target::MacosX86_64,
        Target::WindowsX86_64,
    ];

    /// The target for the supported platform named `platform`. An
    /// unknown name is refused with `E0393`, listing the names. A
    /// supported platform with no backend would be refused with `E0394`,
    /// naming the release that adds it; today every one has a backend.
    pub fn named(platform: &str) -> Result<Target, Diagnostic> {
        match PLATFORMS.iter().find(|(name, _)| *name == platform) {
            Some((_, Ok(target))) => Ok(*target),
            Some((_, Err(release))) => Err(Diagnostic::new(
                codes::NO_BACKEND,
                format!(
                    "`oskac build` cannot build for `{platform}` yet: its native backend \
                     comes in {release}; it builds for {}",
                    listed(Target::ALL.iter().map(|t| t.name()))
                ),
                NOWHERE,
            )),
            None => Err(Diagnostic::new(
                codes::UNKNOWN_PLATFORM,
                format!(
                    "`{platform}` is not a target platform: `--target` takes {}, `all` or `wasm32`",
                    listed(PLATFORMS.iter().map(|(name, _)| *name))
                ),
                NOWHERE,
            )),
        }
    }

    /// The target for the host `oskac` itself runs on, when its platform
    /// has a backend: what `oskac run` and `oskac test` compile for, and
    /// `oskac build` without `--target`. Only the CLI asks; nothing that
    /// compiles reads the host. A platform's name is the host's operating
    /// system and architecture as Rust names them, so no target needs a
    /// line here.
    pub fn host() -> Option<Target> {
        let host = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        Target::HOSTS
            .into_iter()
            .find(|target| target.name() == host)
    }

    /// The targets `oskac run` and `oskac test` compile for on a host of
    /// the same platform: every target (#179).
    pub const HOSTS: [Target; 5] = [
        Target::LinuxAarch64,
        Target::LinuxX86_64,
        Target::MacosAarch64,
        Target::MacosX86_64,
        Target::WindowsX86_64,
    ];

    /// The platform's name, as release assets name `oskac` builds.
    pub fn name(self) -> &'static str {
        match self {
            Target::LinuxAarch64 => "linux-aarch64",
            Target::LinuxX86_64 => "linux-x86_64",
            Target::MacosAarch64 => "macos-aarch64",
            Target::MacosX86_64 => "macos-x86_64",
            Target::WindowsX86_64 => "windows-x86_64",
        }
    }

    /// What an executable's name ends with: `.exe` on Windows, which
    /// runs a file by its extension, and nothing elsewhere.
    pub fn suffix(self) -> &'static str {
        match self {
            Target::WindowsX86_64 => ".exe",
            _ => "",
        }
    }

    /// What the backend gives `std.rt` for this target: its system-call
    /// numbers and its table.
    pub(crate) fn platform(self) -> Platform {
        match self {
            Target::LinuxAarch64 => intrinsics::LINUX_AARCH64,
            Target::LinuxX86_64 => intrinsics::LINUX_X86_64,
            Target::MacosAarch64 => intrinsics::MACOS_AARCH64,
            Target::MacosX86_64 => intrinsics::MACOS_X86_64,
            Target::WindowsX86_64 => intrinsics::WINDOWS_X86_64,
        }
    }

    /// How many arguments a call passes in registers: the rest go through
    /// the module's extra arguments' area.
    pub(crate) fn register_args(self) -> usize {
        match self {
            Target::LinuxAarch64 | Target::MacosAarch64 => aarch64::REGISTER_ARGS,
            Target::LinuxX86_64 | Target::MacosX86_64 | Target::WindowsX86_64 => {
                x86_64::REGISTER_ARGS
            }
        }
    }

    /// For each function of `module`, for each of its instructions, what
    /// this target's machine code for it does that a secret must not
    /// decide (`constant_time.rs`'s tests).
    #[cfg(any(test, feature = "inspect"))]
    pub(crate) fn trace(self, module: &Module) -> Vec<Vec<Selected>> {
        match self {
            Target::LinuxAarch64 | Target::MacosAarch64 => aarch64::trace(module),
            Target::LinuxX86_64 | Target::MacosX86_64 => x86_64::trace(module, false),
            Target::WindowsX86_64 => x86_64::trace(module, true),
        }
    }

    /// Select and encode `module`'s instructions for this target. Fails
    /// only when the code is too large for the target's branches.
    pub(crate) fn emit(self, module: &Module) -> Result<Box<dyn Code>, String> {
        match self {
            Target::LinuxAarch64 | Target::MacosAarch64 => Ok(Box::new(aarch64::emit(module)?)),
            Target::LinuxX86_64 | Target::MacosX86_64 => Ok(Box::new(x86_64::emit(module, false)?)),
            Target::WindowsX86_64 => Ok(Box::new(x86_64::emit(module, true)?)),
        }
    }

    /// The executable file for this target, holding `text`, `rodata`
    /// and `data_size` bytes of zeroed writable data, for a program whose
    /// stack needs `stack` bytes, embedding `assets` (ADR 0060, ticket
    /// #1178; empty from every caller before this ticket, byte for byte
    /// as before).
    #[expect(
        clippy::too_many_arguments,
        reason = "every argument names a distinct, independent input (ADR 0060's `key_source` \
                  and `obscure_key` are the last two); a struct would only rename this list"
    )]
    pub(crate) fn file(
        self,
        text: &dyn Code,
        rodata: &[u8],
        data_size: u32,
        stack: u64,
        assets: &[Asset<'_>],
        key_source: Option<KeySource<'_>>,
        obscure_key: Option<&[u8; 16]>,
    ) -> Vec<u8> {
        let elf = |e_machine, page| {
            elf::write(
                &elf::Machine { e_machine, page },
                text,
                rodata,
                data_size,
                assets,
                key_source,
                obscure_key,
            )
        };
        match self {
            // 64 KiB: the largest page an aarch64 Linux kernel uses.
            Target::LinuxAarch64 => elf(elf::EM_AARCH64, 0x1_0000),
            // 4 KiB: x86_64 Linux's only base page.
            Target::LinuxX86_64 => elf(elf::EM_X86_64, 0x1000),
            Target::MacosAarch64 => self.macho(
                &macho::Machine {
                    cputype: macho::CPU_TYPE_ARM64,
                    cpusubtype: macho::CPU_SUBTYPE_ARM64_ALL,
                    // 16 KiB: Apple silicon's page.
                    page: 0x4000,
                    // macOS 12, the first whose `dyld` binds chained
                    // fixups in an arm64 executable.
                    minos: 0x000c_0000,
                },
                text,
                rodata,
                data_size,
                assets,
                key_source,
                obscure_key,
            ),
            Target::MacosX86_64 => self.macho(
                &macho::Machine {
                    cputype: macho::CPU_TYPE_X86_64,
                    cpusubtype: macho::CPU_SUBTYPE_X86_64_ALL,
                    // 4 KiB: an Intel Mac's page.
                    page: 0x1000,
                    // macOS 12, as on Apple silicon, so both macOS
                    // targets run on the same releases.
                    minos: 0x000c_0000,
                },
                text,
                rodata,
                data_size,
                assets,
                key_source,
                obscure_key,
            ),
            Target::WindowsX86_64 => {
                let imports: Vec<pe::Import> = self
                    .platform()
                    .imports
                    .iter()
                    .map(|i| pe::Import {
                        library: i.library,
                        name: i.symbol,
                    })
                    .collect();
                // The program's stack, and 1 MiB for Windows' own use
                // below it, in the 64 KiB the loader reserves by.
                let reserve = (stack + (1 << 20)).next_multiple_of(1 << 16);
                pe::write(
                    text,
                    rodata,
                    data_size,
                    &imports,
                    reserve,
                    assets,
                    key_source,
                    obscure_key,
                )
            }
        }
    }

    /// A Mach-O for `machine`, importing this target's functions.
    #[expect(
        clippy::too_many_arguments,
        reason = "every argument names a distinct, independent input (ADR 0060's `key_source` \
                  and `obscure_key` are the last two); a struct would only rename this list"
    )]
    fn macho(
        self,
        machine: &macho::Machine,
        text: &dyn Code,
        rodata: &[u8],
        data_size: u32,
        assets: &[Asset<'_>],
        key_source: Option<KeySource<'_>>,
        obscure_key: Option<&[u8; 16]>,
    ) -> Vec<u8> {
        let imports: Vec<&str> = self.platform().imports.iter().map(|i| i.symbol).collect();
        macho::write(
            machine,
            text,
            rodata,
            data_size,
            &imports,
            assets,
            key_source,
            obscure_key,
        )
    }
}

/// `names` in a sentence: `` `a`, `b` and `c` ``.
fn listed<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<String> = names.map(|n| format!("`{n}`")).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// Where the file put each part of the executable, as addresses from
/// the start of the loaded file.
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub rodata: u64,
    pub code: u64,
    pub data: u64,
    /// The import table: one 8-byte slot per library function, which the
    /// dynamic loader fills ([`Symbol::Import`]). Nothing on Linux.
    pub got: u64,
    /// The embedded-asset manifest's address ([`Symbol::Embedded`]),
    /// right after `rodata`'s own bytes: 0 when the build embeds
    /// nothing, which the checker never lets generated code read from
    /// (ADR 0060, ticket #1178).
    pub embedded: u64,
    /// One past the manifest and payload's last byte
    /// ([`Symbol::EmbeddedEnd`]): equal to `embedded` when the build
    /// embeds nothing.
    pub embedded_end: u64,
}

impl Layout {
    /// Where `symbol` is, as an address from the start of the loaded
    /// file. A [`Symbol::Function`] holds the offset of the function's
    /// first byte in the code, as every code generator's [`Code`] holds
    /// it, not the function's id.
    pub fn address(&self, symbol: Symbol) -> u64 {
        match symbol {
            Symbol::Rodata(at) => self.rodata + u64::from(at),
            Symbol::Data(at) => self.data + u64::from(at),
            Symbol::Function(start) => self.code + start as u64,
            Symbol::Import(slot) => self.got + 8 * u64::from(slot),
            Symbol::Embedded => self.embedded,
            Symbol::EmbeddedEnd => self.embedded_end,
        }
    }
}

/// A module's machine code for one target, before the file's layout
/// fixes the addresses it refers to: the interface between every code
/// generator and every file format.
pub trait Code {
    /// Its size in bytes.
    fn size(&self) -> u64;
    /// Where the process starts, in bytes from the start of the code.
    fn entry(&self) -> u64;
    /// Its bytes, placed as `layout` says, with every reference to data
    /// and to code resolved.
    fn link(&self, layout: &Layout) -> Vec<u8>;
}

/// The machine code of one instruction of the backend's code, as the
/// constant-time tests see it ([`Target::trace`]).
#[cfg(any(test, feature = "inspect"))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selected {
    /// Conditional branches.
    pub conditional_branches: usize,
    /// Loads and stores addressed by the stack or frame pointer: stack
    /// slots and saved registers, whose addresses depend on no value.
    pub stack_accesses: usize,
    /// Any other load or store.
    pub other_accesses: usize,
}
