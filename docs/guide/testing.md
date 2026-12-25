# Testing with `oskac test`

Tests are top-level items in the same file as the code they test:

```oska tests
fn double(n: Int) -> Int {
    n * 2
}

test "double doubles" {
    t.assert_eq(double(21), 42)
}
```

`oskac test file.osk` checks the file, then runs every `test` block in source order and reports each as passed or failed. A test takes no parameters. Its name is a plain string with no `{...}` interpolation, and a test is never `pub`.

## The built-in value `t`

Inside a test, `t` holds deterministic stand-in capabilities, so a test needs no setup and sees the same world on every run:

| Value | What it is |
| --- | --- |
| `t.fs` | An empty in-memory `Fs`, with its working directory at `/`. Attenuate it like any `Fs`, for example `t.fs.restrict_to("/")` |
| `t.clock` | A `Clock` fixed at the Unix epoch: `now_millis()` is `0` |
| `t.random` | A `Random` with the same fixed seed in every test |
| `t.stdout` | A recording `Stdout`. `t.printed()` returns one entry per `println`, without its line break. |
| `t.budget` | A `Budget` of 100000 tokens and 100 calls, the same in every test. `t.budget.spent()` reads what the test spent, and `t.budget.limit(tokens, calls)` gives a smaller one to test what happens over budget. |
| `t.approver` | An `Approver` that answers from the test's script: `t.answer_approval(true)` or `t.answer_approval(false)` queues its next answer, and a question with no answer left is refused. `t.approvals_asked()` returns each question it was asked, an `ApprovalRequest` (from `std.approval`) with the `summary` and `details` the code gave. It answers from the script under `--integration` too. |

Each test gets a fresh `t` on a fresh in-memory host, so nothing one test does is visible to another.

The assertions are methods of `t`:

| Call | Fails with |
| --- | --- |
| `t.assert(cond)` | `P0010` when `cond` is `false` |
| `t.assert_eq(actual, expected)` | `P0011` when the values differ through `Eq` |
| `t.assert_ne(actual, other)` | `P0012` when the values are equal |
| `t.fail(message)` | `P0013`, always |
| `t.assert_snapshot(value)` | `P0014` when the value's stored snapshot is missing or differs (see [Snapshots](#snapshots)) |

A failed assertion is a **panic**. It stops that test only, and the other tests still run. A panic from a bug, such as division by zero (`P0004`), fails its test the same way.

## Testing code that needs capabilities

Because capabilities are ordinary values, a function that takes one can be tested by passing it a stand-in. No mocking framework is needed:

```oska tests
fn greet(out: Stdout, name: String) -> Result<(), IoError> {
    out.println("hello, {name}")
}

fn save(out: DirWrite, text: String) -> Result<(), IoError> {
    out.write(Path.new("note.txt"), text)
}

fn word_count(docs: DirRead, path: Path) -> Result<Int, IoError> {
    let text = docs.read_to_string(path)?
    Ok(text.split(" ").len())
}

test "greet prints a greeting" {
    let _ = greet(t.stdout, "Ada")
    let lines = t.printed()
    t.assert_eq(lines.len(), 1)
    t.assert_eq(lines.get(0), Some("hello, Ada"))
}

test "a saved note can be counted" {
    let saved = save(t.fs.restrict_to("/").write_only(), "one two three")
    t.assert(saved.is_ok())
    let counted = word_count(t.fs.restrict_to("/").read_only(), Path.new("note.txt"))
    t.assert_eq(counted, Ok(3))
}

test "a missing file is an error, not a panic" {
    let counted = word_count(t.fs.restrict_to("/").read_only(), Path.new("absent.txt"))
    t.assert(!counted.is_ok())
}

test "the clock is fixed" {
    t.assert_eq(t.clock.now_millis(), 0)
}
```

Notice that `greet` shows its authority in its signature: the test could only pass it a `Stdout`, and cannot give it anything else.

## Reading a report

Without `--format=json` there is one line per test, then the failures, then a summary.

```oska
fn double(n: Int) -> Int {
    n * 2
}

test "adds up" {
    t.assert_eq(double(2), 4)
}

test "gets it wrong" {
    t.assert_eq(double(2), 5)
}

#[integration]
test "reads the real clock" {
    t.assert(t.clock.now_millis() > 0)
}
```

```console cmd=test
test adds up ... ok
test gets it wrong ... FAILED
test reads the real clock ... skipped (#[integration]; run with --integration)

failures:
test gets it wrong: main.osk:10:5: error[P0011]: assertion failed: `actual == expected`: actual 4, expected 5 (bytes 117..142)
    at test "gets it wrong" (main.osk:10:5)

3 tests: 1 passed, 1 failed, 1 skipped
```

Each failure is named by its test and carries a stable code and the byte span of the failing call. Control characters in test names and messages are escaped, so a message cannot forge a line of the report.

With `--format=json` the report is one JSON object on stdout. `status` is `passed`, `failed`, or `skipped`, and `failure` is a diagnostic object or `null`. `duration_ms` is how long the test took, in whole milliseconds, so the slow test is easy to find. Natively it is the test's process from start to exit, process start included; with `--interpret` it is the test's run on a fresh interpreter. A skipped test has 0. Durations vary from run to run:

```console cmd=test json
{"tests":[{"name":"adds up","status":"passed","duration_ms":0,"failure":null},{"name":"gets it wrong","status":"failed","duration_ms":1,"failure":{"code":"P0011","message":"assertion failed: `actual == expected`: actual 4, expected 5","path":"main.osk","span":{"start":117,"end":142},"line":10,"column":5,"end_line":10,"end_column":30,"severity":"error","url":"https://oskalang.dev/codes/P0011","related":[],"suggestions":[],"frames":[{"function":"test \"gets it wrong\"","path":"main.osk","span":{"start":117,"end":142},"line":10,"column":5}],"frames_omitted":0}},{"name":"reads the real clock","status":"skipped","duration_ms":0,"failure":null}],"passed":1,"failed":1,"skipped":1,"diagnostics":[]}
```

If the file does not check, no test runs and the report has no tests and the checker's diagnostics in `diagnostics`.

### Exit codes

| Code | Meaning |
| --- | --- |
| `0` | No test failed. Skipped tests do not count. |
| `1` | A test failed, the checker refused the file, or `--filter` matched no test. |
| `2` | The file uses something that cannot run yet (`E0371`, `E0380`, or natively `E0390`). No test ran. |

## Running some of the tests

`--filter <substring>` runs only the tests whose names contain the substring, case-sensitive, so checking one fix costs one test. The tests it leaves out are neither run nor listed, and the summary says how many were filtered out. On the program above:

```console cmd=test filter=adds
test adds up ... ok

1 tests: 1 passed, 0 failed, 0 skipped, 2 filtered out
```

With `--format=json` the report has `"filtered"`, the number of tests left out, after `skipped`:

```console cmd=test json filter=adds
{"tests":[{"name":"adds up","status":"passed","duration_ms":0,"failure":null}],"passed":1,"failed":0,"skipped":0,"filtered":2,"diagnostics":[]}
```

A filter that matches no test is an error, with exit code 1, so a typo is never mistaken for a passing run:

```console cmd=test filter=Adds stream=stderr
error: no test name contains `Adds`; 3 tests filtered out
```

```sh
oskac test app.osk --filter "gets it"
```

## Snapshots

`t.assert_snapshot(value)` checks a value that is easier to review than to spell out in `assert_eq`. It renders the value as `dbg` does and compares it with a stored snapshot, one file per assertion:

```oska
pub fn evens(n: Int) -> List<Int> {
    var out: List<Int> = []
    for i in 0..n {
        out.push(i * 2)
    }
    out
}

test "shows evens" {
    t.assert_snapshot(evens(3))
}
```

The file is `snapshots/<test-file>/<test-name>.snap`: in a package, under the package's directory, with `<test-file>` the test's file under `src/` without `.osk` (`snapshots/lib/shows evens.snap` for a test in `src/lib.osk`); for a single file, beside it (`snapshots/app/shows evens.snap` for `app.osk`). A test that runs more than one snapshot assertion numbers them in run order, the order the assertions run in: `shows evens-1.snap`, `shows evens-2.snap`. For a straight-line test, run order is source order. An assertion in a helper or a loop gets a number each time it runs. A character a file name cannot hold, such as `/` or `:`, becomes `_`, and a name Windows keeps for a device, such as `CON`, gets a `_` before it. Two tests whose snapshots would get the same file, such as `a/b` and `a_b`, both fail with `P0014`: rename one of them.

The first run has no snapshot, so the test fails with `P0014`, which names the file and `oskac test --update`, and shows the value as the lines to add:

```text
test lib: shows evens ... FAILED

failures:
test lib: shows evens: src/lib.osk:10:5: error[P0014]: no snapshot `snapshots/lib/shows evens.snap` yet; run `oskac test --update` to write it (bytes 150..177)
    at test "shows evens" (src/lib.osk:10:5)
    + [0, 2, 4]
```

`oskac test --update` writes each missing or changed snapshot instead of failing, lists what it wrote, and never deletes one:

```text
test lib: shows evens ... ok

snapshots written:
new snapshots/lib/shows evens.snap

1 tests: 1 passed, 0 failed, 0 skipped, 1 snapshot written
```

With `--format=json` the report lists them in `"snapshots"`, after `skipped` (and after `filtered`, with `--filter`), as `"snapshots":[{"path":"snapshots/lib/shows evens.snap","status":"new"}]`, each `new` or `changed`. Commit the snapshots with the tests. When the value changes, the test fails with the difference, `- ` for the stored line and `+ ` for the new one; if the change is intended, run `oskac test --update` and review the snapshot's diff.

The test runner, not the test, reads and writes the snapshots: a test keeps only its stand-in capabilities, so `t.fs` cannot see them. A test that panics fails with its panic, and its snapshots are neither compared nor written. The runner follows no symlink under `snapshots/`: a symlinked directory or snapshot fails the test with `P0014`. Snapshots behave the same natively and with `--interpret`.

## Tasks in a test

A `scope(t.sched) |s| { ... }` runs its tasks in an order that `t.sched`'s seed chooses, so a test can try an order that a real run might take. The same seed gives the same order, every time. Without `--seed` the seed is a fixed value, so a test is reproducible as it stands. A test that never uses `t.sched` is the same as before.

```sh
oskac test app.osk --seed=7
```

A test that used `t.sched` and failed prints its seed under the failure, `seed: 7 (run again with --seed 7)`, and the JSON report has `"seed":7` for it, so a failure that depends on the order of tasks can be run again. `t.sched` is for tests: `main` cannot take a `Sched`. A scope with no `Sched` runs its tasks in spawn order in a test, as it does anywhere. Today the seeded scope runs on the interpreter: `oskac test` with a `scope(t.sched)` needs `--interpret`.

## Integration tests

A test marked `#[integration]` is skipped unless you pass `--integration`. It then runs on the real operating system: `t.fs` is an `Fs` over the real filesystem (attenuate it like any `Fs`), `t.clock` is the real time, and `t.random` is seeded from the clock. Its `t.stdout` is still recorded and not written to the terminal, so `t.printed()` works and the report stays the only thing on stdout.

```sh
oskac test app.osk
oskac test app.osk --integration
```

`#[integration]` is the only attribute in the language, and it is allowed only on `test` items.

## Coverage

`--coverage` reports which lines of your program the tests ran. It is line coverage only: it does not say whether each side of a branch ran, and it describes one run, not how good the tests are. It works the same natively and with `--interpret`.

```oska
fn covered(n: Int) -> Int {
    let doubled = n * 2
    if doubled > 10 {
        doubled
    } else {
        0
    }
}

fn never_called() -> Int {
    let a = 1
    a + 2
}

test "calls covered" {
    t.assert_eq(covered(1), 0)
}
```

```sh
oskac test main.osk --coverage
```

The text report ends with a `coverage:` summary: for each function, how many of its lines ran, the percentage, and the lines that never ran, then the same for each file, then a total. A function no test calls shows 0 lines run, and a test that panics keeps the lines it ran before it stopped.

```text
test calls covered ... ok

1 tests: 1 passed, 0 failed, 0 skipped

coverage:
  covered (main.osk): 3/4 lines run (75%); never ran: 4
  never_called (main.osk): 0/2 lines run (0%); never ran: 11-12
  files:
    main.osk: 3/6 lines run (50%)
  total: 3/6 lines run (50%)
```

With `--format=json` the report gains a `"coverage"` object before `"diagnostics"`. Each function has its `name`, `file`, `lines_run`, `lines_total`, `never_ran` and `lines`, one `{"line","hits"}` for each line that counts, `files` has a `file`, `lines_run` and `lines_total` for each file, and `total` has `lines_run` and `lines_total`:

```text
"coverage":{"functions":[{"name":"covered","file":"main.osk","lines_run":3,"lines_total":4,"never_ran":[4],"lines":[{"line":2,"hits":1},{"line":3,"hits":1},{"line":4,"hits":0},{"line":6,"hits":1}]},{"name":"never_called","file":"main.osk","lines_run":0,"lines_total":2,"never_ran":[11,12],"lines":[{"line":11,"hits":0},{"line":12,"hits":0}]}],"files":[{"file":"main.osk","lines_run":3,"lines_total":6}],"total":{"lines_run":3,"lines_total":6}}
```

`--coverage-lcov=<path>` counts the same lines (it implies `--coverage`) and also writes an LCOV tracefile to `<path>`, for tools such as `genhtml` and coverage services. For each file it holds a record in the format of the `geninfo` man page: `TN:`, `SF:` with the file's path, an `FN:<line>,<name>` and `FNDA:<count>,<name>` for each function, `FNF:` and `FNH:`, a `DA:<line>,<count>` for each line, `LH:` and `LF:`, then `end_of_record`.

```text
TN:
SF:main.osk
FN:2,covered
FN:11,never_called
FNDA:1,covered
FNDA:0,never_called
FNF:2
FNH:1
DA:2,1
DA:3,1
DA:4,0
DA:6,1
DA:11,0
DA:12,0
LH:3
LF:6
end_of_record
```

The rules:

- `--filter` counts only the tests that ran, so a filtered run reports the lines those tests covered.
- An `#[integration]` test counts only with `--integration`; a skipped test counts nothing.
- Functions of `std` are left out, so the total is your program's lines.
- Coverage changes no test's result or output: the pass and fail lines, the exit code and what a test prints are the same with and without the flag. The report only gains the summary, or the JSON object. Without the flag no counter is added.
- A program the checker refuses gives its diagnostics and no summary. A path `oskac` cannot write for `--coverage-lcov`, or an empty one, is a usage error (exit code 2). With `--filter`, the report says how many tests it left out (`2 filtered out` in the text, `"filtered"` in the JSON), and a filter that matches no test is an error that writes no tracefile.

The counters cost a little: on the repository's test corpus a native run with `--coverage` took about 1.1 to 1.6 times as long as one without, a difference of hundredths of a second, and the build took the same time within noise.

## Output, `dbg`, and isolation

What a test writes to standard error, including `dbg`, goes to the real standard error as it happens, with each line prefixed by the test's name in brackets, such as `[gets it wrong] [dbg] 4`. A runaway recursion fails only the test that caused it (`P0021`).

There is no way to assert that a call panics: a panic always fails the test it happens in. Test the function that returns a `Result` instead, and keep panics for bugs.
