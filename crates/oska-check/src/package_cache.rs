// SPDX-License-Identifier: Apache-2.0
//! The package cache, the pure parts (ADR 0042): where the cache is, where
//! a package is in it, which names are allowed, what a cached package
//! reads as in memory, and the errors. This crate does no file I/O: `oskac`
//! reads the directory (`crates/oskac/src/package_cache.rs`), beneath
//! directory handles that follow no symlink, and returns a
//! [`PackageFiles`].
//!
//! A package is at `<cache>/v1/<url>/<version>/`, which holds `commit`, one
//! line of 40 hex digits, and `files/`, the package's files. A URL or
//! version that holds a `..`, an empty or `.` segment, a NUL, a backslash
//! or a colon is refused before the cache is touched, the same on every
//! platform, so the cache cannot be left through a name.
//!
//! - `E0417`: the package is not in the cache.
//! - `E0418`: the package is in the cache, but a file in it is refused, or
//!   its `commit` or layout is not as ADR 0042 says.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use oska_syntax::{Diagnostic, Span};

use crate::codes;

/// The cache's layout version: the directory beneath the cache that holds
/// every package.
pub const LAYOUT: &str = "v1";

/// The deepest directory nesting a package's files may have.
pub const MAX_DEPTH: usize = 64;

/// The most a `commit` file may hold: 40 digits and a line end, with room.
pub const MAX_COMMIT_BYTES: u64 = 128;

/// The directory of the package cache: `flag` (`--package-cache`), else
/// `env_cache` (`OSKA_PACKAGE_CACHE`), else `packages` under `oska_home`
/// (`OSKA_HOME`), else `.oska/packages` under `user_home`. A value that is
/// empty counts as not set. `None` when none of them is set.
pub fn package_cache_dir(
    flag: Option<&Path>,
    env_cache: Option<&OsStr>,
    oska_home: Option<&OsStr>,
    user_home: Option<&OsStr>,
) -> Option<PathBuf> {
    let set = |value: Option<&OsStr>| value.filter(|v| !v.is_empty()).map(PathBuf::from);
    flag.filter(|f| !f.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| set(env_cache))
        .or_else(|| set(oska_home).map(|home| home.join("packages")))
        .or_else(|| set(user_home).map(|home| home.join(".oska").join("packages")))
}

/// One file of a cached package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedFile {
    /// The path below `files/`: relative, with `/`, UTF-8.
    pub path: String,
    /// The contents, exactly as stored.
    pub contents: Vec<u8>,
}

/// The files of a package read from the cache, in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFiles {
    /// The commit the package was fetched at: 40 hex digits.
    pub commit: String,
    /// Every regular file below `files/`, sorted bytewise by path. An
    /// empty directory is not listed.
    pub files: Vec<CachedFile>,
}

impl PackageFiles {
    /// The package with `commit` and `files`, the files sorted bytewise by
    /// path.
    pub fn new(commit: String, mut files: Vec<CachedFile>) -> PackageFiles {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        PackageFiles { commit, files }
    }
}

/// A package cache at a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageCache {
    root: PathBuf,
}

impl PackageCache {
    /// The cache in `root`. Nothing is read until a package is.
    pub fn new(root: impl Into<PathBuf>) -> PackageCache {
        PackageCache { root: root.into() }
    }

    /// The cache's directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where the package `url` at `version` is: `<cache>/v1/<url>/<version>`.
    pub fn package_dir(&self, url: &str, version: &str) -> PathBuf {
        let mut dir = self.root.join(LAYOUT);
        dir.extend(url.split('/'));
        dir.join(version)
    }

    /// The names below the cache's directory that reach the package `url`
    /// at `version`: `v1`, each segment of `url`, then `version`. A name
    /// that is not a plain path segment is `E0418`, before anything is read.
    pub fn names(&self, url: &str, version: &str) -> Result<Vec<String>, Diagnostic> {
        let mut names: Vec<&str> = vec![LAYOUT];
        names.extend(url.split('/'));
        names.push(version);
        if let Some(bad) = names.iter().find(|name| !is_plain(name)) {
            return Err(self.refused(
                url,
                version,
                &format!(
                    "`{url}` at `{version}` is not a name the cache can hold: `{}` is not a \
                     plain path segment (no `..`, no empty or `.` segment, no NUL, backslash, \
                     colon or other character or name Windows refuses)",
                    bad.escape_debug()
                ),
            ));
        }
        Ok(names.into_iter().map(str::to_string).collect())
    }

    /// `E0417`: the package `url` at `version` is not in the cache.
    pub fn not_cached(&self, url: &str, version: &str) -> Diagnostic {
        let shown = self.package_dir(url, version).display().to_string();
        Diagnostic::new(
            codes::PACKAGE_NOT_CACHED,
            format!(
                "package `{url}` at version `{version}` is not in the package cache `{}`: \
                 it should be at `{shown}`; fill the cache with that package, or point \
                 `--package-cache` or `OSKA_PACKAGE_CACHE` at a cache that has it",
                self.root.display()
            ),
            Span { start: 0, end: 0 },
        )
        .locate(&shown, "")
    }

    /// `E0418`: the cached package `url` at `version` is refused, for `why`.
    pub fn refused(&self, url: &str, version: &str, why: &str) -> Diagnostic {
        let shown = self.package_dir(url, version).display().to_string();
        Diagnostic::new(
            codes::PACKAGE_CACHE_REFUSED,
            format!("the cached package at `{shown}` is refused: {why}"),
            Span { start: 0, end: 0 },
        )
        .locate(&shown, "")
    }
}

/// A name that is one plain component on every platform.
///
/// Names that only Windows refuses are refused everywhere, so a package's
/// listing is the same on all platforms (ADR 0042, ADR 0014): a trailing dot
/// or space, a reserved device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1` to
/// `COM9`, `LPT1` to `LPT9`, with or without an extension), and any of
/// `<>:"|?*` or a backslash.
pub fn is_plain(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['\0', '/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        || name.ends_with(['.', ' '])
    {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && matches!(upper.as_bytes()[3], b'1'..=b'9'));
    !reserved
}

/// The commit in the text of a `commit` file: one line of 40 hex digits,
/// with an optional line end.
pub fn parse_commit(text: &str) -> Result<String, String> {
    let line = text.strip_suffix('\n').unwrap_or(text);
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.len() == 40 && line.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(line.to_string())
    } else {
        Err("its `commit` file is not one line of 40 hex digits".to_string())
    }
}
