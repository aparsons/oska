# Sorted maps and sets

A `SortedMap<K, V>` finds a value by its key and gives its entries in ascending key order. A `SortedSet<T>` holds distinct items and gives them in ascending order. Use one when a program must print or walk its data in order, whatever order the calls came in. Both are in the prelude: write `SortedMap` and `SortedSet` with no `use`. They are Oska code in the standard library (`std.sorted`), and `use std.sorted` still works. Each is a value, like a list: it is copied on write, and a method that changes it (`put`, `add`, `remove`) needs a `var` binding. Every program on this page is checked by `oskac` when the documentation is tested, and the output shown is what `oskac run` prints. The words in **bold** are the project's [glossary](../../GLOSSARY.md) terms.

A [`Map`](maps.md) or a [`Set`](sets.md) gives its entries in **insertion order**. A sorted collection gives them in key order instead.

## SortedMap

`SortedMap.new()` makes an empty map; give it its type in the binding. `put` sets the value of a key and returns `true` when the key is new. `get` returns an `Option` of the value: a missing key is `None`, never a panic. `remove` returns the removed value as an `Option`. `to_list()` gives the entries as a list of `SortedEntry` values, each with a `key` and a `value`, in ascending key order. `first()` and `last()` give the entry with the least or the greatest key as an `Option`, so an empty map is a value, not an error.

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    var ages: SortedMap<String, Int> = SortedMap.new()
    ages.put("mia", 31)
    ages.put("ann", 27)
    ages.put("zed", 45)
    ages.put("ann", 28)
    let gone = ages.remove("zed").unwrap_or(0)
    for e in ages.to_list() {
        let n = e.value
        io.println("{e.key} {n}")?
    }
    let who = match ages.first() {
        Some(e) => e.key
        None => "nobody"
    }
    let oldest = match ages.last() {
        Some(e) => e.value
        None => 0
    }
    io.println("removed {gone}, first {who}, last age {oldest}")?
    let missing = match ages.get("bob") {
        Some(n) => n
        None => -1
    }
    io.println("bob {missing}")?
    Ok(())
}
```

```console cmd=run
ann 28
mia 31
removed 45, first ann, last age 31
bob -1
```

Things to notice:

- `mia` was put first, but `ann` comes first in the output: the order does not depend on the order of the calls.
- `put` on a key the map holds takes the new value. `ann` went from 27 to 28.
- `len()`, `is_empty()` and `contains(key)` work as they do for a `Map`. A `SortedMap` has `contains`, not `contains_key`.
- `SortedMap.of(entries)` puts a list of `SortedEntry` values in order, as repeated `put` calls would: a key that occurs again takes the later value. There is no literal.
- Two sorted maps are equal (`==`) when they hold the same keys and values.

## SortedSet

A `SortedSet` has the same methods as a `Set`, except that it has no `union`, `intersection`, `difference` or `with_max_entries` (a sorted collection has no entry limit), and it adds `first()` and `last()`. `add` returns `true` when the set changed, `remove` returns `true` when the set held the item, and `to_list()` gives the items in ascending order. `SortedSet.of(items)` drops repeats.

The item type of this example is a struct with its own order, which shows how `Ord` decides what is the same item.

```oska
struct Version { major: Int, minor: Int }

impl Eq for Version {
    fn eq(self, other: Version) -> Bool {
        self.major == other.major && self.minor == other.minor
    }
}

impl Ord for Version {
    fn cmp(self, other: Version) -> Ordering {
        match self.major.cmp(other.major) {
            Ordering.Equal => self.minor.cmp(other.minor)
            order => order
        }
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    let seen: SortedSet<Version> = SortedSet.of([
        Version(major: 1, minor: 10),
        Version(major: 1, minor: 2),
        Version(major: 0, minor: 9),
        Version(major: 1, minor: 2),
    ])
    for v in seen.to_list() {
        io.println("{v.major}.{v.minor}")?
    }
    let count = seen.len()
    let empty: SortedSet<Int> = SortedSet.new()
    let none = empty.first().unwrap_or(-1)
    io.println("{count} versions, first of an empty set: {none}")?
    Ok(())
}
```

```console cmd=run
0.9
1.2
1.10
3 versions, first of an empty set: -1
```

## Keys and items

A key or an item type needs `Ord`, not `Eq` and `Hash`. These have it: the integer types, `Bool`, `String`, and an `Option` or a `List` of a type with `Ord`. A struct or an enum has it when it has an `impl Ord`, as `Version` does above. Two keys are the same key when `a.cmp(b)` is `Equal`; a sorted collection never uses `==` on a key. A type without `Ord` is `E0265` where a method is called:

```oska error=E0265
struct Point { x: Int }

fn main() {
    var seen: SortedSet<Point> = SortedSet.new()
    let added = seen.add(Point(x: 1))
}
```

A `Float` has no total order, because `NaN` is unordered, so a `Float` key is `E0265`. A `Secret` key is refused with `E0356`, because the order of keys would leak timing. The value of a `SortedMap` may be a `Secret`, because a value is never compared. A key keeps its **trust** flag, as in a `Map`; see [untrusted data](untrusted-data.md).

## Cost and limits

A sorted collection is a sorted list with a binary search:

- `get` and `contains` take O(log n) calls of `cmp`.
- `put`, `add` and `remove` find the place the same way, then move the items after it: O(n) steps. `first` and `last` are O(1).
- A collection that is read in order often and changed seldom suits it. For a program that inserts many keys, a `Map` and a `sorted()` of its keys at the end can cost less.

There is no entry limit and no new panic code. `--max-steps` and `--max-memory` (`P0040`) bound a growing collection. A `cmp` that is not a total order gives a wrong answer, such as a key that is not found or a list out of order. It never reads outside the list and never loops past `--max-steps`.
