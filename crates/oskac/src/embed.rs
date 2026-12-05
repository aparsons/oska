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
}
