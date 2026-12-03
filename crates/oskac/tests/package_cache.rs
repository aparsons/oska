// SPDX-License-Identifier: Apache-2.0
//! Reading a package from the cache (ADR 0042, #929): what a cached package
//! reads as, and what is refused. The attack tests build a
//! cache that tries to leave the package, and the reader must refuse it.
//! Fixtures are built with `common::fixture_cache`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

#[path = "../src/package_cache.rs"]
mod package_cache;

use std::path::Path;

use common::fixture_cache::{FixtureCache, COMMIT};
use oska_check::PackageCache;

const URL: &str = "github.com/acme/json";

fn read_err(cache: &FixtureCache, url: &str, version: &str) -> (&'static str, String) {
    let d = package_cache::read(&PackageCache::new(cache.root()), url, version)
        .expect_err("should be refused");
    (d.code, d.message)
}

// ---- Reading ---------------------------------------------------------------

#[test]
fn a_cached_package_reads_its_commit_and_files_sorted_by_path() {
    let cache = FixtureCache::new("reads");
    cache.package(
        URL,
        "1.2.0",
        &[
            ("src/b.osk", b"fn b() {}\n"),
            ("oska.toml", b"[package]\n"),
            ("src/a.osk", b"fn a() {}\r\n"),
        ],
    );
    let package =
        package_cache::read(&PackageCache::new(cache.root()), URL, "1.2.0").expect("read");
    assert_eq!(package.commit, COMMIT);
    let listed: Vec<(&str, &[u8])> = package
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.contents.as_slice()))
        .collect();
    assert_eq!(
        listed,
        [
            ("oska.toml", &b"[package]\n"[..]),
            ("src/a.osk", &b"fn a() {}\r\n"[..]),
            ("src/b.osk", &b"fn b() {}\n"[..]),
        ]
    );
}

#[test]
fn an_empty_directory_is_not_listed_and_a_commit_may_end_in_a_line_end() {
    let cache = FixtureCache::new("empty");
    let dir = cache.package_at(URL, "1.0.0", &format!("{COMMIT}\n"), &[("a.osk", b"")]);
    std::fs::create_dir_all(dir.join("files").join("hollow")).expect("dir");
    let package =
        package_cache::read(&PackageCache::new(cache.root()), URL, "1.0.0").expect("read");
    assert_eq!(package.commit, COMMIT);
    assert_eq!(package.files.len(), 1);
    assert_eq!(package.files[0].path, "a.osk");
}

#[test]
fn a_bad_commit_is_refused() {
    let cache = FixtureCache::new("commit");
    for bad in ["", "abc", &"g".repeat(40), &format!("{COMMIT}00")] {
        cache.package_at(URL, "1.0.0", bad, &[]);
        let (code, message) = read_err(&cache, URL, "1.0.0");
        assert_eq!(code, "E0418", "{bad:?}: {message}");
        assert!(message.contains("40 hex digits"), "{message}");
    }
}

#[test]
fn a_package_with_no_files_directory_is_refused() {
    let cache = FixtureCache::new("nofiles");
    let dir = cache.package(URL, "1.0.0", &[]);
    std::fs::remove_dir(dir.join("files")).expect("remove");
    let (code, _) = read_err(&cache, URL, "1.0.0");
    assert_eq!(code, "E0418");
}

#[test]
fn reading_writes_nothing() {
    let cache = FixtureCache::new("readonly");
    let dir = cache.package(URL, "1.0.0", &[("a.osk", b"x")]);
    let before = snapshot(&dir);
    package_cache::read(&PackageCache::new(cache.root()), URL, "1.0.0").expect("read");
    assert_eq!(snapshot(&dir), before);
}

fn snapshot(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).expect("list") {
            let path = e.expect("entry").path();
            out.push(path.display().to_string());
            if path.is_dir() {
                stack.push(path);
            }
        }
    }
    out.sort();
    out
}

// ---- A missing package -----------------------------------------------------

#[test]
fn a_missing_package_names_package_version_and_cache_path() {
    let cache = FixtureCache::new("missing");
    cache.package(URL, "1.0.0", &[]);
    let (code, message) = read_err(&cache, URL, "2.0.0");
    assert_eq!(code, "E0417");
    assert!(message.contains(URL), "{message}");
    assert!(message.contains("2.0.0"), "{message}");
    assert!(
        message.contains(&cache.root().display().to_string()),
        "{message}"
    );
}

#[test]
fn a_cache_directory_that_does_not_exist_is_a_missing_package() {
    let cache = FixtureCache::new("nocache");
    let gone = cache.root().join("absent");
    let d = package_cache::read(&PackageCache::new(&gone), URL, "1.0.0").expect_err("missing");
    assert_eq!(d.code, "E0417");
    assert!(
        d.message.contains(&gone.display().to_string()),
        "{}",
        d.message
    );
}

// ---- Attacks ---------------------------------------------------------------

#[test]
fn a_name_that_escapes_the_cache_is_refused_before_the_cache_is_read() {
    let cache = FixtureCache::new("dotdot");
    // The package the name would reach is real, outside `v1/`.
    let outside = cache.root().join("secret");
    std::fs::create_dir_all(outside.join("files")).expect("dir");
    std::fs::write(outside.join("commit"), COMMIT).expect("commit");
    std::fs::write(outside.join("files").join("stolen"), "x").expect("file");
    for (url, version) in [
        ("../secret", "."),
        (URL, ".."),
        ("github.com/../..", "secret"),
        ("github.com//acme", "1.0.0"),
        ("./github.com", "1.0.0"),
        ("github.com/acme\\..\\..", "1.0.0"),
        ("c:/acme", "1.0.0"),
        ("github.com/acme\0x", "1.0.0"),
        ("", "1.0.0"),
        (URL, ""),
    ] {
        let (code, message) = read_err(&cache, url, version);
        assert_eq!(code, "E0418", "{url:?} {version:?}: {message}");
        assert!(message.contains("plain path segment"), "{message}");
    }
}

#[cfg(unix)]
mod links {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn outside_with_secret(cache: &FixtureCache) -> std::path::PathBuf {
        let outside = cache.root().join("outside");
        std::fs::create_dir_all(&outside).expect("dir");
        std::fs::write(outside.join("secret.osk"), "stolen").expect("file");
        outside
    }

    #[test]
    fn a_symlinked_file_is_refused() {
        let cache = FixtureCache::new("link-file");
        let outside = outside_with_secret(&cache);
        let dir = cache.package(URL, "1.0.0", &[("a.osk", b"fine")]);
        symlink(
            outside.join("secret.osk"),
            dir.join("files").join("link.osk"),
        )
        .expect("link");
        let (code, message) = read_err(&cache, URL, "1.0.0");
        assert_eq!(code, "E0418");
        assert!(message.contains("symlink"), "{message}");
    }

    #[test]
    fn a_symlinked_directory_is_refused_and_not_walked() {
        let cache = FixtureCache::new("link-dir");
        let outside = outside_with_secret(&cache);
        let dir = cache.package(URL, "1.0.0", &[]);
        symlink(&outside, dir.join("files").join("src")).expect("link");
        let (code, message) = read_err(&cache, URL, "1.0.0");
        assert_eq!(code, "E0418");
        assert!(!message.contains("stolen"), "{message}");
    }

    #[test]
    fn a_symlinked_files_directory_or_commit_is_refused() {
        let cache = FixtureCache::new("link-files");
        let outside = outside_with_secret(&cache);
        let dir = cache.package(URL, "1.0.0", &[]);
        std::fs::remove_dir(dir.join("files")).expect("remove");
        symlink(&outside, dir.join("files")).expect("link");
        assert_eq!(read_err(&cache, URL, "1.0.0").0, "E0418");

        let dir = cache.package(URL, "2.0.0", &[]);
        std::fs::remove_file(dir.join("commit")).expect("remove");
        symlink(outside.join("secret.osk"), dir.join("commit")).expect("link");
        assert_eq!(read_err(&cache, URL, "2.0.0").0, "E0418");
    }

    #[test]
    fn a_symlinked_package_directory_or_url_segment_is_refused() {
        let cache = FixtureCache::new("link-package");
        let real = cache.package(URL, "1.0.0", &[("a.osk", b"x")]);
        let link_version = real.parent().expect("parent").join("9.9.9");
        symlink(&real, &link_version).expect("link");
        assert_eq!(read_err(&cache, URL, "9.9.9").0, "E0418");

        let v1 = cache.root().join("v1");
        symlink(v1.join("github.com"), v1.join("mirror.com")).expect("link");
        assert_eq!(read_err(&cache, "mirror.com/acme/json", "1.0.0").0, "E0418");
    }

    #[test]
    fn a_file_that_is_not_regular_is_refused() {
        let cache = FixtureCache::new("fifo");
        let dir = cache.package(URL, "1.0.0", &[]);
        let status = std::process::Command::new("mkfifo")
            .arg(dir.join("files").join("pipe"))
            .status();
        if status.is_ok_and(|s| s.success()) {
            let (code, _) = read_err(&cache, URL, "1.0.0");
            assert_eq!(code, "E0418");
        }
    }

    #[test]
    fn a_file_with_an_execute_bit_is_refused() {
        let cache = FixtureCache::new("exec");
        let dir = cache.package(URL, "1.0.0", &[("tool.sh", b"#!/bin/sh\n")]);
        let file = dir.join("files").join("tool.sh");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let (code, message) = read_err(&cache, URL, "1.0.0");
        assert_eq!(code, "E0418");
        assert!(message.contains("execute bit"), "{message}");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        assert!(package_cache::read(&PackageCache::new(cache.root()), URL, "1.0.0").is_ok());
    }

    #[test]
    fn a_name_with_a_backslash_is_refused_so_unix_and_windows_agree() {
        let cache = FixtureCache::new("backslash");
        cache.package(URL, "1.0.0", &[("a\\b.osk", b"x")]);
        assert_eq!(read_err(&cache, URL, "1.0.0").0, "E0418");
    }
}
