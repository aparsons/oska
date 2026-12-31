# Language tour

A fast tour of Oska, one idea at a time. Every program on this page is checked by `oskac` when the documentation is tested, and the output shown is what `oskac run` prints. The full rules are in the [design notes](../design.md). The words in **bold** are the project's [glossary](../../GLOSSARY.md) terms.

## Functions, bindings, and blocks

A function states the type of every parameter and of its result. Nothing is inferred across a function boundary. The last expression of a block is its value, and `return` leaves early.

Bindings are immutable. `let` binds a value, and `var` makes a binding that can be assigned to. There is no `;`: a line break ends a statement.

```oska
fn add(a: Int, b: Int) -> Int {
    a + b
}

fn clamp_to_ten(n: Int) -> Int {
    if n > 10 {
        return 10
    }
    n
}

fn main(io: Stdout) -> Result<(), IoError> {
    let sum = add(3, 4)
    var best = clamp_to_ten(sum)
    best = best + 1
    io.println("best is {best}")?
    Ok(())
}
```

```console cmd=run
best is 8
```

Things to notice:

- `main(io: Stdout)` asks for the ability to write to standard output. This is the program's [capability](capabilities.md), and it is the only effect the program can have.
- `io.println(...)` returns a `Result`, and ignoring a `Result` is an error (`E0240`). `?` returns early from `main` if the print failed.
- `"best is {best}"` interpolates. A `{...}` hole holds only a name or a field path such as `{user.name}`. Compute anything else with `let` first.
- Arguments can be labeled, as in `add(a: 3, b: 4)`. Labels are optional, and the checker verifies them against the parameter names.
- `Int` is a 64-bit signed integer. Overflow is a **panic**, never a silent wrap.
- `U8`, `U32` and `U64` have the bitwise operators `&`, `|`, `^` and `~`, the shifts `<<` and `>>`, and the rotations `x.rotl(n)` and `x.rotr(n)`. A shift or rotation by the type's width or more panics (`P0008`), and so does a rotation by a negative amount; a shift amount is unsigned, so it is never below 0. Where a bitwise or shift operator meets a different operator, parentheses are required (`E0108`): write `(x & mask) == 0`.
- `+`, `-` and `*` never wrap. `U8`, `U32` and `U64` wrap only when asked: `x.wrapping_add(y)`, `x.wrapping_sub(y)` and `x.wrapping_mul(y)`.
- Integer types convert only explicitly. `Int`, `U8`, `U16`, `U32` and `U64` convert to each other with `to_int()`, `to_u8()`, `to_u16()`, `to_u32()` and `to_u64()`, which panic (`P0001`) when the value does not fit: `b.to_int()` turns a byte into a length, `n.to_u8()` checks that a count fits a byte. `wrapping_to_u8()`, `wrapping_to_u16()` and `wrapping_to_u32()`, from a wider unsigned type, keep the low bits instead.
- `<`, `<=`, `>` and `>=` work on every `Ord` type, as `==` works on every `Eq` type: the integers, `Float`, `Bool` (`false` before `true`) and `String`. Text compares by Unicode code point, the same on every platform: `""` is first, a prefix is before a longer text, and `"Z"` is before `"a"`. `a.cmp(b)` gives an `Ordering`, which you `match` as `Ordering.Less`, `Ordering.Equal` or `Ordering.Greater`. `Float` has no `cmp`, because `NaN` is unordered: use `total_cmp`. A `Secret` is not ordered at all, because an ordering that stops at the first difference leaks through timing (`E0356`): use `constant_time_eq`. Write `impl Ord for` on your own type, and `T: Ord` to take any such type.
- A module-level `const NAME: T = expr` is in scope in every function, method, and test of the module, with the type it declares. A wrong-typed initializer is a type error, as for `let`.

## Structs, methods, and mutation

A struct is built with call syntax. Fields declared by name must all be named, in declaration order.

A method is declared in an `impl` block with `self` as its first parameter. A **mutating method** declares `var self`. It can be called only on a `var` binding, and no other parameter can be mutated.

```oska
struct Counter { count: Int, step: Int }

impl Counter {
    fn current(self) -> Int {
        self.count
    }

    fn tick(var self) {
        self.count = self.count + self.step
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    var counter = Counter(count: 0, step: 5)
    counter.tick()
    counter.tick()
    let now = counter.current()
    io.println("count is {now}")?
    Ok(())
}
```

```console cmd=run
count is 10
```

Values are copied when they are shared and then changed, so assigning a `var` never changes another binding. There are no references to mutate through and no shared mutable state.

## Enums and `match`

An enum's variants can carry data. Variants are declared with positional fields, `Rect(Int, Int)`, or named fields, `Circle { radius: Int }`. They are built and matched with call syntax.

`match` must be **exhaustive**. Each arm sits on its own line, with no commas. An arm after a catch-all arm is an error because it is unreachable.

```oska
enum Shape {
    Circle { radius: Int },
    Rect(Int, Int),
    Empty,
}

fn area(shape: Shape) -> Int {
    match shape {
        Shape.Circle(radius: r) => 3 * r * r
        Shape.Rect(w, h) => w * h
        Shape.Empty => 0
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    let a = area(Shape.Rect(3, 4))
    let b = area(Shape.Circle(radius: 2))
    io.println("{a} {b}")?
    Ok(())
}
```

```console cmd=run
12 12
```

Capitalization is enforced: types, variants, and traits start with an uppercase letter, and everything else starts with a lowercase letter. In a pattern, a bare uppercase name is always a fieldless variant, so a misspelled variant is an error instead of a silent catch-all (`E0250`).

## Option, Result, and `?`

There is no null. An absent value is an `Option<T>`, and a failure is a `Result<T, E>`. Neither can be ignored. `?` returns the `None` or the `Err` early, from a function that returns the same kind.

```oska
fn first_number(text: String) -> Option<Int> {
    let parts = text.split(",")
    let first = parts.get(0)?
    first.parse_int()
}

fn describe(text: String) -> String {
    match first_number(text) {
        Some(n) => "found {n}"
        None => "nothing"
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    io.println(describe("42,7"))?
    io.println(describe("x,7"))?
    Ok(())
}
```

```console cmd=run
found 42
nothing
```

To cross from one kind to the other, convert explicitly, for example with `.ok_or(err)?`. A `?` on a `Result` whose error type differs from the function's needs an `impl From<E1> for E2`; the [capabilities example](examples/capabilities.md) has one.

## Loops, ranges, lists, and closures

`for x in xs` walks a `List` or a range. `a..b` excludes `b`. There is no `loop` keyword; write `while true`. `break` and `continue` work as usual.

```oska
fn sum_to(n: Int) -> Int {
    var total = 0
    for i in 0..n {
        total = total + i
    }
    total
}

fn main(io: Stdout) -> Result<(), IoError> {
    var numbers: List<Int> = List.new()
    numbers.push(1)
    numbers.push(2)
    numbers.push(3)
    let doubled = numbers.map(|x| x * 2)
    let first = doubled.get(0).unwrap_or(0)
    let count = doubled.len()
    let total = sum_to(5)
    io.println("{first} {count} {total}")?
    Ok(())
}
```

```console cmd=run
2 3 10
```

`List` also has `filter`, `fold`, `any`, `all`, `find`, `contains`, `first`, `last`, `is_empty`, `reverse` and `concat`; none changes the list, and `oskac doc List` describes each. `List.get` returns an `Option`. `List.at` panics with `P0002` when the index is out of bounds, because that is a bug. A closure is written `|x| expr` or `|x| { ... }`. A closure that captures a capability has the type `cap fn`; see [capabilities](capabilities.md).

### `Option` and `Result` methods

`Option` has `map`, `and_then`, `filter`, `unwrap_or`, `unwrap_or_else`, `is_some` and `is_none`; `Result` has `map`, `map_err`, `and_then`, `unwrap_or`, `unwrap_or_else`, `is_ok`, `is_err`, `ok` and `err`. There is no `unwrap` or `expect`: a call of one is `E0228`, and the message lists the three ways that keep the failure in the type, `?`, `unwrap_or` and `match`.

```oska
fn parse_port(text: String) -> Result<Int, String> {
    if text == "80" { Ok(80) } else { Err("not a port: {text}") }
}

fn main(io: Stdout) -> Result<(), IoError> {
    let port = parse_port("80").map(|p| p + 1).unwrap_or_else(|why| why.len())
    let bad = parse_port("x").map_err(|why| "bad input ({why})").err()
    let shown = match bad {
        Some(why) => why
        None => "fine"
    }
    io.println("{port} {shown}")?
    Ok(())
}
```

```console cmd=run
81 bad input (not a port: x)
```

## Collections: maps, sets, deques, and sorted collections

Besides `List`, the prelude has five collections. Each is a value, copied on write, and each needs no `use`. A method that changes one needs a `var` binding. There are no literals for them yet; each has `new()` and `of(...)`. A page for each has the full rules.

`Map<K, V>` finds a value by its key and keeps **insertion order**; see [maps](maps.md).

`Set<T>` holds distinct items in insertion order. `add` returns `false` for an item the set holds, and the item keeps its place. `union`, `intersection` and `difference` build a new set. See [sets](sets.md).

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    var seen: Set<String> = Set.new()
    seen.add("b")
    seen.add("a")
    let again = seen.add("b")
    let items = seen.to_list()
    let n = seen.len()
    let first = items.get(0).unwrap_or("")
    if !again {
        io.println("{n} items, first {first}")?
    }
    Ok(())
}
```

```console cmd=run
2 items, first b
```

`Deque<T>` is a line that is open at both ends. `push_back`, `push_front`, `pop_back` and `pop_front` take amortized constant time, and a pop on an empty deque is `None`. See [deques](deques.md).

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    var jobs: Deque<Int> = Deque.new()
    jobs.push_back(1)
    jobs.push_back(2)
    jobs.push_front(0)
    let next = jobs.pop_front().unwrap_or(-1)
    let last = jobs.pop_back().unwrap_or(-1)
    let left = jobs.len()
    io.println("{next} {last} {left}")?
    Ok(())
}
```

```console cmd=run
0 2 1
```

`SortedMap<K, V>` and `SortedSet<T>` give their entries and items in ascending order, whatever order the calls came in. A key type needs `Ord`. `first` and `last` return an `Option`. See [sorted maps and sets](sorted.md).

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    var scores: SortedMap<String, Int> = SortedMap.new()
    scores.put("mia", 3)
    scores.put("ann", 9)
    for e in scores.to_list() {
        let n = e.value
        io.println("{e.key} {n}")?
    }
    let primes: SortedSet<Int> = SortedSet.of([7, 2, 5, 2, 3])
    let smallest = primes.first().unwrap_or(0)
    let largest = primes.last().unwrap_or(0)
    io.println("{smallest} to {largest}")?
    Ok(())
}
```

```console cmd=run
ann 9
mia 3
2 to 7
```

## Generics and traits

Traits are explicitly implemented interfaces. They can provide default methods. There are no trait objects, so all dispatch is static, and there is no inheritance or overloading. Bounds are written inline.

```oska
trait Describe {
    fn describe(self) -> String

    fn shout(self) -> String {
        "LOUD"
    }
}

struct Dog { name: String }

impl Describe for Dog {
    fn describe(self) -> String {
        "a dog"
    }
}

fn pick<T>(a: T, b: T, first: Bool) -> T {
    if first { a } else { b }
}

fn same<T: Eq>(a: T, b: T) -> Bool {
    a == b
}

fn main(io: Stdout) -> Result<(), IoError> {
    let rex = Dog(name: "Rex")
    io.println(rex.describe())?
    io.println(rex.shout())?
    let chosen = pick(1, 2, false)
    io.println("chosen {chosen}")?
    if same(chosen, 2) {
        io.println("it is two")?
    }
    Ok(())
}
```

```console cmd=run
a dog
LOUD
chosen 2
it is two
```

A generic function is checked once, against its bounds. `fn same<T: Eq>` can use `==` but not `+`.

Interpolating a value needs `Display`, which you implement for your own types. This block is a fragment, not a complete program, because `Dog` is declared elsewhere:

```oska fragment
impl Display for Dog {
    fn to_string(self) -> String {
        let n = self.name
        "dog {n}"
    }
}
```

Complete, with the declaration beside it:

```oska
struct Dog { name: String }

impl Display for Dog {
    fn to_string(self) -> String {
        let n = self.name
        "dog {n}"
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    let rex = Dog(name: "Rex")
    io.println("hello {rex}")?
    Ok(())
}
```

```console cmd=run
hello dog Rex
```

Inside a method, a hole may start with `self`, as in `"{self.name}"`. `Bool` has no `Display`, so a `Bool` cannot be interpolated (`E0265`).

## Text

Strings are UTF-8. `len()` counts characters (Unicode code points), and `byte_len()` counts bytes. The prelude's text methods are `lines`, `len`, `byte_len`, `trim`, `split`, `contains`, `starts_with`, `ends_with`, `replace`, `join`, `chars`, `slice`, `repeat`, `parse_int`, `to_lowercase`, `to_uppercase`, `trim_start`, `trim_end`, `find`, `split_once`, `strip_prefix`, `strip_suffix`, and `is_empty`. `+` works only on numbers, so build strings by interpolation.

`find` gives the position in characters of the first match, which `slice` takes as it is, and an empty needle is found at 0. `split_once` gives the text before and after the first separator as a list of two, `strip_prefix` and `strip_suffix` give the rest of the text, and each of the three gives `None` when the text does not match. `to_uppercase` keeps a character whose upper case is several characters, so `"ß"` stays `"ß"`.

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    let line = "  name=Zoë  "
    let kept = line.trim_start().trim_end()
    let parts = kept.split_once("=").unwrap_or([])
    let key = parts.at(0)
    let at = kept.find("=").unwrap_or(-1)
    let rest = kept.slice(at + 1, kept.len())
    let shout = rest.to_uppercase()
    io.println("{key} {at} {shout}")
}
```

This prints `name 4 ZOË`.

Text also carries a trust flag: text from outside the program is an **untrusted value**. That is why a plain `String` parameter is a **structural position**. See [untrusted data and secrets](untrusted-data.md).

## Bytes and secrets

Binary data is **Bytes**, not text. `Bytes.from_hex`, `Bytes.zeroed(len)` and `"text".to_bytes()` make a buffer; `at`, `slice` and the endian reads such as `read_u32_be(offset)` read it, and `push`, `append` and the endian pushes such as `push_u16_be(value)` build one on a `var` binding. Bytes read through a capability are `Untrusted<Bytes>`, and keep the flag as text does. See [bytes and binary data](bytes.md).

Key material is a **secret value**. `Secret.new(value)` makes a `Secret<U8>`, `Secret<U32>`, `Secret<U64>`, `Secret<Bool>` or `Secret<Bytes>`. A **secret integer** wraps on `+`, `-` and `*`, and has the bitwise operators and rotations, but the checker refuses it as a condition, an index, a divisor, a shift amount or an ordering, and the native backend checks that no branch or memory address depends on it. That is what **constant time** means here; [secrets and constant-time code](secrets.md#what-constant-time-means-here) lists what it does not cover. `ct_eq` compares into a `Secret<Bool>`, `ct_select` chooses without a branch, and `.expose()` is the only way out.

```oska
fn round(key: Secret<U32>, data: Bytes) -> Secret<U32> {
    let word = data.read_u32_be(0)
    ((key ^ word) + 1).rotl(8)
}

fn main(io: Stdout) -> Result<(), IoError> {
    var data = Bytes.new()
    data.push_u32_be(258)
    let key: Secret<U32> = Secret.new(1)
    let out = round(key, data).expose().to_int()
    let hex = data.to_hex()
    io.println("{hex} {out}")?
    Ok(())
}
```

```console cmd=run
00000102 66560
```

See [secrets and constant-time code](secrets.md).

## Contracts

`requires` and `ensures` clauses sit between a function's return type and its body, one per line. `ensures |r| ...` binds the return value. A contract may call only pure functions.

```oska
fn halve(n: Int) -> Int
    requires n >= 0
    ensures |r| r <= n
{
    n / 2
}
```

Contracts are checked at runtime, in every build, including `--release`. A false `requires` stops the program with `P0006`, "precondition violated": it points at the call, because the caller broke the contract. A false `ensures` stops it with `P0007`, "postcondition violated": it points at the clause, and the message names the return that broke it, because the function broke its promise. Both quote the condition, exit with code 101, and fail only their own test under `oskac test`. `ensures` is checked on every way out of the function: falling off the end, an early `return`, and a `?` that returns an `Err` or `None`. `r` is that value.

The release check, `oskac check --release`, rejects a **vacuous contract**, one that looks like a promise and says nothing: a clause that is constant `true` or `false` (`E0361`), a clause that compares a value with itself, unless the value is or holds a `Float` or a side holds a call (`E0362`), an `ensures` that never uses the result, unless the result type is `()` (`E0363`), and the `requires` clauses of one function that no integers can meet, as `x > 0` with `x < 0` (`E0364`). An ordinary check accepts them.

A contract must be pure, and it must be a plain condition:

- A contract that calls a function with a capability is rejected (`E0280`).
- A `?` or `return` directly in a clause is rejected (`E0282`), because there is no function to leave. A closure inside a clause may use both for itself.
- If evaluating a clause panics, for example by overflow, that original panic is reported, not a contract violation.
- A function a contract calls keeps its own contract, so contracts compose.

A trait method's contract lives on the trait and binds every impl, whether the call goes through the trait, a qualified call such as `Shape.area(x)`, or a direct `x.area()`. A method of `impl Trait for Type` declares no contract of its own (`E0218`); move the clause to the trait. `main` declares none either (`E0219`), because nothing calls it. A method of an inherent `impl` can declare contracts.

`oskac check --format=json` lists every contract in its `contracts` array, with a **contract status**: `runtime-checked`, `proved` or `counterexample`. Only `runtime-checked` is produced today. There is no prover; the other two names are reserved, so a tool that reads the report keeps working when one exists. `contract_counts` gives the number of contracts with each status. The report format is in the [checker report](../checker.md).

```oska
trait Shape {
    fn scale(self, k: Int) -> Int
        requires k > 0
        ensures |r| r >= 0
}

struct Square { side: Int }

impl Shape for Square {
    fn scale(self, k: Int) -> Int {
        self.side * k
    }
}
```

## Concurrency

Tasks run inside a `scope |s| { ... }` block. `s.spawn(|| work())` starts a task and returns a handle, and `join()` returns its result. A scope does not end until all its tasks have finished, and the scope handle cannot escape the block. `xs.par_map(|x| work(x))` gives the list `xs.map(|x| work(x))` gives, in the same order. Under `oskac run --interpret`, a task that captures no capability may run on another core, and `OSKA_WORKERS=1` runs everything in order. A native run, the default, runs every task in order. On `main` (not yet in a release), on Linux x86-64, `oskac run --workers=<n>` with a count above 1 lets a task that captures no capability run on a worker thread; on the other native targets, parallel tasks are Not built yet. A scope that holds a `Sched`, `scope(t.sched) |s| { ... }`, exists only in tests: the interpreter runs its tasks in an order that the test's seed chooses ([testing](testing.md)), and the native backend refuses it (`E0390`). Running tasks that use capabilities in parallel is Not built yet. There is no `async` or `await`.

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        let a = s.spawn(|| 20)
        let b = s.spawn(|| 22)
        a.join() + b.join()
    }
    io.println("{total}")?
    Ok(())
}
```

```console cmd=run
42
```

Apart from a `scope(t.sched)` in a test, every run gives the result of running the tasks one at a time in the order they were spawned.

## Modules and `std`

One file is one module, and items are private unless marked `pub(pkg)` or `pub`. `use` names a path with `.` as the separator, and its first segment says where a name comes from: `pkg` is this package, `std` the standard library, and any other name a dependency's alias ([packages and modules](packages.md)). There are no glob imports. Most `std` modules run, `std.html`, `std.json`, `std.regex` and `std.store` among them; `std.sql`, `std.proc` and `std.llm` check but do not run yet, so `oskac run` refuses a program that imports one (`E0371`). `oskac doc` lists what they hold, except `std.math` and `std.embedded`.

## Tests

A `test "name" { ... }` item is a top-level test with the built-in value `t`. See [testing](testing.md).

## What is not there yet

These are gaps in this release, so do not write programs that depend on them:

- `std.sql`, `std.proc` and `std.llm` check but do not run (`E0371`). `Net` runs on both backends; a host is an IP address or a DNS name, which both backends resolve with `std.dns`.
- Dependencies work offline only: fetching them from git is Not built yet. Re-exports and renaming of imports are Not built yet. See [packages and modules](packages.md).
- No package manager. `oskac fmt` is the formatter: see the [style guide](style.md).
