// SPDX-License-Identifier: Apache-2.0
//! JSON-RPC 2.0 messages: reading a request's id and writing replies. The
//! reader is the toolchain's one (`oska_syntax::parse_json`) and the string
//! writer is `crate::json::quote`; this adds no third copy.

use crate::json::quote;
use oska_syntax::JsonValue;

/// JSON-RPC and LSP error codes.
pub(crate) const PARSE_ERROR: i64 = -32700;
pub(crate) const INVALID_REQUEST: i64 = -32600;
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;
pub(crate) const INVALID_PARAMS: i64 = -32602;
pub(crate) const SERVER_NOT_INITIALIZED: i64 = -32002;

/// The id of a request, kept as it was written so the reply repeats it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Id {
    Null,
    Number(String),
    Text(String),
}

impl Id {
    /// The id a request carries; `None` for a value that is not an id.
    pub(crate) fn of(value: &JsonValue) -> Option<Id> {
        match value {
            JsonValue::Null => Some(Id::Null),
            JsonValue::Number(n) => Some(Id::Number(n.clone())),
            JsonValue::Str(s) => Some(Id::Text(s.clone())),
            _ => None,
        }
    }

    fn json(&self) -> String {
        match self {
            Id::Null => "null".to_string(),
            Id::Number(n) => n.clone(),
            Id::Text(s) => quote(s),
        }
    }
}

/// A reply with `result`, which is JSON text.
pub(crate) fn result(id: &Id, result: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{result}}}",
        id.json()
    )
}

/// An error reply.
pub(crate) fn error(id: &Id, code: i64, message: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":{code},\"message\":{}}}}}",
        id.json(),
        quote(message)
    )
}

/// A message as it goes on the wire: the headers, then the body.
pub(crate) fn framed(body: &str) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}
