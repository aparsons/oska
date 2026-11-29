// SPDX-License-Identifier: Apache-2.0
//! Reading a package from the package cache (ADR 0042, #929). The pure
//! parts, the location, the names and the errors, are in `oska_check`;
//! this reads the directory. Reading never writes the cache, and nothing
//! touches the network.
//!
//! The files are read beneath a directory handle, one component at a time,
//! never following a symlink or, on Windows, another reparse point
//! (`oska_sys::Dir`), so a link swapped in after a check is refused too. A
//! file that is not regular is refused, and so is a file with an execute
//! bit where the file system shows one (Linux and macOS).
//!
//! The commands that read dependencies call this (#934), so until then
//! only the tests use it.
#![allow(dead_code)]

use std::io::Read;

use oska_check::{
    parse_commit, CachedFile, PackageCache, PackageFiles, MAX_COMMIT_BYTES, PACKAGE_CACHE_MAX_DEPTH,
};
use oska_syntax::Diagnostic;
use oska_sys::{Dir, Kind};

/// Read the package `url` at `version` (`github.com/acme/json`, `1.2.0`)
/// from `cache`. A package that is not in the cache is `E0417`, and one
/// that is but holds a file that is refused is `E0418`.
pub fn read(cache: &PackageCache, url: &str, version: &str) -> Result<PackageFiles, Diagnostic> {
    let names = cache.names(url, version)?;
    let io_error = |error: std::io::Error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            cache.not_cached(url, version)
        } else {
            cache.refused(url, version, &error.to_string())
        }
    };
    let root = Dir::open(cache.root()).map_err(io_error)?;
    let package = root.open_dir(&names).map_err(io_error)?;
    read_package(&package).map_err(|why| cache.refused(url, version, &why))
}

fn read_package(package: &Dir) -> Result<PackageFiles, String> {
    let commit = read_commit(package)?;
    let files_dir = package
        .open_dir(&["files"])
        .map_err(|error| format!("its `files` directory: {error}"))?;
    let mut files = Vec::new();
    walk(&files_dir, &mut Vec::new(), &mut files)?;
    Ok(PackageFiles::new(commit, files))
}

fn read_commit(package: &Dir) -> Result<String, String> {
    let file = package
        .open_file(&["commit"])
        .map_err(|error| format!("its `commit` file: {error}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_COMMIT_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("its `commit` file: {error}"))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| "its `commit` file is not one line of 40 hex digits".to_string())?;
    parse_commit(&text)
}

/// Every regular file beneath `files/` plus `at`.
fn walk(files: &Dir, at: &mut Vec<String>, out: &mut Vec<CachedFile>) -> Result<(), String> {
    if at.len() > PACKAGE_CACHE_MAX_DEPTH {
        return Err(format!(
            "directories nest deeper than {PACKAGE_CACHE_MAX_DEPTH}"
        ));
    }
    let dir = files
        .open_dir(at)
        .map_err(|error| format!("`{}`: {error}", at.join("/")))?;
    for entry in dir.entries().map_err(|error| error.to_string())? {
        let name = entry
            .to_str()
            .ok_or_else(|| format!("`{}` is not UTF-8", entry.to_string_lossy()))?;
        at.push(name.to_string());
        let path = at.join("/");
        if !oska_check::is_plain_cache_name(name) {
            return Err(format!(
                "`{path}` is not a plain file name (no empty or `.` or `..` name, no NUL, \
                 backslash or colon)"
            ));
        }
        let meta = files.metadata(at).map_err(|error| error.to_string())?;
        match meta.kind {
            Kind::Directory => walk(files, at, out)?,
            Kind::File => {
                let mut file = files.open_file(at).map_err(|error| error.to_string())?;
                refuse_executable(&file, &path)?;
                let mut contents = Vec::new();
                file.read_to_end(&mut contents)
                    .map_err(|error| format!("`{path}`: {error}"))?;
                out.push(CachedFile { path, contents });
            }
            _ => {
                return Err(format!(
                    "`{path}` is not a regular file or a directory: a device, a socket or a \
                     pipe is not part of a package"
                ));
            }
        }
        at.pop();
    }
    Ok(())
}

/// A package holds source and data and nothing runs from it, so a file
/// with an execute bit is refused where the file system shows the bit.
#[cfg(unix)]
fn refuse_executable(file: &std::fs::File, path: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = file
        .metadata()
        .map_err(|error| format!("`{path}`: {error}"))?
        .permissions()
        .mode();
    if mode & 0o111 == 0 {
        Ok(())
    } else {
        Err(format!(
            "`{path}` has an execute bit (mode {:o}): a package holds source and data, and \
             nothing runs from it",
            mode & 0o7777
        ))
    }
}

/// Windows shows no execute bit, so there is nothing to refuse.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn refuse_executable(_file: &std::fs::File, _path: &str) -> Result<(), String> {
    Ok(())
}
