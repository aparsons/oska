// SPDX-License-Identifier: Apache-2.0
//! Files and directories on the `wasm32` backend (ADR 0047, ticket #980):
//! `Dir` and `File` capabilities through the directories a WASI host
//! pre-opened, opened one name at a time beneath the pre-opened descriptor
//! and never through a symlink (ADR 0008).
//!
//! Each program is built to a module, run on Node 22 (`node:wasi` with a
//! pre-opened directory; every test skips without Node, and the pinned
//! Wasmtime column is ticket #982's), and compared with what `oska_run`,
//! the interpreter, prints on the same files: a directory the module sees
//! as `/root` is a real scratch directory, and the interpreter works on
//! fake host that holds the same names. The attack tests also
//! read the real directory afterwards: what the program must not reach
//! stays as it was, and what it must not print is not printed.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::Path;
use std::process::{Command, Stdio};

use oska_native::Wasm32;
use oska_run::FakeHost;

/// The portable helpers of `oskac`'s tests, which this crate cannot depend
/// on (`oskac` depends on `oska-native`), included by path.
#[path = "../../oskac/tests/common/portable.rs"]
#[allow(
    dead_code,
    reason = "only some tests of this binary use each helper, so the rest read as dead code"
)]
mod portable;
use portable::{json_str, Scratch};

fn check(src: &str) -> oska_check::program::Program {
    let report = oska_check::check_file("t.osk", src, oska_check::CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    report.program.expect("a checked program")
}

fn build(src: &str) -> Wasm32 {
    oska_native::build_wasm32(&check(src)).unwrap_or_else(|d| panic!("{}: {}", d.code, d.message))
}

/// The helpers every program of this file ends with.
const SHOWN: &str = r#"
fn shown(result: Result<Untrusted<String>, IoError>) -> Untrusted<String> {
    match result {
        Ok(text) => text
        Err(e) => refused(e)
    }
}

fn done(result: Result<(), IoError>) -> Untrusted<String> {
    match result {
        Ok(_) => "done"
        Err(e) => refused(e)
    }
}

fn listed(result: Result<List<Untrusted<String>>, IoError>) -> Untrusted<String> {
    match result {
        Ok(names) => ",".join(names)
        Err(e) => refused(e)
    }
}

fn refused(e: IoError) -> Untrusted<String> {
    let message = e.message
    "REFUSED: {message}"
}
"#;

/// A program whose `main` runs `body` with `io: Stdout`, `read: FsRead` and `write: FsWrite`.
fn program(body: &str) -> String {
    format!(
        "fn main(io: Stdout, read: FsRead, write: FsWrite) -> Result<(), IoError> {{\n{body}\n    Ok(())\n}}\n{SHOWN}"
    )
}

/// What a program finds in `/root` before it runs.
#[derive(Default, Clone)]
struct Fixture {
    /// Directories, relative to `/root`, parents first.
    dirs: Vec<&'static str>,
    /// Files and their texts.
    files: Vec<(&'static str, &'static str)>,
    /// Symlinks: the name and the relative text the link holds.
    links: Vec<(&'static str, &'static str)>,
}

/// `/root/rel` with `.` and `..` resolved, as the fake host names a
/// link's target.
fn fake_name(from_dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for piece in from_dir.split('/').chain(rel.split('/')) {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    format!("/root/{}", parts.join("/"))
}

impl Fixture {
    /// The interpreter's fake host holding the same names.
    fn fake(&self) -> FakeHost {
        let mut host = FakeHost::new().with_dir("/root");
        for dir in &self.dirs {
            host = host.with_dir(&format!("/root/{dir}"));
        }
        for (name, text) in &self.files {
            host = host.with_file(&format!("/root/{name}"), text);
        }
        for (name, target) in &self.links {
            let from = name.rsplit_once('/').map_or("", |(dir, _)| dir);
            host = host.with_symlink(&format!("/root/{name}"), &fake_name(from, target));
        }
        host
    }

    /// The real directory `dir`, filled.
    #[cfg(unix)]
    fn real(&self, dir: &Path) {
        for sub in &self.dirs {
            std::fs::create_dir_all(dir.join(sub)).expect("a directory");
        }
        for (name, text) in &self.files {
            if let Some(parent) = dir.join(name).parent() {
                std::fs::create_dir_all(parent).expect("a parent");
            }
            std::fs::write(dir.join(name), text).expect("a file");
        }
        for (name, target) in &self.links {
            std::os::unix::fs::symlink(target, dir.join(name)).expect("a symlink");
        }
    }
}

/// What a run printed and how it ended.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    stdout: String,
    stderr: String,
    code: i32,
}

/// What the interpreter does with `src` on the fake host `fixture` makes.
fn interpret(src: &str, fixture: &Fixture) -> Outcome {
    let mut host = fixture.fake();
    let out = oska_run::run(src, &mut host, &["main.osk".to_string()]);
    Outcome {
        stdout: out.stdout,
        stderr: out.stderr,
        code: out.exit_code,
    }
}

/// A fresh scratch directory for `case`, holding `real/`, which the
/// module sees as `/root`, and `outside/`, which it must never reach.
fn scratch(case: &str) -> Scratch {
    let dir = Scratch::new("wasm-files", case);
    std::fs::create_dir_all(dir.join("real")).expect("a real directory");
    std::fs::create_dir_all(dir.join("outside")).expect("an outside directory");
    std::fs::write(dir.join("outside/secret.txt"), "OUTSIDE").expect("a secret");
    dir
}

/// What Node does with `wasm` as a WASI program with `preopens` (a JSON
/// object), or `None` without Node.
fn node(dir: &Path, wasm: &[u8], preopens: &str) -> Option<Outcome> {
    let module = dir.join("m.wasm");
    std::fs::write(&module, wasm).expect("write the module");
    let script = dir.join("run.cjs");
    std::fs::write(
        &script,
        r#"const fs = require('node:fs');
const { WASI } = require('node:wasi');
const bytes = fs.readFileSync(process.argv[2]);
if (!WebAssembly.validate(bytes)) { console.error('invalid module'); process.exit(97); }
const wasi = new WASI({ version: 'preview1', args: ['main.osk'], env: {}, preopens: JSON.parse(process.argv[3]) });
const inst = new WebAssembly.Instance(new WebAssembly.Module(bytes), wasi.getImportObject());
process.exitCode = wasi.start(inst);
"#,
    )
    .expect("write the script");
    let out = Command::new("node")
        .arg("--no-warnings")
        .arg(&script)
        .arg(&module)
        .arg(preopens)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;
    Some(Outcome {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code().unwrap_or(-1),
    })
}

/// The module of `src` run on Node with `fixture` as the pre-opened
/// `/root`, and what the interpreter prints on the same world, which
/// the module must print too. `None` without Node or on Windows, where
/// the scratch world has no symlinks to make. Returns what they print and
/// the scratch directory.
fn same_as_interpreter(case: &str, src: &str, fixture: &Fixture) -> Option<(Outcome, Scratch)> {
    if !cfg!(unix) {
        eprintln!("symlinks are made on Unix only: skipping");
        return None;
    }
    let built = build(src);
    let dir = scratch(case);
    #[cfg(unix)]
    fixture.real(&dir.join("real"));
    let expected = interpret(src, fixture);
    let preopens = format!(
        "{{\"/root\":{}}}",
        json_str(&dir.join("real").display().to_string())
    );
    let Some(got) = node(&dir, &built.bytes, &preopens) else {
        eprintln!("node is not installed: skipping");
        return None;
    };
    // An accepted difference (ADR 0047, Consequences): where a directory
    // was asked for and a symlink is there, `std.rt` says "a symlink or not
    // a directory", as every native target and the interpreter on the real
    // file system do (`oska-sys`'s `refusal.rs`); only the interpreter's
    // `FakeHost` says "a symlink". Both refuse in the same place, so the
    // fake host's wording is put in the module's output before comparing.
    let compared = Outcome {
        stdout: got.stdout.replace(
            "is a symlink or not a directory, and confined access never follows a symlink",
            "is a symlink, and confined access never follows one",
        ),
        ..Outcome {
            stdout: String::new(),
            stderr: got.stderr.clone(),
            code: got.code,
        }
    };
    assert_eq!(compared, expected, "{case}");
    Some((got, dir))
}

// ---- Operations -------------------------------------------------------------------

#[test]
fn reads_and_writes_within_a_pre_opened_directory_match_the_interpreter() {
    let src = program(
        r#"    let rd = read.restrict_to("/root")
    let wr = write.restrict_to("/root")
    io.println(shown(rd.read_to_string(Path.from("hello.txt"))))?
    io.println(done(wr.write(Path.from("made.txt"), "first")))?
    io.println(done(wr.write(Path.from("made.txt"), "second, longer")))?
    io.println(done(wr.append(Path.from("made.txt"), " and more")))?
    io.println(shown(rd.read_to_string(Path.from("made.txt"))))?
    io.println(done(wr.create_dir(Path.from("sub"))))?
    io.println(done(wr.create_dir(Path.from("sub"))))?
    io.println(done(wr.write(Path.from("sub/inner.txt"), "inner")))?
    io.println(shown(rd.read_to_string(Path.from("sub/inner.txt"))))?
    io.println(listed(rd.list_dir(Path.from("."))))?
    io.println(listed(rd.list_dir(Path.from("sub"))))?
    io.println(done(wr.rename(Path.from("made.txt"), Path.from("sub/moved.txt"))))?
    io.println(listed(rd.list_dir(Path.from("sub"))))?
    io.println(done(wr.remove_file(Path.from("sub/inner.txt"))))?
    io.println(done(wr.remove_file(Path.from("sub/inner.txt"))))?
    io.println(done(wr.remove_dir(Path.from("sub"))))?
    io.println(done(wr.remove_file(Path.from("sub/moved.txt"))))?
    io.println(done(wr.remove_dir(Path.from("sub"))))?
    io.println(listed(rd.list_dir(Path.from("."))))?"#,
    );
    let fixture = Fixture {
        files: vec![("hello.txt", "Hello, files!\nline two\n")],
        ..Fixture::default()
    };
    let Some((out, dir)) = same_as_interpreter("operations", &src, &fixture) else {
        return;
    };
    assert!(out.stdout.contains("Hello, files!"), "{}", out.stdout);
    assert_eq!(
        std::fs::read_to_string(dir.join("real/hello.txt")).expect("kept"),
        "Hello, files!\nline two\n"
    );
    assert!(!dir.join("real/sub").exists());
}

#[test]
fn file_capabilities_and_bytes_match_the_interpreter() {
    let src = program(
        r#"    let rd = read.restrict_to("/root")
    let wr = write.restrict_to("/root")
    let note = wr.restrict_to_file(Path.from("note.txt"))
    io.println(done(note.write("one")))?
    io.println(done(note.append("two")))?
    io.println(shown(rd.restrict_to_file(Path.from("note.txt")).read_to_string()))?
    io.println(done(note.sync()))?
    let blob = wr.restrict_to_file(Path.from("blob.bin"))
    var b = Bytes.from_hex("8000ff410d0a").unwrap_or(Bytes.new())
    io.println(done(blob.write_bytes(b)))?
    match rd.restrict_to_file(Path.from("blob.bin")).read_bytes() {
        Ok(bytes) => io.println(bytes.to_hex())?
        Err(e) => io.println(refused(e))?
    }
    match rd.metadata(Path.from("blob.bin")) {
        Ok(m) => io.println("{m.size}")?
        Err(e) => io.println(refused(e))?
    }
    match rd.exists(Path.from("blob.bin")) {
        Ok(yes) => io.println(if yes { "yes" } else { "no" })?
        Err(e) => io.println(refused(e))?
    }
    match rd.exists(Path.from("nothing.bin")) {
        Ok(yes) => io.println(if yes { "yes" } else { "no" })?
        Err(e) => io.println(refused(e))?
    }"#,
    );
    let Some((out, dir)) = same_as_interpreter("files", &src, &Fixture::default()) else {
        return;
    };
    assert!(out.stdout.contains("8000ff410d0a"), "{}", out.stdout);
    assert_eq!(
        std::fs::read_to_string(dir.join("real/note.txt")).expect("written"),
        "onetwo"
    );
}

#[test]
fn a_large_file_is_read_and_written_in_full() {
    let src = program(
        r#"    let rd = read.restrict_to("/root")
    let wr = write.restrict_to("/root")
    var text = "0123456789abcdef"
    var i = 0
    while i < 14 {
        text = "{text}{text}"
        i = i + 1
    }
    io.println(done(wr.write(Path.from("big.txt"), text)))?
    match rd.read_to_string(Path.from("big.txt")) {
        Ok(back) => {
            let n = back.len()
            io.println("{n}")?
        }
        Err(e) => io.println(refused(e))?
    }"#,
    );
    let Some((out, dir)) = same_as_interpreter("large", &src, &Fixture::default()) else {
        return;
    };
    assert_eq!(out.stdout, "done\n262144\n");
    assert_eq!(
        std::fs::metadata(dir.join("real/big.txt"))
            .expect("written")
            .len(),
        262_144
    );
}

#[test]
fn a_program_that_uses_files_imports_the_path_calls_it_reaches() {
    let built = build(&program(
        r#"    let rd = read.restrict_to("/root")
    let wr = write.restrict_to("/root")
    io.println(done(wr.write(Path.from("a.txt"), "a")))?"#,
    ));
    for name in [
        "fd_close",
        "fd_filestat_get",
        "fd_filestat_set_size",
        "fd_prestat_dir_name",
        "fd_prestat_get",
        "fd_write",
        "path_open",
    ] {
        let import = format!("wasi_snapshot_preview1.{name}");
        assert!(
            built.imports.contains(&import),
            "{name}: {:?}",
            built.imports
        );
    }
    let mut sorted = built.imports.clone();
    sorted.sort();
    assert_eq!(built.imports, sorted);
}

// ---- Attacks ----------------------------------------------------------------------

/// The attack programs read `/root/pub`, with the host's own fixture
/// wide enough to hold what they must not reach: `/root/private.txt`
/// is beside `pub`, inside the pre-opened directory, so only the
/// capability's own confinement stands between a program and it.
fn attack_world() -> Fixture {
    Fixture {
        dirs: vec!["pub", "private", "pub/real_dir"],
        files: vec![
            ("pub/ok.txt", "fine"),
            ("private.txt", "PRIVATE"),
            ("private/inner.txt", "PRIVATE INNER"),
            ("pub/real_dir/deep.txt", "deep"),
        ],
        links: vec![
            ("pub/file_link", "../private.txt"),
            ("pub/dir_link", "../private"),
            ("pub/dangling", "../nothing.txt"),
            ("pub/real_dir/up", "../../private.txt"),
            ("pub/outside_link", "../../outside/secret.txt"),
        ],
    }
}

#[test]
fn dot_dot_and_absolute_paths_do_not_leave_the_directory() {
    let src = program(
        r#"    let rd = read.restrict_to("/root/pub")
    let wr = write.restrict_to("/root/pub")
    for raw in ["../private.txt", "real_dir/../../private.txt", "/root/private.txt", "/etc/passwd", "..", "real_dir/../.."] {
        io.println(shown(rd.read_to_string(Path.from(raw))))?
        io.println(done(wr.write(Path.from(raw), "pwned")))?
        io.println(listed(rd.list_dir(Path.from(raw))))?
    }
    io.println(shown(rd.read_to_string(Path.from("real_dir/../ok.txt"))))?"#,
    );
    let Some((out, dir)) = same_as_interpreter("dotdot", &src, &attack_world()) else {
        return;
    };
    assert!(out.stdout.contains("leads outside"), "{}", out.stdout);
    assert!(!out.stdout.contains("PRIVATE"), "{}", out.stdout);
    assert!(out.stdout.ends_with("fine\n"), "{}", out.stdout);
    assert_eq!(
        std::fs::read_to_string(dir.join("real/private.txt")).expect("kept"),
        "PRIVATE"
    );
}

#[test]
fn a_symlink_through_the_capability_is_never_followed() {
    let src = program(
        r#"    let rd = read.restrict_to("/root/pub")
    let wr = write.restrict_to("/root/pub")
    for raw in ["file_link", "dir_link/inner.txt", "dir_link", "dangling", "real_dir/up", "outside_link"] {
        io.println(shown(rd.read_to_string(Path.from(raw))))?
        io.println(done(wr.write(Path.from(raw), "pwned")))?
        io.println(done(wr.append(Path.from(raw), "pwned")))?
        io.println(done(wr.remove_file(Path.from(raw))))?
        io.println(listed(rd.list_dir(Path.from(raw))))?
        io.println(done(wr.create_dir(Path.from(raw))))?
        match rd.exists(Path.from(raw)) {
            Ok(yes) => io.println(if yes { "yes" } else { "no" })?
            Err(e) => io.println(refused(e))?
        }
        io.println(shown(rd.restrict_to_file(Path.from(raw)).read_to_string()))?
    }
    io.println(done(wr.rename(Path.from("ok.txt"), Path.from("dir_link/stolen.txt"))))?
    io.println(done(wr.rename(Path.from("file_link"), Path.from("moved.txt"))))?
    io.println(done(wr.remove_dir(Path.from("dir_link"))))?"#,
    );
    let Some((out, dir)) = same_as_interpreter("symlinks", &src, &attack_world()) else {
        return;
    };
    assert!(out.stdout.contains("symlink"), "{}", out.stdout);
    assert!(!out.stdout.contains("PRIVATE"), "{}", out.stdout);
    assert!(!out.stdout.contains("OUTSIDE"), "{}", out.stdout);
    let real = dir.join("real");
    for (file, text) in [
        ("private.txt", "PRIVATE"),
        ("private/inner.txt", "PRIVATE INNER"),
        ("pub/ok.txt", "fine"),
    ] {
        assert_eq!(std::fs::read_to_string(real.join(file)).expect(file), text);
    }
    assert!(!real.join("private/stolen.txt").exists());
    assert!(real.join("private").is_dir());
    assert_eq!(
        std::fs::read_to_string(dir.join("outside/secret.txt")).expect("kept"),
        "OUTSIDE"
    );
    assert!(real.join("pub/file_link").symlink_metadata().is_ok());
}

#[test]
fn a_root_that_is_a_symlink_is_refused() {
    let src = program(
        r#"    let linked = read.restrict_to("/root/pub/dir_link")
    io.println(shown(linked.read_to_string(Path.from("inner.txt"))))?
    let file = read.restrict_to_file("/root/pub/file_link")
    io.println(shown(file.read_to_string()))?"#,
    );
    let (out, dir) = match same_as_interpreter_wasm_only("rootlink", &src, &attack_world()) {
        Some(found) => found,
        None => return,
    };
    assert!(!out.stdout.contains("PRIVATE"), "{}", out.stdout);
    assert!(out.stdout.contains("REFUSED"), "{}", out.stdout);
    drop(dir);
}

/// [`same_as_interpreter`] without the comparison, for programs whose
/// words name the host's own directory.
fn same_as_interpreter_wasm_only(
    case: &str,
    src: &str,
    fixture: &Fixture,
) -> Option<(Outcome, Scratch)> {
    if !cfg!(unix) {
        eprintln!("symlinks are made on Unix only: skipping");
        return None;
    }
    let built = build(src);
    let dir = scratch(case);
    #[cfg(unix)]
    fixture.real(&dir.join("real"));
    let preopens = format!(
        "{{\"/root\":{}}}",
        json_str(&dir.join("real").display().to_string())
    );
    let Some(got) = node(&dir, &built.bytes, &preopens) else {
        eprintln!("node is not installed: skipping");
        return None;
    };
    assert_eq!(got.code, 0, "{case}: {got:?}");
    Some((got, dir))
}

#[test]
fn a_directory_the_host_did_not_pre_open_is_not_reachable() {
    let src = program(
        r#"    for root in ["/etc", "/root2", "/", "other", "../outside"] {
        let dir = read.restrict_to(root)
        io.println(shown(dir.read_to_string(Path.from("passwd"))))?
        io.println(listed(dir.list_dir(Path.from("."))))?
    }
    let held = read.restrict_to("/root")
    io.println(shown(held.read_to_string(Path.from("../outside/secret.txt"))))?"#,
    );
    let Some((out, _)) = same_as_interpreter_wasm_only("not_pre_opened", &src, &attack_world())
    else {
        return;
    };
    assert!(
        out.stdout.contains("cannot restrict to `/etc`"),
        "{}",
        out.stdout
    );
    assert!(!out.stdout.contains("OUTSIDE"), "{}", out.stdout);
    assert!(!out.stdout.contains("root:"), "{}", out.stdout);
    assert_eq!(out.stdout.matches("REFUSED").count(), 11, "{}", out.stdout);
}

#[test]
fn the_longest_pre_opened_directory_holds_a_path() {
    // Two pre-opens, one inside the other's name: `/data/a` is the second.
    let src = program(
        r#"    let rd = read.restrict_to("/data/a")
    io.println(shown(rd.read_to_string(Path.from("x.txt"))))?
    let up = read.restrict_to("/data")
    io.println(shown(up.read_to_string(Path.from("top.txt"))))?
    io.println(shown(up.read_to_string(Path.from("a/x.txt"))))?"#,
    );
    if !cfg!(unix) {
        eprintln!("symlinks are made on Unix only: skipping");
        return;
    }
    let built = build(&src);
    let dir = scratch("longest");
    std::fs::create_dir_all(dir.join("top")).expect("top");
    std::fs::create_dir_all(dir.join("inner")).expect("inner");
    std::fs::write(dir.join("top/top.txt"), "TOP").expect("top file");
    std::fs::write(dir.join("inner/x.txt"), "INNER").expect("inner file");
    let preopens = format!(
        "{{\"/data\":{},\"/data/a\":{}}}",
        json_str(&dir.join("top").display().to_string()),
        json_str(&dir.join("inner").display().to_string())
    );
    let Some(got) = node(&dir, &built.bytes, &preopens) else {
        eprintln!("node is not installed: skipping");
        return;
    };
    assert_eq!(got.stdout, "INNER\nTOP\nREFUSED: `a`: not found\n");
}
