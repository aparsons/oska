// SPDX-License-Identifier: Apache-2.0
//! `oskac lsp`: the language server (spec #275). One long-running process
//! that an editor or an agent harness starts and talks to over standard
//! input and output with LSP 3.17: `Content-Length` framing and JSON-RPC
//! 2.0, hand-written, with no outside crate.
//!
//! Only protocol goes to standard output. Logs go to standard error, so the
//! stream is never corrupted (Claude Code disconnects a server that writes
//! anything else). The server reads files and writes none, starts no
//! program and opens no network connection.
//!
//! The server holds the documents the client has open and checks the
//! package of each after a change: whole-package, as `oskac check` does,
//! with each open buffer in place of its file. A burst of edits is checked
//! once: the server waits [`DEBOUNCE`] after the last message before it
//! checks, and a message that arrives first makes that check stale, so it
//! never runs.

mod frame;
mod message;
mod navigate;
mod position;
mod semantic;
mod symbols;
mod uri;
mod workspace;

use message::{
    Id, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR, SERVER_NOT_INITIALIZED,
};
use oska_syntax::JsonValue;
use std::io::{BufReader, Write};
use std::process::ExitCode;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;
use workspace::Workspace;

/// How long the server waits after the last message before it checks.
const DEBOUNCE: Duration = Duration::from_millis(60);

/// Where the server is in its life, as the protocol defines it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Before `initialize`.
    Created,
    /// After `initialize`.
    Running,
    /// After `shutdown`: only `exit` is left.
    ShutDown,
}

/// What the server does with one message: the messages to write, and the
/// exit code when the server is done.
struct Step {
    replies: Vec<String>,
    exit: Option<u8>,
}

impl Step {
    fn reply(message: String) -> Step {
        Step {
            replies: vec![message],
            exit: None,
        }
    }

    fn nothing() -> Step {
        Step {
            replies: Vec::new(),
            exit: None,
        }
    }
}

struct Server {
    phase: Phase,
    workspace: Workspace,
    /// A change since the last check.
    dirty: bool,
    /// Whether to publish diagnostics (the client can turn them off).
    diagnostics: bool,
}

impl Server {
    fn new() -> Server {
        Server {
            phase: Phase::Created,
            workspace: Workspace::default(),
            dirty: false,
            diagnostics: true,
        }
    }

    /// Whether a check is due once the input is quiet.
    fn pending(&self) -> bool {
        self.diagnostics && self.dirty && self.workspace.has_open()
    }

    /// The check that a quiet input makes due.
    fn flush(&mut self) -> Vec<String> {
        self.dirty = false;
        self.workspace.diagnostics()
    }

    /// Handle the body of one frame.
    fn handle(&mut self, body: &[u8]) -> Step {
        let Ok(text) = std::str::from_utf8(body) else {
            return Step::reply(message::error(
                &Id::Null,
                PARSE_ERROR,
                "the message is not UTF-8",
            ));
        };
        let value = match oska_syntax::parse_json(text) {
            Ok(value) => value,
            Err(why) => {
                return Step::reply(message::error(
                    &Id::Null,
                    PARSE_ERROR,
                    &format!("the message is not JSON: {why}"),
                ))
            }
        };
        if !matches!(value, JsonValue::Object(_)) {
            return Step::reply(message::error(
                &Id::Null,
                INVALID_REQUEST,
                "a message is a JSON object (batches are not part of LSP)",
            ));
        }
        let id = match value.get("id") {
            None => None,
            Some(raw) => match Id::of(raw) {
                Some(id) => Some(id),
                None => {
                    return Step::reply(message::error(
                        &Id::Null,
                        INVALID_REQUEST,
                        "an id is a string, a number or null",
                    ))
                }
            },
        };
        let Some(method) = value.get("method").and_then(JsonValue::as_str) else {
            // A response to a request of the server's, which sends none.
            return if id.is_some() {
                Step::nothing()
            } else {
                Step::reply(message::error(
                    &Id::Null,
                    INVALID_REQUEST,
                    "a message has a method",
                ))
            };
        };
        let params = value.get("params");
        match id {
            Some(id) => self.request(&id, method, params),
            None => self.notification(method, params),
        }
    }

    fn request(&mut self, id: &Id, method: &str, params: Option<&JsonValue>) -> Step {
        match (self.phase, method) {
            (Phase::Created, "initialize") => {
                self.phase = Phase::Running;
                self.initialize(params);
                Step::reply(message::result(
                    id,
                    &initialize_result(self.workspace.encoding),
                ))
            }
            (Phase::Created, _) => Step::reply(message::error(
                id,
                SERVER_NOT_INITIALIZED,
                "the server is not initialized: send `initialize` first",
            )),
            (Phase::ShutDown, _) => Step::reply(message::error(
                id,
                INVALID_REQUEST,
                "the server is shut down: send `exit`",
            )),
            (Phase::Running, "initialize") => Step::reply(message::error(
                id,
                INVALID_REQUEST,
                "the server is already initialized",
            )),
            (Phase::Running, "shutdown") => {
                self.phase = Phase::ShutDown;
                Step::reply(message::result(id, "null"))
            }
            (Phase::Running, "textDocument/definition") => {
                self.at_position(id, params, |ws, uri, position, _| {
                    ws.definition(uri, position)
                })
            }
            (Phase::Running, "textDocument/references") => {
                self.at_position(id, params, |ws, uri, position, params| {
                    let include = params
                        .and_then(|p| p.get("context"))
                        .and_then(|c| c.get("includeDeclaration"))
                        .and_then(JsonValue::as_bool)
                        .unwrap_or(false);
                    ws.references(uri, position, include)
                })
            }
            (Phase::Running, "textDocument/hover") => {
                self.at_position(id, params, |ws, uri, position, _| ws.hover(uri, position))
            }
            (Phase::Running, "textDocument/documentSymbol") => {
                let uri_text = document_uri(params).unwrap_or_default();
                Step::reply(message::result(
                    id,
                    &self.workspace.document_symbols(uri_text),
                ))
            }
            (Phase::Running, "textDocument/semanticTokens/full") => {
                let uri_text = document_uri(params).unwrap_or_default();
                // Names come from the index: check first if none has run.
                let mut replies = self.workspace.ensure_checked(uri_text);
                replies.push(message::result(
                    id,
                    &self.workspace.semantic_tokens(uri_text),
                ));
                Step {
                    replies,
                    exit: None,
                }
            }
            (Phase::Running, "workspace/symbol") => {
                let query = params
                    .and_then(|p| p.get("query"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or_default();
                Step::reply(message::result(
                    id,
                    &self.workspace.workspace_symbols(query),
                ))
            }
            (Phase::Running, _) => Step::reply(message::error(
                id,
                METHOD_NOT_FOUND,
                &format!("the method {method} is not supported"),
            )),
        }
    }

    /// Answer a request about a position in a document: check the package
    /// first if no check has run yet, then give the result `answer` makes.
    fn at_position(
        &mut self,
        id: &Id,
        params: Option<&JsonValue>,
        answer: impl Fn(&Workspace, &str, position::Position, Option<&JsonValue>) -> String,
    ) -> Step {
        let uri_text = document_uri(params).unwrap_or_default();
        let position = params.and_then(|p| p.get("position")).and_then(|p| {
            Some(position::Position {
                line: usize::try_from(p.get("line")?.as_u64()?).ok()?,
                character: usize::try_from(p.get("character")?.as_u64()?).ok()?,
            })
        });
        let Some(position) = position else {
            return Step::reply(message::error(
                id,
                INVALID_PARAMS,
                "the request has no position",
            ));
        };
        let mut replies = self.workspace.ensure_checked(uri_text);
        let result = answer(&self.workspace, uri_text, position, params);
        replies.push(message::result(id, &result));
        Step {
            replies,
            exit: None,
        }
    }

    /// Read what the client says about itself: the position encoding it
    /// accepts and the folders it opened.
    fn initialize(&mut self, params: Option<&JsonValue>) {
        let offered = params
            .and_then(|p| p.get("capabilities"))
            .and_then(|c| c.get("general"))
            .and_then(|g| g.get("positionEncodings"));
        self.workspace.encoding = position::Encoding::negotiate(offered);
        // `initializationOptions.diagnostics: false` keeps the server from
        // publishing diagnostics: a client, such as Claude Code, whose own
        // hook is the one source of check results asks for navigation only.
        self.diagnostics = params
            .and_then(|p| p.get("initializationOptions"))
            .and_then(|o| o.get("diagnostics"))
            .is_none_or(|d| !matches!(d, JsonValue::Bool(false)));
        let mut roots = Vec::new();
        let folders = params
            .and_then(|p| p.get("workspaceFolders"))
            .and_then(JsonValue::as_array)
            .unwrap_or_default();
        let uris = folders
            .iter()
            .filter_map(|f| f.get("uri").and_then(JsonValue::as_str))
            .chain(
                params
                    .and_then(|p| p.get("rootUri"))
                    .and_then(JsonValue::as_str),
            );
        for uri_text in uris {
            match uri::to_path(uri_text) {
                Ok(path) => roots.push(path),
                Err(why) => eprintln!(
                    "oskac lsp: a workspace folder is refused: {}",
                    why.message()
                ),
            }
        }
        self.workspace.set_roots(roots);
    }

    fn notification(&mut self, method: &str, params: Option<&JsonValue>) -> Step {
        if method == "exit" {
            let code = u8::from(self.phase != Phase::ShutDown);
            return Step {
                replies: Vec::new(),
                exit: Some(code),
            };
        }
        if self.phase != Phase::Running {
            return Step::nothing();
        }
        let document = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|d| d.get("uri"))
            .and_then(JsonValue::as_str);
        let outcome = match (method, document) {
            ("textDocument/didOpen", Some(uri_text)) => {
                let text = params
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|d| d.get("text"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or_default();
                self.workspace.open(uri_text, text.to_string())
            }
            ("textDocument/didChange", Some(uri_text)) => {
                // Full-document sync: the last change is the whole text.
                let text = params
                    .and_then(|p| p.get("contentChanges"))
                    .and_then(JsonValue::as_array)
                    .and_then(<[JsonValue]>::last)
                    .and_then(|c| c.get("text"))
                    .and_then(JsonValue::as_str);
                match text {
                    Some(text) => self.workspace.change(uri_text, text.to_string()),
                    None => Err("a change with no text".to_string()),
                }
            }
            ("textDocument/didClose", Some(uri_text)) => {
                return Step {
                    replies: self.workspace.close(uri_text),
                    exit: None,
                };
            }
            // A file saved, or changed on disk behind the editor's back:
            // the next check reads it again.
            ("textDocument/didSave" | "workspace/didChangeWatchedFiles", _) => Ok(()),
            // `initialized`, `$/` notifications and the rest: nothing to
            // do, and a notification never gets a reply.
            _ => return Step::nothing(),
        };
        match outcome {
            Ok(()) => self.dirty = true,
            Err(why) => eprintln!("oskac lsp: {method}: {why}"),
        }
        Step::nothing()
    }
}

/// The reply to `initialize`: the position encoding agreed on, and
/// diagnostics for the documents the client syncs in full.
fn initialize_result(encoding: position::Encoding) -> String {
    format!(
        "{{\"capabilities\":{{\"positionEncoding\":\"{}\",\"textDocumentSync\":{{\"openClose\":true,\"change\":1,\"save\":{{}}}},\"definitionProvider\":true,\"referencesProvider\":true,\"hoverProvider\":true,\"documentSymbolProvider\":true,\"workspaceSymbolProvider\":true,\"semanticTokensProvider\":{}}},\"serverInfo\":{{\"name\":\"oskac\",\"version\":{}}}}}",
        encoding.name(),
        semantic::capability(),
        crate::json::quote(env!("CARGO_PKG_VERSION"))
    )
}

/// The URI of `params.textDocument`.
fn document_uri(params: Option<&JsonValue>) -> Option<&str> {
    params?.get("textDocument")?.get("uri")?.as_str()
}

/// Write one message. `false` when the reader has gone.
fn send_message(message: &str) -> bool {
    let mut out = std::io::stdout().lock();
    out.write_all(&message::framed(message))
        .and_then(|()| out.flush())
        .is_ok()
}

/// What the reader thread found on the input.
enum Input {
    Frame(Vec<u8>),
    Broken(frame::FrameError),
    Closed,
}

/// Read frames until the input ends or is not LSP, and send each to the
/// server loop, so that it can time a debounce while the input is quiet.
fn read_input(send: &std::sync::mpsc::Sender<Input>) {
    let stdin = std::io::stdin();
    let mut input = BufReader::new(stdin.lock());
    loop {
        let event = match frame::read_frame(&mut input) {
            Ok(Some(body)) => Input::Frame(body),
            Ok(None) => Input::Closed,
            Err(error) => Input::Broken(error),
        };
        let last = !matches!(event, Input::Frame(_));
        if send.send(event).is_err() || last {
            return;
        }
    }
}

/// Run the server until the client ends it. The exit code is 0 after
/// `shutdown` then `exit`, and when the input closes; 1 for `exit` alone
/// and for a stream that is not LSP.
pub(crate) fn run() -> ExitCode {
    let (send, receive) = channel();
    std::thread::spawn(move || read_input(&send));
    let mut server = Server::new();
    loop {
        let event = if server.pending() {
            match receive.recv_timeout(DEBOUNCE) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => {
                    for message in server.flush() {
                        if !send_message(&message) {
                            return ExitCode::SUCCESS;
                        }
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => Input::Closed,
            }
        } else {
            receive.recv().unwrap_or(Input::Closed)
        };
        match event {
            Input::Closed => {
                eprintln!("oskac lsp: the input closed");
                return ExitCode::SUCCESS;
            }
            Input::Frame(body) => {
                let step = server.handle(&body);
                for reply in &step.replies {
                    if !send_message(reply) {
                        return ExitCode::SUCCESS;
                    }
                }
                if let Some(code) = step.exit {
                    return ExitCode::from(code);
                }
            }
            Input::Broken(error) => {
                eprintln!("oskac lsp: {}", error.message());
                let code = match error {
                    frame::FrameError::TooLarge(_) | frame::FrameError::Malformed(_) => {
                        INVALID_REQUEST
                    }
                    frame::FrameError::Truncated(_) => PARSE_ERROR,
                };
                send_message(&message::error(&Id::Null, code, error.message()));
                return ExitCode::from(1);
            }
        }
    }
}
