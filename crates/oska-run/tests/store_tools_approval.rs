// SPDX-License-Identifier: Apache-2.0
//! The write tools of `std.store`'s toolsets follow the approval rules of
//! `std.mcp` (#1136, spec #1074, ADR 0081 and 0079): a toolset that requires
//! approval writes nothing without one; the approval is for exactly one
//! write, named by the summary and details the approver was shown; a tool
//! never consumes an approval it was not given (a read tool, another write,
//! a refused request); and an approval is single use. Each program runs on the
//! interpreter and natively (`common/mod.rs`). The approver is the terminal
//! one, reading its answers from the test's standard input.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::FakeHost;

const SECRET: &str = "TOPSECRETVALUE";

/// `main` (with an `approver` over the test's stdin and stderr) with a store of `Item` open for writing on `/data`; `body` runs
/// inside the closure that holds the store `st` (a `var`), with three
/// records `a/1`, `a/2` and `b/1`, and its last expression is printed. The
/// helpers `args` (JSON text to a value) and `show` (a tool result as a line)
/// are in scope, and so are `projection`, `schema`, `codec`, `all`, and
/// `disk(read, key, codec, cp)`, a reader of the log as it is on disk now
/// (`st` is the closure's own copy and does not see a write that a tool did).
fn program(body: &str) -> String {
    format!(
        r#"use std.approval.{{Approver}}
use std.json
use std.mcp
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

fn schema() -> json.Schema {{
    json.Schema.object([
        json.Field.required("name", json.Schema.string()),
        json.Field.required("qty", json.Schema.integer()),
        json.Field.required("secret", json.Schema.string()),
    ])
}}

fn item(q: Int) -> Item {{
    Item(name: "n{{q}}", qty: q, secret: "{SECRET}")
}}

fn args(text: String) -> json.Value {{
    match json.parse(text) {{
        Ok(v) => v
        Err(_) => json.Value.Null
    }}
}}

fn show(r: mcp.ToolResult) -> String {{
    let state = if r.is_error() {{ "error" }} else {{ "ok" }}
    let content = r.content()
    "{{state}}: {{content}}".assume_trusted()
}}

fn disk(read: DirRead, key: Secret<Bytes>, codec: store.Codec<Item>, cp: store.CheckpointCapability) -> Option<store.Reader<Item>> {{
    match store.read_protected(read, key, codec, cp) {{
        Ok(r) => Some(r)
        Err(_) => None
    }}
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs, stdin: Stdin, stderr: Stderr) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("tools key".to_bytes())
    let approver = Approver.terminal(stdin, stderr)
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let projection = store.Projection.removing(codec, ["secret"])
    let all: store.Query<Item> = store.Query.all()
    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        let _ = st.put("a/1", item(1))
        let _ = st.put("a/2", item(2))
        let _ = st.put("b/1", item(3))
{body}
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}
    Ok(())
}}
"#
    )
}

fn host() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

fn output(body: &str, stdin: &str) -> String {
    run(body, stdin).0
}

/// What `body` printed and what it wrote to standard error (the questions
/// the approver asked), with `stdin` as the person's answers.
fn run(body: &str, stdin: &str) -> (String, String) {
    let mut h = host().with_stdin(stdin);
    let src = program(body);
    let out = run_differential(&mut h, &src, &[]);
    let seen: Vec<String> = out
        .diagnostics
        .iter()
        .map(|d| {
            format!(
                "{} {}: {:?}",
                d.code,
                d.message,
                src.get(d.span.start..d.span.end)
            )
        })
        .collect();
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{seen:#?}\n{out:#?}"
    );
    (out.stdout, out.stderr)
}

/// Two writes and their arguments, as Oska text: `put1` writes `a/1` over
/// revision 1, `put2` writes `a/2` over revision 2, `del1` deletes `a/1`.
const ARGS: &str = r#"        let put1 = args("\{\"key\":\"a/1\",\"rev\":1,\"value\":\{\"name\":\"new\",\"qty\":9,\"secret\":\"s\"\}\}")
        let put2 = args("\{\"key\":\"a/2\",\"rev\":2,\"value\":\{\"name\":\"new\",\"qty\":9,\"secret\":\"s\"\}\}")
        let del1 = args("\{\"key\":\"a/1\",\"rev\":1\}")
        let tools = store.ScopedTools.new(st.within("a/"), codec, schema(), projection, all).requiring_approval()
"#;

/// The text of `a/1` on disk now, for a body's last line.
const NAME_OF_A1: &str = r#"        let on_disk = || {
            match disk(read, key, codec, cp) {
                Some(r) => match r.get("a/1") {
                    Some(i) => i.name
                    None => "none"
                }
                None => "no log"
            }
        }"#;

fn with(body: &str) -> String {
    format!("{ARGS}{NAME_OF_A1}\n{body}")
}

#[test]
fn a_write_tool_without_an_approval_does_not_write() {
    let text = output(
        &with(
            r#"        let a = show(tools.call("store_put", put1))
        let b = show(tools.call("store_delete", del1))
        let n = match disk(read, key, codec, cp) { Some(r) => r.len()
            None => -1 }
        let now = on_disk()
        "{a}\n{b}\n{n} {now}""#,
        ),
        "y\ny\n",
    );
    assert_eq!(
        text,
        "error: store_put needs an approval\nerror: store_delete needs an approval\n3 n1\n"
    );
}

#[test]
fn an_approved_write_runs_and_the_question_names_the_key_and_the_operation() {
    let (text, asked) = run(
        &with(
            r#"        let put = match tools.ask(approver, "store_put", put1) {
            Ok(approval) => show(tools.call_approved("store_put", put1, approval))
            Err(m) => "no: {m}".assume_trusted()
        }
        let gone = match tools.ask(approver, "store_delete", del1) {
            Ok(approval) => show(tools.call_approved("store_delete", del1, approval))
            Err(m) => "no: {m}".assume_trusted()
        }
        "{put}\n{gone}""#,
        ),
        "y\ny\n",
    );
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("ok: "), "{text}");
    assert!(lines[1].starts_with("error: S0012"), "{text}");
    assert!(
        asked.starts_with(
            "approval needed: \"store_put: write the record under the key in the first detail\"\n  \"key: a/1\"\n  \"rev: 1\"\n  \"value: "
        ),
        "{asked}"
    );
    assert!(
        asked.contains("approval needed: \"store_delete: delete the record under the key in the first detail\"\n  \"key: a/1\"\n  \"rev: 1\"\napprove? [y/N]\n"),
        "{asked}"
    );
}

#[test]
fn a_refused_question_gives_no_approval_and_writes_nothing() {
    let (text, asked) = run(
        &with(
            r#"        let r = match tools.ask(approver, "store_put", put1) {
            Ok(_) => "approved"
            Err(m) => "{m}".assume_trusted()
        }
        let bad = match tools.ask(approver, "store_put", args("\{\"key\":\"a/1\"\}")) {
            Ok(_) => "approved"
            Err(m) => "{m}".assume_trusted()
        }
        let get = match tools.ask(approver, "store_get", put1) {
            Ok(_) => "approved"
            Err(m) => "{m}".assume_trusted()
        }
        let now = on_disk()
        "{r}\n{bad}\n{get}\n{now}""#,
        ),
        "n\n",
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "not approved");
    assert!(lines[1].contains("rev is required"), "{text}");
    assert_eq!(lines[2], "store_get is not a write tool");
    assert_eq!(lines[3], "n1");
    // Only the first request reached the approver.
    assert_eq!(asked.matches("approval needed").count(), 1, "{asked}");
}

#[test]
fn attack_an_approval_is_for_one_write_and_is_single_use() {
    let text = output(
        &with(
            r#"        match tools.ask(approver, "store_put", put1) {
            Ok(approval) => {
                // Another key, another operation and a read are refused and leave it unused.
                let other_key = show(tools.call_approved("store_put", put2, approval))
                let other_op = show(tools.call_approved("store_delete", del1, approval))
                let read = show(tools.call_approved("store_get", args("\{\"key\":\"a/1\"\}"), approval))
                let unknown = show(tools.call_approved("store_nope", put1, approval))
                let bad = show(tools.call_approved("store_put", args("\{\"key\":\"a/1\"\}"), approval))
                let untouched = on_disk()
                let used = show(tools.call_approved("store_put", put1, approval))
                let after = on_disk()
                let again = show(tools.call_approved("store_put", put1, approval))
                "{other_key}\n{other_op}\n{read}\n{unknown}\n{bad}\n{untouched}\n{used}\n{after}\n{again}"
            }
            Err(m) => "no: {m}".assume_trusted()
        }"#,
        ),
        "y\n",
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "error: approval does not match: it was given for a different action"
    );
    assert_eq!(lines[1], lines[0]);
    assert!(lines[2].starts_with("ok: {\"key\":\"a/1\""), "{text}");
    assert_eq!(lines[3], "error: no such tool");
    assert!(lines[4].starts_with("error: rev is required"), "{text}");
    // After every refusal nothing was written, and the approval still works once.
    assert_eq!(lines[5], "n1");
    assert!(lines[6].starts_with("ok: "), "{text}");
    assert_eq!(lines[7], "new");
    assert_eq!(
        lines[8],
        "error: approval already used: one approval covers one action"
    );
}

#[test]
fn attack_an_approval_given_to_a_changed_record_or_revision_is_refused() {
    let text = output(
        &with(
            r#"        let other_value = args("\{\"key\":\"a/1\",\"rev\":1,\"value\":\{\"name\":\"evil\",\"qty\":9,\"secret\":\"s\"\}\}")
        let other_rev = args("\{\"key\":\"a/1\",\"rev\":5,\"value\":\{\"name\":\"new\",\"qty\":9,\"secret\":\"s\"\}\}")
        match tools.ask(approver, "store_put", put1) {
            Ok(approval) => {
                let a = show(tools.call_approved("store_put", other_value, approval))
                let b = show(tools.call_approved("store_put", other_rev, approval))
                let now = on_disk()
                "{a}\n{b}\n{now}"
            }
            Err(m) => "no: {m}".assume_trusted()
        }"#,
        ),
        "y\n",
    );
    assert_eq!(
        text,
        "error: approval does not match: it was given for a different action\n\
         error: approval does not match: it was given for a different action\nn1\n"
    );
}

#[test]
fn attack_the_inbox_consumes_only_an_approval_given_for_an_append() {
    let text = output(
        r#"        let inbox = store.InboxTools.new(st.inbox(), codec, schema()).requiring_approval()
        let scoped = store.ScopedTools.new(st.within("a/"), codec, schema(), projection, all).requiring_approval()
        let put1 = args("\{\"key\":\"a/1\",\"rev\":1,\"value\":\{\"name\":\"new\",\"qty\":9,\"secret\":\"s\"\}\}")
        let append = args("\{\"key\":\"c/1\",\"value\":\{\"name\":\"in\",\"qty\":1,\"secret\":\"s\"\}\}")
        let plain = show(inbox.call("store_append", append))
        let count = match disk(read, key, codec, cp) { Some(r) => r.len()
            None => -1 }
        let first = match scoped.ask(approver, "store_put", put1) {
            Ok(approval) => show(inbox.call_approved("store_append", append, approval))
            Err(m) => "no: {m}".assume_trusted()
        }
        let second = match inbox.ask(approver, "store_append", append) {
            Ok(approval) => {
                let ok = show(inbox.call_approved("store_append", append, approval))
                let again = show(inbox.call_approved("store_append", append, approval))
                "{ok}\n{again}"
            }
            Err(m) => "no: {m}".assume_trusted()
        }
        let n = match disk(read, key, codec, cp) { Some(r) => r.len()
            None => -1 }
        "{plain}\n{count}\n{first}\n{second}\n{n}""#,
        "y\ny\n",
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "error: store_append needs an approval");
    assert_eq!(lines[1], "3");
    assert_eq!(
        lines[2],
        "error: approval does not match: it was given for a different action"
    );
    assert!(lines[3].starts_with("ok: "), "{text}");
    assert_eq!(
        lines[4],
        "error: approval already used: one approval covers one action"
    );
    assert_eq!(lines[5], "4");
}
