// SPDX-License-Identifier: Apache-2.0
//! The run limits on the `wasm32` backend (ADR 0047, ADR 0021, ticket
//! #984): `--max-steps`, `--max-memory` and the call depth limit stop a
//! module at the same place, with the same report and exit code, as the
//! interpreter (`oska_run`) does for the same program and limits.
//!
//! Modules run on Node 22 (`node:wasi`); every test skips without it.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::Path;
use std::process::Command;

use oska_check::limits::Limits;
use oska_run::{FakeHost, RunOutcome};

fn check(src: &str) -> oska_check::program::Program {
    let report = oska_check::check_file("t.osk", src, oska_check::CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    report.program.expect("a checked program")
}

fn build(src: &str, limits: Limits) -> Vec<u8> {
    oska_native::build_wasm32_limited(&check(src), limits)
        .unwrap_or_else(|d| panic!("{}: {}", d.code, d.message))
        .bytes
}

#[derive(Debug)]
struct Ran {
    stderr: String,
    code: Option<i32>,
    trap: Option<String>,
    memory: u64,
}

/// What the interpreter does with `src` under `limits`: the panic that
/// stopped it as (code, message, span), and the exit code.
fn interpret(src: &str, limits: Limits) -> (Option<Report>, i32) {
    let mut host = FakeHost::new();
    let RunOutcome {
        panic, exit_code, ..
    } = oska_run::run_with_limits(src, &mut host, &["main.osk".to_string()], limits);
    (
        panic.map(|d| {
            (
                d.code.to_string(),
                d.message.clone(),
                d.span.start,
                d.span.end,
            )
        }),
        exit_code,
    )
}

type Report = (String, String, usize, usize);

/// The panic a module reported on standard error, as [`interpret`] gives it.
fn reported(ran: &Ran) -> Option<Report> {
    let d = oska_native::test_failure(ran.stderr.as_bytes())?;
    Some((
        d.code.to_string(),
        d.message.clone(),
        d.span.start,
        d.span.end,
    ))
}

/// Run `wasm` on Node, with `node_args` before the script (a deeper engine
/// stack), or `None` without Node.
fn node(case: &str, wasm: &[u8], node_args: &[&str]) -> Option<Ran> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("wasm_limits")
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
const wasi = new WASI({ version: 'preview1', args: ['main.osk'], env: {} });
const inst = new WebAssembly.Instance(new WebAssembly.Module(bytes), wasi.getImportObject());
const result = {};
try { result.code = wasi.start(inst); } catch (e) { result.trap = String(e); }
result.memory = inst.exports.memory.buffer.byteLength;
fs.writeFileSync(process.argv[3], JSON.stringify(result));
"#,
    )
    .expect("write the script");
    let result = dir.join("result.json");
    let _ = std::fs::remove_file(&result);
    // Without Node every test skips (a missing `sh -c exec node` would
    // exit 127 and leave no result).
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node is not installed: skipping");
        return None;
    }
    // A larger engine stack needs a larger process stack under it.
    let out = Command::new("sh")
        .args([
            "-c",
            "if [ -n \"$OSKA_BIG_STACK\" ]; then ulimit -s unlimited 2>/dev/null || ulimit -s \"$(ulimit -H -s)\"; fi; exec node \"$@\"",
            "sh",
        ])
        .env("OSKA_BIG_STACK", if node_args.is_empty() { "" } else { "1" })
        .arg("--no-warnings")
        .args(node_args)
        .arg(&script)
        .arg(&module)
        .arg(&result)
        .output();
    let out = match out {
        Ok(out) => out,
        Err(_) => {
            eprintln!("node is not installed: skipping");
            return None;
        }
    };
    let json = std::fs::read_to_string(&result).unwrap_or_else(|_| {
        panic!(
            "node wrote no result: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    let field = |name: &str| -> Option<String> {
        let at = json.find(&format!("\"{name}\":"))? + name.len() + 3;
        let rest = &json[at..];
        let end = rest.find([',', '}']).unwrap_or(rest.len());
        Some(rest[..end].trim_matches('"').to_string())
    };
    Some(Ran {
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: field("code").and_then(|c| c.parse().ok()),
        trap: field("trap"),
        memory: field("memory").and_then(|m| m.parse().ok()).unwrap_or(0),
    })
}

/// Build `src` under `limits`, run it on Node and on the interpreter, and
/// require the same report and exit code. Returns the wasm run.
fn same_as_interpreter(case: &str, src: &str, limits: Limits, node_args: &[&str]) -> Option<Ran> {
    let wasm = build(src, limits);
    let ran = node(case, &wasm, node_args)?;
    let (want, code) = interpret(src, limits);
    assert_eq!(ran.trap, None, "{ran:?}");
    assert_eq!(ran.code, Some(code), "{ran:?}");
    if limits.max_memory.is_some() && limits.max_steps.is_none() {
        // Where the memory is counted differs between the backends (the
        // interpreter at the value, `std.rt` at its allocator), as on
        // native: the code and the message are the report.
        let drop_span = |r: Option<Report>| r.map(|(c, m, _, _)| (c, m));
        assert_eq!(drop_span(reported(&ran)), drop_span(want), "{ran:?}");
    } else {
        assert_eq!(reported(&ran), want, "{ran:?}");
    }
    Some(ran)
}

fn steps(n: u64) -> Limits {
    Limits {
        max_steps: Some(n),
        ..Limits::NONE
    }
}

fn memory(n: u64) -> Limits {
    Limits {
        max_memory: Some(n),
        ..Limits::NONE
    }
}

// ---- Steps ----------------------------------------------------------------------

#[test]
fn a_loop_without_end_stops_at_the_step_limit_as_the_interpreter_does() {
    let src = "fn main() {\n    var i = 0\n    while true {\n        i = i + 1\n    }\n}\n";
    let Some(ran) = same_as_interpreter("loop", src, steps(1000), &[]) else {
        return;
    };
    assert_eq!(ran.code, Some(101));
    assert!(ran.stderr.contains("P0038"), "{}", ran.stderr);
}

#[test]
fn calls_count_as_steps_and_stop_at_the_same_step() {
    let src = "fn f(n: Int) -> Int {\n    n + 1\n}\n\nfn main() {\n    var i = 0\n    var x = 0\n    while i < 100 {\n        x = f(x)\n        i = i + 1\n    }\n}\n";
    // 100 iterations take 200 steps (a call and a back-edge each): every
    // limit around the boundary must stop where the interpreter stops.
    for limit in [1, 2, 3, 99, 100, 199, 200, 201, 500] {
        if same_as_interpreter("calls", src, steps(limit), &[]).is_none() {
            return;
        }
    }
}

#[test]
fn a_program_under_its_step_limit_runs_to_the_end() {
    let src = "fn main() {\n    var i = 0\n    while i < 10 {\n        i = i + 1\n    }\n}\n";
    let Some(ran) = same_as_interpreter("under", src, steps(1_000_000), &[]) else {
        return;
    };
    assert_eq!(ran.code, Some(0));
}

// ---- Memory ---------------------------------------------------------------------

const ALLOCATES: &str = "fn main() {\n    var xs: List<String> = List.new()\n    var i = 0\n    while true {\n        xs.push(\"item-{i}\")\n        i = i + 1\n    }\n}\n";

#[test]
fn a_program_that_allocates_without_bound_stops_at_the_memory_limit() {
    let Some(ran) = same_as_interpreter("attack", ALLOCATES, memory(1 << 20), &[]) else {
        return;
    };
    assert_eq!(ran.code, Some(101));
    assert!(ran.stderr.contains("P0040"), "{}", ran.stderr);
    // Linear memory stopped near the limit: the limit plus a fixed slack
    // for what is not counted against it (the runtime's call-stack records,
    // 8 pages = 512 KiB, the program's data and stack, and the growth step).
    assert!(ran.memory <= (1 << 20) + (1 << 20), "{ran:?}");
}

#[test]
fn without_the_memory_limit_the_same_allocation_goes_on_past_it() {
    // The attack test's control: the same loop, bounded only by a count,
    // takes far more than the limit and exits normally, so the limit is
    // what stops the unbounded one.
    let src = "fn main() {\n    var xs: List<String> = List.new()\n    var i = 0\n    while i < 200000 {\n        xs.push(\"item-{i}\")\n        i = i + 1\n    }\n}\n";
    let wasm = build(src, Limits::NONE);
    let Some(ran) = node("control", &wasm, &[]) else {
        return;
    };
    assert_eq!(ran.code, Some(0), "{ran:?}");
    assert!(ran.memory > 2 << 20, "{ran:?}");
}

#[test]
fn a_program_under_its_memory_limit_runs_to_the_end() {
    let src = "fn main() {\n    var xs: List<Int> = List.new()\n    var i = 0\n    while i < 10 {\n        xs.push(i)\n        i = i + 1\n    }\n}\n";
    let Some(ran) = same_as_interpreter("memunder", src, memory(1 << 20), &[]) else {
        return;
    };
    assert_eq!(ran.code, Some(0));
}

// ---- Budget ---------------------------------------------------------------------

#[test]
fn steps_and_memory_together_stop_at_whichever_comes_first() {
    let limits = Limits {
        max_steps: Some(100),
        max_memory: Some(1 << 20),
        ..Limits::NONE
    };
    let Some(ran) = same_as_interpreter("both", ALLOCATES, limits, &[]) else {
        return;
    };
    assert!(ran.stderr.contains("P0038"), "{}", ran.stderr);
}

// ---- Depth ----------------------------------------------------------------------

#[test]
fn deep_recursion_reports_p0021_as_the_interpreter_does() {
    let src = "fn down(n: Int) -> Int {\n    if n == 0 { 0 } else { 1 + down(n - 1) }\n}\n\nfn main() {\n    let a = down(1000)\n    let b = down(1000000)\n}\n";
    let wasm = build(src, Limits::NONE);
    // The module's own depth limit needs an engine stack that holds it.
    let Some(ran) = node("deep", &wasm, &["--stack-size=40000"]) else {
        return;
    };
    if ran
        .trap
        .as_deref()
        .is_some_and(|t| t.contains("call stack"))
    {
        // The engine's own stack ran out first, so P0021 was not tested.
        // Only a host that cannot give the stack may say so.
        assert!(
            std::env::var_os("OSKA_WASM_ALLOW_SHALLOW_STACK").is_some_and(|v| v == "1"),
            "the host allows no engine stack that deep (set OSKA_WASM_ALLOW_SHALLOW_STACK=1 to skip): {ran:?}"
        );
        eprintln!("the host allows no engine stack that deep: skipping");
        return;
    }
    let (want, code) = interpret(src, Limits::NONE);
    assert_eq!(ran.code, Some(code), "{ran:?}");
    assert_eq!(reported(&ran), want, "{ran:?}");
    assert!(ran.stderr.contains("P0021"), "{}", ran.stderr);
}
