// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s schema versions (spec #1073, ticket #1124, ADR 0056). A
//! versioned codec writes the schema version and the fingerprint of its
//! schema in every record's header; an older record is read through
//! upcasters; a version that cannot be read is `Schema` (`S0014`); a codec
//! whose versions break the compatibility rules (`Schema.resolves`, Avro's
//! rules) is `Incompatible` (`S0015`) when the store opens. Each program
//! runs on the interpreter and natively (`common/mod.rs`) and must print
//! the same. The printed errors are the golden file
//! `tests/golden/store_schema.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_schema`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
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

fn item(name: Untrusted<String>, qty: Int) -> Item {{
    Item(name: name, qty: qty, note: "new")
}}

fn show(i: Item) -> Untrusted<String> {{
    let n = i.name
    let q = i.qty
    let note = i.note
    "{{n}} {{q}} {{note}}"
}}

fn write(read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>, name: Untrusted<String>, qty: Int) -> Untrusted<String> {{
    let r = store.open(read, dir, key, codec, |s: store.Store<Item>| {{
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

fn snapshot(read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>) -> Untrusted<String> {{
    let r = store.open(read, dir, key, codec, |s: store.Store<Item>| {{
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

fn dump(read: DirRead, key: Secret<Bytes>, codec: store.Codec<Item>, names: List<Untrusted<String>>) -> Untrusted<String> {{
    match store.read(read, key, codec) {{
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

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("schema key".to_bytes())
{body}
    Ok(())
}}
"#
    )
}

fn run_on(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data")
}

/// Write `name` with `codec` into a fresh world and return the world.
fn written(codec: &str, name: &str, qty: i64) -> FakeHost {
    let mut host = world();
    let out = run_on(
        &mut host,
        &format!("    io.println(write(read, dir, key, {codec}(), \"{name}\", {qty}))?"),
    );
    assert_eq!(out, "wrote\n");
    host
}

fn dump(host: &mut FakeHost, codec: &str, names: &str) -> String {
    run_on(
        host,
        &format!("    io.println(dump(read, key, {codec}(), {names}))?"),
    )
}

#[test]
fn a_versioned_record_carries_its_schema_version_and_fingerprint_in_the_header() {
    let host = written("v1", "a", 1);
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

#[test]
fn an_old_record_reads_through_a_direct_upcaster_and_new_ones_beside_it() {
    let mut host = written("v1", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_direct", r#"["a", "b"]"#),
        "a 3 none\nmissing\n"
    );
    let out = run_on(
        &mut host,
        "    io.println(write(read, dir, key, v2_direct(), \"b\", 4))?",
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
    let out = run_on(&mut host, "    io.println(snapshot(read, dir, key, v1()))?");
    assert_eq!(out, "snapshot\n");
    assert_eq!(dump(&mut host, "v2_function", r#"["a"]"#), "a 3 upcast\n");
    // A snapshot taken under version 2 holds version 2.
    let out = run_on(
        &mut host,
        "    io.println(snapshot(read, dir, key, v2_function()))?",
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
        "S0014 store: unreadable schema: line 1: schema version 0: no upcaster from version 0\n"
    );
}

#[test]
fn an_unknown_tag_is_a_typed_error() {
    let mut host = written("v3", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_direct", r#"["a"]"#),
        "S0014 store: unreadable schema: line 1: schema version 3: newer than the codec's version 2\n"
    );
    // A tag that the codec has no upcaster for.
    let mut host = written("v1", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_without_upcaster", r#"["a"]"#),
        "S0014 store: unreadable schema: line 1: schema version 1: no upcaster from version 1\n"
    );
    // A tagged record and a codec that declares no version.
    assert_eq!(
        dump(&mut host, "plain", r#"["a"]"#),
        "S0014 store: unreadable schema: line 1: schema version 1: the record has a schema version and the codec declares none\n"
    );
    // An error is not a repair: open fails too, and the log is as it was.
    let before = host.file("data/log").expect("the log").to_string();
    let out = run_on(
        &mut host,
        "    io.println(write(read, dir, key, v2_without_upcaster(), \"b\", 1))?",
    );
    assert!(out.starts_with("S0014 "), "{out}");
    assert_eq!(host.file("data/log").expect("the log"), before);
}

#[test]
fn a_schema_that_changed_without_a_new_version_is_refused_by_its_fingerprint() {
    let mut host = written("v1", "a", 3);
    assert_eq!(
        dump(&mut host, "v1_other_schema", r#"["a"]"#),
        "S0014 store: unreadable schema: line 1: schema version 1: the schema of this version is not the one the record was written with\n"
    );
    // The upcaster's declared schema must be the one the record was written with.
    let mut host = written("v1_other_schema", "a", 3);
    assert_eq!(
        dump(&mut host, "v2_direct", r#"["a"]"#),
        "S0014 store: unreadable schema: line 1: schema version 1: the schema of this version is not the one the record was written with\n"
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
    let expected = "S0015 store: incompatible schema: version 1 to 2: $.note: a required field that the old schema does not have\n";
    assert_eq!(dump(&mut host, "v2_strict_direct", r#"["a"]"#), expected);
    let before = host.file("data/log").expect("the log").to_string();
    let out = run_on(
        &mut host,
        "    io.println(write(read, dir, key, v2_strict_direct(), \"b\", 1))?",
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
