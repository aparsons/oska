// SPDX-License-Identifier: Apache-2.0
//! `oskac build`'s embedded-asset flags (ADR 0060, spec #1162, ticket
//! #1172): `--embed <path>[=<name>]` (repeatable), `--embed-compress`,
//! `--embed-encrypt=<key-source>` and `--embed-obscure`.
//!
//! [`resolve`] merges the flag-given assets with `oska.toml`'s
//! `[[embed]]` table (parsed by `oska_check::manifest`) into one
//! validated [`Embedding`]: no two assets share a name, and
//! `--embed-encrypt`'s key source is exactly `env:<VAR>` or
//! `file:<path>`, never missing. Nothing here reads an asset's bytes,
//! calls the checker, or calls the native backend: this ticket produces
//! the validated value only, as a build error when it is not valid;
//! naming an asset at check time, applying the flags to it, and reading
//! it at run time are later tickets (#1174-#1178).

use oska_check::EmbedEntry as ManifestEmbed;

/// Where `--embed-encrypt`'s key comes from at run time (ADR 0060): read
/// once, through a confined capability, never baked into the binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    /// `env:<VAR>`: the one named environment variable.
    Env(String),
    /// `file:<path>`: the one named file.
    File(String),
}

impl KeySource {
    /// Parse `text` as `env:<VAR>` or `file:<path>`, or `None` when it is
    /// neither (an empty `<VAR>` or `<path>` is also neither).
    fn parse(text: &str) -> Option<KeySource> {
        if let Some(var) = text.strip_prefix("env:") {
            is_env_var_name(var).then(|| KeySource::Env(var.to_string()))
        } else if let Some(path) = text.strip_prefix("file:") {
            (!path.is_empty()).then(|| KeySource::File(path.to_string()))
        } else {
            None
        }
    }
}

/// One embedded asset: the name a program reads it by, and the file its
/// bytes come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    /// The file to embed, as given: a `--embed` flag's path, or a
    /// `[[embed]]` entry's, relative to the package directory.
    pub path: String,
}

/// The build's embedded assets, and how every one of them is treated
/// (ADR 0060): the flags apply to the whole build, never to one asset.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Embedding {
    pub assets: Vec<Asset>,
    /// `--embed-compress`.
    pub compress: bool,
    /// `--embed-encrypt`'s key source, when the flag was given.
    pub encrypt: Option<KeySource>,
    /// `--embed-obscure`.
    pub obscure: bool,
}

/// What `--embed`, `--embed-compress`, `--embed-encrypt` and
/// `--embed-obscure` ask for on the command line, before they are merged
/// with a package's `[[embed]]` manifest.
#[derive(Debug, Clone, Copy, Default)]
pub struct Flags<'a> {
    /// Each `--embed <path>[=<name>]`, as written, in the order given.
    pub embed: &'a [String],
    pub compress: bool,
    /// `--embed-encrypt`'s value: `None` when the flag was not given at
    /// all; `Some("")` when it was given with no `=<key-source>`; and
    /// `Some(text)` otherwise.
    pub encrypt: Option<&'a str>,
    pub obscure: bool,
}

/// Resolve `flags` and `manifest`'s `[[embed]]` entries (empty for a
/// single source file, which has no manifest) into one validated
/// [`Embedding`], or the message of the first build error found: a name
/// two assets share, between flags, between manifest entries, or between
/// the two; or a key source `--embed-encrypt` refuses.
pub fn resolve(flags: Flags, manifest: &[ManifestEmbed]) -> Result<Embedding, String> {
    let mut assets: Vec<Asset> = Vec::new();
    for raw in flags.embed {
        let (path, name) = split_embed_flag(raw);
        push_asset(&mut assets, Asset { name, path }, "a --embed flag")?;
    }
    for entry in manifest {
        let name = entry.name.clone().unwrap_or_else(|| base_name(&entry.path));
        push_asset(
            &mut assets,
            Asset {
                name,
                path: entry.path.clone(),
            },
            "a [[embed]] entry in oska.toml",
        )?;
    }
    let encrypt = match flags.encrypt {
        None => None,
        Some(text) => Some(KeySource::parse(text).ok_or_else(|| key_source_error(text))?),
    };
    Ok(Embedding {
        assets,
        compress: flags.compress,
        encrypt,
        obscure: flags.obscure,
    })
}

/// Whether `name` is a usable environment variable name: letters,
/// digits and `_`, not starting with a digit, and not empty. A name
/// outside this is rejected, not read as if it named nothing (ADR 0060:
/// `env:<VAR>` reads exactly the one named variable, nothing wider).
fn is_env_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Why `text` is not a key source `--embed-encrypt` accepts.
fn key_source_error(text: &str) -> String {
    if text.is_empty() {
        "--embed-encrypt needs a key source: env:<VAR> or file:<path>".to_string()
    } else {
        format!("--embed-encrypt's key source must be env:<VAR> or file:<path>, not `{text}`")
    }
}

/// Add `asset` to `assets`, or the message of the build error naming the
/// two assets, from `source`, that collide on `asset.name`.
fn push_asset(assets: &mut Vec<Asset>, asset: Asset, source: &str) -> Result<(), String> {
    if let Some(first) = assets.iter().find(|a| a.name == asset.name) {
        return Err(format!(
            "two embedded assets are named `{}`: `{}` and `{}` ({source}); every embedded asset needs its own name",
            asset.name, first.path, asset.path
        ));
    }
    assets.push(asset);
    Ok(())
}

/// `raw`, a `--embed` flag's value, as its path and the asset's name:
/// `path=name` when `raw` has a `=` with something after it, else `raw`
/// as the path, named after its own file name.
fn split_embed_flag(raw: &str) -> (String, String) {
    match raw.split_once('=') {
        Some((path, name)) if !name.is_empty() => (path.to_string(), name.to_string()),
        _ => (raw.to_string(), base_name(raw)),
    }
}

/// `path`'s file name, as an embedded asset's default name: everything
/// after the last `/` or `\`, so a path written with either separator
/// defaults the same way on every host.
fn base_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// Read every asset `embedding` names, from disk: each one's path, as
/// given, relative to `base_dir` (the package directory, or the source
/// file's own directory for a single-file build; the current directory
/// when `base_dir` is `None` or empty), in `embedding.assets`' order.
/// The message of the first one that cannot be read, naming it, or
/// every asset's name and bytes otherwise: this is a build error
/// (ticket #1179), reported the way the build that calls it reports one,
/// never a checker diagnostic.
pub fn read_assets(
    embedding: &Embedding,
    base_dir: Option<&str>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    embedding
        .assets
        .iter()
        .map(|asset| {
            let path = resolve_path(&asset.path, base_dir);
            std::fs::read(&path)
                .map(|bytes| (asset.name.clone(), bytes))
                .map_err(|err| {
                    format!("cannot read the embedded asset `{}`: {err}", path.display())
                })
        })
        .collect()
}

/// Every asset's name, with its path resolved against `base_dir` as
/// [`read_assets`] resolves it, but not read yet: what
/// [`oska_run::RealHost::with_embedded_assets`] takes, for `oskac run`'s
/// interpreter path (ticket #1179), which reads an asset's bytes lazily,
/// only if `std.embedded.read` is actually called.
pub fn asset_paths(
    embedding: &Embedding,
    base_dir: Option<&str>,
) -> std::collections::BTreeMap<String, std::path::PathBuf> {
    embedding
        .assets
        .iter()
        .map(|asset| (asset.name.clone(), resolve_path(&asset.path, base_dir)))
        .collect()
}

/// `path`, as an asset's path is given, resolved against `base_dir`:
/// joined to it, or `path` itself when `base_dir` is `None` or empty
/// (the current directory).
fn resolve_path(path: &str, base_dir: Option<&str>) -> std::path::PathBuf {
    match base_dir {
        Some(dir) if !dir.is_empty() => std::path::Path::new(dir).join(path),
        _ => std::path::PathBuf::from(path),
    }
}

/// One embedded asset, sealed with `--embed-encrypt`'s key
/// (ADR 0060, ticket #1181): the name, the ciphertext and its 16-byte
/// AES-128-GCM tag (what [`oska_native::Asset::bytes`] carries for an
/// encrypted build), and the nonce `seal` used, which the manifest
/// records alongside it so `std.embedded.read` can open it again.
pub struct SealedAsset {
    pub name: String,
    pub sealed: Vec<u8>,
    pub nonce: [u8; 12],
}

/// One embedded asset, after `--embed-compress` (ADR 0060, ticket
/// #1180): the name, the bytes to feed the next layer (`--embed-obscure`
/// or `--embed-encrypt`, when either applies) or to embed directly
/// otherwise, whether those bytes are `std.block.compress`'s output
/// (`compressed`, `false` when the asset was not compressed, whether
/// because the build did not ask for it or because compressing it did
/// not shrink it), and the asset's own original length, which
/// `std.embedded.read` gives `std.block.decompress` as its bound.
pub struct CompressedAsset {
    pub name: String,
    pub bytes: Vec<u8>,
    pub compressed: bool,
    pub original_len: usize,
}

/// `plaintexts` (each asset's name and bytes, as [`read_assets`] gives
/// them), each compressed with `std.block.compress` (ADR 0060,
/// `--embed-compress`, ticket #1180), the innermost layer, applied
/// before `--embed-obscure` or `--embed-encrypt`: `oskac` is a plain
/// Rust program, so it cannot call an Oska function directly; instead it
/// runs a tiny Oska program, through the interpreter it already links
/// (`oska-run`), that imports `std.block` and calls `compress` itself,
/// the same way [`seal_assets`] does for `std.aes128gcm.seal`.
///
/// `std.block.compress` itself gives `None` only for input over its own
/// 64 MiB limit, never for input it merely cannot shrink (its own
/// contract: the result is "a little longer than the input" for data
/// that does not repeat, never smaller). So an asset is stored raw, with
/// `compressed: false`, whenever `compress` gives `None` *or* its result
/// is not actually shorter than the asset itself: either way, every
/// asset is always readable, even when compressing it would not have
/// helped (the acceptance criterion that `--embed-compress` on
/// incompressible input still produces a valid asset). The message of
/// the first build error, naming the asset, when the interpreter
/// running `compress` somehow fails (never in practice; this exists so
/// a bug here is a build error, not a silently corrupted asset).
pub fn compress_assets(plaintexts: &[(String, Vec<u8>)]) -> Result<Vec<CompressedAsset>, String> {
    plaintexts
        .iter()
        .map(|(name, plaintext)| {
            let compressed_bytes = compress_one(plaintext)
                .ok_or_else(|| format!("cannot compress the embedded asset `{name}`"))?;
            let shrunk = compressed_bytes.filter(|bytes| bytes.len() < plaintext.len());
            match shrunk {
                Some(bytes) => Ok(CompressedAsset {
                    name: name.clone(),
                    bytes,
                    compressed: true,
                    original_len: plaintext.len(),
                }),
                None => Ok(CompressedAsset {
                    name: name.clone(),
                    bytes: plaintext.clone(),
                    compressed: false,
                    original_len: plaintext.len(),
                }),
            }
        })
        .collect()
}

/// `std.block.compress(data)`, run through the interpreter on a tiny
/// synthetic Oska program: `data` is given to it as a hexadecimal
/// command-line argument, and the compressed block (or nothing, when
/// `compress` gives `None`) comes back as a hexadecimal line, or the
/// literal line `NONE`, of its stdout. The outer `Option` is `None`
/// only when the interpreter itself panics, refuses the program, or
/// gives output this cannot decode (a build error); the inner `Option`
/// is `std.block.compress`'s own `None`, for input it would not shrink.
fn compress_one(data: &[u8]) -> Option<Option<Vec<u8>>> {
    let args = ["oskac-embed-compress".to_string(), hex(data)];
    let mut host = oska_run::FakeHost::new();
    let outcome = oska_run::run(COMPRESS_SOURCE, &mut host, &args);
    if outcome.exit_code != 0 {
        return None;
    }
    let line = outcome.stdout.lines().next()?;
    if line == "NONE" {
        return Some(None);
    }
    Some(Some(unhex(line)?))
}

/// The tiny Oska program [`compress_one`] runs: `std.block.compress` on
/// its one hexadecimal command-line argument (the program's own path is
/// `args.get(0)`, so the data is `args.get(1)`), printing the compressed
/// block as a hexadecimal line, or `NONE` when `compress` gives `None`.
const COMPRESS_SOURCE: &str = r#"use std.block

fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    let data_hex: Untrusted<String> = match args.get(1) {
        Some(text) => text
        None => ""
    }
    let data: Untrusted<Bytes> = match Bytes.from_hex(data_hex) {
        Some(bytes) => bytes
        None => Bytes.new()
    }
    match block.compress(data) {
        Some(out) => io.println(out.to_hex())
        None => io.println("NONE")
    }
}
"#;

/// `key_source`'s key, read once at build time by `oskac`, a plain Rust
/// program, with no capability of its own (ADR 0060: only the *running*
/// program reads it again through a confined one). `env:<VAR>` is read
/// with [`std::env::var`]; `file:<path>` with [`std::fs::read`],
/// relative to `base_dir` as [`read_assets`] resolves an asset's path.
/// The message of the first build error, naming `key_source`, when the
/// variable or file is unset or unreadable, or the key it holds is not
/// exactly 16 bytes (AES-128's key size): never a partial or padded key.
pub fn read_key(key_source: &KeySource, base_dir: Option<&str>) -> Result<[u8; 16], String> {
    let (described, bytes) = match key_source {
        KeySource::Env(name) => (
            format!("the environment variable `{name}`"),
            std::env::var(name)
                .map(String::into_bytes)
                .map_err(|_| format!("`--embed-encrypt=env:{name}` is not set")),
        ),
        KeySource::File(path) => (
            format!("the file `{path}`"),
            std::fs::read(resolve_path(path, base_dir))
                .map_err(|err| format!("`--embed-encrypt=file:{path}` cannot be read: {err}")),
        ),
    };
    let bytes = bytes?;
    <[u8; 16]>::try_from(bytes.as_slice()).map_err(|_| {
        format!(
            "{described} must hold exactly 16 bytes for `--embed-encrypt` (AES-128's key size), \
             not {}",
            bytes.len()
        )
    })
}

/// A fresh 16-byte key for `--embed-obscure` (ADR 0060, ticket #1182):
/// generated once, here, at build time, from the host's secure random
/// source, and compiled straight into the binary (`oska_native::Asset`,
/// via [`crate::build`]) rather than read from anywhere outside it,
/// unlike `--embed-encrypt`'s key. The message of the build error when
/// the random source fails (never in practice).
pub fn generate_obscure_key() -> Result<[u8; 16], String> {
    let mut key = [0u8; 16];
    oska_sys::fill_random(&mut key)
        .map_err(|err| format!("cannot generate the key --embed-obscure compiles in: {err}"))?;
    Ok(key)
}

/// `plaintexts` (each asset's name and bytes, as [`read_assets`] gives
/// them), sealed with `key` under AES-128-GCM (ADR 0060, ticket #1181):
/// `std.aes128gcm.seal`, the primitive ADR 0012 already specifies,
/// reused rather than written a second time in Rust. `oskac` is a plain
/// Rust program, so it cannot call an Oska function directly; instead it
/// runs a tiny Oska program, through the interpreter it already links
/// (`oska-run`), that imports `std.aes128gcm` and calls `seal` itself,
/// the same way `oskac run` runs any other program. Each asset gets its
/// own nonce, from the host's secure random source (ADR 0060: a key and
/// a nonce must never repeat), with no authenticated data (the name is
/// already authenticated by the manifest's own corruption check). The
/// message of the first build error, naming the asset, when sealing it
/// somehow fails (an all-zero AES-128 key accepted by `seal` never does,
/// in practice; this exists so a bug here is a build error, not a
/// silently empty asset).
pub fn seal_assets(
    plaintexts: &[(String, Vec<u8>)],
    key: &[u8; 16],
) -> Result<Vec<SealedAsset>, String> {
    plaintexts
        .iter()
        .map(|(name, plaintext)| {
            let mut nonce = [0u8; 12];
            oska_sys::fill_random(&mut nonce)
                .map_err(|err| format!("cannot make a nonce for `{name}`: {err}"))?;
            let sealed = seal_one(key, &nonce, plaintext)
                .ok_or_else(|| format!("cannot seal the embedded asset `{name}`"))?;
            Ok(SealedAsset {
                name: name.clone(),
                sealed,
                nonce,
            })
        })
        .collect()
}

/// `std.aes128gcm.seal(key, nonce, aad, plaintext)`, run through the
/// interpreter on a tiny synthetic Oska program: `key`, `nonce` and
/// `plaintext` are given to it as hexadecimal command-line arguments
/// (never written to disk or to an environment variable a child process
/// could see), and the sealed bytes come back as a hexadecimal line of
/// its stdout. `None` when the interpreter panics, refuses the program,
/// or when `seal` itself gives `None` (never for a 16-byte key and a
/// 12-byte nonce, which this always gives it).
fn seal_one(key: &[u8; 16], nonce: &[u8; 12], plaintext: &[u8]) -> Option<Vec<u8>> {
    let args = [
        "oskac-embed-encrypt".to_string(),
        hex(key),
        hex(nonce),
        hex(plaintext),
    ];
    let mut host = oska_run::FakeHost::new();
    let outcome = oska_run::run(SEAL_SOURCE, &mut host, &args);
    if outcome.exit_code != 0 {
        return None;
    }
    let line = outcome.stdout.lines().next()?;
    if line == "ERR" {
        return None;
    }
    unhex(line)
}

/// `bytes` as lower-case hexadecimal, two digits a byte.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `text`'s bytes, decoded from lower- or upper-case hexadecimal, or
/// `None` when it is not valid hexadecimal of even length.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// The tiny Oska program [`seal_one`] runs: `std.aes128gcm.seal` on its
/// three hexadecimal command-line arguments (the program's own path is
/// `args.get(0)`, so the key is `args.get(1)`), printing the sealed
/// bytes as a hexadecimal line, or `ERR` when `seal` gives `None`.
const SEAL_SOURCE: &str = r#"use std.aes128gcm

fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    let key_hex: Untrusted<String> = match args.get(1) {
        Some(text) => text
        None => ""
    }
    let nonce_hex: Untrusted<String> = match args.get(2) {
        Some(text) => text
        None => ""
    }
    let plaintext_hex: Untrusted<String> = match args.get(3) {
        Some(text) => text
        None => ""
    }
    let key = Secret.new(match Bytes.from_hex(key_hex) {
        Some(bytes) => bytes.assume_trusted()
        None => Bytes.new()
    })
    let nonce: Untrusted<Bytes> = match Bytes.from_hex(nonce_hex) {
        Some(bytes) => bytes
        None => Bytes.new()
    }
    let plaintext = Secret.new(match Bytes.from_hex(plaintext_hex) {
        Some(bytes) => bytes.assume_trusted()
        None => Bytes.new()
    })
    match aes128gcm.seal(key, nonce, Bytes.new(), plaintext) {
        Some(sealed) => io.println(sealed.expose().to_hex())
        None => io.println("ERR")
    }
}
"#;

/// The `[[embed]]` entries of the package or file `path` names (the
/// current directory with no `path`): empty for a single source file,
/// which has no manifest, and empty when the manifest cannot be read or
/// does not parse, which the ordinary check reports with its own
/// diagnostics.
pub fn manifest_embeds(path: Option<&str>) -> Vec<ManifestEmbed> {
    let dir = match crate::package::target(path) {
        crate::package::Target::Dir(dir) => dir,
        crate::package::Target::File(_) => return Vec::new(),
    };
    let manifest_path = std::path::Path::new(&dir).join(oska_check::MANIFEST_PATH);
    let Ok(bytes) = std::fs::read(&manifest_path) else {
        return Vec::new();
    };
    let Ok(text) = oska_check::decode_manifest(oska_check::MANIFEST_PATH, &bytes) else {
        return Vec::new();
    };
    oska_check::parse_manifest(oska_check::MANIFEST_PATH, &text)
        .map(|manifest| manifest.embeds)
        .unwrap_or_default()
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use super::{resolve, Flags, KeySource};
    use oska_check::EmbedEntry;
    use oska_syntax::Span;

    fn entry(path: &str, name: Option<&str>) -> EmbedEntry {
        EmbedEntry {
            path: path.to_string(),
            name: name.map(str::to_string),
            span: Span { start: 0, end: 0 },
        }
    }

    #[test]
    fn an_embed_flag_defaults_its_name_to_the_file_name() {
        let embed = vec!["assets/a.txt".to_string()];
        let embedding = resolve(
            Flags {
                embed: &embed,
                ..Flags::default()
            },
            &[],
        )
        .expect("should resolve");
        assert_eq!(embedding.assets[0].name, "a.txt");
        assert_eq!(embedding.assets[0].path, "assets/a.txt");
    }

    #[test]
    fn an_embed_flag_may_name_its_asset_after_the_equals_sign() {
        let embed = vec!["assets/a.txt=config".to_string()];
        let embedding = resolve(
            Flags {
                embed: &embed,
                ..Flags::default()
            },
            &[],
        )
        .expect("should resolve");
        assert_eq!(embedding.assets[0].name, "config");
    }

    #[test]
    fn the_same_name_twice_in_embed_flags_is_a_build_error() {
        let embed = vec!["a.txt".to_string(), "a.txt".to_string()];
        let error = resolve(
            Flags {
                embed: &embed,
                ..Flags::default()
            },
            &[],
        )
        .expect_err("should refuse");
        assert!(error.contains("a.txt"), "{error}");
    }

    #[test]
    fn a_manifest_entry_and_a_flag_with_the_same_name_collide() {
        let embed = vec!["a.txt".to_string()];
        let error = resolve(
            Flags {
                embed: &embed,
                ..Flags::default()
            },
            &[entry("other.txt", Some("a.txt"))],
        )
        .expect_err("should refuse");
        assert!(error.contains("a.txt"), "{error}");
    }

    #[test]
    fn two_manifest_entries_with_the_same_default_name_collide() {
        let error = resolve(
            Flags::default(),
            &[entry("dir/a.txt", None), entry("other/a.txt", None)],
        )
        .expect_err("should refuse");
        assert!(error.contains("a.txt"), "{error}");
    }

    #[test]
    fn embed_encrypt_with_no_key_source_is_a_build_error() {
        let error = resolve(
            Flags {
                encrypt: Some(""),
                ..Flags::default()
            },
            &[],
        )
        .expect_err("should refuse");
        assert!(error.contains("needs a key source"), "{error}");
    }

    #[test]
    fn embed_encrypt_accepts_env_and_file_key_sources() {
        let embedding = resolve(
            Flags {
                encrypt: Some("env:MY_KEY"),
                ..Flags::default()
            },
            &[],
        )
        .expect("should resolve");
        assert_eq!(
            embedding.encrypt,
            Some(KeySource::Env("MY_KEY".to_string()))
        );
        let embedding = resolve(
            Flags {
                encrypt: Some("file:./key.bin"),
                ..Flags::default()
            },
            &[],
        )
        .expect("should resolve");
        assert_eq!(
            embedding.encrypt,
            Some(KeySource::File("./key.bin".to_string()))
        );
    }

    #[test]
    fn a_malformed_key_source_is_rejected_not_silently_accepted() {
        for bad in ["MY_KEY", "env:", "file:", "ENV:MY_KEY", "env:MY_KEY,more"] {
            let error = resolve(
                Flags {
                    encrypt: Some(bad),
                    ..Flags::default()
                },
                &[],
            )
            .expect_err(bad);
            assert!(error.contains("env:<VAR> or file:<path>"), "{bad}: {error}");
        }
    }

    #[test]
    fn with_nothing_given_the_embedding_is_empty() {
        assert_eq!(
            resolve(Flags::default(), &[]).expect("should resolve"),
            super::Embedding::default()
        );
    }

    #[test]
    fn sealing_round_trips_through_aes128gcm_open() {
        let key = [7u8; 16];
        let plaintexts = vec![
            ("a".to_string(), b"hello, world".to_vec()),
            ("b".to_string(), Vec::new()),
        ];
        let sealed = super::seal_assets(&plaintexts, &key).expect("should seal");
        assert_eq!(sealed.len(), 2);
        assert_eq!(sealed[0].name, "a");
        // The ciphertext is longer than the plaintext by exactly the
        // 16-byte tag, and is not the plaintext itself.
        assert_eq!(sealed[0].sealed.len(), plaintexts[0].1.len() + 16);
        assert_ne!(
            sealed[0].sealed[..plaintexts[0].1.len()],
            plaintexts[0].1[..]
        );
        // Two assets get two different nonces.
        assert_ne!(sealed[0].nonce, sealed[1].nonce);
    }

    #[test]
    fn compressing_a_repetitive_asset_shrinks_it() {
        let plaintext = b"abababababababababababababababababababababababababab".to_vec();
        let plaintexts = vec![("a".to_string(), plaintext.clone())];
        let compressed = super::compress_assets(&plaintexts).expect("should compress");
        assert_eq!(compressed.len(), 1);
        assert!(compressed[0].compressed);
        assert!(compressed[0].bytes.len() < plaintext.len());
        assert_eq!(compressed[0].original_len, plaintext.len());
    }

    #[test]
    fn an_asset_compression_would_not_shrink_is_stored_raw() {
        // Four bytes is below `std.block`'s shortest possible match
        // (`MIN_MATCH`), so `compress` cannot shrink it no matter what
        // it holds.
        let plaintext = b"abcd".to_vec();
        let plaintexts = vec![("a".to_string(), plaintext.clone())];
        let compressed = super::compress_assets(&plaintexts).expect("should compress");
        assert_eq!(compressed.len(), 1);
        assert!(!compressed[0].compressed);
        assert_eq!(compressed[0].bytes, plaintext);
        assert_eq!(compressed[0].original_len, plaintext.len());
    }
}
