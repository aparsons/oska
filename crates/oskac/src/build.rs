// SPDX-License-Identifier: Apache-2.0
//! `oskac build`: check a source file or package and compile it with the
//! native backend (`oska-native`) to an executable for a target
//! platform, whatever the host.
//!
//! `--target <platform>` names the target platform as release assets
//! name `oskac` builds, such as `linux-aarch64`. Without it, the host's
//! platform is built for when it has a backend, else `linux-aarch64`.
//! An unknown name is refused with `E0393` before anything is read, with
//! exit code 2, as a usage error. (`E0394`, a supported platform with no
//! backend yet, is reserved: every supported platform has one.)
//!
//! The output is the file's stem, or the package directory's name, in the
//! current directory, with `.exe` for Windows, unless `-o` names it.
//! `--target all` builds for every target with a backend, into the
//! directory `-o` names (the current one without it), one file each named
//! `<name>-<platform>`, with `.exe` for Windows. Every
//! target is compiled before any file is written, so a refusal writes
//! nothing.
//!
//! `--target wasm32` writes a core WebAssembly module, `<name>.wasm`, and
//! prints the WASI 0.1 functions it imports, one `import
//! wasi_snapshot_preview1.<name>` line each (ADR 0047); `--target all`
//! never includes it.
//!
//! Success prints nothing, or `{"output": path, "diagnostics": []}` with
//! `--format=json`; for `--target all`, `{"outputs": [path, ...],
//! "diagnostics": []}`. A refusal prints its diagnostics as `oskac check`
//! does, or as `{"output": null, "diagnostics": [...]}`. The exit code is
//! 1 for the checker's diagnostics and an unwritable output (`E0391`), and
//! 2 for a program the backend cannot compile yet (`E0371`, `E0390`), as
//! `oskac run`'s is for one the interpreter cannot run, and for a
//! `--target` it cannot build for.

use std::path::Path;
use std::process::ExitCode;

use oska_check::program::Program;
use oska_native::Target;
use oska_syntax::{json_escape, Diagnostic, Span};

use crate::authority::{Authority, Cleared, Stopped};
use crate::cache::{self, Cached};
use crate::check::print_diagnostics;
use crate::cli::Flags;
use crate::places::Places;
use crate::release;
use crate::source::read_source;

/// What `oskac build` builds for: one target platform, or all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetChoice {
    /// One target: one executable, at the output path.
    One(Target),
    /// `--target all`: every target with a backend, into the output
    /// directory.
    All,
    /// `--target wasm32`: a core WebAssembly module (ADR 0047). It is
    /// not a target platform and `All` does not include it.
    Wasm32,
}

impl TargetChoice {
    /// The choice `--target`'s value names, or with none, the host's
    /// platform when it has a backend, else `linux-aarch64`.
    pub fn named(platform: Option<&str>) -> Result<TargetChoice, Diagnostic> {
        match platform {
            Some("all") => Ok(TargetChoice::All),
            Some("wasm32") => Ok(TargetChoice::Wasm32),
            Some(platform) => Target::named(platform).map(TargetChoice::One),
            None => Ok(TargetChoice::One(
                Target::host().unwrap_or(Target::LinuxAarch64),
            )),
        }
    }
}

/// How `oskac build` was asked to build: the output `-o` names, and the
/// target platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options<'a> {
    pub output: Option<&'a str>,
    pub target: TargetChoice,
    /// `--allow-variable-time`, for `--target wasm32` only (ADR 0047).
    pub allow_variable_time: bool,
    /// The build's embedded assets (ADR 0060, ticket #1179): `--embed`
    /// and `[[embed]]`, already merged and validated by
    /// [`crate::embed::resolve`]. Empty for a build with none, which is
    /// unaffected: the same executable, byte for byte, as before this
    /// field existed.
    pub embedding: &'a crate::embed::Embedding,
}

/// What to make of a program that checked: `oskac build`'s executables,
/// or `oskac release`'s signed release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal<'a> {
    Build(Options<'a>),
    Release(release::Options<'a>),
}

impl Goal<'_> {
    /// The names of the goal's embedded assets, for `CheckOptions`
    /// (ADR 0060, ticket #1179): empty for `Release`, which takes no
    /// embedding flags.
    fn embedded_asset_names(self) -> Vec<String> {
        match self {
            Goal::Build(options) => options
                .embedding
                .assets
                .iter()
                .map(|asset| asset.name.clone())
                .collect(),
            Goal::Release(_) => Vec::new(),
        }
    }

    /// Make the goal of the cleared program, named `name`.
    fn make(
        self,
        cleared: &Cleared,
        places: &Places,
        name: &str,
        json: bool,
        cached: &Cached,
    ) -> ExitCode {
        match self {
            Goal::Build(options) => compile(cleared, places, name, options, json, cached),
            Goal::Release(options) => {
                release::release(cleared, places, name, options, json, cached)
            }
        }
    }

    /// Print a refusal of the program, as the goal's command prints one.
    fn refuse(self, diagnostics: &[Diagnostic], json: bool, code: ExitCode) -> ExitCode {
        match self {
            Goal::Build(_) => refuse(diagnostics, json, code),
            Goal::Release(_) => release::refuse(diagnostics, json, code),
        }
    }
}

/// `oskac build` or `oskac release` on the source file `path`.
pub(crate) fn file(
    authority: &Authority,
    path: &str,
    Flags { json, .. }: Flags,
    goal: Goal,
    store: Option<&cache::Store>,
) -> ExitCode {
    let Some(src) = read_source(path) else {
        return ExitCode::FAILURE;
    };
    let cached = Cached::new(authority, store, cache::file_sources(path, &src));
    let report = oska_check::check_file(
        path,
        &src,
        oska_check::CheckOptions {
            embedded_assets: goal.embedded_asset_names(),
            ..oska_check::CheckOptions::default()
        },
    );
    build_report(authority, report, path, &src, json, goal, &cached)
}

/// [`file`] after the check: build what `report` checked, or refuse it
/// with the report's diagnostics and write nothing. A report with no
/// program (an error node, ADR 0066, or any error) builds nothing.
pub(crate) fn build_report(
    authority: &Authority,
    report: oska_check::CheckReport,
    path: &str,
    src: &str,
    json: bool,
    goal: Goal,
    cached: &Cached,
) -> ExitCode {
    let places = Places::File { path, src };
    if report.runnable().is_none() {
        let diagnostics: Vec<Diagnostic> = report
            .diagnostics
            .into_iter()
            .map(|d| places.locate(d))
            .collect();
        return goal.refuse(&diagnostics, json, ExitCode::FAILURE);
    }
    let stopped = match goal {
        Goal::Build(_) => Stopped::Build,
        Goal::Release(_) => Stopped::Release,
    };
    let cleared = match authority.clear(&report, json, path, None, stopped) {
        Ok(cleared) => cleared,
        Err(code) => return code,
    };
    let stem = Path::new(path)
        .file_stem()
        .map_or_else(|| path.to_string(), |s| s.to_string_lossy().into_owned());
    goal.make(&cleared, &places, &stem, json, cached)
}

/// `oskac build` or `oskac release` on the package in `dir`, whose program
/// the gate cleared.
pub(crate) fn package(
    cleared: &Cleared,
    places: &Places,
    dir: &str,
    goal: Goal,
    json: bool,
    cached: &Cached,
) -> ExitCode {
    let name = std::fs::canonicalize(dir)
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "main".to_string());
    goal.make(cleared, places, &name, json, cached)
}

/// Compile the cleared program, named `name`, for each target `options` asks for,
/// and write the executables. An executable whose inputs are unchanged is
/// reused from the build cache (`cached`).
fn compile(
    cleared: &Cleared,
    places: &Places,
    name: &str,
    options: Options,
    json: bool,
    cached: &Cached,
) -> ExitCode {
    let program = cleared.program();
    if options.target == TargetChoice::Wasm32 {
        if !options.embedding.assets.is_empty() {
            return refuse(
                &[not_yet_implemented(
                    "`oskac build --target wasm32` does not embed assets yet; build without \
                     `--embed` for this target",
                )],
                json,
                ExitCode::from(2),
            );
        }
        return compile_wasm32(program, places, name, options, json);
    }
    let assets = match crate::embed::read_assets(options.embedding, places.base_dir()) {
        Ok(assets) => assets,
        Err(message) => return refuse(&[unreadable_asset(&message)], json, ExitCode::FAILURE),
    };
    // `--embed-compress` (ADR 0060, ticket #1180): `std.block.compress`
    // is the innermost layer, applied to the raw plaintext before
    // `--embed-obscure` or `--embed-encrypt` seal anything, since it is
    // cheapest to run on the data before either adds its own overhead.
    // An asset `compress` cannot shrink is stored raw (`compressed:
    // false`), so every asset is still readable.
    let compressed: Vec<crate::embed::CompressedAsset> = if options.embedding.compress {
        match crate::embed::compress_assets(&assets) {
            Ok(compressed) => compressed,
            Err(message) => return refuse(&[unreadable_asset(&message)], json, ExitCode::FAILURE),
        }
    } else {
        assets
            .iter()
            .map(|(name, bytes)| crate::embed::CompressedAsset {
                name: name.clone(),
                bytes: bytes.clone(),
                compressed: false,
                original_len: bytes.len(),
            })
            .collect()
    };
    let after_compress: Vec<(String, Vec<u8>)> = compressed
        .iter()
        .map(|asset| (asset.name.clone(), asset.bytes.clone()))
        .collect();
    // `--embed-obscure` (ADR 0060, ticket #1182): a fresh key, generated
    // here and compiled straight into the binary, seals every asset
    // next — the inner layer of the two encryption flags, when
    // `--embed-encrypt` also applies, so its externally supplied key
    // ends up sealing the obscured ciphertext rather than the plaintext
    // (or compressed) bytes directly.
    let obscure_key: Option<[u8; 16]> = if options.embedding.obscure {
        match crate::embed::generate_obscure_key() {
            Ok(key) => Some(key),
            Err(message) => return refuse(&[unreadable_asset(&message)], json, ExitCode::FAILURE),
        }
    } else {
        None
    };
    let obscured: Option<Vec<crate::embed::SealedAsset>> = match &obscure_key {
        None => None,
        Some(key) => match crate::embed::seal_assets(&after_compress, key) {
            Ok(sealed) => Some(sealed),
            Err(message) => return refuse(&[unreadable_asset(&message)], json, ExitCode::FAILURE),
        },
    };
    // What the next layer, `--embed-encrypt`, seals: the obscured
    // ciphertext when `--embed-obscure` applied, the plaintext
    // otherwise.
    let after_obscure: Vec<(String, Vec<u8>)> = match &obscured {
        None => after_compress.clone(),
        Some(sealed) => sealed
            .iter()
            .map(|asset| (asset.name.clone(), asset.sealed.clone()))
            .collect(),
    };
    // `--embed-encrypt` (ADR 0060, ticket #1181): the key is read once,
    // here, by `oskac` itself (plain Rust, not through Oska's capability
    // model, which is for the *running* program instead), and every
    // asset is sealed with it, over whatever `--embed-obscure` already
    // did, before any backend sees it: a native build never holds a
    // plaintext asset's bytes once this returns.
    let mut key_digest: Option<String> = None;
    let encrypted = match &options.embedding.encrypt {
        None => None,
        Some(key_source) => {
            let key = match crate::embed::read_key(key_source, places.base_dir()) {
                Ok(key) => key,
                Err(message) => {
                    return refuse(&[unreadable_asset(&message)], json, ExitCode::FAILURE)
                }
            };
            // The key's own bytes never join the build cache's key (a
            // cache flag is not a secret): only their digest, so a
            // build whose key value changed misses the cache rather
            // than reusing a stale build sealed under the old key.
            key_digest = Some(crate::sha256::hex(&crate::sha256::digest(&key)));
            match crate::embed::seal_assets(&after_obscure, &key) {
                Ok(sealed) => Some(sealed),
                Err(message) => {
                    return refuse(&[unreadable_asset(&message)], json, ExitCode::FAILURE)
                }
            }
        }
    };
    let native_assets: Vec<oska_native::Asset<'_>> = compressed
        .iter()
        .enumerate()
        .map(|(i, asset)| {
            let obscure_nonce = obscured.as_ref().map(|sealed| sealed[i].nonce);
            let encrypt_nonce = encrypted.as_ref().map(|sealed| sealed[i].nonce);
            let bytes: &[u8] = match (&encrypted, &obscured) {
                (Some(sealed), _) => sealed[i].sealed.as_slice(),
                (None, Some(sealed)) => sealed[i].sealed.as_slice(),
                (None, None) => asset.bytes.as_slice(),
            };
            oska_native::Asset {
                name: &asset.name,
                bytes,
                obscure_nonce,
                encrypt_nonce,
                compressed: asset.compressed,
                original_len: asset.original_len as u64,
            }
        })
        .collect();
    let key_source: Option<oska_native::KeySource<'_>> =
        options
            .embedding
            .encrypt
            .as_ref()
            .map(|key_source| match key_source {
                crate::embed::KeySource::Env(name) => oska_native::KeySource::Env(name.as_str()),
                crate::embed::KeySource::File(path) => oska_native::KeySource::File(path.as_str()),
            });
    // Only a build that embeds something feeds its assets into the cache
    // key, so a build with none keys exactly as it always has. An
    // encrypted build's key source joins the key too: two builds of the
    // same plaintext under `env:` and `file:` (or different names or
    // paths) must never share a cached executable, since each is sealed
    // for a different key, read back a different way at run time. An
    // obscured build's freshly generated key joins it too, by digest
    // alone, never the key's own bytes: since it is generated anew every
    // build, this means `--embed-obscure` never reuses a cached
    // executable across builds, which is the point of generating a
    // fresh key each time.
    let mut embed_cache_flags: Vec<String> = assets
        .iter()
        .map(|(name, bytes)| {
            format!(
                "{name}:{}",
                crate::sha256::hex(&crate::sha256::digest(bytes))
            )
        })
        .collect();
    if options.embedding.compress {
        // `--embed-compress` changes the bytes the backend writes for
        // the same plaintext (compressed, or raw with its own flag bit,
        // per asset), so the flag itself must join the cache key, not
        // only the plaintext's digest above.
        embed_cache_flags.push("compress:true".to_string());
    }
    if let Some(key) = &obscure_key {
        embed_cache_flags.push(format!(
            "obscure:{}",
            crate::sha256::hex(&crate::sha256::digest(key))
        ));
    }
    if let Some(key_source) = &options.embedding.encrypt {
        let described = match key_source {
            crate::embed::KeySource::Env(name) => format!("env:{name}"),
            crate::embed::KeySource::File(path) => format!("file:{path}"),
        };
        embed_cache_flags.push(format!(
            "encrypt:{described}:{}",
            key_digest.as_deref().unwrap_or("")
        ));
    }
    let builds: Vec<(Target, String)> = match options.target {
        TargetChoice::One(target) => vec![(
            target,
            options
                .output
                .map_or_else(|| format!("{name}{}", target.suffix()), str::to_string),
        )],
        #[expect(
            clippy::unreachable,
            reason = "the `Wasm32` target returned at the top of this function"
        )]
        TargetChoice::Wasm32 => unreachable!("built above"),
        TargetChoice::All => Target::ALL
            .iter()
            .map(|target| {
                let file = format!("{name}-{}{}", target.name(), target.suffix());
                let path = match options.output {
                    Some(dir) => Path::new(dir).join(file).to_string_lossy().into_owned(),
                    None => file,
                };
                (*target, path)
            })
            .collect(),
    };
    let mut executables = Vec::with_capacity(builds.len());
    for (target, path) in builds {
        match cached.native("build", target, json, &embed_cache_flags, || {
            if native_assets.is_empty() {
                oska_native::build_hooked(
                    program,
                    target,
                    places,
                    oska_check::limits::Limits::NONE,
                    crate::DNS_TEST_HOOKS,
                )
            } else {
                oska_native::build_embedded(
                    program,
                    target,
                    places,
                    oska_check::limits::Limits::NONE,
                    crate::DNS_TEST_HOOKS,
                    &native_assets,
                    key_source,
                    obscure_key.as_ref(),
                )
            }
        }) {
            Ok(bytes) => executables.push((path, bytes)),
            Err(refusal) => return refuse(&[places.locate(refusal)], json, ExitCode::from(2)),
        }
    }
    for (path, bytes) in &executables {
        if let Err(err) = write_executable(path, bytes) {
            return refuse(&[unwritable(path, &err)], json, ExitCode::FAILURE);
        }
    }
    if json {
        let paths: Vec<String> = executables
            .iter()
            .map(|(path, _)| format!("\"{}\"", json_escape(path)))
            .collect();
        match options.target {
            TargetChoice::One(_) => outln!("{{\"output\":{},\"diagnostics\":[]}}", paths.concat()),
            TargetChoice::All => outln!("{{\"outputs\":[{}],\"diagnostics\":[]}}", paths.join(",")),
            #[expect(
                clippy::unreachable,
                reason = "the `Wasm32` target returned at the top of this function"
            )]
            TargetChoice::Wasm32 => unreachable!("built above"),
        }
    }
    ExitCode::SUCCESS
}

/// `oskac build --target wasm32`: write the module, `<name>.wasm` unless
/// `-o` names it, and list the WASI functions it imports, which are its
/// authority (ADR 0047). Text output is one `import` line each, or
/// `imports: none`; JSON output has an `imports` array.
fn compile_wasm32(
    program: &Program,
    places: &Places,
    name: &str,
    options: Options,
    json: bool,
) -> ExitCode {
    // A program that needs a refused capability never reaches the backend
    // (ADR 0047): every one is named, under every flag.
    let refusals = oska_check::wasm_refusal::refusals(program);
    if !refusals.is_empty() {
        let located: Vec<Diagnostic> = refusals.into_iter().map(|d| places.locate(d)).collect();
        return refuse(&located, json, ExitCode::from(2));
    }
    let module = match oska_native::build_wasm32_located(
        program,
        oska_check::limits::Limits::NONE,
        places,
    ) {
        Ok(module) => module,
        Err(refusal) => return refuse(&[places.locate(refusal)], json, ExitCode::from(2)),
    };
    // A program that computes on a secret integer is refused unless the
    // build says that the guarantee is not promised (ADR 0047).
    if !module.variable_time.is_empty() && !options.allow_variable_time {
        let located: Vec<Diagnostic> = oska_native::variable_time_refusals(&module.variable_time)
            .into_iter()
            .map(|d| places.locate(d))
            .collect();
        return refuse(&located, json, ExitCode::from(2));
    }
    // With the flag the module is the same; one note per function says so,
    // on standard error, even with `--format=json`.
    for note in oska_native::variable_time_notes(&module.variable_time) {
        eprintln!("{note}");
    }
    let path = options
        .output
        .map_or_else(|| format!("{name}.wasm"), str::to_string);
    if let Err(err) = std::fs::write(&path, &module.bytes) {
        return refuse(&[unwritable(&path, &err)], json, ExitCode::FAILURE);
    }
    if json {
        let imports: Vec<String> = module
            .imports
            .iter()
            .map(|i| format!("\"{}\"", json_escape(i)))
            .collect();
        outln!(
            "{{\"output\":\"{}\",\"imports\":[{}],\"diagnostics\":[]}}",
            json_escape(&path),
            imports.join(",")
        );
    } else if module.imports.is_empty() {
        outln!("imports: none");
    } else {
        for import in &module.imports {
            outln!("import {import}");
        }
    }
    ExitCode::SUCCESS
}

/// Print a refusal's `diagnostics`, already located, and return `code`.
pub fn refuse(diagnostics: &[Diagnostic], json: bool, code: ExitCode) -> ExitCode {
    if json {
        let entries: Vec<String> = diagnostics.iter().map(Diagnostic::to_json).collect();
        outln!(
            "{{\"output\":null,\"diagnostics\":[{}]}}",
            entries.join(",")
        );
    } else {
        print_diagnostics(diagnostics);
    }
    code
}

/// Write the executable to `path`, executable by everyone, as a compiler's
/// output is. Nothing runs it here, and `oskac` starts no process on
/// another thread, so no fork can hold its descriptor open (#270).
pub(crate) fn write_executable(path: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// The refusal of an embedded asset's file that could not be read
/// (`E0442`, ADR 0060, ticket #1179). `message` already names the file
/// and the reason ([`crate::embed::read_assets`]).
fn unreadable_asset(message: &str) -> Diagnostic {
    Diagnostic::new(
        oska_native::codes::UNREADABLE_EMBEDDED_ASSET,
        message.to_string(),
        Span { start: 0, end: 0 },
    )
}

/// The refusal of a flag this build cannot honour yet (`E0390`), as the
/// backend refuses anything else it cannot compile.
fn not_yet_implemented(message: &str) -> Diagnostic {
    Diagnostic::new(
        oska_native::codes::UNSUPPORTED,
        message.to_string(),
        Span { start: 0, end: 0 },
    )
}

/// The refusal of an output that could not be written (`E0391`). The
/// reason is in words of its own, the same on every host. A directory is
/// checked first: Windows refuses to write one as "permission denied",
/// Linux as "is a directory".
fn unwritable(path: &str, err: &std::io::Error) -> Diagnostic {
    let reason = match err.kind() {
        _ if Path::new(path).is_dir() => "it is a directory".to_string(),
        std::io::ErrorKind::NotFound => "its directory does not exist".to_string(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        _ => err.to_string(),
    };
    Diagnostic::new(
        oska_native::codes::UNWRITABLE_OUTPUT,
        format!("cannot write the executable `{path}`: {reason}; name another path with `-o`"),
        Span { start: 0, end: 0 },
    )
}

/// ADR 0066: `oskac build` refuses a tree with an error node and writes
/// nothing. The test makes the error node by hand.
#[cfg(test)]
mod error_node_tests {
    use super::{build_report, Goal, Options, TargetChoice};
    use crate::authority::Authority;
    use crate::cache::{self, Cached};
    use oska_check::{check_tree, CheckOptions};
    use oska_syntax::ast::{Item, ItemKind, Visibility};
    use oska_syntax::{parse_module_result, Span};
    use std::process::ExitCode;

    #[test]
    fn oskac_build_refuses_a_tree_with_an_error_node_and_writes_nothing() {
        let src = "fn main() {\n}\n";
        let mut module = parse_module_result(src).module;
        module.items.push(Item {
            visibility: Visibility::Private,
            attributes: Vec::new(),
            kind: ItemKind::Error,
            span: Span { start: 0, end: 2 },
        });
        let report = check_tree(src, &module, CheckOptions::default());
        assert!(report.program.is_none());
        let out = std::env::temp_dir().join(format!("oska-1228-build-{}", std::process::id()));
        let out_path = out.to_string_lossy().into_owned();
        let embedding = crate::embed::Embedding::default();
        let goal = Goal::Build(Options {
            output: Some(&out_path),
            target: TargetChoice::One(oska_native::Target::LinuxAarch64),
            allow_variable_time: false,
            embedding: &embedding,
        });
        let authority = Authority::new(&crate::flag_rules::BUILD, None, None);
        let cached = Cached::new(&authority, None, cache::file_sources("a.osk", src));
        let code = build_report(&authority, report, "a.osk", src, false, goal, &cached);
        assert_eq!(code, ExitCode::FAILURE);
        assert!(!out.exists(), "a refused build writes no file");
    }
}
