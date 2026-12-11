// SPDX-License-Identifier: Apache-2.0
//! `oskac lsp` (spec #275), protocol layer: the real server over standard
//! input and output, driven by a fake editor (`common/lsp.rs`). The tests
//! write protocol messages and assert on what comes back; they never call
//! the server's internals.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::lsp::{frame, Editor};
use common::portable::Scratch;
use oska_syntax::JsonValue;

fn code(reply: &JsonValue) -> Option<String> {
    match reply.get("error")?.get("code")? {
        JsonValue::Number(n) => Some(n.clone()),
        _ => None,
    }
}

#[test]
fn initialize_shutdown_and_exit_end_with_0() {
    let dir = Scratch::new("oskac", "lsp-lifecycle");
    let mut editor = Editor::start(&dir);
    let reply = editor.initialize();
    let result = reply.get("result").expect("a result");
    assert_eq!(
        result
            .get("serverInfo")
            .and_then(|i| i.get("name"))
            .and_then(JsonValue::as_str),
        Some("oskac")
    );
    assert_eq!(
        editor.call("shutdown", "null").get("result"),
        Some(&JsonValue::Null)
    );
    editor.notify("exit", "null");
    assert_eq!(editor.wait(), Some(0));
    assert!(editor.output_ended());
}

#[test]
fn exit_without_shutdown_ends_with_1() {
    let dir = Scratch::new("oskac", "lsp-exit-alone");
    let mut editor = Editor::start(&dir);
    editor.initialize();
    editor.notify("exit", "null");
    assert_eq!(editor.wait(), Some(1));
}

#[test]
fn closed_input_ends_the_server_cleanly() {
    let dir = Scratch::new("oskac", "lsp-closed-input");
    let mut editor = Editor::start(&dir);
    editor.initialize();
    let (status, stderr) = editor.finish();
    assert_eq!(status, Some(0), "stderr: {stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[test]
fn a_request_before_initialize_gets_32002() {
    let dir = Scratch::new("oskac", "lsp-early");
    let mut editor = Editor::start(&dir);
    let reply = editor.call("textDocument/hover", "{}");
    assert_eq!(code(&reply).as_deref(), Some("-32002"));
    // `initialize` still works afterwards.
    assert!(editor.initialize().get("result").is_some());
}

#[test]
fn an_unknown_method_gets_method_not_found() {
    let dir = Scratch::new("oskac", "lsp-unknown");
    let mut editor = Editor::start(&dir);
    editor.initialize();
    let reply = editor.call("textDocument/rename", "{}");
    assert_eq!(code(&reply).as_deref(), Some("-32601"));
    // An unknown notification gets no reply: the next message is the next
    // request's.
    editor.notify("$/setTrace", "{}");
    let reply = editor.call("shutdown", "null");
    assert_eq!(reply.get("result"), Some(&JsonValue::Null));
}

#[test]
fn a_request_after_shutdown_is_refused() {
    let dir = Scratch::new("oskac", "lsp-after-shutdown");
    let mut editor = Editor::start(&dir);
    editor.initialize();
    editor.call("shutdown", "null");
    let reply = editor.call("textDocument/hover", "{}");
    assert_eq!(code(&reply).as_deref(), Some("-32600"));
}

#[test]
fn string_ids_come_back_as_written() {
    let dir = Scratch::new("oskac", "lsp-string-id");
    let mut editor = Editor::start(&dir);
    editor.send("{\"jsonrpc\":\"2.0\",\"id\":\"a-1\",\"method\":\"initialize\",\"params\":{}}");
    let reply = editor.next();
    assert_eq!(reply.get("id").and_then(JsonValue::as_str), Some("a-1"));
}

#[test]
fn bad_json_in_a_frame_is_answered_and_the_server_goes_on() {
    let dir = Scratch::new("oskac", "lsp-bad-json");
    let mut editor = Editor::start(&dir);
    editor.send("{not json");
    assert_eq!(code(&editor.next()).as_deref(), Some("-32700"));
    editor.send("[1,2]");
    assert_eq!(code(&editor.next()).as_deref(), Some("-32600"));
    editor.write_raw(&frame("\"just a string\""));
    assert_eq!(code(&editor.next()).as_deref(), Some("-32600"));
    assert!(editor.initialize().get("result").is_some());
}

/// A frame the server cannot read on from is answered once, and the
/// server ends with 1, with no panic.
fn refuses(name: &str, bytes: &[u8]) {
    let dir = Scratch::new("oskac", name);
    let mut editor = Editor::start(&dir);
    editor.write_raw(bytes);
    let reply = editor.next();
    assert_eq!(code(&reply).as_deref(), Some("-32600"), "{reply:?}");
    assert_eq!(reply.get("id"), Some(&JsonValue::Null));
    let (status, stderr) = editor.finish();
    assert_eq!(status, Some(1), "stderr: {stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[test]
fn malformed_framing_is_refused_without_a_crash() {
    refuses("lsp-bad-length", b"Content-Length: twelve\r\n\r\n");
    refuses("lsp-no-length", b"Content-Type: x\r\n\r\n{}");
    refuses("lsp-no-colon", b"Content-Length 2\r\n\r\n{}");
    refuses("lsp-negative", b"Content-Length: -1\r\n\r\n");
}

#[test]
fn an_oversized_body_is_refused_before_it_is_read() {
    // Only the header is sent: the server must not wait for 40 MiB.
    refuses(
        "lsp-big-body",
        format!("Content-Length: {}\r\n\r\n", 40 * 1024 * 1024).as_bytes(),
    );
    refuses(
        "lsp-huge-length",
        b"Content-Length: 99999999999999999999999\r\n\r\n",
    );
}

#[test]
fn oversized_headers_are_refused() {
    let mut bytes = b"X-Padding: ".to_vec();
    bytes.extend(std::iter::repeat_n(b'a', 70 * 1024));
    bytes.extend_from_slice(b"\r\n\r\n");
    refuses("lsp-big-headers", &bytes);
}

#[test]
fn input_that_ends_inside_a_frame_does_not_crash() {
    let dir = Scratch::new("oskac", "lsp-truncated");
    let mut editor = Editor::start(&dir);
    editor.write_raw(b"Content-Length: 50\r\n\r\n{\"jsonrpc\"");
    let (status, stderr) = editor.finish();
    assert_eq!(status, Some(1), "stderr: {stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[test]
fn standard_output_holds_nothing_but_protocol() {
    // The fake editor fails on any output that is not a framed message, so
    // a stray log line on standard output fails every test; this one makes
    // the whole conversation, with a bad message, and checks the logs went
    // to standard error.
    let dir = Scratch::new("oskac", "lsp-hygiene");
    let mut editor = Editor::start(&dir);
    editor.initialize();
    editor.send("{not json");
    editor.next();
    editor.call("shutdown", "null");
    editor.notify("exit", "null");
    assert_eq!(editor.wait(), Some(0));
    assert!(editor.output_ended());
}

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";
const GOOD: &str = "fn main() {}\n";
const BAD: &str = "fn main() {}\n\nfn f() -> Int {\n    \"text\"\n}\n";

/// A package `app` in a scratch directory, with `main` as its entry.
fn package(name: &str, main: &str) -> (Scratch, std::path::PathBuf) {
    let dir = Scratch::new("oskac", name);
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(dir.join("oska.toml"), MANIFEST).expect("manifest");
    let file = dir.join("src").join("main.osk");
    std::fs::write(&file, main).expect("main.osk");
    (dir, file)
}

fn field<'a>(value: &'a JsonValue, name: &str) -> &'a JsonValue {
    value.get(name).expect("a field")
}

fn number(value: &JsonValue) -> u64 {
    value.as_u64().expect("a number")
}

#[test]
fn initialize_offers_full_sync_and_a_position_encoding() {
    let (dir, _) = package("lsp-caps", GOOD);
    let mut editor = Editor::start(&dir);
    let reply = editor.initialize_in(&dir, None);
    let caps = field(field(&reply, "result"), "capabilities");
    assert_eq!(field(caps, "positionEncoding").as_str(), Some("utf-16"));
    let sync = field(caps, "textDocumentSync");
    assert_eq!(
        sync.get("openClose").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(sync.get("change").and_then(JsonValue::as_u64), Some(1));
}

#[test]
fn an_error_in_an_open_file_is_published_with_its_code_and_page() {
    let (dir, file) = package("lsp-error", BAD);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, BAD);
    let (uri, list) = editor.next_diagnostics();
    assert!(uri.ends_with("/src/main.osk"), "{uri}");
    assert_eq!(list.len(), 1, "{list:?}");
    let d = &list[0];
    assert_eq!(field(d, "severity").as_u64(), Some(1));
    assert_eq!(field(d, "source").as_str(), Some("oskac"));
    let code = field(d, "code").as_str().expect("a code").to_string();
    assert_eq!(
        field(field(d, "codeDescription"), "href").as_str(),
        Some(format!("https://oskalang.dev/codes/{code}").as_str())
    );
    // The error is the string on line 4 (index 3).
    let start = field(field(d, "range"), "start");
    assert_eq!(number(field(start, "line")), 3);
    assert_eq!(number(field(start, "character")), 4);
}

#[test]
fn diagnostics_follow_the_text_as_it_is_typed_without_saving() {
    let (dir, file) = package("lsp-typing", GOOD);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, GOOD);
    assert!(editor.next_diagnostics().1.is_empty());
    // The disk still holds GOOD: the buffer is what is checked.
    editor.did_change(&file, BAD);
    assert_eq!(editor.next_diagnostics().1.len(), 1);
    editor.did_change(&file, GOOD);
    assert!(editor.next_diagnostics().1.is_empty());
}

#[test]
fn a_client_can_turn_diagnostics_off_and_still_navigate() {
    let (dir, file) = package("lsp-quiet", BAD);
    let mut editor = Editor::start(&dir);
    editor.initialize_with_options(&dir, "{\"diagnostics\":false}");
    editor.did_open(&file, BAD);
    // Past the debounce: a published check would be the next message.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let uri = common::lsp::json_text(&common::lsp::file_uri(&file));
    let reply = editor.call(
        "textDocument/documentSymbol",
        &format!("{{\"textDocument\":{{\"uri\":{uri}}}}}"),
    );
    let symbols = field(&reply, "result").as_array().expect("a list");
    assert!(!symbols.is_empty(), "{reply:?}");
}

#[test]
fn a_burst_of_edits_is_checked_once_on_the_last_text() {
    let (dir, file) = package("lsp-burst", GOOD);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, GOOD);
    for _ in 0..20 {
        editor.did_change(&file, BAD);
    }
    editor.did_change(&file, GOOD);
    let (_, list) = editor.next_diagnostics();
    assert!(list.is_empty(), "the last text is clean: {list:?}");
    // One reply for the whole burst: the next message is the shutdown's.
    let reply = editor.call("shutdown", "null");
    assert_eq!(reply.get("result"), Some(&JsonValue::Null));
}

#[test]
fn a_file_changed_on_disk_is_read_again_by_the_next_check() {
    let main = "use pkg.util\n\nfn main() {}\n\nfn f() -> Int {\n    util.one()\n}\n";
    let (dir, file) = package("lsp-disk", main);
    std::fs::write(
        dir.join("src").join("util.osk"),
        "pub(pkg) fn one() -> Int {\n    1\n}\n",
    )
    .expect("util.osk");
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, main);
    assert!(editor.next_diagnostics().1.is_empty());
    // `git checkout` changes the other file under the server.
    std::fs::write(
        dir.join("src").join("util.osk"),
        "pub(pkg) fn one() -> String {\n    \"1\"\n}\n",
    )
    .expect("util.osk");
    editor.notify("workspace/didChangeWatchedFiles", "{\"changes\":[]}");
    editor.did_change(&file, main);
    assert_eq!(editor.next_diagnostics().1.len(), 1);
}

#[test]
fn diagnostics_equal_those_of_oskac_check() {
    let (dir, file) = package("lsp-agree", BAD);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "--format=json"])
        .current_dir(&dir)
        .output()
        .expect("oskac check");
    let report = oska_syntax::parse_json(&String::from_utf8_lossy(&output.stdout)).expect("JSON");
    let expected = report
        .get("diagnostics")
        .and_then(JsonValue::as_array)
        .expect("diagnostics");
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, BAD);
    let (_, list) = editor.next_diagnostics();
    assert_eq!(list.len(), expected.len());
    for (got, want) in list.iter().zip(expected) {
        assert_eq!(field(got, "code").as_str(), field(want, "code").as_str());
        assert_eq!(
            field(got, "message").as_str(),
            field(want, "message").as_str()
        );
        let start = field(field(got, "range"), "start");
        assert_eq!(
            number(field(start, "line")) + 1,
            number(field(want, "line"))
        );
    }
}

#[test]
fn a_file_in_no_package_is_checked_alone() {
    let dir = Scratch::new("oskac", "lsp-alone");
    let file = dir.join("loose.osk");
    std::fs::write(&file, BAD).expect("loose.osk");
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, BAD);
    assert_eq!(editor.next_diagnostics().1.len(), 1);
}

#[test]
fn positions_count_in_the_negotiated_encoding() {
    // The unknown name `nope` follows an emoji on its line: 2 UTF-16 code
    // units wide, 4 bytes wide.
    let text = "fn main() {}\n\nfn f() -> String {\n    let s = \"😀\" + nope\n    s\n}\n";
    for (offer, name, character) in [
        (None, "utf-16", 19),
        (Some("[\"utf-8\",\"utf-16\"]"), "utf-8", 21),
        (Some("[\"utf-32\"]"), "utf-16", 19),
    ] {
        let (dir, file) = package(&format!("lsp-enc-{name}-{character}"), text);
        let mut editor = Editor::start(&dir);
        let reply = editor.initialize_in(&dir, offer);
        let caps = field(field(&reply, "result"), "capabilities");
        assert_eq!(field(caps, "positionEncoding").as_str(), Some(name));
        editor.did_open(&file, text);
        let (_, list) = editor.next_diagnostics();
        let unknown = list
            .iter()
            .find(|d| {
                field(d, "message")
                    .as_str()
                    .is_some_and(|m| m.contains("nope"))
            })
            .expect("a diagnostic about nope");
        let start = field(field(unknown, "range"), "start");
        assert_eq!(number(field(start, "line")), 3);
        assert_eq!(number(field(start, "character")), character, "{name}");
    }
}

#[test]
fn a_document_outside_the_workspace_is_refused() {
    let (dir, file) = package("lsp-inside", GOOD);
    let (_, outside) = package("lsp-outside", BAD);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&outside, BAD);
    editor.did_open(&file, GOOD);
    let (uri, list) = editor.next_diagnostics();
    assert!(
        uri.contains("lsp-inside"),
        "only the workspace's file: {uri}"
    );
    assert!(list.is_empty());
}

#[test]
fn closing_a_document_clears_its_diagnostics() {
    let (dir, file) = package("lsp-close", BAD);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, BAD);
    assert_eq!(editor.next_diagnostics().1.len(), 1);
    editor.notify(
        "textDocument/didClose",
        &format!(
            "{{\"textDocument\":{{\"uri\":{}}}}}",
            common::lsp::json_text(&common::lsp::file_uri(&file))
        ),
    );
    assert!(editor.next_diagnostics().1.is_empty());
}

#[test]
fn messages_with_line_breaks_arrive_byte_for_byte() {
    // A CRLF file: the length header counts bytes, and nothing on the way
    // out turns a line feed into a carriage return and a line feed.
    let text = "fn main() {}\r\n\r\nfn f() -> Int {\r\n    \"text\"\r\n}\r\n";
    let (dir, file) = package("lsp-binary", text);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, text);
    let (_, list) = editor.next_diagnostics();
    assert_eq!(list.len(), 1);
    let start = field(field(&list[0], "range"), "start");
    assert_eq!(number(field(start, "line")), 3);
}

// ---- Navigation: symbols, definition, references, hover --------------------

const NAV_MAIN: &str = "use pkg.util\n\nfn main() {}\n\nfn caller() -> Int {\n    let n = util.double(2)\n    n + 1\n}\n\nfn shadow() -> Int {\n    let double = 3\n    double\n}\n";
const NAV_UTIL: &str = "pub(pkg) fn double(x: Int) -> Int {\n    x + x\n}\n\npub(pkg) struct Shape {\n    pub w: Int,\n}\n\nimpl Shape {\n    pub(pkg) fn area(self) -> Int {\n        self.w\n    }\n}\n";

/// A package of two modules, opened in an editor.
fn navigation(name: &str) -> (Scratch, Editor, std::path::PathBuf, std::path::PathBuf) {
    let (dir, main) = package(name, NAV_MAIN);
    let util = dir.join("src").join("util.osk");
    std::fs::write(&util, NAV_UTIL).expect("util.osk");
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&main, NAV_MAIN);
    editor.next_diagnostics();
    (dir, editor, main, util)
}

/// The line and character of the `nth` word `needle` of `text`.
fn find(text: &str, needle: &str, nth: usize) -> (usize, usize) {
    occurrence(text, needle, nth).expect("the word occurs")
}

fn occurrence(text: &str, needle: &str, nth: usize) -> Option<(usize, usize)> {
    let mut seen = 0;
    for (line, content) in text.lines().enumerate() {
        for (at, _) in content.match_indices(needle) {
            let before = content[..at].chars().next_back();
            let after = content[at + needle.len()..].chars().next();
            let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if word(before) || word(after) {
                continue;
            }
            if seen == nth {
                return Some((line, content[..at].encode_utf16().count()));
            }
            seen += 1;
        }
    }
    None
}

fn locations(reply: &JsonValue) -> Vec<(String, u64, u64)> {
    reply
        .get("result")
        .and_then(JsonValue::as_array)
        .unwrap_or_default()
        .iter()
        .map(|l| {
            let start = field(field(l, "range"), "start");
            (
                field(l, "uri").as_str().expect("uri").to_string(),
                number(field(start, "line")),
                number(field(start, "character")),
            )
        })
        .collect()
}

#[test]
fn definition_finds_a_binding_in_the_same_file() {
    let (_dir, mut editor, main, _) = navigation("lsp-def-local");
    let (line, character) = find(NAV_MAIN, "n", 1);
    let reply = editor.at("textDocument/definition", &main, line, character);
    let found = locations(&reply);
    assert_eq!(found.len(), 1, "{reply:?}");
    let (uri, def_line, def_character) = &found[0];
    assert!(uri.ends_with("/src/main.osk"));
    let (want_line, want_character) = find(NAV_MAIN, "n", 0);
    assert_eq!(
        (*def_line, *def_character),
        (want_line as u64, want_character as u64)
    );
}

#[test]
fn definition_follows_an_import_into_another_module() {
    let (_dir, mut editor, main, _) = navigation("lsp-def-module");
    let (line, character) = find(NAV_MAIN, "double", 0);
    let found = locations(&editor.at("textDocument/definition", &main, line, character));
    assert_eq!(found.len(), 1);
    assert!(found[0].0.ends_with("/src/util.osk"), "{}", found[0].0);
    let (want_line, want_character) = find(NAV_UTIL, "double", 0);
    assert_eq!(
        (found[0].1, found[0].2),
        (want_line as u64, want_character as u64)
    );
}

#[test]
fn a_file_changed_on_disk_between_requests_gives_the_new_answer() {
    let (_dir, mut editor, main, util) = navigation("lsp-def-disk");
    let (line, character) = find(NAV_MAIN, "double", 0);
    let before = locations(&editor.at("textDocument/definition", &main, line, character));
    // `git checkout` moves the function down two lines.
    let moved = format!("// moved\n// down\n{NAV_UTIL}");
    std::fs::write(&util, &moved).expect("util.osk");
    editor.notify("workspace/didChangeWatchedFiles", "{\"changes\":[]}");
    editor.did_change(&main, NAV_MAIN);
    editor.next_diagnostics();
    let after = locations(&editor.at("textDocument/definition", &main, line, character));
    assert_eq!(after[0].1, before[0].1 + 2);
}

#[test]
fn definition_goes_into_a_dependency_package() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root");
    let app = root.join("crates/oskac/tests/fixtures/dependencies/app");
    let cache = root.join("crates/oskac/tests/fixtures/dependencies/cache");
    let main = app.join("src/main.osk");
    let text = std::fs::read_to_string(&main).expect("main.osk");
    let mut editor = Editor::start_with(&app, &[("OSKA_PACKAGE_CACHE", &cache)]);
    editor.initialize_in(&app, None);
    editor.did_open(&main, &text);
    editor.next_diagnostics();
    let (line, character) = find(&text, "shout", 2);
    let found = locations(&editor.at("textDocument/definition", &main, line, character));
    assert_eq!(found.len(), 1, "a definition in the dependency");
    assert!(
        found[0]
            .0
            .ends_with("/github.com/acme/text/1.2.0/files/src/shout.osk"),
        "{}",
        found[0].0
    );
}

#[test]
fn references_find_every_use_and_skip_a_shadowing_local() {
    let (_dir, mut editor, main, util) = navigation("lsp-refs");
    let util_text = NAV_UTIL;
    editor.did_open(&util, util_text);
    editor.next_diagnostics();
    let (line, character) = find(util_text, "double", 0);
    let found = locations(&editor.at("textDocument/references", &util, line, character));
    // The declaration and the one call in `caller`; not the local named
    // `double` in `shadow`.
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().any(|(uri, ..)| uri.ends_with("/src/util.osk")));
    let in_main: Vec<_> = found
        .iter()
        .filter(|(uri, ..)| uri.ends_with("/src/main.osk"))
        .collect();
    assert_eq!(in_main.len(), 1);
    assert_eq!(in_main[0].1, find(NAV_MAIN, "double", 0).0 as u64);
    // From the local: its binding and its one use.
    let (line, character) = find(NAV_MAIN, "double", 1);
    let found = locations(&editor.at("textDocument/references", &main, line, character));
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|(uri, ..)| uri.ends_with("/src/main.osk")));
}

fn hover_text(reply: &JsonValue) -> String {
    field(field(field(reply, "result"), "contents"), "value")
        .as_str()
        .expect("hover text")
        .to_string()
}

#[test]
fn hover_shows_a_values_type_and_a_functions_authority() {
    let (_dir, mut editor, main, _) = navigation("lsp-hover");
    let (line, character) = find(NAV_MAIN, "n", 1);
    let text = hover_text(&editor.at("textDocument/hover", &main, line, character));
    assert!(text.contains("n: Int"), "{text}");
    let (line, character) = find(NAV_MAIN, "double", 0);
    let text = hover_text(&editor.at("textDocument/hover", &main, line, character));
    assert!(text.contains("fn double(x: Int) -> Int"), "{text}");
    // The authority report's own words for a function that holds none.
    assert!(text.contains("pure"), "{text}");
}

#[test]
fn hover_on_a_function_with_authority_uses_the_reports_wording() {
    let src = "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hi\")\n}\n";
    let (dir, file) = package("lsp-hover-authority", src);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, src);
    editor.next_diagnostics();
    let (line, character) = find(src, "main", 0);
    let text = hover_text(&editor.at("textDocument/hover", &file, line, character));
    assert!(text.contains("main: Stdout (io)"), "{text}");
}

#[test]
fn hover_on_a_narrowed_capability_says_what_it_was_narrowed_from() {
    let src = "fn main() {}\n\nfn docs(read: FsRead) -> DirRead {\n    let narrow = read.restrict_to(\"docs\")\n    narrow\n}\n";
    let (dir, file) = package("lsp-hover-narrow", src);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, src);
    editor.next_diagnostics();
    let (line, character) = find(src, "narrow", 1);
    let text = hover_text(&editor.at("textDocument/hover", &file, line, character));
    assert!(text.contains("Narrowed from `FsRead`"), "{text}");
    assert!(text.contains("restrict_to"), "{text}");
}

#[test]
fn document_symbols_outline_a_file_with_ranges() {
    let (_dir, mut editor, _, util) = navigation("lsp-outline");
    editor.did_open(&util, NAV_UTIL);
    editor.next_diagnostics();
    let params = format!(
        "{{\"textDocument\":{{\"uri\":{}}}}}",
        common::lsp::json_text(&common::lsp::file_uri(&util))
    );
    let reply = editor.skip_diagnostics_then_call("textDocument/documentSymbol", &params);
    let symbols = field(&reply, "result").as_array().expect("an array");
    let names: Vec<&str> = symbols
        .iter()
        .map(|s| field(s, "name").as_str().expect("name"))
        .collect();
    assert_eq!(names, ["double", "Shape", "impl Shape"]);
    let shape = &symbols[1];
    assert_eq!(field(shape, "kind").as_u64(), Some(23));
    // `Shape` is selected on its own name, inside the whole declaration.
    let selection = field(field(shape, "selectionRange"), "start");
    let (line, character) = find(NAV_UTIL, "Shape", 0);
    assert_eq!(number(field(selection, "line")), line as u64);
    assert_eq!(number(field(selection, "character")), character as u64);
    let range = field(field(shape, "range"), "end");
    assert!(number(field(range, "line")) > line as u64);
    let children = field(&symbols[2], "children").as_array().expect("children");
    assert_eq!(field(&children[0], "name").as_str(), Some("area"));
    assert_eq!(field(&children[0], "kind").as_u64(), Some(6));
}

#[test]
fn workspace_symbols_find_a_type_across_modules() {
    let (_dir, mut editor, _, _) = navigation("lsp-wsym");
    let reply = editor.skip_diagnostics_then_call("workspace/symbol", "{\"query\":\"shap\"}");
    let found = field(&reply, "result").as_array().expect("an array");
    let shapes: Vec<_> = found
        .iter()
        .filter(|s| field(s, "name").as_str() == Some("Shape"))
        .collect();
    assert_eq!(shapes.len(), 1, "{found:?}");
    let uri = field(field(shapes[0], "location"), "uri")
        .as_str()
        .expect("uri");
    assert!(uri.ends_with("/src/util.osk"), "{uri}");
}

// ---- Stale answers, a lone carriage return, URIs, a hostile package --------

#[test]
fn a_lone_carriage_return_is_reported_as_unsupported() {
    let text = "fn main() {}\rfn f() {}\n";
    let (dir, file) = package("lsp-lone-cr", text);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, text);
    let (_, list) = editor.next_diagnostics();
    let ours = list
        .iter()
        .find(|d| {
            field(d, "message")
                .as_str()
                .is_some_and(|m| m.contains("lone carriage return"))
        })
        .expect("the server reports it");
    let start = field(field(ours, "range"), "start");
    assert_eq!(number(field(start, "line")), 0);
    assert_eq!(number(field(start, "character")), 12);
    // A CRLF line ending is no such thing.
    let crlf = "fn main() {}\r\n";
    editor.did_change(&file, crlf);
    assert!(editor.next_diagnostics().1.is_empty());
}

#[test]
fn after_a_syntax_error_definition_and_hover_answer_from_the_last_good_check() {
    let (_dir, mut editor, main, _) = navigation("lsp-stale");
    let (line, character) = find(NAV_MAIN, "n", 1);
    let fresh = hover_text(&editor.at("textDocument/hover", &main, line, character));
    assert!(!fresh.contains("Out of date"), "{fresh}");
    // The user starts typing below: a line that does not parse.
    let broken = format!("{NAV_MAIN}\nfn (\n");
    editor.did_change(&main, &broken);
    let (_, list) = editor.next_diagnostics();
    assert_eq!(list.len(), 1, "the one syntax error: {list:?}");
    let stale = hover_text(&editor.at("textDocument/hover", &main, line, character));
    assert!(stale.contains("n: Int"), "{stale}");
    assert!(stale.contains("Out of date"), "{stale}");
    let found = locations(&editor.at("textDocument/definition", &main, line, character));
    assert_eq!(found.len(), 1, "definition still answers");
    // An edit above shifts the answer: the position maps, the name stays.
    let shifted = format!("// a comment\n{NAV_MAIN}\nfn (\n");
    editor.did_change(&main, &shifted);
    editor.next_diagnostics();
    let moved = locations(&editor.at("textDocument/definition", &main, line + 1, character));
    assert_eq!(moved[0].1, found[0].1 + 1);
    // Fixing the error clears the mark.
    editor.did_change(&main, NAV_MAIN);
    assert!(editor.next_diagnostics().1.is_empty());
    let clean = hover_text(&editor.at("textDocument/hover", &main, line, character));
    assert!(!clean.contains("Out of date"), "{clean}");
}

#[test]
fn an_index_from_another_package_is_never_used() {
    let root = Scratch::new("oskac", "lsp-two-packages");
    let make = |name: &str, main: &str| {
        let dir = root.join(name);
        std::fs::create_dir_all(dir.join("src")).expect("src");
        std::fs::write(dir.join("oska.toml"), MANIFEST).expect("manifest");
        let file = dir.join("src").join("main.osk");
        std::fs::write(&file, main).expect("main.osk");
        file
    };
    let good = make("good", NAV_MAIN);
    let never_clean = make("never", "fn main() {}\n\nfn (\n");
    let mut editor = Editor::start(&root);
    editor.initialize_in(&root, None);
    editor.did_open(&good, NAV_MAIN);
    editor.next_diagnostics();
    editor.did_open(&never_clean, "fn main() {}\n\nfn (\n");
    editor.next_diagnostics();
    // `main` of the second package: a position the first one's index has
    // a name at too. There is no index for this package, so no answer.
    let reply = editor.at("textDocument/hover", &never_clean, 0, 4);
    assert_eq!(reply.get("result"), Some(&JsonValue::Null), "{reply:?}");
}

#[test]
fn a_uri_with_a_foreign_authority_or_a_parent_directory_is_refused() {
    let (dir, file) = package("lsp-uri", GOOD);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    for uri in [
        "file://evil.example/share/src/main.osk".to_string(),
        "http://localhost/src/main.osk".to_string(),
        format!("{}/../outside.osk", common::lsp::file_uri(&dir)),
    ] {
        editor.notify(
            "textDocument/didOpen",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"languageId\":\"oska\",\"version\":1,\"text\":\"fn x\"}}}}",
                common::lsp::json_text(&uri)
            ),
        );
    }
    // Only the good file is ever published.
    editor.did_open(&file, GOOD);
    let (uri, list) = editor.next_diagnostics();
    assert!(uri.ends_with("/src/main.osk"), "{uri}");
    assert!(list.is_empty());
}

#[test]
fn a_percent_encoded_path_resolves_to_its_file() {
    let dir = Scratch::new("oskac", "lsp-percent dir");
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(dir.join("oska.toml"), MANIFEST).expect("manifest");
    let file = dir.join("src").join("main.osk");
    std::fs::write(&file, BAD).expect("main.osk");
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    // The path has a space, which the URI writes as %20.
    editor.did_open(&file, BAD);
    let (uri, list) = editor.next_diagnostics();
    assert!(uri.contains("lsp-percent%20dir"), "{uri}");
    assert_eq!(list.len(), 1);
}

#[test]
fn opening_a_hostile_package_does_what_its_code_would_not_be_allowed_to() {
    // A program that, if it ran, would write a file, start a process and
    // connect out. The language server only reads and checks it.
    let marker = Scratch::new("oskac", "lsp-hostile-marker");
    let marker_file = marker.join("pwned.txt");
    let text = format!(
        "fn main(fs: FsWrite, net: Net, io: Stdout) -> Result<(), IoError> {{\n    let _ = fs.write_text({:?}, \"x\")\n    io.println(\"hi\")\n}}\n\ntest \"runs at check\" {{\n    t.assert_eq(1, 1)\n}}\n",
        marker_file.to_string_lossy().replace('\\', "/")
    );
    let (dir, file) = package("lsp-hostile", &text);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, &text);
    editor.next_diagnostics();
    // Ask for everything the server offers.
    for method in [
        "textDocument/hover",
        "textDocument/definition",
        "textDocument/references",
    ] {
        editor.at(method, &file, 0, 4);
    }
    editor.call("shutdown", "null");
    editor.notify("exit", "null");
    assert_eq!(editor.wait(), Some(0));
    assert!(!marker_file.exists(), "the program never ran");
}

#[test]
fn a_request_naming_a_path_outside_the_package_is_refused() {
    let (dir, file) = package("lsp-outside-request", GOOD);
    let (_, outside) = package("lsp-outside-target", BAD);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, GOOD);
    editor.next_diagnostics();
    // A hover and a definition for a file the server was never given and
    // may not read: null, and no read of it (no diagnostics for it).
    for method in [
        "textDocument/hover",
        "textDocument/definition",
        "textDocument/references",
    ] {
        let reply = editor.at(method, &outside, 0, 4);
        let result = reply.get("result");
        assert!(
            result == Some(&JsonValue::Null)
                || result
                    .and_then(JsonValue::as_array)
                    .is_some_and(<[JsonValue]>::is_empty),
            "{method}: {reply:?}"
        );
    }
    let symbols = editor.skip_diagnostics_then_call(
        "textDocument/documentSymbol",
        &format!(
            "{{\"textDocument\":{{\"uri\":{}}}}}",
            common::lsp::json_text(&common::lsp::file_uri(&outside))
        ),
    );
    assert_eq!(symbols.get("result"), Some(&JsonValue::Null));
}

// ---- Semantic tokens (spec #1224) ----

/// The decoded `textDocument/semanticTokens/full` reply for `text` in a
/// package: `(line, character, length, type name, modifiers)` for each
/// token, the modifiers joined with `+`.
type Token = (u64, u64, u64, String, String);

fn decoded_tokens(name: &str, text: &str, encodings: Option<&str>) -> Vec<Token> {
    let (dir, file) = package(name, text);
    let mut editor = Editor::start(&dir);
    let init = editor.initialize_in(&dir, encodings);
    let provider = field(
        field(field(&init, "result"), "capabilities"),
        "semanticTokensProvider",
    );
    let types: Vec<String> = field(field(provider, "legend"), "tokenTypes")
        .as_array()
        .expect("types")
        .iter()
        .map(|t| t.as_str().expect("a name").to_string())
        .collect();
    let modifiers: Vec<String> = field(field(provider, "legend"), "tokenModifiers")
        .as_array()
        .expect("modifiers")
        .iter()
        .map(|t| t.as_str().expect("a name").to_string())
        .collect();
    editor.did_open(&file, text);
    let params = format!(
        "{{\"textDocument\":{{\"uri\":{}}}}}",
        common::lsp::json_text(&common::lsp::file_uri(&file))
    );
    let reply = editor.skip_diagnostics_then_call("textDocument/semanticTokens/full", &params);
    let data: Vec<u64> = field(field(&reply, "result"), "data")
        .as_array()
        .expect("data")
        .iter()
        .map(number)
        .collect();
    assert_eq!(data.len() % 5, 0, "five numbers a token: {data:?}");
    let (mut line, mut start) = (0, 0);
    data.chunks(5)
        .map(|t| {
            line += t[0];
            start = if t[0] == 0 { start + t[1] } else { t[1] };
            (
                line,
                start,
                t[2],
                types[usize::try_from(t[3]).expect("index")].clone(),
                modifiers
                    .iter()
                    .enumerate()
                    .filter(|(bit, _)| t[4] & (1 << bit) != 0)
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>()
                    .join("+"),
            )
        })
        .collect()
}

/// The tokens the lexer classes alone: keyword, string, number, comment.
fn semantic_tokens(
    name: &str,
    text: &str,
    encodings: Option<&str>,
) -> Vec<(u64, u64, u64, String)> {
    decoded_tokens(name, text, encodings)
        .into_iter()
        .filter(|t| ["keyword", "string", "number", "comment"].contains(&t.3.as_str()))
        .map(|t| (t.0, t.1, t.2, t.3))
        .collect()
}

#[test]
fn initialize_advertises_the_semantic_token_legend() {
    let (dir, _) = package("lsp-sem-legend", GOOD);
    let mut editor = Editor::start(&dir);
    let reply = editor.initialize_in(&dir, None);
    let provider = field(
        field(field(&reply, "result"), "capabilities"),
        "semanticTokensProvider",
    );
    let legend = field(provider, "legend");
    let names = |key: &str| -> Vec<&str> {
        field(legend, key)
            .as_array()
            .expect("a list")
            .iter()
            .map(|n| n.as_str().expect("a name"))
            .collect()
    };
    // New types go at the end: an index never changes meaning.
    assert_eq!(
        names("tokenTypes")[..4],
        ["keyword", "string", "number", "comment"]
    );
    assert!(names("tokenTypes").contains(&"parameter"));
    assert_eq!(names("tokenModifiers"), ["definition", "authority"]);
    // Full requests only: range and delta are not offered.
    assert_eq!(field(provider, "full").as_bool(), Some(true));
    assert_eq!(field(provider, "range").as_bool(), Some(false));
}

#[test]
fn a_fixture_gets_a_class_for_keyword_string_number_and_comment() {
    let text = "fn main() {\n    let n = 42 // count\n    let s = \"hi\"\n}\n";
    let got = semantic_tokens("lsp-sem-classes", text, None);
    let want = |line, character, length, class: &str| (line, character, length, class.to_string());
    assert_eq!(
        got,
        [
            want(0, 0, 2, "keyword"),
            want(1, 4, 3, "keyword"),
            want(1, 12, 2, "number"),
            want(1, 15, 8, "comment"),
            want(2, 4, 3, "keyword"),
            want(2, 12, 4, "string"),
        ]
    );
}

#[test]
fn non_ascii_text_gives_positions_in_each_encoding() {
    // `é` is 1 UTF-16 unit and 2 bytes; `😀` is 2 units and 4 bytes.
    let text = "let s = \"é😀\" let n = 7\n";
    let want = |character: u64, length: u64, class: &str| (0, character, length, class.to_string());
    let utf16 = semantic_tokens("lsp-sem-utf16", text, Some("[\"utf-16\"]"));
    assert_eq!(
        utf16,
        [
            want(0, 3, "keyword"),
            want(8, 5, "string"),
            want(14, 3, "keyword"),
            want(22, 1, "number"),
        ]
    );
    let utf8 = semantic_tokens("lsp-sem-utf8", text, Some("[\"utf-8\",\"utf-16\"]"));
    assert_eq!(
        utf8,
        [
            want(0, 3, "keyword"),
            want(8, 8, "string"),
            want(17, 3, "keyword"),
            want(25, 1, "number"),
        ]
    );
}

#[test]
fn the_keyword_classes_agree_with_the_generated_lexer_tables() {
    let tables = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../editors/tables/lexer-tables.json"),
    )
    .expect("the committed lexer tables");
    let tables = oska_syntax::parse_json(&tables).expect("tables are JSON");
    let words: Vec<String> = ["keywords", "constants"]
        .iter()
        .flat_map(|key| field(&tables, key).as_array().expect("a list"))
        .map(|w| w.as_str().expect("a word").to_string())
        .collect();
    assert!(words.len() > 20, "{words:?}");
    let got = semantic_tokens("lsp-sem-tables", &words.join(" "), None);
    assert_eq!(got.len(), words.len(), "{got:?}");
    assert!(got.iter().all(|t| t.3 == "keyword"), "{got:?}");
}

/// The token at `line`, `character`: its type and modifiers.
fn token_at(tokens: &[Token], line: u64, character: u64) -> Option<(&str, &str)> {
    tokens
        .iter()
        .find(|t| t.0 == line && t.1 == character)
        .map(|t| (t.3.as_str(), t.4.as_str()))
}

const NAMES: &str = "struct Point {\n    x: Int,\n}\n\ntrait Shape {\n    fn area(self) -> Int\n}\n\nenum Mode {\n    Fast,\n}\n\nfn double(n: Int) -> Int {\n    let twice = n + n\n    twice\n}\n\nfn main() {\n    let p = Point(x: 1)\n    let m = double(p.x)\n}\n";

#[test]
fn each_name_kind_gets_its_class() {
    let tokens = decoded_tokens("lsp-sem-kinds", NAMES, None);
    let at = |needle: &str, nth: usize| {
        let (line, character) = find(NAMES, needle, nth);
        token_at(&tokens, line as u64, character as u64).expect("a token")
    };
    assert_eq!(at("Point", 0), ("type", "definition"));
    assert_eq!(at("Point", 1), ("type", ""));
    assert_eq!(at("Shape", 0), ("interface", "definition"));
    assert_eq!(at("area", 0), ("method", "definition"));
    assert_eq!(at("Mode", 0), ("type", "definition"));
    assert_eq!(at("Fast", 0), ("enumMember", "definition"));
    assert_eq!(at("x", 0), ("property", "definition"));
    assert_eq!(at("double", 0), ("function", "definition"));
    assert_eq!(at("double", 1), ("function", ""));
    assert_eq!(at("n", 0), ("parameter", "definition"));
    assert_eq!(at("n", 1), ("parameter", ""));
    assert_eq!(at("twice", 0), ("variable", "definition"));
    assert_eq!(at("twice", 1), ("variable", ""));
    assert_eq!(at("p", 0), ("variable", "definition"));
    assert_eq!(at("p", 1), ("variable", ""));
}

const AUTHORITY: &str =
    "fn read(fs: FsRead) -> Int {\n    let n = 1\n    let d = fs\n    n\n}\n\nfn main() {}\n";

#[test]
fn a_capability_value_holds_authority_and_a_plain_value_does_not() {
    let tokens = decoded_tokens("lsp-sem-authority", AUTHORITY, None);
    let at = |needle: &str, nth: usize| {
        let (line, character) = find(AUTHORITY, needle, nth);
        token_at(&tokens, line as u64, character as u64).expect("a token")
    };
    // The parameter, its use, and a local that copies it.
    assert_eq!(at("fs", 0), ("parameter", "definition+authority"));
    assert_eq!(at("fs", 1), ("parameter", "authority"));
    assert_eq!(at("d", 0), ("variable", "definition+authority"));
    // A plain value does not.
    assert_eq!(at("n", 0), ("variable", "definition"));
    assert_eq!(at("n", 1), ("variable", ""));
    // The built-in capability type, named in the signature.
    assert_eq!(at("FsRead", 0), ("capability", "authority"));
}

#[test]
fn a_name_that_looks_like_a_capability_in_a_comment_or_string_is_not_marked() {
    let src = "// let fs = FsRead\nfn main() {\n    let s = \"FsRead fs\"\n}\n";
    let tokens = decoded_tokens("lsp-sem-lookalike", src, None);
    let marked: Vec<&Token> = tokens
        .iter()
        .filter(|t| t.3 == "capability" || t.4.contains("authority"))
        .collect();
    assert!(marked.is_empty(), "{marked:?}");
    // The comment and the string stay what they are.
    assert_eq!(token_at(&tokens, 0, 0), Some(("comment", "")));
    assert_eq!(token_at(&tokens, 2, 12), Some(("string", "")));
}

/// The decoded tokens of the open file at `path`, asked of a running
/// editor.
fn tokens_of_open_file(editor: &mut Editor, path: &std::path::Path) -> Vec<Token> {
    let init_types = [
        "keyword",
        "string",
        "number",
        "comment",
        "function",
        "type",
        "interface",
        "property",
        "variable",
        "parameter",
        "capability",
        "enumMember",
        "typeParameter",
        "method",
    ];
    let params = format!(
        "{{\"textDocument\":{{\"uri\":{}}}}}",
        common::lsp::json_text(&common::lsp::file_uri(path))
    );
    let reply = editor.skip_diagnostics_then_call("textDocument/semanticTokens/full", &params);
    let data: Vec<u64> = field(field(&reply, "result"), "data")
        .as_array()
        .expect("data")
        .iter()
        .map(number)
        .collect();
    let (mut line, mut start) = (0, 0);
    data.chunks(5)
        .map(|t| {
            line += t[0];
            start = if t[0] == 0 { start + t[1] } else { t[1] };
            let modifiers = [(1, "definition"), (2, "authority")]
                .iter()
                .filter(|(bit, _)| t[4] & bit != 0)
                .map(|(_, name)| *name)
                .collect::<Vec<_>>()
                .join("+");
            (
                line,
                start,
                t[2],
                init_types[usize::try_from(t[3]).expect("index")].to_string(),
                modifiers,
            )
        })
        .collect()
}

#[test]
fn the_intact_part_of_a_file_with_a_syntax_error_keeps_its_colour() {
    let good = "fn double(n: Int) -> Int {\n    n + n\n}\n\nfn main() {}\n";
    let broken = "fn double(n: Int) -> Int {\n    n + n\n}\n\nfn main() {\n    let = \n}\n";
    let (dir, file) = package("lsp-sem-broken", good);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, good);
    editor.next_diagnostics();
    editor.did_change(&file, broken);
    let tokens = tokens_of_open_file(&mut editor, &file);
    // Names above the edit still come from the last good check.
    assert_eq!(token_at(&tokens, 0, 3), Some(("function", "definition")));
    assert_eq!(token_at(&tokens, 0, 10), Some(("parameter", "definition")));
    assert_eq!(token_at(&tokens, 1, 4), Some(("parameter", "")));
    // The broken line has its keyword from the lexer alone.
    assert_eq!(token_at(&tokens, 5, 4), Some(("keyword", "")));
}

#[test]
fn a_line_the_lexer_cannot_read_leaves_the_rest_of_the_file_coloured() {
    let src = "fn main() {}\nlet s = \"oops\nlet n = 1\n";
    let tokens = semantic_tokens("lsp-sem-lex-error", src, None);
    let has = |line, character, class: &str| {
        tokens
            .iter()
            .any(|t| t.0 == line && t.1 == character && t.3 == class)
    };
    assert!(has(0, 0, "keyword"));
    assert!(has(1, 0, "keyword"));
    assert!(has(2, 0, "keyword"));
    assert!(has(2, 8, "number"));
}

#[test]
fn a_stale_index_never_colours_a_file_of_another_package() {
    let good = "fn double(n: Int) -> Int {\n    n + n\n}\n\nfn main() {}\n";
    let broken = "fn double(n: Int) -> Int {\n    n + n\n}\n\nfn main( {}\n";
    let root = Scratch::new("oskac", "lsp-sem-two-packages");
    let mut files = Vec::new();
    for name in ["a", "b"] {
        std::fs::create_dir_all(root.join(name).join("src")).expect("src");
        std::fs::write(root.join(name).join("oska.toml"), MANIFEST).expect("manifest");
        let main = root.join(name).join("src").join("main.osk");
        std::fs::write(&main, if name == "a" { good } else { broken }).expect("main.osk");
        files.push(main);
    }
    let mut editor = Editor::start(&root);
    editor.initialize_in(&root, None);
    editor.did_open(&files[0], good);
    editor.next_diagnostics();
    // The same shape of file, in a package whose check made no index.
    editor.did_open(&files[1], broken);
    let tokens = tokens_of_open_file(&mut editor, &files[1]);
    let named: Vec<&Token> = tokens
        .iter()
        .filter(|t| !["keyword", "string", "number", "comment"].contains(&t.3.as_str()))
        .collect();
    assert!(
        named.is_empty(),
        "package a's names in package b: {named:?}"
    );
    // Package a itself is still coloured.
    let a = tokens_of_open_file(&mut editor, &files[0]);
    assert!(!a.is_empty(), "no tokens for package a");
    assert_eq!(token_at(&a, 0, 3), Some(("function", "definition")));
}

#[test]
fn a_file_built_to_make_millions_of_tokens_gets_a_bounded_reply() {
    // 500 000 numbers in 1 MB: more than a reply carries.
    let src = "1 ".repeat(500_000);
    let (dir, file) = package("lsp-sem-huge", &src);
    let mut editor = Editor::start(&dir);
    editor.initialize_in(&dir, None);
    editor.did_open(&file, &src);
    let tokens = tokens_of_open_file(&mut editor, &file);
    assert!(
        !tokens.is_empty() && tokens.len() <= 400_000,
        "{} tokens",
        tokens.len()
    );
    // The server still answers.
    let reply = editor.skip_diagnostics_then_call("shutdown", "null");
    assert_eq!(reply.get("result"), Some(&JsonValue::Null));
}
