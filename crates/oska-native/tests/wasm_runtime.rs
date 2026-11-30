// SPDX-License-Identifier: Apache-2.0
//! The runtime of the `wasm32` backend (ADR 0047, ticket #978): linear
//! memory with the program's data placed in it, `std.rt`'s allocator on
//! `memory.grow`, the depth global, frame records and the panic path, and
//! the real `_main` with exit codes through `proc_exit`.
//!
//! Node 22 (`node:wasi`) runs the modules and every test skips without it;
//! the pinned Wasmtime column is ticket #982's. Programs here print
//! nothing (printing is `tests/wasm_wasi.rs`'s): each checks
//! its own results with `assert_eq`, so a wrong value is a panic, and the
//! test reads the exit code, the panic report on standard error and the
//! size of the module's memory. Every program that is run also runs under
//! `oskac run --interpret` by hand when a test is written, and its
//! expected values are the interpreter's.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::Path;
use std::process::Command;

use oska_check::limits::Limits;
use oska_native::Wasm32;

fn check(src: &str) -> oska_check::program::Program {
    let report = oska_check::check_file("t.osk", src, oska_check::CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    report.program.expect("a checked program")
}

fn build(src: &str) -> Wasm32 {
    oska_native::build_wasm32(&check(src)).unwrap_or_else(|d| panic!("{}: {}", d.code, d.message))
}

fn build_limited(src: &str, limits: Limits) -> Wasm32 {
    oska_native::build_wasm32_limited(&check(src), limits)
        .unwrap_or_else(|d| panic!("{}: {}", d.code, d.message))
}

/// How a module ended on the engine.
#[derive(Debug)]
struct Ran {
    /// The exit code, or `None` when the engine trapped.
    code: Option<i32>,
    trap: Option<String>,
    stderr: String,
    /// The bytes of linear memory when it ended.
    memory: u64,
}

/// Run `wasm` as a WASI program on Node, or `None` without Node.
/// `node_args` go before the script (`--stack-size=...`).
fn run_with(case: &str, wasm: &[u8], node_args: &[&str]) -> Option<Ran> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("wasm_runtime")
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
if (!WebAssembly.validate(bytes)) { fs.writeFileSync(process.argv[3], JSON.stringify({ trap: 'invalid' })); process.exit(0); }
const wasi = new WASI({ version: 'preview1', args: [], env: {} });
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
        .output()
        .ok()?;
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
        code: field("code").and_then(|c| c.parse().ok()),
        trap: field("trap"),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        memory: field("memory").and_then(|m| m.parse().ok()).unwrap_or(0),
    })
}

fn run(case: &str, wasm: &[u8]) -> Option<Ran> {
    let ran = run_with(case, wasm, &[]);
    if ran.is_none() {
        eprintln!("node is not installed: skipping");
    }
    ran
}

/// A check a program makes of its own results, since only a test block may
/// assert: a wrong value ends `main` with `Err`, which exits with 1 and
/// names it on standard error.
const EXPECT: &str = "fn expect(ok: Bool, what: String) -> Result<(), String> {\n    if ok { Ok(()) } else { Err(what) }\n}\n\n";

fn ran_ok(case: &str, src: &str) {
    let built = build(&format!("{EXPECT}{src}"));
    if let Some(ran) = run(case, &built.bytes) {
        assert_eq!(ran.trap, None, "{case}: {ran:?}");
        assert_eq!(ran.code, Some(0), "{case}: {ran:?}");
        assert_eq!(ran.stderr, "", "{case}");
    }
}

// ---- Results equal the interpreter's -------------------------------------------

#[test]
fn recursion_arithmetic_and_text_give_the_interpreters_results() {
    ran_ok(
        "values",
        r#"fn fib(n: Int) -> Int {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn main() -> Result<(), String> {
    expect(fib(20) == 6765, "fib")?
    let name = "wasm"
    let f = fib(10)
    let s = "{name}-{f}"
    expect(s == "wasm-55", "text")?
    expect(s.len() == 7, "len")?
    expect("a,b,c".split(",").len() == 3, "split")?
    expect(s.to_uppercase() == "WASM-55", "upper")?
    Ok(())
}
"#,
    );
}

#[test]
fn lists_structs_enums_and_matches_give_the_interpreters_results() {
    ran_ok(
        "data",
        r#"struct Point { x: Int, y: Int }

enum Shape {
    Circle { radius: Int },
    Rect(Point),
}

fn area(s: Shape) -> Int {
    match s {
        Shape.Circle(radius: r) => 3 * r * r
        Shape.Rect(p) => p.x * p.y
    }
}

struct Counter { count: Int }

impl Counter {
    fn tick(var self) {
        self.count = self.count + 1
    }
}

fn main() -> Result<(), String> {
    var xs: List<Int> = List.new()
    xs.push(1)
    xs.push(2)
    xs.push(3)
    xs.push(4)
    xs.push(5)
    var total = 0
    for x in xs {
        total = total + x
    }
    expect(total == 15, "sum")?
    expect(xs.len() == 5, "len")?
    let shapes = [Shape.Circle(radius: 2), Shape.Rect(Point(x: 3, y: 4))]
    expect(area(shapes.at(0)) == 12, "circle")?
    expect(area(shapes.at(1)) == 12, "rect")?
    let moved = xs
    xs.push(6)
    expect(moved.len() == 5, "copy on write")?
    expect(xs.len() == 6, "pushed")?
    var c = Counter(count: 0)
    c.tick()
    c.tick()
    expect(c.count == 2, "mutating method")?
    Ok(())
}
"#,
    );
}

#[test]
fn a_main_that_returns_an_error_exits_with_one_and_reports_it_on_stderr() {
    let built = build("fn main() -> Result<(), String> {\n    Err(\"boom\")\n}\n");
    if let Some(ran) = run("main_err", &built.bytes) {
        assert_eq!(ran.code, Some(1), "{ran:?}");
        assert_eq!(ran.stderr, "boom\n");
    }
}

#[test]
fn a_main_that_returns_ok_exits_with_zero() {
    ran_ok(
        "main_ok",
        "fn main() -> Result<(), String> {\n    Ok(())\n}\n",
    );
}

#[test]
fn imports_list_only_what_the_runtime_calls() {
    let built = build("fn main() -> Result<(), String> {\n    Err(\"x\")\n}\n");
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

// ---- Panics ---------------------------------------------------------------------

const OVERFLOW: &str = r#"fn grow(x: Int) -> Int {
    x + 1
}

fn main() {
    let big = 9223372036854775807
    let y = grow(big)
}
"#;

#[test]
fn a_panic_exits_with_101_and_the_shared_report_on_stderr() {
    let built = build(OVERFLOW);
    let Some(ran) = run("panic", &built.bytes) else {
        return;
    };
    assert_eq!(ran.code, Some(101), "{ran:?}");
    // The report `oskac` reads back and prints as the JSON panic.
    let diagnostic =
        oska_native::test_failure(ran.stderr.as_bytes()).expect("a report in the shared shape");
    assert_eq!(diagnostic.code, "P0001");
    // Word for word the interpreter's report for the same program
    // (`oskac run --interpret --format=json`).
    assert_eq!(
        diagnostic.message,
        "`9223372036854775807 + 1` overflows `Int`, which ranges from -9223372036854775808 to 9223372036854775807"
    );
    assert_eq!((diagnostic.span.start, diagnostic.span.end), (29, 34));
    let frames = diagnostic.frames.expect("the call stack");
    let names: Vec<_> = frames.frames.iter().map(|f| f.function.as_str()).collect();
    assert_eq!(names, ["grow", "main"]);
}

#[test]
fn a_division_by_zero_panics_with_p0004() {
    let built = build("fn main() {\n    let zero = 0\n    let n = 10 / zero\n}\n");
    let Some(ran) = run("div", &built.bytes) else {
        return;
    };
    assert_eq!(ran.code, Some(101), "{ran:?}");
    let diagnostic = oska_native::test_failure(ran.stderr.as_bytes()).expect("a report");
    assert_eq!(diagnostic.code, "P0004");
}

#[test]
fn an_index_out_of_bounds_panics_with_p0002() {
    let built =
        build("fn main() {\n    let xs = [1, 2, 3]\n    let i = 7\n    let x = xs.at(i)\n}\n");
    let Some(ran) = run("index", &built.bytes) else {
        return;
    };
    assert_eq!(ran.code, Some(101), "{ran:?}");
    let diagnostic = oska_native::test_failure(ran.stderr.as_bytes()).expect("a report");
    assert_eq!(diagnostic.code, "P0002");
}

// ---- Memory ---------------------------------------------------------------------

/// A program that makes and drops `n` texts, lists and structs.
fn churn(n: u32) -> String {
    format!(
        r#"struct Node {{ id: Int, label: String }}

fn work(i: Int) -> Int {{
    let text = "item-{{i}}"
    var xs: List<Int> = List.new()
    xs.push(i)
    xs.push(i + 1)
    let node = Node(id: i, label: text)
    node.label.len() + xs.len() + node.id - i
}}

fn main() -> Result<(), String> {{
    var total = 0
    var i = 0
    while i < {n} {{
        total = total + work(i)
        i = i + 1
    }}
    expect(total > 0, "total")
}}
"#
    )
}

#[test]
fn many_allocations_and_frees_leak_nothing() {
    // The memory a run ends with does not depend on how long it ran: the
    // freed blocks go back to `std.rt`'s free lists and are reused.
    let few = build(&format!("{EXPECT}{}", churn(1_000)));
    let many = build(&format!("{EXPECT}{}", churn(100_000)));
    let (Some(few), Some(many)) = (run("churn_few", &few.bytes), run("churn_many", &many.bytes))
    else {
        return;
    };
    assert_eq!(
        (few.code, many.code),
        (Some(0), Some(0)),
        "{few:?} {many:?}"
    );
    assert_eq!(few.memory, many.memory);
}

#[test]
fn a_leak_would_show_in_the_counting_test() {
    // The counting test can tell: a program that keeps what it makes holds
    // more memory the longer it runs.
    let program = |n: u32| {
        format!(
            "{EXPECT}fn main() -> Result<(), String> {{\n    var xs: List<String> = List.new()\n    var i = 0\n    while i < {n} {{\n        xs.push(\"item-{{i}}\")\n        i = i + 1\n    }}\n    expect(xs.len() == {n}, \"len\")\n}}\n"
        )
    };
    let few = build(&program(1_000));
    let many = build(&program(100_000));
    let (Some(few), Some(many)) = (run("keep_few", &few.bytes), run("keep_many", &many.bytes))
    else {
        return;
    };
    assert_eq!(
        (few.code, many.code),
        (Some(0), Some(0)),
        "{few:?} {many:?}"
    );
    assert!(many.memory > few.memory, "{few:?} {many:?}");
}

#[test]
fn the_memory_limit_stops_growth_and_reports_as_on_other_targets() {
    let src = "fn main() {\n    var xs: List<String> = List.new()\n    var i = 0\n    while i < 10000000 {\n        xs.push(\"item-{i}\")\n        i = i + 1\n    }\n}\n";
    let limits = Limits {
        max_memory: Some(1 << 20),
        ..Limits::NONE
    };
    let built = build_limited(src, limits);
    let Some(ran) = run("limit", &built.bytes) else {
        return;
    };
    assert_eq!(ran.code, Some(101), "{ran:?}");
    let diagnostic = oska_native::test_failure(ran.stderr.as_bytes()).expect("a report");
    assert_eq!(diagnostic.code, "P0040", "{diagnostic:?}");
    // And the module's memory stayed near the limit.
    assert!(ran.memory < 64 << 20, "{ran:?}");
}

// ---- Calls ----------------------------------------------------------------------

#[test]
fn calls_through_function_values_and_closures_work() {
    ran_ok(
        "closures",
        r#"fn apply(f: fn(Int) -> Int, x: Int) -> Int {
    f(x)
}

fn double(x: Int) -> Int {
    x * 2
}

fn main() -> Result<(), String> {
    let k = 10
    expect(apply(double, 21) == 42, "named")?
    expect(apply(|x| x + k, 5) == 15, "closure")?
    let xs = [3, 1, 2].map(|x| x * x)
    expect(xs.at(0) + xs.at(1) + xs.at(2) == 14, "map")?
    Ok(())
}
"#,
    );
}

#[test]
fn floats_give_the_interpreters_results() {
    ran_ok(
        "floats",
        r#"fn main() -> Result<(), String> {
    let a = 1.5
    let b = 2.25
    expect(a + b == 3.75, "add")?
    expect(a < b, "less")?
    expect(b.sqrt() == 1.5, "sqrt")?
    expect(a * b / b == a, "mul div")?
    Ok(())
}
"#,
    );
}

#[test]
fn deep_recursion_panics_with_p0021_instead_of_trapping() {
    let built = build(
        "fn down(n: Int) -> Int {\n    if n == 0 { 0 } else { 1 + down(n - 1) }\n}\n\nfn main() {\n    let a = down(1000)\n    let b = down(1000000)\n}\n",
    );
    // A deeper engine stack than Node's default holds the module's own
    // 50,000 nested calls.
    let Some(ran) = run_with("deep", &built.bytes, &["--stack-size=40000"]) else {
        eprintln!("node is not installed: skipping");
        return;
    };
    if ran
        .trap
        .as_deref()
        .is_some_and(|t| t.contains("call stack"))
    {
        eprintln!("the host allows no engine stack that deep: skipping");
        return;
    }
    assert_eq!(ran.code, Some(101), "{ran:?}");
    let diagnostic = oska_native::test_failure(ran.stderr.as_bytes()).expect("a report");
    assert_eq!(diagnostic.code, "P0021", "{diagnostic:?}");
}

// ---- Refusals -------------------------------------------------------------------

#[test]
fn a_program_that_prints_builds_now_that_the_stream_calls_exist() {
    build(
        "fn main(io: Stdout) -> Result<(), IoError> {\n    let n = 1 + 2\n    io.println(\"{n}\")\n}\n",
    );
}

#[test]
fn a_program_that_needs_files_builds_with_the_wasi_path_calls() {
    // Files are #980's: the calls are WASI's, and `crates/oska-native/tests/wasm_files.rs`
    // runs them.
    let built = build(
        "fn main(fs: FsRead) -> Result<(), IoError> {\n    let dir = fs.restrict_to(\"root\")\n    let text = dir.read_to_string(Path.new(\"a.txt\"))?\n    Ok(())\n}\n",
    );
    assert!(built
        .imports
        .contains(&"wasi_snapshot_preview1.path_open".to_string()));
}
