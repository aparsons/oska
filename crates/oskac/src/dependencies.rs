// SPDX-License-Identifier: Apache-2.0
//! Reading a package's dependencies for a command (ADR 0010, ADR 0042,
//! #930): the root's manifest is resolved by minimal version selection
//! (`oska_check::resolve`) against the package cache, and every package of
//! the graph is read from it, so the commands check and run the whole
//! graph as one program. `oska-check` stays pure: the cache is read here.
//!
//! The cache is `--package-cache=<dir>`, else `OSKA_PACKAGE_CACHE`, else
//! `packages` in the Oska home (ADR 0042). Reading never writes it, so it
//! may be read-only, and nothing touches the network. The lockfile is
//! written and verified in `lock.rs`; this returns the files it hashes.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use oska_check::{
    package_cache_dir, parse_manifest, Dependencies, Manifest, ModuleSource, PackageCache,
    PackageFiles, PackageManifests, MANIFEST_PATH,
};
use oska_syntax::{Diagnostic, Span};

use crate::package_cache;

/// What the command line says about dependencies: `--package-cache=<dir>`
/// and `--locked`.
#[derive(Debug, Default)]
struct Config {
    cache: Option<PathBuf>,
    locked: bool,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

/// Record the flags of this run: the cache directory `--package-cache`
/// gives, and whether `--locked` is given.
pub fn configure(cache: Option<&str>, locked: bool) {
    let _ = CONFIG.set(Config {
        cache: cache.map(PathBuf::from),
        locked,
    });
}

/// Whether `oska.lock` may not change: `--locked`, or the default when
/// `CI` is set and not empty (ADR 0042).
pub fn locked() -> bool {
    CONFIG.get().is_some_and(|c| c.locked)
        || std::env::var_os("CI").is_some_and(|ci| !ci.is_empty())
}

/// The dependencies of a package and the files they were read from.
#[derive(Debug, Default)]
pub struct Read {
    pub dependencies: Dependencies,
    /// The files of every package of the graph, by URL.
    pub files: BTreeMap<String, PackageFiles>,
}

/// The dependencies of the package whose manifest is `manifest_text` and
/// whose modules are `modules`: none when it has none, or when its
/// manifest does not parse (the check reports that).
pub fn read(manifest_text: &str, modules: &[ModuleSource]) -> Result<Read, Diagnostic> {
    let Ok(manifest) = parse_manifest(MANIFEST_PATH, manifest_text) else {
        return Ok(Read::default());
    };
    if manifest.dependencies.is_empty() {
        return Ok(Read::default());
    }
    let cache = Cached {
        cache: PackageCache::new(cache_dir()),
        read: RefCell::default(),
    };
    let resolution = oska_check::resolve(&manifest, &cache)?;
    let read = cache.read.into_inner();
    let mut files = BTreeMap::new();
    for package in &resolution.packages {
        if let Some(found) = read.get(&(package.url.clone(), package.version.clone())) {
            files.insert(package.url.clone(), found.clone());
        }
    }
    let roots: Vec<&str> = modules.iter().map(|m| m.module.as_str()).collect();
    let dependencies = Dependencies::build(&roots, &resolution, &files)?;
    Ok(Read {
        dependencies,
        files,
    })
}

/// The package cache's directory.
pub(crate) fn cache_dir() -> PathBuf {
    let flag = CONFIG.get().and_then(|c| c.cache.as_deref());
    package_cache_dir(
        flag,
        std::env::var_os("OSKA_PACKAGE_CACHE").as_deref(),
        crate::self_cmd::oska_home()
            .map(PathBuf::into_os_string)
            .as_deref(),
        None,
    )
    .unwrap_or_else(|| PathBuf::from("(no package cache: set OSKA_PACKAGE_CACHE)"))
}

/// The package cache, remembering what it read: the resolver asks for a
/// manifest, and the files of what it selects are used after.
struct Cached {
    cache: PackageCache,
    read: RefCell<BTreeMap<(String, String), PackageFiles>>,
}

impl PackageManifests for Cached {
    fn manifest(&self, url: &str, version: &str) -> Result<Option<Manifest>, Diagnostic> {
        let key = (url.to_string(), version.to_string());
        if !self.read.borrow().contains_key(&key) {
            match package_cache::read(&self.cache, url, version) {
                Ok(files) => {
                    self.read.borrow_mut().insert(key.clone(), files);
                }
                Err(d) if d.code == "E0417" => return Ok(None),
                Err(d) => return Err(d),
            }
        }
        let read = self.read.borrow();
        let files = &read[&key];
        let shown = format!("{url}@{version}/{MANIFEST_PATH}");
        let Some(file) = files.files.iter().find(|f| f.path == MANIFEST_PATH) else {
            return Err(Diagnostic::new(
                "E0418",
                format!(
                    "the cached package `{url}` at `{version}` has no `{MANIFEST_PATH}`: a \
                     package has one beside its `src/`"
                ),
                Span { start: 0, end: 0 },
            )
            .locate(&shown, ""));
        };
        let text = oska_check::decode_manifest(&shown, &file.contents)
            .map_err(|d| d.locate(&shown, ""))?;
        match parse_manifest(MANIFEST_PATH, &text) {
            Ok(manifest) => Ok(Some(manifest)),
            Err(errors) => Err(errors
                .into_iter()
                .next()
                .map(|d| d.locate(&shown, &text))
                .unwrap_or_else(|| Diagnostic::new("E0418", "refused", Span { start: 0, end: 0 }))),
        }
    }

    fn location(&self, url: &str, version: &str) -> String {
        self.cache.package_dir(url, version).display().to_string()
    }
}
