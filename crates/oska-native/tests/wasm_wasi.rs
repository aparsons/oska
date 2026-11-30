// SPDX-License-Identifier: Apache-2.0
//! The WASI 0.1 calls of the `wasm32` backend (ADR 0047, ticket #979):
//! standard streams, arguments, the environment, the clock and random
//! bytes, through `std.rt`'s own `println`, `read_line`, `Args`, `Env`,
//! `Clock` and `Random`, with no call made outside the runtime module.
//!
//! Each program is built to a module, run on Node 22 (`node:wasi`; every
//! test skips without it, and the pinned Wasmtime column is ticket
//! #982's), and compared with what `oska_run`, the interpreter `oskac run
//! --interpret` is, prints for the same program, arguments, environment
//! and standard input.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use oska_native::Wasm32;
use oska_run::{FakeHost, RunOutcome};

fn check(src: &str) -> oska_check::program::Program {
    let report = oska_check::check_file("t.osk", src, oska_check::CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    report.program.expect("a checked program")
}

fn build(src: &str) -> Wasm32 {
    oska_native::build_wasm32(&check(src)).unwrap_or_else(|d| panic!("{}: {}", d.code, d.message))
}

/// A program's world: what it is given and what it prints.
#[derive(Default, Clone)]
struct World {
    args: Vec<&'static str>,
    env: Vec<(&'static str, &'static str)>,
    stdin: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    stdout: String,
    stderr: String,
    code: i32,
}

/// What the interpreter does with `src` in `world`.
fn interpret(src: &str, world: &World) -> Outcome {
    let mut host = FakeHost::new().with_stdin(world.stdin);
    for (name, value) in &world.env {
        host = host.with_env(name, value);
    }
    let mut args = vec!["main.osk".to_string()];
    args.extend(world.args.iter().map(|a| a.to_string()));
    let RunOutcome {
        stdout,
        stderr,
        exit_code,
        ..
    } = oska_run::run(src, &mut host, &args);
    Outcome {
        stdout,
        stderr,
        code: exit_code,
    }
}

/// What Node does with `wasm` as a WASI program in `world`, or `None`
/// without Node.
fn node(case: &str, wasm: &[u8], world: &World) -> Option<Outcome> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("wasm_wasi")
        .join(case);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let module = dir.join("m.wasm");
    std::fs::write(&module, wasm).expect("write the module");
    let script = dir.join("run.cjs");
    std::fs::write(
        &script,
        r#"const fs = require('node:fs');
const { WASI } = require('node:wasi');
const bytes = fs.readFileSync(process.argv[2]);
if (!WebAssembly.validate(bytes)) { console.error('invalid module'); process.exit(97); }
const config = JSON.parse(process.argv[3]);
const wasi = new WASI({ version: 'preview1', args: config.args, env: config.env });
const inst = new WebAssembly.Instance(new WebAssembly.Module(bytes), wasi.getImportObject());
process.exitCode = wasi.start(inst);
"#,
    )
    .expect("write the script");
    let mut args = vec!["main.osk".to_string()];
    args.extend(world.args.iter().map(|a| a.to_string()));
    let env: Vec<String> = world.env.iter().map(|(n, v)| format!("{n}={v}")).collect();
    let json = |items: &[String]| {
        let quoted: Vec<String> = items
            .iter()
            .map(|s| {
                let mut out = String::from("\"");
                for c in s.chars() {
                    match c {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        c => out.push(c),
                    }
                }
                out.push('"');
                out
            })
            .collect();
        format!("[{}]", quoted.join(","))
    };
    // `env` is an object in `node:wasi`.
    let env_object = {
        let pairs: Vec<String> = world
            .env
            .iter()
            .map(|(n, v)| format!("\"{n}\":\"{v}\""))
            .collect();
        format!("{{{}}}", pairs.join(","))
    };
    let _ = env;
    let config = format!("{{\"args\":{},\"env\":{env_object}}}", json(&args));
    let mut child = Command::new("node")
        .arg("--no-warnings")
        .arg(&script)
        .arg(&module)
        .arg(config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    // Standard input is written beside the reads of the output, or a
    // program that echoes a long input fills the pipe and both wait.
    let mut pipe = child.stdin.take().expect("a stdin pipe");
    let input = world.stdin.as_bytes().to_vec();
    let writer = std::thread::spawn(move || {
        let _ = pipe.write_all(&input);
    });
    let out = child.wait_with_output().expect("node ends");
    writer.join().expect("the writer ends");
    Some(Outcome {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code().unwrap_or(-1),
    })
}

/// The program's module gives the interpreter's output and exit code.
fn same_as_interpreter(case: &str, src: &str, world: &World) -> Outcome {
    let built = build(src);
    let expected = interpret(src, world);
    if let Some(got) = node(case, &built.bytes, world) {
        assert_eq!(got, expected, "{case}");
    } else {
        eprintln!("node is not installed: skipping");
    }
    expected
}

// ---- Standard streams -----------------------------------------------------------

#[test]
fn println_writes_standard_output_and_standard_error_in_order() {
    let src = r#"fn main(out: Stdout, err: Stderr) -> Result<(), IoError> {
    out.println("a")?
    err.println("b")?
    let n = 40 + 2
    out.println("c {n}")
}
"#;
    let expected = same_as_interpreter("streams", src, &World::default());
    assert_eq!(expected.stdout, "a\nc 42\n");
    assert_eq!(expected.stderr, "b\n");
}

const ECHO: &str = r#"fn main(io: Stdout, input: Stdin) {
    var n = 0
    var more = true
    while more {
        match input.read_line() {
            Ok(Some(line)) => {
                n = n + 1
                let _ = io.println(line)
            }
            Ok(None) => {
                more = false
            }
            Err(e) => {
                more = false
                let _ = io.println("error")
            }
        }
    }
    let _ = io.println("{n} lines")
}
"#;

#[test]
fn stdin_lines_are_read_as_the_interpreter_reads_them() {
    for (case, stdin) in [
        ("stdin_plain", "one\ntwo\nthree\n"),
        ("stdin_no_final_newline", "one\ntwo"),
        ("stdin_empty", ""),
        ("stdin_blank_lines", "\n\na\n\n"),
        ("stdin_unicode", "héllo\n日本語\n😀\n"),
    ] {
        let world = World {
            stdin,
            ..World::default()
        };
        let expected = same_as_interpreter(case, ECHO, &world);
        assert_eq!(expected.code, 0, "{case}");
    }
}

#[test]
fn a_long_input_and_many_lines_are_read_in_full() {
    let long = "z".repeat(150_000);
    let long: &'static str = Box::leak(format!("{long}\nshort\n{long}").into_boxed_str());
    let many: &'static str = Box::leak(
        (0..5_000)
            .map(|i| format!("row {i}\n"))
            .collect::<String>()
            .into_boxed_str(),
    );
    for (case, stdin) in [("stdin_long", long), ("stdin_many", many)] {
        let world = World {
            stdin,
            ..World::default()
        };
        let expected = same_as_interpreter(case, ECHO, &world);
        assert!(expected.stdout.ends_with(" lines\n"), "{case}");
    }
}

#[test]
fn a_write_to_a_stream_that_works_returns_ok_and_lists_fd_write() {
    // A failed `fd_write` is not tested: Node gives the module its
    // descriptors and no engine here closes one under it. The failure
    // path is `std.rt`'s, shared with every target (`write_all`), and
    // its words are the `wasm32` table's (`std_rt_errors.rs`).
    let src = r#"fn main(out: Stdout, err: Stderr) -> Result<(), IoError> {
    out.println("x")?
    err.println("after")
}
"#;
    let built = build(src);
    assert!(built
        .imports
        .contains(&"wasi_snapshot_preview1.fd_write".to_string()));
    let expected = same_as_interpreter("write_ok", src, &World::default());
    assert_eq!(expected.code, 0);
}

// ---- Arguments and environment --------------------------------------------------

const SHOW_ARGS: &str = r#"fn main(io: Stdout, args: Args) {
    var i = 1
    var more = true
    while more {
        match args.get(i) {
            Some(arg) => {
                let _ = io.println("[{i}] ")
                let _ = io.println(arg)
                i = i + 1
            }
            None => {
                more = false
            }
        }
    }
    let _ = io.println("end at {i}")
    match args.get(0) {
        Some(_) => {
            let _ = io.println("program path present")
        }
        None => {
            let _ = io.println("no program path")
        }
    }
    match args.get(-1) {
        Some(_) => {
            let _ = io.println("negative index found")
        }
        None => {
            let _ = io.println("negative index missing")
        }
    }
}
"#;

#[test]
fn arguments_after_the_program_path_arrive_unchanged() {
    for (case, args) in [
        ("args_none", vec![]),
        (
            "args_some",
            vec!["a", "b c", "", "--flag=1", "-x", "日本語", "--"],
        ),
    ] {
        let world = World {
            args,
            ..World::default()
        };
        let expected = same_as_interpreter(case, SHOW_ARGS, &world);
        assert!(expected.stdout.contains("program path present"), "{case}");
    }
}

#[test]
fn environment_variables_are_read_only_when_the_program_asks() {
    let src = r#"fn show(io: Stdout, env: Env, name: String) {
    match env.get(name) {
        Some(value) => {
            let _ = io.println("{name} is set to:")
            let _ = io.println(value)
        }
        None => {
            let _ = io.println("{name} is not set")
        }
    }
}

fn main(io: Stdout, env: Env) {
    show(io, env, "GREETING")
    show(io, env, "EMPTY")
    show(io, env, "GREET")
    show(io, env, "GREETINGS")
    show(io, env, "MISSING")
    show(io, env, "")
    show(io, env, "A=B")
    show(io, env, "WITH_EQUALS")
    show(io, env, "UNICODE")
}
"#;
    let world = World {
        env: vec![
            ("GREETING", "hello world"),
            ("EMPTY", ""),
            ("GREETINGS", "plural"),
            ("WITH_EQUALS", "a=b=c"),
            ("UNICODE", "日本語 é"),
            ("UNUSED_SECRET_TOKEN", "do not read me"),
        ],
        ..World::default()
    };
    let expected = same_as_interpreter("env", src, &world);
    assert!(expected
        .stdout
        .contains("GREETING is set to:\nhello world\n"));
    assert!(expected.stdout.contains("GREET is not set"));
    assert!(!expected.stdout.contains("do not read me"));
}

// ---- Clock and random bytes -----------------------------------------------------

#[test]
fn the_clock_tells_the_time_and_does_not_run_backwards() {
    let src = r#"fn main(io: Stdout, clock: Clock) {
    let a = clock.now_millis()
    let b = clock.now_millis()
    let _ = io.println(if a > 1600000000000 { "after 2020" } else { "too early" })
    let _ = io.println(if a < 4000000000000 { "before 2096" } else { "too late" })
    let _ = io.println(if b >= a { "monotone" } else { "backwards" })
}
"#;
    let built = build(src);
    let Some(got) = node("clock", &built.bytes, &World::default()) else {
        eprintln!("node is not installed: skipping");
        return;
    };
    assert_eq!(got.stdout, "after 2020\nbefore 2096\nmonotone\n");
    assert_eq!((got.stderr.as_str(), got.code), ("", 0));
}

#[test]
fn random_draws_are_in_range_and_vary() {
    let src = r#"fn main(io: Stdout, random: Random) {
    let first = random.next_int()
    var in_range = true
    var different = 0
    var i = 0
    while i < 200 {
        let n = random.next_int()
        if n < 0 {
            in_range = false
        }
        if n != first {
            different = different + 1
        }
        i = i + 1
    }
    let _ = io.println(if in_range { "in range" } else { "negative" })
    let _ = io.println(if different > 190 { "varied" } else { "constant" })
}
"#;
    let built = build(src);
    let Some(got) = node("random", &built.bytes, &World::default()) else {
        eprintln!("node is not installed: skipping");
        return;
    };
    assert_eq!(got.stdout, "in range\nvaried\n");
    assert_eq!((got.stderr.as_str(), got.code), ("", 0));
}

#[test]
fn each_run_is_seeded_by_the_engines_random_bytes() {
    let src = "fn main(io: Stdout, random: Random) {\n    let n = random.next_int()\n    let _ = io.println(\"{n}\")\n}\n";
    let built = build(src);
    let draws: Vec<Option<Outcome>> = (0..4)
        .map(|i| node(&format!("seed{i}"), &built.bytes, &World::default()))
        .collect();
    if draws[0].is_none() {
        eprintln!("node is not installed: skipping");
        return;
    }
    let texts: Vec<String> = draws.into_iter().map(|o| o.expect("ran").stdout).collect();
    assert!(
        texts.iter().any(|t| *t != texts[0]),
        "four runs drew the same number: {texts:?}"
    );
}

// ---- Imports --------------------------------------------------------------------

#[test]
fn a_program_that_prints_imports_the_startup_calls_fd_write_and_proc_exit() {
    let built = build("fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hi\")\n}\n");
    assert_eq!(
        built.imports,
        [
            "wasi_snapshot_preview1.args_get",
            "wasi_snapshot_preview1.args_sizes_get",
            "wasi_snapshot_preview1.environ_get",
            "wasi_snapshot_preview1.environ_sizes_get",
            "wasi_snapshot_preview1.fd_write",
            "wasi_snapshot_preview1.proc_exit"
        ]
    );
}

#[test]
fn the_import_list_names_a_function_only_when_the_program_reaches_it() {
    let built = build(
        r#"fn main(io: Stdout, input: Stdin, clock: Clock, random: Random) -> Result<(), IoError> {
    let line = input.read_line()?
    let t = clock.now_millis()
    let r = random.next_int()
    io.println("{t} {r}")
}
"#,
    );
    let mut sorted = built.imports.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(built.imports, sorted, "sorted and listed once");
    for name in [
        "fd_read",
        "fd_write",
        "clock_time_get",
        "random_get",
        "proc_exit",
    ] {
        assert!(
            built
                .imports
                .contains(&format!("wasi_snapshot_preview1.{name}")),
            "{name} in {:?}",
            built.imports
        );
    }
}
