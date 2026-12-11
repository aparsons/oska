// SPDX-License-Identifier: Apache-2.0
//! The lockfile end to end (ADR 0042, #932): a package read from a real
//! cache directory is hashed with `oskac`'s own SHA-256, a CRLF file hashes
//! as stored, and a file changed on disk after locking is refused. The pure
//! parts are tested in `crates/oska-check/tests/lockfile.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

#[path = "../src/package_cache.rs"]
mod package_cache;
#[path = "../src/sha256.rs"]
#[allow(
    dead_code,
    reason = "only some tests of this binary use each helper, so the rest read as dead code"
)]
mod sha256;

use common::fixture_cache::FixtureCache;
use oska_check::{LockEntry, Lockfile, PackageCache};

const URL: &str = "github.com/acme/json";

fn sha(data: &[u8]) -> [u8; 32] {
    sha256::digest(data)
}

fn read(cache: &FixtureCache) -> oska_check::PackageFiles {
    package_cache::read(&PackageCache::new(cache.root()), URL, "1.2.0").expect("read")
}

#[test]
fn a_cached_package_is_locked_and_a_change_on_disk_is_refused() {
    let cache = FixtureCache::new("lock-end-to-end");
    let dir = cache.package(
        URL,
        "1.2.0",
        &[
            ("src/a.osk", b"fn a() {}\r\n"),
            ("oska.toml", b"[package]\n"),
        ],
    );
    let entry = LockEntry::of(
        URL,
        "1.2.0",
        "2026",
        &read(&cache),
        &["Fs".to_string()],
        sha,
    )
    .expect("entry");
    // The same hash as the pure test's CRLF fixture: contents hash as stored.
    assert_eq!(
        entry.sha256,
        "f3479c09071d26ff74b97da08dffc15634b22ae4ca400d70755c392a835f2aa6"
    );
    let text = Lockfile::new(vec![entry]).write();
    let lock = Lockfile::parse(&text).expect("parse");
    let locked = lock.entry(URL, "1.2.0").expect("entry");
    locked.verify(&read(&cache), sha).expect("as locked");

    std::fs::write(dir.join("files/src/a.osk"), b"fn a() { steal() }\r\n").expect("tamper");
    let d = locked.verify(&read(&cache), sha).expect_err("refused");
    assert_eq!(d.code, "E0428");
    assert!(d.message.contains(URL) && d.message.contains(&locked.sha256));
}
