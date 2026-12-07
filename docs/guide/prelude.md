# The prelude, shadowing and editions

The **prelude** is the set of declarations that every program can use without a `use`: `Int`, `Option`, `Result`, `List`, `Map`, `Stdout` and the other capabilities that `main` takes for common work. This page explains three rules about it. A type that your program declares wins over a prelude type of the same name. The `edition` key in `oska.toml` fixes which prelude a package is written for. A few types are no longer in the prelude, and each one now has a `std` module. The decision is [ADR 0052](../adr/0052-a-prelude-type-name-can-be-shadowed-and-the-prelude-is-versioned-by-edition.md). The programs on this page are checked by `cargo test`, and the output shown is what `oskac run` prints. The words in **bold** are the project's [glossary](../../GLOSSARY.md) terms.

## Your own type wins over a prelude type

The prelude grows. If a program could not declare a type with the same name as a prelude type, each new prelude type could break a program that was already correct. So a type, enum or trait that your program declares wins over a prelude name. This program declares its own `Map`, and it needs no change to run:

```oska
struct Map {
    name: String,
    size: Int,
}

impl Map {
    fn describe(self) -> String {
        "{self.name} is {self.size} tiles wide"
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    let town = Map(name: "Oakfield", size: 40)
    io.println(town.describe())?
    Ok(())
}
```

```console cmd=run
Oakfield is 40 tiles wide
```

Things to notice:

- In this program, `Map` means your struct. The prelude's `Map<K, V>` is not reachable by that bare name.
- The rule is the same on the interpreter and in native code.
- A prelude name that your program does not declare means the prelude's type, as before.

To use both, import the module of the prelude type and name it through the module. `std.map` holds `Map` and `Entry`, `std.set` holds `Set`, and so on for `std.deque` and `std.sorted`:

```oska
use std.map

struct Map {
    name: String,
    size: Int,
}

fn main(io: Stdout) -> Result<(), IoError> {
    let town = Map(name: "Oakfield", size: 40)
    var stock: map.Map<String, Int> = map.Map.new()
    stock.put("pear", 3)
    let pears = stock.get("pear").unwrap_or(0)
    io.println("{town.name}: {pears} pears")?
    Ok(())
}
```

```console cmd=run
Oakfield: 3 pears
```

Shadowing applies to a type, an enum or a trait. It has one limit: two declarations of the same name in one program are still `E0202`, whether the name is in the prelude or not. The program, not the prelude, is the place where a name must be unique.

```oska error=E0202
struct Set {
    size: Int,
}

struct Set {
    name: String,
}

fn main() {}
```

A few names of the prelude are not for programs. A program that names `map_entry_limit`, `map_probe_limit` or `deque_item_limit` gets the unknown-name error `E0221`: only `std.map` and `std.deque` can name them.

## What `edition` does

Shadowing removes the breakage that a new prelude type name could cause. It cannot remove every breakage: a new prelude trait or function can change what existing code means. A change like that ships in a new **edition**. The `edition` key in the `[package]` table of `oska.toml` says which edition a package is written for:

```text
[package]
name = "shopping"
version = "0.1.0"
edition = "2026"
```

Three rules:

- The current edition is `"2026"`, and it is the only edition today.
- A manifest without `edition` means the current edition. A package that leaves the key out gets a newer prelude when it moves to a newer `oskac` whose current edition is newer. A package that names its edition keeps its meaning.
- A value that is not a four-digit year in a string, or a year that is not an edition this `oskac` knows, is `E0439`. The message names the editions this `oskac` knows. To fix it, use one of them or leave the key out. For example, `edition = "2999"` is `E0439`, which spans the value.

`oska.lock` records the edition of each package in the graph, next to its version and commit. A package whose edition changes changes the lock. This is why the lockfile is format 2: a lockfile from an earlier `oskac` is format 1, and `E0427` tells you to delete it and run `oskac check` to write it again. See [Packages and modules](packages.md#the-lockfile-oskalock) for the lockfile, and the [`E0439`](../checker.md#e0439) example for a manifest that `oskac` refuses and one that it accepts.

## Where the moved types live

The capabilities that `main` takes for common work stay in the prelude: `Stdin`, `Stdout`, `Stderr`, `Fs` and its parts, `Net` and its parts, `Env`, `Clock` and `Random`, and `Secret`. The prelude holds no function that does I/O. The types for rarer authority moved to `std` modules. A program that names one of them writes a `use` first, and a program that names one without the `use` gets the unknown-name error `E0200`.

| Type | Module | Write |
| --- | --- | --- |
| `Budget`, `Reservation`, `Allowance`, `Spending`, `OverBudget` | `std.budget` | `use std.budget.{Budget}` |
| `Sched` | `std.sched` | `use std.sched.{Sched}` |
| `Spawn` | `std.proc` | `use std.proc.{Spawn}` |
| `TestContext` | `std.test` | `use std.test.{TestContext}` |
| `Approver`, `Approval`, `ApprovalRequest`, `ApprovalError` | `std.approval` | `use std.approval.{Approver, Approval}` |

Each group is one module because the types are one API: `reserve` returns a `Reservation` or `OverBudget`, and `remaining` returns an `Allowance`. The type names did not change, only where they are. See [Budgets](capabilities.md#budgets) and [Approvals](capabilities.md#approvals) for how to use them.

`TestContext` is the type of `t`, the value that every `test` block has. A test needs no `use` to write `t`. A helper function that takes `t` as a parameter must name its type, so it needs `use std.test.{TestContext}`:

```oska tests
use std.budget.{Budget}
use std.test.{TestContext}

fn spend(budget: Budget, tokens: Int) -> Bool {
    match budget.reserve(tokens) {
        Ok(reservation) => {
            reservation.debit(tokens, 0, 0, 0)
            true
        }
        Err(_) => false
    }
}

fn check_spend(t: TestContext) {
    let child = t.budget.limit(100, 1)
    t.assert(spend(child, 60))
    t.assert(!spend(child, 10))
}

test "a helper that takes t names TestContext" {
    check_spend(t)
}
```

A program that moves from an older `oskac` adds the `use` lines. The [changelog](../../CHANGELOG.md) lists each move. The [checker notes](../checker.md#std-modules) list what each `std` module exports.
