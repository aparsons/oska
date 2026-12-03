# Profiling: where a program's steps go

`oskac profile` reports where a program spends its **steps** and where it makes its values. Both numbers are counts, so the same program gives the same report on every run and on every platform. A profile you saved yesterday can be compared with one from today, and a difference means the program changed, not the machine.

This page covers the command, the report, the size formula and `--compare`. It does not cover wall-clock time or sampling, profiling a native executable or WebAssembly, a debugger, or a REPL. A profile is a report, never a gate: it does not fail a build.

## What is counted

A **step** is what the [step limit](../adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md) counts: one call of a function, method or closure written in Oska, or one loop back-edge. A call's step belongs to the function it calls. A back-edge belongs to the function whose loop it is.

- **Exclusive** steps are the ones a function takes itself. The exclusive steps of all functions add up to the steps of the run.
- **Inclusive** steps add those of everything the function calls. In a recursion each step counts once, in the outermost call.
- A **call site** is one call in the source. The report gives its caller, its callee, its position, how many calls it made and the inclusive steps of those calls.

A **value** is one creation of a heap value at the Oska level: a text, a list, a `Bytes`, a struct, an enum value or a closure. It is not an allocator call, so the number is the same on every backend.

## Profile the tests

```oska tests
fn count(n: Int) -> Int {
    var i = 0
    while i < n {
        i = i + 1
    }
    i
}

fn twice(n: Int) -> Int {
    count(n) + count(n)
}

test "twice counts both loops" {
    t.assert_eq(twice(3), 6)
}
```

```sh
oskac profile
oskac profile --filter "twice"
oskac profile --format=json > before.json
```

By default `oskac profile` runs the tests of a file or package on the interpreter, as `oskac test` does: a fixed clock, a seeded random source and fake hosts. So the profile is deterministic and uses no real authority. `#[integration]` tests are not run. With `--filter <substring>` only the tests whose names contain it run. A package with no tests prints an error that points to `--main`.

For the program above, `count` takes 8 steps (2 calls and 6 back-edges), `twice` takes 1, and `twice` has 9 inclusive steps. The human output is a table sorted by steps, and the costliest call sites.

## Profile `main`

```sh
oskac profile --main
oskac profile --main --grant=grant.json --max-steps=1000000
```

`--main` profiles `main` instead of the tests, with the program's real capabilities. It takes the same `--grant` and run-limit flags as `oskac run` and is refused as `run` refuses: past its grant it exits with 3 and runs nothing. The program's own output comes first; the profile is the last thing on standard output. A program that panics, or stops at a limit, still gets its profile, and the panic goes to standard error. `--main` gives no authority that `oskac run` does not.

## The JSON report

`--format=json` prints one object. Any other format is the table.

| Field | Meaning |
| --- | --- |
| `version` | The schema version, 1. A change to the meaning of a field raises it. |
| `measure` | `steps`. |
| `target` | `tests`, or `main` with its `exit_code`. |
| `size_formula` | The `header` and `item` bytes of the formula below. |
| `tests` | Each test that ran, by name: `passed` and its `steps`. |
| `functions` | Each function or test body, most `steps` first: `name`, `module`, `file`, `line`, `column`, `steps` (exclusive), `inclusive`, and `allocations` by kind (`text`, `list`, `bytes`, `struct`, `enum`, `closure`), each with `count`, `bytes`, `released` and `released_bytes`. A position is `null` for a closure, which is named for the function it is written in. |
| `call_sites` | Each call: `caller`, `callee`, its position, `calls` and `steps` (inclusive). |

The report holds names, positions and counts, never a value of the program, so it cannot leak a secret.

## The size formula

A value's size does not come from the allocator. It follows one formula over what the value holds, and is taken when the value is made:

- Every value takes **16 bytes**.
- A text or a `Bytes` takes 1 more byte for each of its bytes.
- A list, struct, enum value or closure takes 16 more bytes for each of its items, fields or captured values. A closure's receiver counts as one.
- A list that grows in place adds 16 bytes for each item it takes room for, and no value.

So a list of three items is 64 bytes, and the text `hello` is 21. **Released** counts the values the program no longer held when the run ended, by the function that made them.

## Compare two profiles

```sh
oskac profile --compare before.json after.json
```

`--compare` lists the functions whose steps or values made changed most, the biggest change in steps first, with the change in absolute numbers and in percent (`new` for a function that took no steps before). It lists at most 20. It refuses two profiles of different schema versions, with exit code 1, so you never compare numbers that mean different things. It exits 0 whatever the difference: a threshold waits for real data.
