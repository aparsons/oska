// SPDX-License-Identifier: Apache-2.0
//! A ranged read through a directory capability (#1085, spec #1045):
//! `DirRead.read_bytes_at(path, position, length)` gives exactly the
//! bytes asked for, a range that is not wholly inside the file is an
//! `IoError`, and the read stays beneath the capability's root.
//!
//! The behaviour tests run on [`FakeHost`] and, where native executables
//! run, natively on the same world, which must agree (ADR 0014). The
//! confinement test runs on [`oska_run::RealHost`] against a real
//! temporary directory with a real symlink.

mod common;

use common::{fs_program, run_differential, TempTree};
use oska_run::FakeHost;

/// What a ranged read gave, as a line: the bytes in hex, or the refusal.
const HEXED: &str = r#"
fn hexed(result: Result<Untrusted<Bytes>, IoError>) -> Untrusted<String> {
    match result {
        Ok(bytes) => bytes.to_hex()
        Err(e) => refused(e)
    }
}
"#;

/// The lines `body` printed on `host`, which both backends agreed on.
fn printed(mut host: FakeHost, body: &str) -> String {
    let src = format!("{}{HEXED}", fs_program(body));
    let outcome = run_differential(&mut host, &src, &[]);
    assert!(
        outcome.diagnostics.is_empty() && outcome.panic.is_none() && outcome.exit_code == 0,
        "{src} should run: {outcome:#?}"
    );
    outcome.stdout
}

/// A file of ten bytes: 0, 1, 2 ... 9 as text `0123456789`.
fn host() -> FakeHost {
    FakeHost::new()
        .with_file("data/ten.bin", "0123456789")
        .with_file("data/empty.bin", "")
        .with_file("secret.txt", "secret")
}

#[test]
fn a_ranged_read_returns_exactly_the_bytes_asked_for() {
    let out = printed(
        host(),
        r#"    let data = read.restrict_to("data")
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 0, 3)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 4, 2)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 7, 3)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 10, 0)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 5, 0)))?
    io.println(hexed(data.read_bytes_at(Path.new("empty.bin"), 0, 0)))?"#,
    );
    assert_eq!(out, "303132\n3435\n373839\n\n\n\n");
}

#[test]
fn a_read_past_the_end_is_an_io_error() {
    let out = printed(
        host(),
        r#"    let data = read.restrict_to("data")
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 8, 3)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 11, 0)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 0, 11)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 5, 9223372036854775807)))?
    io.println(hexed(data.read_bytes_at(Path.new("empty.bin"), 0, 1)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 0, 10)))?"#,
    );
    let end = "REFUSED: unexpected end of file\n";
    assert_eq!(out, format!("{}30313233343536373839\n", end.repeat(5)));
}

#[test]
fn a_negative_position_or_length_is_an_io_error() {
    let out = printed(
        host(),
        r#"    let data = read.restrict_to("data")
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), -1, 2)))?
    io.println(hexed(data.read_bytes_at(Path.new("ten.bin"), 2, -1)))?"#,
    );
    let refused = "REFUSED: position and length must not be negative\n";
    assert_eq!(out, refused.repeat(2));
}

#[test]
fn the_root_itself_is_not_a_file_to_read() {
    let out = printed(
        host(),
        r#"    let data = read.restrict_to("data")
    io.println(hexed(data.read_bytes_at(Path.new("."), 0, 1)))?"#,
    );
    assert!(out.lines().all(|l| l.starts_with("REFUSED: ")), "{out}");
    assert_eq!(out.lines().count(), 1, "{out}");
}

#[test]
fn a_ranged_read_stays_inside_the_directory_capability() {
    let out = printed(
        host(),
        r#"    let data = read.restrict_to("data")
    io.println(hexed(data.read_bytes_at(Path.new("../secret.txt"), 0, 3)))?
    io.println(hexed(data.read_bytes_at(Path.new("/secret.txt"), 0, 3)))?"#,
    );
    assert!(out.lines().all(|l| l.starts_with("REFUSED: ")), "{out}");
    assert!(out.contains("leads outside the capability's root"), "{out}");
    assert!(!out.contains("736563"), "{out}");
}

#[test]
fn a_ranged_read_on_the_real_file_system_is_exact_and_confined() {
    let tree = TempTree::new("ranged-read");
    tree.write("root/ten.bin", "0123456789");
    tree.write("outside.txt", "outside text");
    #[cfg(any(unix, windows))]
    common::symlink(&tree.path("outside.txt"), &tree.path("root/link.txt"));
    let seen = tree.saw_with(
        r#"    say(hexed(read.read_bytes_at(Path.new("ten.bin"), 2, 4)))
    say(hexed(read.read_bytes_at(Path.new("ten.bin"), 10, 0)))
    say(hexed(read.read_bytes_at(Path.new("ten.bin"), 9, 2)))
    say(hexed(read.read_bytes_at(Path.new("../outside.txt"), 0, 3)))
    say(hexed(read.read_bytes_at(Path.new("link.txt"), 0, 3)))"#,
        HEXED,
    );
    let lines: Vec<&str> = seen.lines().collect();
    assert_eq!(lines.len(), 5, "{seen}");
    assert_eq!(lines[0], "32333435");
    assert_eq!(lines[1], "");
    assert_eq!(lines[2], "REFUSED: unexpected end of file");
    assert!(lines[3].starts_with("REFUSED: "), "{seen}");
    assert!(lines[4].starts_with("REFUSED: "), "{seen}");
    assert!(!seen.contains("6f7574"), "outside text leaked: {seen}");
}
