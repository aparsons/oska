// SPDX-License-Identifier: Apache-2.0
//! The lockfile and the hash of a package's canonical listing (ADR 0042,
//! #932): golden bytes, contents hashed as stored, and a package whose
//! contents changed while the lock did not. The SHA-256 is `oskac`'s own
//! source file, included here so the checker crate needs no hash of its
//! own and no new dependency.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

#[path = "../../oskac/src/sha256.rs"]
#[allow(
    dead_code,
    reason = "only some tests of this binary use each helper, so the rest read as dead code"
)]
mod sha256;

use oska_check::{canonical_listing, listing_hash, CachedFile, LockEntry, Lockfile, PackageFiles};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const URL: &str = "github.com/acme/json";

fn sha(data: &[u8]) -> [u8; 32] {
    sha256::digest(data)
}

fn file(path: &str, contents: &[u8]) -> CachedFile {
    CachedFile {
        path: path.to_string(),
        contents: contents.to_vec(),
    }
}

fn package(files: Vec<CachedFile>) -> PackageFiles {
    PackageFiles::new(COMMIT.to_string(), files)
}

fn json_package(contents: &[u8]) -> PackageFiles {
    package(vec![
        file("src/a.osk", contents),
        file("oska.toml", b"[package]\n"),
    ])
}

fn entry(url: &str, package: &PackageFiles, authority: &[&str]) -> LockEntry {
    let authority: Vec<String> = authority.iter().map(|s| s.to_string()).collect();
    LockEntry::of(url, "1.2.0", "2026", package, &authority, sha).expect("entry")
}

// ---- The canonical listing ------------------------------------------------------

#[test]
fn the_listing_is_path_mode_length_contents_sorted_bytewise() {
    let listing =
        canonical_listing(&[file("src/a.osk", b"hi"), file("oska.toml", b"")]).expect("listing");
    assert_eq!(
        listing,
        b"oska.toml\x00100644\x000\x00src/a.osk\x00100644\x002\x00hi".to_vec()
    );
}

#[test]
fn the_listing_sorts_by_bytes_not_by_the_order_given() {
    let a = canonical_listing(&[file("b", b"1"), file("B", b"2"), file("a", b"3")]).expect("a");
    let b = canonical_listing(&[file("a", b"3"), file("B", b"2"), file("b", b"1")]).expect("b");
    assert_eq!(a, b);
    assert!(a.starts_with(b"B\x00"), "uppercase sorts before lowercase");
}

#[test]
fn the_hash_is_a_known_sha256_of_the_listing() {
    assert_eq!(
        listing_hash(&[], sha).expect("empty"),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        listing_hash(&[file("a", b"")], sha).expect("one"),
        "9b3b6e6b223c48c755663ce06554dd12be0abe310f8562b1df09bf0075596da4"
    );
}

#[test]
fn contents_hash_as_stored_so_crlf_and_lf_differ() {
    let crlf = listing_hash(&json_package(b"fn a() {}\r\n").files, sha).expect("crlf");
    let lf = listing_hash(&json_package(b"fn a() {}\n").files, sha).expect("lf");
    assert_eq!(
        crlf,
        "f3479c09071d26ff74b97da08dffc15634b22ae4ca400d70755c392a835f2aa6"
    );
    assert_eq!(
        lf,
        "1b2ffa0974fc2773553d702bfee9d4b372206167a5b6feec95f399b6547f4bc4"
    );
}

#[test]
fn a_path_that_is_not_plain_or_is_listed_twice_is_e0429() {
    for bad in ["../x", "a//b", "./a", "a\\b", "c:x", "", "a/", "a\0b"] {
        let d = canonical_listing(&[file(bad, b"")]).expect_err(bad);
        assert_eq!(d.code, "E0429", "{bad:?}");
    }
    let d = canonical_listing(&[file("a", b"1"), file("a", b"2")]).expect_err("twice");
    assert_eq!(d.code, "E0429");
}

// ---- Writing and reading --------------------------------------------------------

#[test]
fn the_lockfile_bytes_are_golden() {
    let json = entry(URL, &json_package(b"fn a() {}\r\n"), &["Net", "Fs"]);
    let pure = LockEntry::of(
        "github.com/acme/abc",
        "0.3.1",
        "2026",
        &package(vec![]),
        &[],
        sha,
    )
    .expect("pure");
    // Given out of order: the file is sorted by URL.
    let text = Lockfile::new(vec![json, pure]).write();
    let expected = r#"{
  "format": 2,
  "packages": [
    {
      "url": "github.com/acme/abc",
      "version": "0.3.1",
      "edition": "2026",
      "commit": "0123456789abcdef0123456789abcdef01234567",
      "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      "authority": []
    },
    {
      "url": "github.com/acme/json",
      "version": "1.2.0",
      "edition": "2026",
      "commit": "0123456789abcdef0123456789abcdef01234567",
      "sha256": "f3479c09071d26ff74b97da08dffc15634b22ae4ca400d70755c392a835f2aa6",
      "authority": [
        "Fs",
        "Net"
      ]
    }
  ]
}
"#;
    assert_eq!(text, expected);
    assert!(!text.contains('\r'), "LF line ends only");
}

#[test]
fn an_empty_lockfile_is_golden() {
    assert_eq!(
        Lockfile::new(vec![]).write(),
        "{\n  \"format\": 2,\n  \"packages\": []\n}\n"
    );
}

#[test]
fn the_lockfile_reads_back_what_it_wrote() {
    let lock = Lockfile::new(vec![
        entry(URL, &json_package(b"x"), &["Fs"]),
        entry("github.com/acme/other", &package(vec![]), &[]),
    ]);
    assert_eq!(Lockfile::parse(&lock.write()).expect("parse"), lock);
    // A checkout that turned the line ends into CRLF still reads.
    let crlf = lock.write().replace('\n', "\r\n");
    assert_eq!(Lockfile::parse(&crlf).expect("crlf"), lock);
}

fn parse_code(text: &str) -> &'static str {
    Lockfile::parse(text).expect_err(text).code
}

#[test]
fn another_format_is_e0427() {
    assert_eq!(parse_code("{\"format\": 3, \"packages\": []}"), "E0427");
    let d = Lockfile::parse("{\"format\": 3, \"packages\": []}").expect_err("format");
    assert!(d.message.contains("format 3"), "{}", d.message);
}

#[test]
fn a_format_1_lock_is_refused_and_the_message_says_to_write_it_again() {
    // Format 1 had no `edition` (ADR 0042, amendment): no migration, so a
    // format 1 lock is refused, however well formed.
    let old = "{\n  \"format\": 1,\n  \"packages\": []\n}\n";
    let d = Lockfile::parse(old).expect_err("format 1");
    assert_eq!(d.code, "E0427");
    assert!(d.message.contains("format 1"), "{}", d.message);
    assert!(d.message.contains("format 2 only"), "{}", d.message);
    assert!(d.message.contains("delete `oska.lock`"), "{}", d.message);
    assert!(d.message.contains("`oskac check`"), "{}", d.message);
}

#[test]
fn text_that_is_not_a_lockfile_is_e0426() {
    let good = Lockfile::new(vec![entry(URL, &json_package(b"x"), &[])]).write();
    let hash = &good[good.find("\"sha256\": \"").expect("sha") + 11..][..64];
    let cases = [
        "".to_string(),
        "not json".to_string(),
        "[]".to_string(),
        "{\"packages\": []}".to_string(),
        "{\"format\": 2}".to_string(),
        "{\"format\": 2, \"packages\": [], \"extra\": 1}".to_string(),
        "{\"format\": 2, \"packages\": []} trailing".to_string(),
        good.replace(hash, "XYZ"),
        good.replace(hash, &hash.to_uppercase()),
        good.replace("\"version\": \"1.2.0\",", ""),
        good.replace("      \"edition\": \"2026\",\n", ""),
        good.replace("\"edition\": \"2026\"", "\"edition\": \"2999\""),
        good.replace("\"edition\": \"2026\"", "\"edition\": 2026"),
        good.replace("\"authority\": []", "\"authority\": [\"Net\", \"Fs\"]"),
    ];
    for case in cases {
        assert_eq!(parse_code(&case), "E0426", "{case}");
    }
}

#[test]
fn packages_out_of_order_or_twice_are_e0426() {
    let a = entry("github.com/acme/a", &package(vec![]), &[]);
    let b = entry("github.com/acme/b", &package(vec![]), &[]);
    let one = |e: &LockEntry| {
        Lockfile::new(vec![e.clone()])
            .write()
            .lines()
            .skip(3)
            .take_while(|l| *l != "  ]")
            .collect::<Vec<_>>()
            .join("\n")
    };
    let wrap = |body: String| format!("{{\n  \"format\": 2,\n  \"packages\": [\n{body}\n  ]\n}}\n");
    let unsorted = wrap(format!("{},\n{}", one(&b), one(&a)));
    assert_eq!(parse_code(&unsorted), "E0426");
    let twice = wrap(format!("{},\n{}", one(&a), one(&a)));
    assert_eq!(parse_code(&twice), "E0426");
    let sorted = wrap(format!("{},\n{}", one(&a), one(&b)));
    assert_eq!(Lockfile::parse(&sorted).expect("sorted").packages.len(), 2);
}

// ---- Verifying a cached package against its lock entry --------------------------

#[test]
fn a_package_that_is_as_locked_is_accepted() {
    let locked = json_package(b"fn a() {}\n");
    entry(URL, &locked, &[]).verify(&locked, sha).expect("same");
}

/// The attack: a cached package whose contents changed after it was locked
/// (or a tampered cache) while `oska.lock` stayed as it was. Without the
/// check the build would use the changed code.
#[test]
fn changed_contents_with_a_stale_lock_are_refused_naming_both_hashes() {
    let locked = json_package(b"fn a() {}\n");
    let lock = entry(URL, &locked, &[]);
    let tampered = json_package(b"fn a() { steal() }\n");
    let d = lock.verify(&tampered, sha).expect_err("must be refused");
    assert_eq!(d.code, "E0428");
    let actual = listing_hash(&tampered.files, sha).expect("hash");
    for needle in [URL, "1.2.0", lock.sha256.as_str(), actual.as_str()] {
        assert!(d.message.contains(needle), "{needle}: {}", d.message);
    }
    assert_ne!(lock.sha256, actual);
}

#[test]
fn a_line_ending_change_is_a_change() {
    let lock = entry(URL, &json_package(b"fn a() {}\n"), &[]);
    let d = lock
        .verify(&json_package(b"fn a() {}\r\n"), sha)
        .expect_err("crlf is not lf");
    assert_eq!(d.code, "E0428");
}

#[test]
fn an_added_or_removed_file_is_a_change() {
    let locked = json_package(b"x");
    let lock = entry(URL, &locked, &[]);
    let mut more = locked.files.clone();
    more.push(file("src/extra.osk", b""));
    assert_eq!(
        lock.verify(&package(more), sha).expect_err("added").code,
        "E0428"
    );
    let fewer = package(vec![file("oska.toml", b"[package]\n")]);
    assert_eq!(lock.verify(&fewer, sha).expect_err("removed").code, "E0428");
}

#[test]
fn another_commit_with_the_same_files_is_refused() {
    let locked = json_package(b"x");
    let lock = entry(URL, &locked, &[]);
    let other = PackageFiles::new("f".repeat(40), locked.files.clone());
    let d = lock.verify(&other, sha).expect_err("commit");
    assert_eq!(d.code, "E0428");
    assert!(d.message.contains(COMMIT) && d.message.contains(&"f".repeat(40)));
}

#[test]
fn the_lock_records_each_packages_edition_and_a_changed_edition_changes_it() {
    let files = json_package(b"x");
    let authority: Vec<String> = vec![];
    let of = |edition: &str| {
        LockEntry::of(URL, "1.2.0", edition, &files, &authority, sha).expect("entry")
    };
    let current = of(oska_check::CURRENT_EDITION);
    assert_eq!(current.edition, oska_check::CURRENT_EDITION);
    let text = Lockfile::new(vec![current.clone()]).write();
    assert!(
        text.contains(&format!("\"edition\": \"{}\"", oska_check::CURRENT_EDITION)),
        "{text}"
    );
    // Same files, hash and commit: the edition alone changes the lock.
    let mut other = current.clone();
    other.edition = "2999".to_string();
    assert_eq!(other.sha256, current.sha256);
    assert_ne!(Lockfile::new(vec![other]).write(), text);
}

#[test]
fn a_lock_with_an_unknown_edition_is_refused_naming_the_package() {
    let good = Lockfile::new(vec![entry(URL, &json_package(b"x"), &[])]).write();
    let bad = good.replace("\"edition\": \"2026\"", "\"edition\": \"2999\"");
    let d = Lockfile::parse(&bad).expect_err("unknown edition");
    assert_eq!(d.code, "E0426");
    assert!(
        d.message.contains("2999") && d.message.contains(URL),
        "{}",
        d.message
    );
}
