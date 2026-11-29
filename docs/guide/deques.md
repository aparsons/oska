# Deques

A `Deque<T>` holds items in a line and is open at both ends: `push_back`, `push_front`, `pop_back` and `pop_front` each take amortized constant time. Use it when a program adds at one end and removes at the other, or at either end. It is in the prelude: write `Deque` with no `use`. It is Oska code in the standard library (`std.deque`), and `use std.deque` still works. A deque is a value, like a list: it is copied on write, and a method that changes it (a push or a pop) needs a `var` binding. Every program on this page is checked by `oskac` when the documentation is tested, and the output shown is what `oskac run` prints. The words in **bold** are the project's [glossary](../../GLOSSARY.md) terms.

## Push, pop, and get

`Deque.new()` makes an empty deque; give it its type in the binding. `push_back` adds an item at the back, and `push_front` adds one at the front. `pop_front` and `pop_back` remove an item and return it as an `Option`: a pop on an empty deque is `None`, never a panic. `get(i)` counts from the front, so `get(0)` is the front item; an index out of range is `None`. `to_list()` gives the items from front to back.

```oska
fn show(io: Stdout, label: String, d: Deque<String>) -> Result<(), IoError> {
    var line = ""
    for item in d.to_list() {
        line = "{line} {item}"
    }
    io.println("{label}:{line}")?
    Ok(())
}

fn main(io: Stdout) -> Result<(), IoError> {
    var line: Deque<String> = Deque.new()
    line.push_back("ann")
    line.push_back("bo")
    line.push_front("cy")
    show(io, "start", line)?
    let front = line.pop_front().unwrap_or("nobody")
    let back = line.pop_back().unwrap_or("nobody")
    let left = line.len()
    io.println("front {front}, back {back}, left {left}")?
    let only = line.get(0).unwrap_or("none")
    let second = line.get(1).unwrap_or("none")
    io.println("get 0 {only}, get 1 {second}")?
    line.pop_front()
    let empty = line.pop_front().unwrap_or("nobody")
    io.println("pop of an empty deque: {empty}")?
    Ok(())
}
```

```console cmd=run
start: cy ann bo
front cy, back bo, left 1
get 0 ann, get 1 none
pop of an empty deque: nobody
```

Things to notice:

- `push_front` of `cy` put it before `ann`.
- A pop returns an `Option`. Ignore it when you do not need the item, as the first `pop_front` of `ann` does here.
- `len()` and `is_empty()` count the items.
- `Deque.of(items)` makes a deque from a list, with the first item at the front. There is no deque literal.

## A deque is a value

A copy made before a push or a pop does not see it.

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    var d: Deque<Int> = Deque.of([1, 2, 3])
    let before = d
    d.push_back(4)
    let n = before.len()
    let m = d.len()
    io.println("copy has {n} items, deque has {m}")?
    Ok(())
}
```

```console cmd=run
copy has 3 items, deque has 4
```

Two deques are equal (`==`) when their items are equal and in the same order. The item type needs `Eq` for `==`, and for nothing else: a deque never hashes or compares an item, so its item type has no bound.

## Trust

An item keeps its **trust** flag: `get`, the pops and `to_list()` return an item as it went in. A deque may hold a `Secret`, because nothing reads the item's value. See [untrusted data](untrusted-data.md).

## Limits

A deque holds at most 4,194,304 items. `Deque.with_max_entries(n)` sets a lower limit. A push past the limit panics with `P0051`. `--max-memory` bounds a growing deque with `P0040`. Each step of a push, a pop or a rebuild counts under `--max-steps`, the same on both backends. Both panics are listed in [debugging](debugging.md).
