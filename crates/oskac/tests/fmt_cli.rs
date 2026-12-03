// SPDX-License-Identifier: Apache-2.0
//! `oskac fmt` (spec #662, ticket #675): exit codes, in place and on
//! standard input, `--check`, `--format=json`, a refused file left
//! untouched, symlinks refused, and `target/` skipped. The style itself is
//! `oska_syntax::format_source`'s.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::Path;
use std::process::Output;

use common::golden::assert_golden_file;
use common::portable::{output_of, output_with_input, Scratch};

const UNFORMATTED: &str = "fn main() {\n  let x = 1\n}\n";
const FORMATTED: &str = "fn main() {\n    let x = 1\n}\n";
const BROKEN: &str = "fn main( {\n";

fn oskac(dir: &Path, args: &[&str]) -> Output {
    output_of(
        std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(args)
            .current_dir(dir),
    )
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}

fn write(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    std::fs::write(path, body).expect("write");
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).expect("read")
}

#[test]
fn a_file_is_formatted_in_place_and_listed() {
    let dir = Scratch::new("fmt_cli", "in_place");
    write(&dir, "app.osk", UNFORMATTED);
    let out = oskac(&dir, &["fmt", "app.osk"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), "app.osk\n");
    assert_eq!(read(&dir, "app.osk"), FORMATTED);
    let again = oskac(&dir, &["fmt", "app.osk"]);
    assert_eq!(again.status.code(), Some(0));
    assert_eq!(text(&again.stdout), "");
}

#[test]
fn check_changes_nothing_and_exits_1_when_a_file_differs() {
    let dir = Scratch::new("fmt_cli", "check");
    write(&dir, "app.osk", UNFORMATTED);
    let out = oskac(&dir, &["fmt", "--check", "app.osk"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "app.osk\n");
    assert_eq!(read(&dir, "app.osk"), UNFORMATTED);
    write(&dir, "ok.osk", FORMATTED);
    let ok = oskac(&dir, &["fmt", "--check", "ok.osk"]);
    assert_eq!(ok.status.code(), Some(0));
    assert_eq!(text(&ok.stdout), "");
}

#[test]
fn a_parse_error_is_refused_with_the_check_diagnostics_and_the_file_untouched() {
    let dir = Scratch::new("fmt_cli", "parse_error");
    write(&dir, "app.osk", BROKEN);
    let out = oskac(&dir, &["fmt", "app.osk"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(read(&dir, "app.osk"), BROKEN);
    let check = oskac(&dir, &["check", "app.osk"]);
    let diagnostic = text(&check.stderr);
    let first = diagnostic.lines().next().expect("a diagnostic");
    assert!(
        text(&out.stderr).contains(first),
        "fmt should print `{first}`: {}",
        text(&out.stderr)
    );
    let check_mode = oskac(&dir, &["fmt", "--check", "app.osk"]);
    assert_eq!(check_mode.status.code(), Some(2));
}

#[test]
fn a_refusal_wins_over_a_change_in_the_exit_code_and_other_files_are_still_formatted() {
    let dir = Scratch::new("fmt_cli", "mixed");
    write(
        &dir,
        "oska.toml",
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
    );
    write(&dir, "src/a.osk", UNFORMATTED);
    write(&dir, "src/b.osk", BROKEN);
    let out = oskac(&dir, &["fmt"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(read(&dir, "src/a.osk"), FORMATTED);
    assert_eq!(read(&dir, "src/b.osk"), BROKEN);
}

#[test]
fn standard_input_goes_to_standard_output() {
    let dir = Scratch::new("fmt_cli", "stdin");
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"));
    command.args(["fmt", "-"]).current_dir(&dir);
    let out = output_with_input(&mut command, UNFORMATTED.as_bytes());
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), FORMATTED);

    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"));
    command.args(["fmt", "-"]).current_dir(&dir);
    let out = output_with_input(&mut command, BROKEN.as_bytes());
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "");
    assert!(text(&out.stderr).contains("<stdin>:1:"));

    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"));
    command.args(["fmt", "-", "--check"]).current_dir(&dir);
    let out = output_with_input(&mut command, UNFORMATTED.as_bytes());
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "");
}

#[test]
fn a_package_formats_src_and_tests_and_skips_target_and_others() {
    let dir = Scratch::new("fmt_cli", "package");
    write(
        &dir,
        "oska.toml",
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
    );
    write(&dir, "src/main.osk", UNFORMATTED);
    write(&dir, "src/deep/util.osk", UNFORMATTED);
    write(&dir, "tests/t.osk", UNFORMATTED);
    write(&dir, "target/gen.osk", UNFORMATTED);
    write(&dir, "vendor/dep.osk", UNFORMATTED);
    write(&dir, "src/notes.txt", "x");
    let out = oskac(&dir, &["fmt"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        text(&out.stdout),
        "src/deep/util.osk\nsrc/main.osk\ntests/t.osk\n"
    );
    assert_eq!(read(&dir, "target/gen.osk"), UNFORMATTED);
    assert_eq!(read(&dir, "vendor/dep.osk"), UNFORMATTED);
    assert_eq!(read(&dir, "src/main.osk"), FORMATTED);
}

#[test]
fn json_report_is_golden() {
    let dir = Scratch::new("fmt_cli", "json");
    write(
        &dir,
        "oska.toml",
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
    );
    write(&dir, "src/a.osk", UNFORMATTED);
    write(&dir, "src/b.osk", FORMATTED);
    write(&dir, "src/c.osk", BROKEN);
    let out = oskac(&dir, &["fmt", "--format=json"]);
    assert_eq!(out.status.code(), Some(2));
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/fmt/report.json");
    assert_golden_file(&golden, &text(&out.stdout));
}

// Unix only: creating a symlink on Windows needs a privilege CI does not grant.
#[cfg(unix)]
#[test]
fn a_symlink_is_refused_and_never_written_through() {
    use std::os::unix::fs::symlink;
    let dir = Scratch::new("fmt_cli", "symlink");
    write(&dir, "real.osk", UNFORMATTED);
    symlink("real.osk", dir.join("link.osk")).expect("symlink");
    let out = oskac(&dir, &["fmt", "link.osk"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).contains("symlink"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(read(&dir, "real.osk"), UNFORMATTED);
}

// Unix only: creating a symlink on Windows needs a privilege CI does not grant.
#[cfg(unix)]
#[test]
fn symlinks_out_of_a_package_are_refused() {
    use std::os::unix::fs::symlink;
    let dir = Scratch::new("fmt_cli", "pkg_symlink");
    let outside = Scratch::new("fmt_cli", "pkg_symlink_outside");
    write(&outside, "secret.osk", UNFORMATTED);
    write(&outside, "dir/inner.osk", UNFORMATTED);
    write(
        &dir,
        "oska.toml",
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
    );
    write(&dir, "src/main.osk", UNFORMATTED);
    symlink(outside.join("secret.osk"), dir.join("src/link.osk")).expect("file symlink");
    symlink(outside.join("dir"), dir.join("src/linked")).expect("dir symlink");
    let out = oskac(&dir, &["fmt"]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("src/link.osk"), "{stderr}");
    assert!(stderr.contains("src/linked"), "{stderr}");
    assert_eq!(read(&outside, "secret.osk"), UNFORMATTED);
    assert_eq!(read(&outside, "dir/inner.osk"), UNFORMATTED);
    // The regular file next to them is still formatted.
    assert_eq!(read(&dir, "src/main.osk"), FORMATTED);
    // A symlinked `src` itself is refused too.
    let dir2 = Scratch::new("fmt_cli", "pkg_symlink_src");
    symlink(&outside, dir2.join("src")).expect("src symlink");
    let out = oskac(&dir2, &["fmt"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(read(&outside, "secret.osk"), UNFORMATTED);
}

#[test]
fn a_placeable_comment_is_kept_and_the_file_formatted() {
    let dir = Scratch::new("fmt_cli", "comment");
    write(&dir, "app.osk", "fn main() {\n  // note\n  let x = 1\n}\n");
    let out = oskac(&dir, &["fmt", "app.osk"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        read(&dir, "app.osk"),
        "fn main() {\n    // note\n    let x = 1\n}\n"
    );
    let again = oskac(&dir, &["fmt", "--check", "app.osk"]);
    assert_eq!(again.status.code(), Some(0));
}

#[test]
fn a_comment_it_cannot_place_is_refused_and_the_file_untouched() {
    for (name, source) in [
        (
            "before_else",
            "fn main() {\n  if true { 1 }\n  // c\n  else { 2 }\n}\n",
        ),
        ("in_expression", "fn main() {\n  let x = 1 + // c\n 2\n}\n"),
    ] {
        let dir = Scratch::new("fmt_cli", name);
        write(&dir, "app.osk", source);
        let out = oskac(&dir, &["fmt", "app.osk"]);
        assert_eq!(out.status.code(), Some(2), "{name}");
        assert!(
            text(&out.stderr).contains("cannot place this comment"),
            "{name}: {}",
            text(&out.stderr)
        );
        assert_eq!(read(&dir, "app.osk"), source, "{name}");
    }
}
