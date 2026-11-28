# Sets

A `Set<T>` holds distinct items and keeps them in **insertion order**. It is in the prelude: write `Set` with no `use`. It is Oska code in the standard library (`std.set`), and `use std.set` still works. A set is a value, like a list: it is copied on write, and a method that changes it (`add`, `remove`) needs a `var` binding. A set is built over a [`Map`](maps.md), so it has the same order rules, item types and limits. Every program on this page is checked by `oskac` when the documentation is tested, and the output shown is what `oskac run` prints. The words in **bold** are the project's [glossary](../../GLOSSARY.md) terms.

## Add, remove, and order

`Set.new()` makes an empty set; give it its type in the binding. `add` puts an item in, last, and returns `true` when the set changed. `remove` takes an item out and returns `true` when the set held it. `contains` asks without changing the set. `to_list()` gives the items in insertion order. It never depends on a hash, so every platform and both backends print the same order.

Two rules keep the order easy to predict:

- `add` of an item the set holds changes nothing, and the item keeps its place.
- `remove` takes the item out, and a later `add` of it puts it last.

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    var tags: Set<String> = Set.new()
    let first = tags.add("red")
    tags.add("green")
    tags.add("blue")
    let again = tags.add("red")
    let removed = tags.remove("green")
    tags.add("green")

    var line = ""
    for item in tags.to_list() {
        line = "{line} {item}"
    }
    io.println("tags:{line}")?
    if first && !again && removed {
        io.println("red was new once, then a repeat")?
    }
    let count = tags.len()
    let has_blue = tags.contains("blue")
    let has_pink = tags.contains("pink")
    if has_blue && !has_pink {
        io.println("{count} items, blue in, pink out")?
    }
    Ok(())
}
```

```console cmd=run
tags: red blue green
red was new once, then a repeat
3 items, blue in, pink out
```

Things to notice:

- `green` was removed and added again, so it moved to the end.
- `add` and `remove` return a `Bool`. Ignore it when you do not need it, as the calls on `green` do.
- `len()` and `is_empty()` count the items.
- Two sets are equal (`==`) when they hold the same items in the same order. `Set.of([1, 2])` and `Set.of([2, 1])` are not equal.

## Building a set from a list

`Set.of(items)` adds a list in order, as repeated `add` calls would: an item that occurs again keeps its first place. There is no set literal yet; use `Set.of`.

## Union, intersection, and difference

`a.union(b)`, `a.intersection(b)` and `a.difference(b)` each return a new set. Neither `a` nor `b` changes. The result follows the order of `a`:

- `union` holds the items of `a`, then the items of `b` that `a` does not hold, in the order of `b`.
- `intersection` holds the items of `a` that `b` also holds.
- `difference` holds the items of `a` that `b` does not hold.

```oska
fn show(io: Stdout, label: String, s: Set<Int>) -> Result<(), IoError> {
    var line = ""
    for item in s.to_list() {
        line = "{line} {item}"
    }
    io.println("{label}:{line}")?
    Ok(())
}

fn main(io: Stdout) -> Result<(), IoError> {
    let a: Set<Int> = Set.of([3, 1, 2, 3])
    let b: Set<Int> = Set.of([2, 4, 3])
    show(io, "a", a)?
    show(io, "union", a.union(b))?
    show(io, "intersection", a.intersection(b))?
    show(io, "difference", a.difference(b))?
    show(io, "a again", a)?
    if Set.of([1, 2]) == Set.of([2, 1]) {
        io.println("equal in either order")?
    } else {
        io.println("not equal: the order differs")?
    }
    Ok(())
}
```

```console cmd=run
a: 3 1 2
union: 3 1 2 4
intersection: 3 2
difference: 1
a again: 3 1 2
not equal: the order differs
```

## Items

An item type needs `Eq` and `Hash`, the same as a map key. These are items: the integer types, `Bool`, `String`, `Path`, `Bytes`, and an `Option` or a `List` of an item type. A struct or an enum is an item when it has an `impl Eq` and every field is an item. A type that is not an item is `E0266` where a `Set` method is called:

```oska error=E0266
struct Point { x: Int }

fn main() {
    var seen: Set<Point> = Set.new()
    let added = seen.add(Point(x: 1))
}
```

A `Secret` is refused as an item (`E0351` and `E0354`), because a hash or a probe order would leak timing. A `Float` is `E0266`, because it has no `Hash`. For items that you must read in ascending order, use a [`SortedSet`](sorted.md).

An item keeps its **trust** flag: the items of a set of `Untrusted<String>` are still untrusted when you read them back with `to_list()`. `contains`, `add` and `remove` return trusted `Bool` values. See [untrusted data](untrusted-data.md).

## Limits

A set shares the limits of a map:

- A set holds at most 4,194,304 items. `Set.with_max_entries(n)` sets a lower limit. An `add` of a new item past it panics with `P0044`; an `add` of an item the set holds is not a new item.
- The hash is fixed and has no seed. Items that collide under every hash the set tries panic with `P0045`.
- Each probe is a step under `--max-steps`, the same on both backends.

Both panics are listed in [debugging](debugging.md).
