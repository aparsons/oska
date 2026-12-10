// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s schema versions (spec #1073, ticket #1124, ADR 0056). A
//! versioned codec writes the schema version and the fingerprint of its
//! schema in every record's header; an older record is read through
//! upcasters; a version that cannot be read is `Schema` (`S0016`); a codec
//! whose versions break the compatibility rules (`Schema.resolves`, Avro's
//! rules) is `Incompatible` (`S0017`) when the store opens. Each program
//! runs on the interpreter and natively (`common/mod.rs`) and must print
//! the same. The printed errors are the golden file
//! `tests/golden/store_schema.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_schema`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted, without_checkpoint, without_signer};
use oska_run::FakeHost;
use std::path::Path;

/// The record type, the codecs of every version used below, and `main` with
/// `io`, `read` and `dir` on `/data`; `body` runs inside it.
///
/// Version 1 is `{name, qty}`. Version 2 adds an optional `note` (a
/// compatible change, read through `Upcaster.direct`). `strict` is version
/// 2 with a required `note` (an incompatible change when read directly, and
/// fine through a function that adds it).
fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.ed25519
use std.store

struct Item {{ name: Untrusted<String>, qty: Int, note: Untrusted<String> }}

fn v1_to(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
    ])
}}

fn v2_to(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
        json.Member(key: "note", value: json.Value.Text(item.note)),
    ])
}}

fn from_value(v: json.Value) -> Option<Item> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    let note = match v.text("note") {{
        Some(n) => n
        None => "none"
    }}
    Some(Item(name: name, qty: qty, note: note))
}}

fn v1_schema() -> json.Schema {{
    json.Schema.object([
        json.Field.required("name", json.Schema.string()),
        json.Field.required("qty", json.Schema.integer()),
    ])
}}

fn v2_schema() -> json.Schema {{
    json.Schema.object([
        json.Field.required("name", json.Schema.string()),
        json.Field.required("qty", json.Schema.integer()),
        json.Field.optional("note", json.Schema.string()),
    ])
}}

fn strict_schema() -> json.Schema {{
    json.Schema.object([
        json.Field.required("name", json.Schema.string()),
        json.Field.required("qty", json.Schema.integer()),
        json.Field.required("note", json.Schema.string()),
    ])
}}

fn add_note(v: json.Value) -> Option<json.Value> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    Some(json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(qty))),
        json.Member(key: "note", value: json.Value.Text("upcast")),
    ]))
}}

fn refuse(v: json.Value) -> Option<json.Value> {{
    None
}}

fn plain() -> store.Codec<Item> {{
    store.Codec.new(v1_to, from_value)
}}

fn v1() -> store.Codec<Item> {{
    store.Codec.new(v1_to, from_value).versioned(1, v1_schema(), [])
}}

fn v2_direct() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, v2_schema(), [store.Upcaster.direct(1, v1_schema())])
}}

fn v2_function() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, strict_schema(), [store.Upcaster.new(1, v1_schema(), add_note)])
}}

fn v2_strict_direct() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, strict_schema(), [store.Upcaster.direct(1, v1_schema())])
}}

fn v2_refusing() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, v2_schema(), [store.Upcaster.new(1, v1_schema(), refuse)])
}}

fn v2_without_upcaster() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, v2_schema(), [])
}}

fn v3() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(3, v2_schema(), [store.Upcaster.direct(2, v2_schema())])
}}

fn v1_other_schema() -> store.Codec<Item> {{
    store.Codec.new(v1_to, from_value).versioned(1, v2_schema(), [])
}}

fn v1_from_legacy() -> store.Codec<Item> {{
    store.Codec.new(v1_to, from_value).versioned(1, v1_schema(), [store.Upcaster.direct(0, v1_schema())])
}}

fn described() -> json.Schema {{
    json.Schema.object([
        json.Field.required("name", json.Schema.string().describe("the item")),
        json.Field.required("qty", json.Schema.integer().describe("how many")),
    ]).describe("an item")
}}

fn v1_described() -> store.Codec<Item> {{
    store.Codec.new(v1_to, from_value).versioned(1, described(), [])
}}

fn v1_validated() -> store.Codec<Item> {{
    store.Codec.validated(v1_to, from_value).versioned(1, v1_schema(), [])
}}

fn version_zero() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(0, v2_schema(), [])
}}

fn from_the_codecs_version() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, v2_schema(), [store.Upcaster.direct(2, v1_schema())])
}}

fn from_below_zero() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, v2_schema(), [store.Upcaster.direct(0 - 1, v1_schema())])
}}

fn two_from_one_version() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, v2_schema(), [store.Upcaster.direct(1, v1_schema()), store.Upcaster.new(1, v1_schema(), add_note)])
}}

fn direct_with_a_gap() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(3, v2_schema(), [store.Upcaster.direct(1, v1_schema())])
}}

fn v2_from_legacy() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, v2_schema(), [store.Upcaster.direct(0, v1_schema()), store.Upcaster.direct(1, v1_schema())])
}}

fn label_of(cp: store.CheckpointCapability, read: DirRead, key: Secret<Bytes>, codec: store.Codec<Item>) -> Untrusted<String> {{
    match store.read_protected(read, key, codec, cp) {{
        Ok(st) => {{
            match st.label("a") {{
                Some(l) => {{
                    let class = l.classification_name()
                    if l.is_trusted() {{ "{{class}} trusted" }} else {{ "{{class}} untrusted" }}
                }}
                None => "no label"
            }}
        }}
        Err(e) => e.message()
    }}
}}

fn item(name: Untrusted<String>, qty: Int) -> Item {{
    Item(name: name, qty: qty, note: "new")
}}

fn show(i: Item) -> Untrusted<String> {{
    let n = i.name
    let q = i.qty
    let note = i.note
    "{{n}} {{q}} {{note}}"
}}

fn write(cp: store.CheckpointCapability, read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>, name: Untrusted<String>, qty: Int) -> Untrusted<String> {{
    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        match st.put(name, item(name, qty)) {{
            Ok(()) => "wrote"
            Err(e) => e.message()
        }}
    }})
    match r {{
        Ok(text) => text
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            "{{code}} {{message}}"
        }}
    }}
}}

fn snapshot(cp: store.CheckpointCapability, read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>) -> Untrusted<String> {{
    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        match st.snapshot() {{
            Ok(()) => "snapshot"
            Err(e) => e.message()
        }}
    }})
    match r {{
        Ok(text) => text
        Err(e) => e.message()
    }}
}}

fn dump(cp: store.CheckpointCapability, read: DirRead, key: Secret<Bytes>, codec: store.Codec<Item>, names: List<Untrusted<String>>) -> Untrusted<String> {{
    match store.read_protected(read, key, codec, cp) {{
        Ok(st) => {{
            var lines: List<Untrusted<String>> = []
            for name in names {{
                match st.get(name) {{
                    Some(i) => lines.push(show(i))
                    None => lines.push("missing")
                }}
            }}
            "\n".join(lines)
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            "{{code}} {{message}}"
        }}
    }}
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("schema key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
{body}
    Ok(())
}}
"#
    )
}

/// Runs `body` on a store with no checkpoint (see `without_checkpoint`), on
/// the interpreter: a native run costs a compile, so only some steps ask for it.
fn run_on(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false, false)
}

/// The same on the interpreter and natively.
fn run_on_both(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false, true)
}

/// Runs `body` as written, on a store under a checkpoint, on the interpreter.
fn run_protected(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, true, false)
}

/// The same on the interpreter and natively.
fn run_protected_both(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, true, true)
}

/// The program for `body` on a store with no checkpoint: the checkpoint calls
/// are the unprotected ones and the capability, whose signing key costs the
/// interpreter some 0.6 s on every run, is not made.
fn unprotected(body: &str) -> String {
    without_signer(&without_checkpoint(&program(body)))
}

fn run_program(host: &mut FakeHost, body: &str, protected: bool, native: bool) -> String {
    let source = if protected {
        program(body)
    } else {
        unprotected(body)
    };
    let out = if native {
        run_differential(host, &source, &[])
    } else {
        run_interpreted(host, &source, &[])
    };
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// An empty store with no checkpoint. Every open and every commit of a
/// protected store signs, which the interpreter does in some 0.3 s each, and
/// what most of these tests check does not depend on the checkpoint; an
/// empty log is what `open_unprotected` takes for an existing store. The
/// `protected_*` tests run the same on a store under a checkpoint.
fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", "")
}

fn protected_world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// Write `name` with `codec` into a fresh world and return the world.
fn written(codec: &str, name: &str, qty: i64) -> FakeHost {
    let mut host = world();
    let out = run_on(
        &mut host,
        &format!("    io.println(write(cp, read, dir, key, {codec}(), \"{name}\", {qty}))?"),
    );
    assert_eq!(out, "wrote\n");
    host
}

/// The same, on the interpreter and natively.
fn written_both(codec: &str, name: &str, qty: i64) -> FakeHost {
    let mut host = world();
    let out = run_on_both(
        &mut host,
        &format!("    io.println(write(cp, read, dir, key, {codec}(), \"{name}\", {qty}))?"),
    );
    assert_eq!(out, "wrote\n");
    host
}

fn dump(host: &mut FakeHost, codec: &str, names: &str) -> String {
    run_on(
        host,
        &format!("    io.println(dump(cp, read, key, {codec}(), {names}))?"),
    )
}

#[test]
fn a_versioned_record_carries_its_schema_version_and_fingerprint_in_the_header() {
    let host = written_both("v1", "a", 1);
    let log = host.file("data/log").expect("the log");
    let line = log.lines().next().expect("a record");
    assert!(line.contains(r#""schema":1,"fingerprint":""#), "{line}");
    let plain = written("plain", "a", 1);
    let log = plain.file("data/log").expect("the log");
    assert!(
        !log.contains("schema") && !log.contains("fingerprint"),
        "{log}"
    );
}

/// A schema upgrade on a store under a checkpoint: an old record reads
/// through an upcaster, a new one is written beside it, and both read back.
#[test]
fn a_protected_store_reads_an_old_record_through_an_upcaster() {
    let mut host = protected_world();
    let out = run_protected_both(
        &mut host,
        "    io.println(write(cp, read, dir, key, v1(), \"a\", 3))?",
    );
    assert_eq!(out, "wrote\n");
    let out = run_protected(
        &mut host,
        "    io.println(write(cp, read, dir, key, v2_direct(), \"b\", 4))?",
    );
    assert_eq!(out, "wrote\n");
    let out = run_protected(
        &mut host,
        "    io.println(dump(cp, read, key, v2_direct(), [\"a\", \"b\", \"c\"]))?",
    );
    assert_eq!(out, "a 3 none\nb 4 new\nmissing\n");
}

#[test]
fn an_old_record_reads_through_a_direct_upcaster_and_new_ones_beside_it() {
    let mut host = written("v1", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_direct", r#"["a", "b"]"#),
        "a 3 none\nmissing\n"
    );
    let out = run_on(
        &mut host,
        "    io.println(write(cp, read, dir, key, v2_direct(), \"b\", 4))?",
    );
    assert_eq!(out, "wrote\n");
    assert_eq!(
        dump(&mut host, "v2_direct", r#"["a", "b"]"#),
        "a 3 none\nb 4 new\n"
    );
    // The log holds a version 1 and a version 2 record.
    let log = host.file("data/log").expect("the log");
    let tags: Vec<bool> = log.lines().map(|l| l.contains(r#""schema":2,"#)).collect();
    assert_eq!(tags, vec![false, true]);
}

#[test]
fn an_old_record_reads_through_an_upcaster_function() {
    let mut host = written("v1", "a", 3);
    assert_eq!(dump(&mut host, "v2_function", r#"["a"]"#), "a 3 upcast\n");
}

#[test]
fn an_old_record_reads_through_a_snapshot_taken_under_the_old_version() {
    let mut host = written("v1", "a", 3);
    let out = run_on(
        &mut host,
        "    io.println(snapshot(cp, read, dir, key, v1()))?",
    );
    assert_eq!(out, "snapshot\n");
    assert_eq!(dump(&mut host, "v2_function", r#"["a"]"#), "a 3 upcast\n");
    // A snapshot taken under version 2 holds version 2.
    let out = run_on(
        &mut host,
        "    io.println(snapshot(cp, read, dir, key, v2_function()))?",
    );
    assert_eq!(out, "snapshot\n");
    assert_eq!(dump(&mut host, "v2_function", r#"["a"]"#), "a 3 upcast\n");
}

#[test]
fn a_record_with_no_version_is_version_zero() {
    let mut host = written("plain", "a", 3);
    assert_eq!(dump(&mut host, "v1_from_legacy", r#"["a"]"#), "a 3 none\n");
    let out = dump(&mut host, "v1", r#"["a"]"#);
    assert_eq!(
        out,
        "S0016 store: unreadable schema: line 1: schema version 0: no upcaster from version 0\n"
    );
}

#[test]
fn an_unknown_tag_is_a_typed_error() {
    let mut host = written("v3", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_direct", r#"["a"]"#),
        "S0016 store: unreadable schema: line 1: schema version 3: newer than the codec's version 2\n"
    );
    // A tag that the codec has no upcaster for.
    let mut host = written("v1", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_without_upcaster", r#"["a"]"#),
        "S0016 store: unreadable schema: line 1: schema version 1: no upcaster from version 1\n"
    );
    // A tagged record and a codec that declares no version.
    assert_eq!(
        dump(&mut host, "plain", r#"["a"]"#),
        "S0016 store: unreadable schema: line 1: schema version 1: the record has a schema version and the codec declares none\n"
    );
    // An error is not a repair: open fails too, and the log is as it was.
    let before = host.file("data/log").expect("the log").to_string();
    let out = run_on(
        &mut host,
        "    io.println(write(cp, read, dir, key, v2_without_upcaster(), \"b\", 1))?",
    );
    assert!(out.starts_with("S0016 "), "{out}");
    assert_eq!(host.file("data/log").expect("the log"), before);
}

#[test]
fn a_schema_that_changed_without_a_new_version_is_refused_by_its_fingerprint() {
    let mut host = written("v1", "a", 3);
    assert_eq!(
        dump(&mut host, "v1_other_schema", r#"["a"]"#),
        "S0016 store: unreadable schema: line 1: schema version 1: the schema of this version is not the one the record was written with\n"
    );
    // The upcaster's declared schema must be the one the record was written with.
    let mut host = written("v1_other_schema", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_direct", r#"["a"]"#),
        "S0016 store: unreadable schema: line 1: schema version 1: the schema of this version is not the one the record was written with\n"
    );
}

#[test]
fn an_upcaster_that_refuses_a_value_is_a_content_error() {
    let mut host = written("v1", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_refusing", r#"["a"]"#),
        "S0004 store: corrupt log: line 1: an upcaster from version 1 did not accept the value\n"
    );
}

#[test]
fn a_compatible_change_is_accepted_and_an_incompatible_one_is_refused_on_open() {
    // Compatible: an optional field was added (see the direct upcaster above).
    let mut host = written("v1", "a", 3);
    assert_eq!(dump(&mut host, "v2_direct", r#"["a"]"#), "a 3 none\n");
    // Incompatible: a required field was added, and nothing converts old data.
    let expected = "S0017 store: incompatible schema: version 1 to 2: $.note: a required field that the old schema does not have\n";
    assert_eq!(dump(&mut host, "v2_strict_direct", r#"["a"]"#), expected);
    let before = host.file("data/log").expect("the log").to_string();
    let out = run_on(
        &mut host,
        "    io.println(write(cp, read, dir, key, v2_strict_direct(), \"b\", 1))?",
    );
    assert_eq!(out, expected);
    assert_eq!(host.file("data/log").expect("the log"), before);
    // The same change is fine when a function adds the field.
    assert_eq!(dump(&mut host, "v2_function", r#"["a"]"#), "a 3 upcast\n");
}

#[test]
fn schema_resolves_follows_avro_rules_for_a_new_reader_and_old_data() {
    let mut host = world();
    let out = run_on(
        &mut host,
        r#"    let s = json.Schema.string()
    let i = json.Schema.integer()
    let n = json.Schema.number()
    let b = json.Schema.boolean()
    let ab = json.Schema.one_of(["a", "b"])
    let abc = json.Schema.one_of(["a", "b", "c"])
    let cases: List<Result<(), String>> = [
        n.resolves(i),
        i.resolves(n),
        s.resolves(i),
        b.resolves(b),
        abc.resolves(ab),
        ab.resolves(abc),
        s.resolves(ab),
        ab.resolves(s),
        json.Schema.list(n).resolves(json.Schema.list(i)),
        json.Schema.list(i).resolves(json.Schema.list(s)),
        v2_schema().resolves(v1_schema()),
        v1_schema().resolves(v2_schema()),
        strict_schema().resolves(v1_schema()),
        strict_schema().resolves(v2_schema()),
        json.Schema.object([json.Field.optional("qty", i)]).resolves(json.Schema.object([json.Field.required("qty", s)])),
    ]
    for case in cases {
        match case {
            Ok(_) => io.println("ok")?
            Err(why) => io.println(why)?
        }
    }"#,
    );
    assert_eq!(
        out,
        "\
ok
$: was a number, now an integer
$: was an integer, now a string
ok
ok
$: the choice c is no longer accepted
ok
$: was any string, now only some
ok
$[]: was a string, now an integer
ok
ok
$.note: a required field that the old schema does not have
$.note: was optional, now required
$.qty: was a string, now an integer
"
    );
}

#[test]
fn the_schema_errors_print_as_the_golden_file_says() {
    let mut host = world();
    let printed = run_on(
        &mut host,
        r#"    let errors = [
        store.StoreError.Schema(4, 3, "newer than the codec's version 2"),
        store.StoreError.Incompatible(1, "$.note: a required field that the old schema does not have"),
    ]
    for e in errors {
        io.println(e.code())?
        io.println(e.message())?
        io.println(json.encode(e.to_json()))?
    }"#,
    );
    let out = format!("== every schema error\n{printed}");
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_schema.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &out).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        out == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{out}",
        golden.display()
    );
}

/// `line` with `from` in its header replaced by `to`, and hashed again, so
/// only the header's text differs.
fn rewritten(line: &str, from: &str, to: &str) -> String {
    let (_, body) = line.split_once(' ').expect("record");
    assert!(body.contains(from), "{body}");
    let body = body.replacen(from, to, 1);
    let src = format!(
        "use std.sha2\nfn main(io: Stdout) -> Result<(), IoError> {{\n    \
         io.println(sha2.sha256(\"{}\".to_bytes()).to_hex())?\n    Ok(())\n}}\n",
        body.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('{', "\\{")
            .replace('}', "\\}")
    );
    let out = oska_run::run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    format!("{} {body}", out.stdout.trim())
}

#[test]
fn a_description_only_change_still_reads_and_a_structural_one_does_not() {
    let mut host = written("v1", "a", 3);
    assert_eq!(dump(&mut host, "v1_described", r#"["a"]"#), "a 3 none\n");
    // And the other way: records written under descriptions read without them.
    let mut host = written("v1_described", "a", 3);
    assert_eq!(dump(&mut host, "v1", r#"["a"]"#), "a 3 none\n");
    assert_eq!(
        dump(&mut host, "v1_other_schema", r#"["a"]"#),
        "S0016 store: unreadable schema: line 1: schema version 1: the schema of this version is not the one the record was written with\n"
    );
}

#[test]
fn a_codec_that_breaks_the_rules_is_incompatible_before_any_record_is_read() {
    let cases = [
        ("version_zero", "version 0 to 1: the version is not 1 or more"),
        (
            "from_the_codecs_version",
            "version 2 to 3: an upcaster is from a version of 0 up to below the codec's 2",
        ),
        (
            "from_below_zero",
            "version -1 to 0: an upcaster is from a version of 0 up to below the codec's 2",
        ),
        (
            "two_from_one_version",
            "version 1 to 2: two upcasters are from this version",
        ),
        (
            "direct_with_a_gap",
            "version 1 to 2: a gap: there is no upcaster from version 2, so the next schema is not known",
        ),
    ];
    for (codec, why) in cases {
        let mut host = world();
        assert_eq!(
            dump(&mut host, codec, r#"["a"]"#),
            format!("S0017 store: incompatible schema: {why}\n"),
            "{codec}"
        );
        let out = run_on(
            &mut host,
            &format!("    io.println(write(cp, read, dir, key, {codec}(), \"a\", 1))?"),
        );
        assert_eq!(
            out,
            format!("S0017 store: incompatible schema: {why}\n"),
            "{codec}"
        );
        // The store has no checkpoint, so its log starts as an empty file.
        assert!(
            host.file("data/log").is_none_or(|log| log.is_empty()),
            "{codec}: nothing is written"
        );
    }
}

#[test]
fn a_snapshot_is_tagged_and_read_by_its_version_and_fingerprint() {
    let mut host = written("v1", "a", 3);
    run_on(
        &mut host,
        "    io.println(snapshot(cp, read, dir, key, v1()))?",
    );
    // The snapshot is the only file with the record: the log keeps its last line.
    assert_eq!(dump(&mut host, "v1", r#"["a"]"#), "a 3 none\n");
    assert_eq!(
        dump(&mut host, "v1_other_schema", r#"["a"]"#),
        "S0016 store: unreadable schema: schema version 1: the schema of this version is not the one the record was written with\n"
    );
    assert_eq!(
        dump(&mut host, "plain", r#"["a"]"#),
        "S0016 store: unreadable schema: schema version 1: the record has a schema version and the codec declares none\n"
    );
    assert_eq!(
        dump(&mut host, "v2_without_upcaster", r#"["a"]"#),
        "S0016 store: unreadable schema: schema version 1: no upcaster from version 1\n"
    );
}

#[test]
fn a_label_and_trust_flag_survive_an_upcast() {
    let mut host = written("v1_validated", "a", 3);
    assert_eq!(
        run_on(
            &mut host,
            "    io.println(label_of(cp, read, key, v2_direct()))?"
        ),
        "public trusted\n"
    );
    let mut host = written("v1", "a", 3);
    assert_eq!(
        run_on(
            &mut host,
            "    io.println(label_of(cp, read, key, v2_function()))?"
        ),
        "public untrusted\n"
    );
}

#[test]
fn a_schema_version_that_is_not_one_or_more_is_content_in_a_header() {
    let host = written("v1", "a", 3);
    let line = host
        .file("data/log")
        .expect("the log")
        .lines()
        .next()
        .expect("a record")
        .to_string();
    for (to, why) in [
        ("\"schema\":0", "the schema version is not 1 or more"),
        ("\"schema\":-2", "the schema version is not 1 or more"),
        (
            "\"schema\":\"one\"",
            "the schema version is not a whole number",
        ),
    ] {
        let changed = rewritten(&line, "\"schema\":1", to);
        let mut host = world().with_file("data/log", &format!("{changed}\n"));
        assert_eq!(
            dump(&mut host, "v1", r#"["a"]"#),
            format!("S0004 store: corrupt log: line 1: {why}\n"),
            "{to}"
        );
    }
}

#[test]
fn the_format_version_stays_2_and_an_untagged_reader_refuses_a_tagged_store() {
    let mut host = written("v1", "a", 3);
    let log = host.file("data/log").expect("the log");
    assert!(log.contains(r#""format":2,"#), "{log}");
    assert_eq!(
        dump(&mut host, "plain", r#"["a"]"#),
        "S0016 store: unreadable schema: line 1: schema version 1: the record has a schema version and the codec declares none\n"
    );
}

/// Stores written by the build before schema versions (no `schema` and no
/// `fingerprint` in any header or snapshot): the fixtures of #1049, a
/// snapshot at record 3 with the log from record 4 (`store_v0`) and a log of
/// five records (`store_v0_log`), under the key "hardening key". They were
/// written by older code, not by this code's unversioned codec.
fn old_stores() -> [(&'static str, FakeHost); 2] {
    [
        (
            "snapshot",
            FakeHost::new()
                .with_dir("data")
                .with_dir("cp")
                .with_file("data/log", include_str!("fixtures/store_v0/log"))
                .with_file("data/snapshot", include_str!("fixtures/store_v0/snapshot")),
        ),
        (
            "log",
            FakeHost::new()
                .with_dir("data")
                .with_dir("cp")
                .with_file("data/log", include_str!("fixtures/store_v0_log/log")),
        ),
    ]
}

fn run_old(host: &mut FakeHost, body: &str) -> String {
    run_old_with(host, body, false)
}

/// The same on the interpreter and natively.
fn run_old_both(host: &mut FakeHost, body: &str) -> String {
    run_old_with(host, body, true)
}

fn run_old_with(host: &mut FakeHost, body: &str, native: bool) -> String {
    // A store from before checkpoints: opened without one, read without one.
    let src = without_signer(
        &program(body)
            .replace("schema key", "hardening key")
            .replace(
                "store.open(read, dir, key, codec, cp,",
                "store.open_unprotected(read, dir, key, codec,",
            )
            .replace(
                "store.read_protected(read, key, codec, cp)",
                "store.read(read, key, codec)",
            ),
    );
    let out = if native {
        run_differential(host, &src, &[])
    } else {
        run_interpreted(host, &src, &[])
    };
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

#[test]
fn a_store_written_before_schema_versions_opens_and_reads_through_version_zero() {
    for (name, mut host) in old_stores() {
        let names = r#"["k1", "k2", "k3"]"#;
        let want = "k1 3 none\nmissing\nk3 4 none\n";
        let read = |host: &mut FakeHost, codec: &str| {
            run_old(
                host,
                &format!("    io.println(dump(cp, read, key, {codec}(), {names}))?"),
            )
        };
        assert_eq!(read(&mut host, "plain"), want, "{name}");
        assert_eq!(read(&mut host, "v1_from_legacy"), want, "{name}");
        let refused = read(&mut host, "v1");
        assert!(
            refused.starts_with("S0016 store: unreadable schema: ")
                && refused.ends_with("schema version 0: no upcaster from version 0\n"),
            "{name}: {refused}"
        );
        // A versioned codec writes beside the old records, and all read.
        let wrote = run_old_both(
            &mut host,
            "    io.println(write(cp, read, dir, key, v2_from_legacy(), \"b\", 5))?",
        );
        assert_eq!(wrote, "wrote\n", "{name}");
        let out = run_old(
            &mut host,
            "    io.println(dump(cp, read, key, v2_from_legacy(), [\"k1\", \"k3\", \"b\"]))?",
        );
        assert_eq!(out, "k1 3 none\nk3 4 none\nb 5 new\n", "{name}");
        // The old code's reader (no version) now refuses the tagged record.
        let out = read(&mut host, "plain");
        assert!(out.starts_with("S0016 "), "{name}: {out}");
    }
}

#[test]
fn history_shows_old_versions_upcast_with_their_actor_and_new_ones_beside_them() {
    let mut host = world();
    let out = run_on(
        &mut host,
        r#"    let r = store.open(read, dir, key, v1(), cp, |s: store.Store<Item>| {
        var st = s
        st.set_actor("alice")
        let _ = st.put("a", item("a", 1))
        "ok"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#,
    );
    assert_eq!(out, "ok\n");
    let out = run_on(
        &mut host,
        r#"    let hist = store.History.new(read, "")
    let r = store.open(read, dir, key, v2_function(), cp, |s: store.Store<Item>| {
        var st = s
        st.set_actor("bob")
        let _ = st.put("a", item("a", 2))
        match st.history(hist, "a", 0, 10) {
            Ok(p) => {
                var lines: List<Untrusted<String>> = []
                for v in p.items {
                    let actor = v.actor
                    let seq = v.seq
                    match v.value {
                        Some(i) => {
                            let text = show(i)
                            lines.push("{seq} {actor} {text}")
                        }
                        None => lines.push("{seq} {actor} -")
                    }
                }
                "\n".join(lines)
            }
            Err(e) => e.message()
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#,
    );
    assert_eq!(out, "2 bob a 2 new\n1 alice a 1 upcast\n");
}
