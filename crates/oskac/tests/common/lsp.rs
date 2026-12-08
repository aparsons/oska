// SPDX-License-Identifier: Apache-2.0
//! A fake editor for `oskac lsp`: starts the built server, writes protocol
//! messages to its input and reads what it writes back, with the in-repo
//! JSON reader. Tests never call the server's internals.

#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

use oska_syntax::{parse_json, JsonValue};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::Duration;

/// How long a test waits for the server before it fails.
const WAIT: Duration = Duration::from_secs(20);

/// `text` as a JSON string literal: every control character escaped.
pub fn json_text(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `file:` URI of `path`, as a client writes it.
pub fn file_uri(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text).to_string();
    let mut out = String::from("file://");
    if !text.starts_with('/') {
        out.push('/');
    }
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || "/-._~:".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// One running `oskac lsp`.
pub struct Editor {
    child: Child,
    input: Option<ChildStdin>,
    messages: Receiver<Result<JsonValue, String>>,
    stderr: Receiver<String>,
    next_id: u64,
}

/// `body` as a frame.
pub fn frame(body: &str) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

impl Editor {
    /// Start the server in `dir`.
    pub fn start(dir: &std::path::Path) -> Editor {
        Editor::start_with(dir, &[])
    }

    /// Start the server in `dir` with these environment variables.
    pub fn start_with(dir: &std::path::Path, env: &[(&str, &std::path::Path)]) -> Editor {
        let mut child = Command::new(env!("CARGO_BIN_EXE_oskac"))
            .arg("lsp")
            .envs(env.iter().copied())
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("oskac lsp should start");
        let input = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout");
        let mut stderr_pipe = child.stderr.take().expect("stderr");
        let (send, messages) = channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_message(&mut reader) {
                    Ok(Some(value)) => {
                        if send.send(Ok(value)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => return,
                    Err(why) => {
                        let _ = send.send(Err(why));
                        return;
                    }
                }
            }
        });
        let (send_err, stderr) = channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr_pipe.read_to_string(&mut text);
            let _ = send_err.send(text);
        });
        Editor {
            child,
            input,
            messages,
            stderr,
            next_id: 1,
        }
    }

    /// Write raw bytes to the server's input.
    pub fn write_raw(&mut self, bytes: &[u8]) {
        let input = self.input.as_mut().expect("the input is open");
        // The server may have gone already, as after a refused frame.
        let _ = input.write_all(bytes).and_then(|()| input.flush());
    }

    /// Send a message.
    pub fn send(&mut self, body: &str) {
        self.write_raw(&frame(body));
    }

    /// Send a request and return its id.
    pub fn request(&mut self, method: &str, params: &str) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"{method}\",\"params\":{params}}}"
        ));
        id
    }

    /// Send a notification.
    pub fn notify(&mut self, method: &str, params: &str) {
        self.send(&format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"{method}\",\"params\":{params}}}"
        ));
    }

    /// The next message the server wrote.
    pub fn next(&mut self) -> JsonValue {
        match self.messages.recv_timeout(WAIT) {
            Ok(Ok(value)) => value,
            Ok(Err(why)) => panic!("the server wrote something that is not a message: {why}"),
            Err(RecvTimeoutError::Timeout) => panic!("the server wrote nothing in {WAIT:?}"),
            Err(RecvTimeoutError::Disconnected) => panic!("the server closed its output"),
        }
    }

    /// Whether the server wrote nothing more: its output is closed.
    pub fn output_ended(&mut self) -> bool {
        matches!(
            self.messages.recv_timeout(WAIT),
            Err(RecvTimeoutError::Disconnected)
        )
    }

    /// Send a request and wait for its reply.
    pub fn call(&mut self, method: &str, params: &str) -> JsonValue {
        let id = self.request(method, params);
        let reply = self.next();
        assert_eq!(
            reply.get("id").and_then(JsonValue::as_u64),
            Some(id),
            "the reply carries the request's id: {reply:?}"
        );
        reply
    }

    /// `initialize` and `initialized`, as an editor starts.
    pub fn initialize(&mut self) -> JsonValue {
        let reply = self.call(
            "initialize",
            "{\"processId\":null,\"rootUri\":null,\"capabilities\":{}}",
        );
        self.notify("initialized", "{}");
        reply
    }

    /// `initialize` for a client that opened the folder `root`, offering the
    /// position encodings `encodings` (a JSON array) when given.
    pub fn initialize_in(&mut self, root: &std::path::Path, encodings: Option<&str>) -> JsonValue {
        let general = encodings.map_or(String::new(), |list| {
            format!("\"general\":{{\"positionEncodings\":{list}}}")
        });
        let reply = self.call(
            "initialize",
            &format!(
                "{{\"processId\":null,\"rootUri\":{},\"capabilities\":{{{general}}}}}",
                json_text(&file_uri(root))
            ),
        );
        self.notify("initialized", "{}");
        reply
    }

    /// `initialize` for a client that opened the folder `root` and sends
    /// `options` (a JSON object) as `initializationOptions`.
    pub fn initialize_with_options(&mut self, root: &std::path::Path, options: &str) -> JsonValue {
        let reply = self.call(
            "initialize",
            &format!(
                "{{\"processId\":null,\"rootUri\":{},\"capabilities\":{{}},\"initializationOptions\":{options}}}",
                json_text(&file_uri(root))
            ),
        );
        self.notify("initialized", "{}");
        reply
    }

    /// `textDocument/didOpen` for the file at `path`.
    pub fn did_open(&mut self, path: &std::path::Path, text: &str) {
        self.notify(
            "textDocument/didOpen",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"languageId\":\"oska\",\"version\":1,\"text\":{}}}}}",
                json_text(&file_uri(path)),
                json_text(text)
            ),
        );
    }

    /// `textDocument/didChange` of the file at `path`: the whole text.
    pub fn did_change(&mut self, path: &std::path::Path, text: &str) {
        self.notify(
            "textDocument/didChange",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"version\":2}},\"contentChanges\":[{{\"text\":{}}}]}}",
                json_text(&file_uri(path)),
                json_text(text)
            ),
        );
    }

    /// A request about the position (`line`, `character`) of the file at
    /// `path`, as `textDocument/definition` and `hover` take it.
    pub fn at(
        &mut self,
        method: &str,
        path: &std::path::Path,
        line: usize,
        character: usize,
    ) -> JsonValue {
        let params = format!(
            "{{\"textDocument\":{{\"uri\":{}}},\"position\":{{\"line\":{line},\"character\":{character}}},\"context\":{{\"includeDeclaration\":true}}}}",
            json_text(&file_uri(path))
        );
        self.skip_diagnostics_then_call(method, &params)
    }

    /// A request whose answer may follow published diagnostics: those are
    /// skipped, and the reply to the request is returned.
    pub fn skip_diagnostics_then_call(&mut self, method: &str, params: &str) -> JsonValue {
        let id = self.request(method, params);
        loop {
            let message = self.next();
            if message.get("id").and_then(JsonValue::as_u64) == Some(id) {
                return message;
            }
        }
    }

    /// The next `publishDiagnostics`: the URI and its diagnostics.
    pub fn next_diagnostics(&mut self) -> (String, Vec<JsonValue>) {
        loop {
            let message = self.next();
            assert!(
                message.get("error").is_none(),
                "an error reply: {message:?}"
            );
            if message.get("method").and_then(JsonValue::as_str)
                == Some("textDocument/publishDiagnostics")
            {
                let params = message.get("params").expect("params");
                let uri = params
                    .get("uri")
                    .and_then(JsonValue::as_str)
                    .expect("a uri")
                    .to_string();
                let list = params
                    .get("diagnostics")
                    .and_then(JsonValue::as_array)
                    .expect("diagnostics")
                    .to_vec();
                return (uri, list);
            }
        }
    }

    /// Close the input, wait for the server to end, and return its exit
    /// code and what it wrote to standard error.
    pub fn finish(mut self) -> (Option<i32>, String) {
        self.input = None;
        let status = self.wait();
        let stderr = self.stderr.recv_timeout(WAIT).unwrap_or_default();
        (status, stderr)
    }

    /// Wait for the server to end on its own, and return its exit code.
    pub fn wait(&mut self) -> Option<i32> {
        let start = std::time::Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait") {
                return status.code();
            }
            assert!(start.elapsed() < WAIT, "the server did not end in {WAIT:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        // A test that failed leaves no server behind.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Read one framed message; `Ok(None)` at the end of the output.
fn read_message(reader: &mut impl BufRead) -> Result<Option<JsonValue>, String> {
    let mut length = None;
    let mut any = false;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if read == 0 {
            return if any {
                Err("the output ended inside the headers".to_string())
            } else {
                Ok(None)
            };
        }
        any = true;
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| format!("a header without a colon: {line}"))?;
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.trim().parse::<usize>().map_err(|e| e.to_string())?);
        }
    }
    let length = length.ok_or("no Content-Length")?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    let text = String::from_utf8(body).map_err(|e| e.to_string())?;
    parse_json(&text).map(Some)
}
