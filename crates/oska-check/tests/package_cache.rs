// SPDX-License-Identifier: Apache-2.0
//! The pure parts of the package cache (ADR 0042, #929): where the cache
//! is, which names it can hold, the commit, the in-memory listing and the
//! errors. Reading the directory, and the attack tests on it, are in
//! `crates/oskac/tests/package_cache.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::ffi::OsStr;
use std::path::Path;

use oska_check::{
    is_plain_cache_name, package_cache_dir, parse_commit, CachedFile, PackageCache, PackageFiles,
};

const URL: &str = "github.com/acme/json";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn the_flag_beats_the_environment_and_the_home() {
    let dir = package_cache_dir(
        Some(Path::new("flag")),
        Some(OsStr::new("env")),
        Some(OsStr::new("home")),
        Some(OsStr::new("user")),
    );
    assert_eq!(dir, Some(Path::new("flag").to_path_buf()));
}

#[test]
fn the_environment_beats_the_home() {
    let dir = package_cache_dir(
        None,
        Some(OsStr::new("env")),
        Some(OsStr::new("home")),
        Some(OsStr::new("user")),
    );
    assert_eq!(dir, Some(Path::new("env").to_path_buf()));
}

#[test]
fn oska_home_holds_packages_and_beats_the_user_home() {
    let dir = package_cache_dir(
        None,
        None,
        Some(OsStr::new("home")),
        Some(OsStr::new("user")),
    );
    assert_eq!(dir, Some(Path::new("home").join("packages")));
}

#[test]
fn the_default_is_dot_oska_packages_under_the_user_home() {
    let dir = package_cache_dir(None, None, None, Some(OsStr::new("user")));
    assert_eq!(dir, Some(Path::new("user").join(".oska").join("packages")));
}

#[test]
fn an_empty_value_counts_as_not_set_and_nothing_set_gives_none() {
    let dir = package_cache_dir(
        Some(Path::new("")),
        Some(OsStr::new("")),
        Some(OsStr::new("")),
        Some(OsStr::new("user")),
    );
    assert_eq!(dir, Some(Path::new("user").join(".oska").join("packages")));
    assert_eq!(package_cache_dir(None, None, None, None), None);
}

#[test]
fn a_package_is_at_v1_url_version() {
    let cache = PackageCache::new("cache");
    assert_eq!(
        cache.package_dir(URL, "1.2.0"),
        Path::new("cache")
            .join("v1")
            .join("github.com")
            .join("acme")
            .join("json")
            .join("1.2.0")
    );
    assert_eq!(
        cache.names(URL, "1.2.0").expect("names"),
        ["v1", "github.com", "acme", "json", "1.2.0"]
    );
}

#[test]
fn a_name_that_escapes_the_cache_is_refused_before_anything_is_read() {
    let cache = PackageCache::new("cache");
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
        let d = cache.names(url, version).expect_err("refused");
        assert_eq!(d.code, "E0418", "{url:?} {version:?}");
        assert!(d.message.contains("plain path segment"), "{}", d.message);
    }
}

#[test]
fn plain_names_are_one_component() {
    for good in [
        "a", "a.b", "json_2", "1.2.0", "-x", "console", "com10", "com0", "lpt", "a b",
    ] {
        assert!(is_plain_cache_name(good), "{good}");
    }
    for bad in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a:b",
        "a\0b",
        "a.",
        "a ",
        "con",
        "CON",
        "Nul.txt",
        "aux.tar.gz",
        "COM1",
        "lpt9.x",
        "a<b",
        "a>b",
        "a\"b",
        "a|b",
        "a?b",
        "a*b",
    ] {
        assert!(!is_plain_cache_name(bad), "{bad:?}");
    }
}

#[test]
fn a_commit_is_one_line_of_40_hex_digits() {
    assert_eq!(parse_commit(COMMIT).as_deref(), Ok(COMMIT));
    assert_eq!(parse_commit(&format!("{COMMIT}\n")).as_deref(), Ok(COMMIT));
    assert_eq!(
        parse_commit(&format!("{COMMIT}\r\n")).as_deref(),
        Ok(COMMIT)
    );
    for bad in [
        "",
        "abc",
        &"g".repeat(40),
        &format!("{COMMIT}00"),
        &format!("{COMMIT}\n\n"),
    ] {
        let why = parse_commit(bad).expect_err("refused");
        assert!(why.contains("40 hex digits"), "{bad:?}: {why}");
    }
}

#[test]
fn a_listing_is_sorted_bytewise_by_path() {
    let file = |path: &str| CachedFile {
        path: path.to_string(),
        contents: Vec::new(),
    };
    let files = PackageFiles::new(
        COMMIT.to_string(),
        vec![
            file("src/b.osk"),
            file("oska.toml"),
            file("src/a.osk"),
            file("Z"),
        ],
    );
    let paths: Vec<&str> = files.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["Z", "oska.toml", "src/a.osk", "src/b.osk"]);
}

#[test]
fn a_missing_package_names_package_version_and_cache_path() {
    let cache = PackageCache::new(Path::new("some").join("cache"));
    let d = cache.not_cached(URL, "2.0.0");
    assert_eq!(d.code, "E0417");
    assert!(d.message.contains(URL), "{}", d.message);
    assert!(d.message.contains("2.0.0"), "{}", d.message);
    assert!(
        d.message.contains(&cache.root().display().to_string()),
        "{}",
        d.message
    );
}
