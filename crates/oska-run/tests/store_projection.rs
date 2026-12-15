// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s redacting projections (#1134, spec #1074, ADR 0081): a read
//! for a model is a projection of the record with named fields removed. The
//! removal happens before anything is built for the model, so the removed
//! field never appears in the output (the attack test, with a control that
//! shows the secret is in the unprojected read), the projection carries the
//! record's label and trust flag (a projection is attenuation of a read and
//! never lowers a label), and a name that is not a field of the record is the
//! typed error `S0035` (`NoField`). Each program runs on the interpreter, and
//! the golden file `tests/golden/store_projection.txt` is what they print;
//! regenerate it with `UPDATE_GOLDEN=1 cargo test -p oska-run --test
//! store_projection`. One program also runs natively (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted};
use oska_run::FakeHost;
use std::sync::OnceLock;

const SECRET: &str = "TOPSECRETVALUE";

/// `main` with `io`, `read` and `dir` on `/data`, `key`, `cp`, the untrusted
/// codec `codec` and the validating codec `vcodec`; `body` runs inside it.
fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.ed25519
use std.store

struct Item {{ name: Untrusted<String>, qty: Int, secret: Untrusted<String> }}

fn to_value(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
        json.Member(key: "secret", value: json.Value.Text(item.secret)),
    ])
}}

fn from_value(v: json.Value) -> Option<Item> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    let secret = v.text("secret")?
    Some(Item(name: name, qty: qty, secret: secret))
}}

fn valid(v: json.Value) -> Option<Item> {{
    let item = from_value(v)?
    if item.name == "pen" || item.name == "ink" {{ Some(item) }} else {{ None }}
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn label_text(l: store.Label) -> String {{
    let c = l.classification_name()
    if l.is_trusted() {{ "{{c}} trusted" }} else {{ "{{c}} untrusted" }}
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("projection key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let vcodec = store.Codec.validated(to_value, valid)
{body}
    Ok(())
}}
"#
    )
}

fn run_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn run_differential_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

const WRITE: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "pen", qty: 3, secret: "TOPSECRETVALUE"))
        let _ = st.put("b", Item(name: "ink", qty: 5, secret: "TOPSECRETVALUE"))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;

/// The same two records through the validating codec: their label is trusted.
const WRITE_TRUSTED: &str = r#"    let r = store.open(read, dir, key, vcodec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "pen", qty: 3, secret: "TOPSECRETVALUE"))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;

const FILES: [&str; 3] = ["data/log", "data/protected", "cp/checkpoint"];

fn fresh(name: &'static str, write: &'static str) -> FakeHost {
    static UNTRUSTED: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    static TRUSTED: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    let cell = if name == "untrusted" {
        &UNTRUSTED
    } else {
        &TRUSTED
    };
    let files = cell.get_or_init(|| {
        let mut host = FakeHost::new().with_dir("data").with_dir("cp");
        assert_eq!(run_with(&mut host, write), "done\n");
        FILES
            .into_iter()
            .map(|n| (n, host.file(n).expect("a file").to_string()))
            .collect()
    });
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    for (n, text) in files {
        host = host.with_file(n, text);
    }
    host
}

fn written() -> FakeHost {
    fresh("untrusted", WRITE)
}

fn written_trusted() -> FakeHost {
    fresh("trusted", WRITE_TRUSTED)
}

/// Project record `a` removing `fields`, and print it with its label.
fn projected(codec: &str, fields: &str) -> String {
    format!(
        r#"    match store.read_protected(read, key, {codec}, cp) {{
        Ok(rd) => {{
            let p = store.Projection.removing({codec}, {fields})
            match rd.project("a", p) {{
                Ok(Some(row)) => {{
                    let text = json.encode(row.value)
                    let label = label_text(row.label)
                    io.println("{{text}} | {{label}}")?
                }}
                Ok(None) => io.println("no record")?
                Err(e) => {{
                    let code = e.code()
                    let message = e.message()
                    io.println("{{code}} {{message}}")?
                }}
            }}
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// Project every record removing `fields`.
fn projected_scan(fields: &str) -> String {
    format!(
        r#"    match store.read_protected(read, key, codec, cp) {{
        Ok(rd) => {{
            let p = store.Projection.removing(codec, {fields})
            match rd.project_scan(store.Query.all(), 10, p) {{
                Ok(rows) => {{
                    for row in rows {{
                        let k = row.key
                        let text = json.encode(row.value)
                        let label = label_text(row.label)
                        io.println("{{k}}: {{text}} | {{label}}")?
                    }}
                }}
                Err(e) => io.println(e.message())?
            }}
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// The record unprojected, as a control: the secret is in what a plain read
/// holds, so the attack test below is red if the projection left it in.
const CONTROL: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            match rd.get("a") {
                Some(item) => {
                    let text = json.encode(to_value(item))
                    io.println(text)?
                }
                None => io.println("no record")?
            }
        }
        Err(e) => io.println(e.message())?
    }"#;

#[test]
fn a_removed_field_never_appears_in_the_output() {
    let mut host = written();
    // Control: the unprojected read holds the secret and the field's name.
    let plain = run_differential_with(&mut host, CONTROL);
    assert!(
        plain.contains(SECRET) && plain.contains("secret"),
        "{plain}"
    );

    // A projection removing it holds neither, by `project` and by
    // `project_scan`, and keeps the other fields.
    let one = run_differential_with(&mut host, &projected("codec", "[\"secret\"]"));
    assert!(!one.contains(SECRET) && !one.contains("secret"), "{one}");
    assert!(one.contains("pen") && one.contains("qty"), "{one}");
    let all = run_differential_with(&mut host, &projected_scan("[\"secret\"]"));
    assert!(!all.contains(SECRET) && !all.contains("secret"), "{all}");
    assert_eq!(all.lines().count(), 2, "{all}");

    // Removing another field leaves the secret where it was: the removal is
    // by the name given, not by a general mask.
    let other = run_differential_with(&mut host, &projected("codec", "[\"qty\"]"));
    assert!(other.contains(SECRET) && !other.contains("qty"), "{other}");

    // Removing every field leaves an empty object, still with the label.
    let none = run_differential_with(
        &mut host,
        &projected("codec", "[\"name\", \"qty\", \"secret\"]"),
    );
    assert_eq!(none, "{} | public untrusted\n");
}

#[test]
fn a_projection_keeps_the_label_and_the_trust_flag_of_the_record() {
    let mut host = written();
    assert_eq!(
        run_differential_with(&mut host, &projected("codec", "[\"secret\"]")),
        "{\"name\":\"pen\",\"qty\":3} | public untrusted\n"
    );
    // A record written through the validating codec stays trusted, and a
    // projection that removes its text fields does not change that.
    let mut host = written_trusted();
    assert_eq!(
        run_differential_with(&mut host, &projected("vcodec", "[\"secret\"]")),
        "{\"name\":\"pen\",\"qty\":3} | public trusted\n"
    );
    assert_eq!(
        run_differential_with(&mut host, &projected("vcodec", "[\"name\", \"secret\"]")),
        "{\"qty\":3} | public trusted\n"
    );
}

#[test]
fn a_name_that_is_not_a_field_is_a_typed_error_and_nothing_is_read_out() {
    let mut host = written();
    let got = run_differential_with(&mut host, &projected("codec", "[\"secrect\"]"));
    assert_eq!(
        got,
        "S0035 store: projection: the record has no field named secrect\n"
    );
    assert!(!got.contains(SECRET), "{got}");
    // One unknown name among known ones refuses the whole projection.
    let got = run_differential_with(&mut host, &projected("codec", "[\"secret\", \"nope\"]"));
    assert!(got.starts_with("S0035 "), "{got}");
    let got = run_differential_with(&mut host, &projected_scan("[\"nope\"]"));
    assert_eq!(
        got,
        "store: projection: the record has no field named nope\n"
    );
    assert!(!got.contains(SECRET), "{got}");
}

#[test]
fn a_projection_writes_nothing() {
    let mut host = written();
    let before: Vec<String> = FILES
        .into_iter()
        .map(|n| host.file(n).expect("a file").to_string())
        .collect();
    let _ = run_differential_with(&mut host, &projected("codec", "[\"secret\"]"));
    let after: Vec<String> = FILES
        .into_iter()
        .map(|n| host.file(n).expect("a file").to_string())
        .collect();
    assert_eq!(before, after);
}

#[test]
fn projection_output_matches_its_golden_file() {
    let mut out = String::new();
    for (name, trusted, body) in [
        ("secret removed", false, projected("codec", "[\"secret\"]")),
        (
            "two fields removed",
            false,
            projected("codec", "[\"name\", \"secret\"]"),
        ),
        ("nothing removed", false, projected("codec", "[]")),
        ("scan", false, projected_scan("[\"secret\"]")),
        ("trusted record", true, projected("vcodec", "[\"secret\"]")),
        ("unknown field", false, projected("codec", "[\"nope\"]")),
    ] {
        let mut host = if trusted {
            written_trusted()
        } else {
            written()
        };
        out.push_str(&format!("== {name}\n"));
        out.push_str(&run_differential_with(&mut host, &body));
    }
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_projection.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &out).expect("write golden");
    }
    let want = std::fs::read_to_string(&path).expect("golden file");
    assert_eq!(out, want);
}
