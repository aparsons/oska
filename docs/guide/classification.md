# Data classification

Some data must not reach a log, the network or a model prompt: a customer's email, a record from a medical system, a key that is not a `Secret`. Oska lets a program mark text and bytes with a **classification**, and gives each place that data can leave a **ceiling**. The checker refuses a value above a ceiling, so the mistake is a compile error with a stable code and not a review comment ([ADR 0029](../adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md)). This page covers marking, flow, ceilings, `Declassify` and what the feature does not stop. Every program on this page is checked by `oskac` when the documentation is tested, and the output shown is what `oskac run` prints.

Read [the limits](#what-classification-does-not-do) before you rely on a classification. A classification is a way to find mistakes. It is not a proof that data cannot leak.

## The four classifications

There are four, in this order, lowest first:

| Name | Use it for |
|---|---|
| `Public` | Data anyone may see. Plain `String` and `Bytes` are `Public`. |
| `Internal` | Data for your own organization. |
| `Confidential` | Data for named people, such as a customer's email. |
| `Restricted` | The data you handle that needs the most care. |

The names and the order are fixed by the language. Oska does not map them to any standard's scheme.

A classification is a **flag** on text and bytes, like trust in [Untrusted data](untrusted-data.md), and not a wrapper type. Write it where data enters:

```oska fragment
fn lookup(id: Int) -> Classified<String, Confidential> {
    "ada@example.com"
}

fn key_blob() -> Classified<Bytes, Internal> {
    Bytes.new()
}
```

Only `String` and `Bytes` take a classification. `Classified<Int, Internal>` is `E0322`; to mark text inside a container, write it inside, as in `List<Classified<String, Internal>>`. Classification is independent of trust: `Untrusted<Classified<String, Confidential>>` is both, and each flag has its own rule and its own error codes. It is also separate from `Secret`, which keeps its own rules ([Secrets](secrets.md)); a `Secret` is not classified, and a classified value is not secret.

## A value flows up, never down

A value may flow into a slot of the same or a higher classification, never a lower one. A `Public` value can go into a `Confidential` field, and a `Confidential` value cannot go where `String` (`Public`) is required:

```oska error=E0321
fn log_line(line: String) {}

fn show(email: Classified<String, Confidential>) {
    log_line(email)
}
```

The error is `E0321`. It names the value and both classifications. Every text or byte operation in the prelude gives its result the highest classification of its inputs, so slicing, trimming, joining and interpolation cannot launder a classification. A list, map, struct or option keeps the flag of what it holds, and so does a generic's result.

Inspecting classified text gives an `Int` or a `Bool`, and those are unclassified: `len`, `contains` and `parse_int` results can be used freely. That is what lets the program in the next section print how long an email is, and it is also the first known hole, described [below](#what-classification-does-not-do).

## Sinks have ceilings

A **sink** is a capability through which data leaves the program. Each has a **ceiling**, the highest classification it accepts, and the default ceiling is `Public`:

- `Stdout.println`, `Stderr.println` and `dbg` refuse text and bytes above `Public` (`E0323`).
- `Connection.send` and `send_bytes` refuse a value above the ceiling of the `HostConnect` that opened the connection, and so does `HostConnect.exchange_datagram` for its message (`E0328`).
- The `std.llm` `Model` refuses a prompt, its instructions or its data, above its ceiling (`E0323`). `std.llm` checks but has no runtime yet (`E0371`).

File sinks (`DirWrite`, `FileWrite`) have no ceiling yet. The error names the value, its classification, the sink and the ceiling:

```oska error=E0323
fn show(io: Stdout, email: Classified<String, Confidential>) -> Result<(), IoError> {
    io.println(email)
}
```

The refusal holds for a string that interpolates the value, and for a list, struct or option that holds it. The fix is to print something that is not classified, such as a count:

```oska
fn show(io: Stdout, email: Classified<String, Confidential>) -> Result<(), IoError> {
    let n = email.len()
    io.println("email of {n} characters")
}

fn main(io: Stdout) -> Result<(), IoError> {
    let email: Classified<String, Confidential> = "ada@example.com"
    show(io, email)
}
```

```console cmd=run
email of 15 characters
```

The literal `"ada@example.com"` is `Public`, and a `Public` value flows up into the `Confidential` slot.

## Raising a ceiling is a widening

Code cannot raise a ceiling. A ceiling is part of the capability's type, written `HostConnect<Internal>` for a `HostConnect` that may send `Internal` data. It is `Public` when not written, so existing programs mean what they meant before. A program that sends `Confidential` data over the network says so in `main`:

```oska fragment
fn leak(host: HostConnect, email: Classified<String, Confidential>) {
    match host.connect() {
        Ok(c) => { let _ = c.send(email) }
        Err(_) => {}
    }
}
```

That is `E0328`: the connection's ceiling is `Public`. Declaring `host: HostConnect<Confidential>` accepts the send. A capability flows into a slot of the same or a lower ceiling, never a higher one.

Raising a ceiling above the approved authority baseline is a **widening**. [`oskac check --baseline`](cli-reference.md#authority-baseline) exits with 3 on it until a reviewer approves the change with `--update-baseline`, so the raise shows in the diff of the baseline file. The authority report writes a ceiling above `Public` into the capability's entry, such as `HostConnect<Internal>`, and a manifest `[approved]` list may name it too. Lowering a ceiling is a narrowing and never fails.

Attenuation can only lower a ceiling. `host.restrict_classification(Internal)` returns a `HostConnect<Internal>` from a `HostConnect<Confidential>`. A level above the capability's ceiling is `E0329`, and the level is written out (`Internal`, not a variable). `Model.restrict_classification` with a level above `Public` is `E0330`, because the model's ceiling is `Public` unless the baseline raises it.

## Lowering a classification with `Declassify`

Sometimes data must go below its level: a hashed email sent to analytics, a count of records, a name approved for a report. Only code that holds a `Declassify` capability can do that. `main` receives it like any capability and passes it down, and `declass.lower(value, Public)` returns the value at the level written. The level is written out as `Public`, `Internal`, `Confidential`, `Restricted` or `ClassLevel.Public`; a variable is `E0325`. The trust of the value is unchanged.

```oska
fn masked(declass: Declassify, email: Classified<String, Confidential>) -> String {
    let at = email.find("@").unwrap_or(0)
    let first = declass.lower(email.slice(0, 1), Public)
    let domain = declass.lower(email.slice(at, email.len()), Public)
    "{first}***{domain}"
}

fn main(io: Stdout, declass: Declassify) -> Result<(), IoError> {
    let email: Classified<String, Confidential> = "ada@example.com"
    io.println(masked(declass, email))
}
```

```console cmd=run
a***@example.com
```

A function that was not handed a `Declassify` has none to call (`E0221`), and code cannot make one. `lower` is the identity when the program runs, so every backend prints the same.

Declassification is reviewed three ways:

- Each `lower` call is an **audit site**. `oskac audit` lists them under `declassification sites:`, and the report's `audit` array holds them with kind `lower`.
- The authority report lists each function that holds `Declassify`, and the baseline records it. A function that newly holds one is a widening.
- A `Declassify` that nothing uses is `E0296` under `--release` ([ADR 0016](../adr/0016-unused-authority-is-a-release-check-error.md)), so authority is not held for nothing.

An agent clearing errors can pass `Declassify` to every function. The report and `E0296` make that visible; they do not stop it, so review each new holder and each `lower` call.

## What classification does not do

Say this to anyone who reads a classification as a guarantee.

- **Implicit flows are not tracked.** The `Bool` from inspecting classified text is unclassified, so this program is accepted and leaks one bit of the email:

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    let email: Classified<String, Confidential> = "ada@example.com"
    if email.contains("ada") {
        io.println("the email contains ada")?
    }
    Ok(())
}
```

```console cmd=run
the email contains ada
```

- **Timing channels are not covered.** Classification gives no timing guarantee. Constant time is a separate, narrower promise for [secret values](secrets.md), and holds for native code only.
- **Termination channels are not covered.** A program that loops or panics depending on classified data tells an observer the answer by whether it finishes.
- **It is not a standard.** Using the names `Confidential` or `Restricted` does not make a program conform to ISO/IEC 27001, FIPS 199, TLP or any other scheme. The authority report is evidence for a self-assessment ([ADR 0017](../adr/0017-compliance-reports-are-self-assessments.md)), not a certification.

Also out of scope for the first release:

- A classification on `Int`, `Float`, structs or lists as such. Only text and bytes carry one.
- Classifying the results of inspecting classified text, such as `len`.
- A per-package order of classifications, owners and readers, and principals.
- Ceilings on file sinks (`DirWrite`, `FileWrite`), and carrying the flag through `std.json` and `std.sql`, which are follow-ups.
- A full noninterference proof in the Lean model. The model covers the flow rule and the ceiling check.
- Any mapping of the names to a standard in the compliance reports.

## Error codes

| Code | Meaning |
|---|---|
| `E0321` | Classified text flowing into a lower classification. |
| `E0322` | `Classified<T, L>` on a type other than text or bytes, or a bad level. |
| `E0323` | Text or bytes above `Public` passed to `Stdout.println`, `Stderr.println`, `dbg` or a `std.llm` prompt. |
| `E0325` | `declass.lower` with a level that is not written out. |
| `E0326` | `declass.lower` on a value that holds no text or bytes. |
| `E0328` | Text or bytes above a connection's ceiling passed to `send`, `send_bytes` or `exchange_datagram`. |
| `E0329` | `restrict_classification` with a level above the ceiling, or not written out. |
| `E0330` | `restrict_classification` on a `std.llm` `Model` with a level above `Public`. |

Each has an example and a fix in [the checker reference](../checker.md).
