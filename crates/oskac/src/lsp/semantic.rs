// SPDX-License-Identifier: Apache-2.0
//! Semantic tokens (spec #1224): `textDocument/semanticTokens/full`. The
//! lexer classes the words of a file: keywords (and the constants `true`
//! and `false`), strings, numbers and comments. The server reads the
//! document's text and nothing else, so the request adds no authority.
//!
//! The legend below is the one place that names the token types and
//! modifiers. A client reads it from the `initialize` result and maps the
//! indexes in each reply to its own colours; a new type goes at the end,
//! so an index never changes meaning.

use super::position::{position_of, Encoding};
use super::workspace::Workspace;
use oska_syntax::{Span, TokenKind};

/// The token types the server uses, in the order of their index. Names are
/// the standard LSP 3.17 ones.
pub(super) const TOKEN_TYPES: [&str; 4] = ["keyword", "string", "number", "comment"];

/// The token modifiers the server uses, in the order of their bit.
pub(super) const TOKEN_MODIFIERS: [&str; 0] = [];

const KEYWORD: u32 = 0;
const STRING: u32 = 1;
const NUMBER: u32 = 2;
const COMMENT: u32 = 3;

/// The `semanticTokensProvider` capability: the legend, and full requests
/// only (range and delta are out of scope for version one).
pub(super) fn capability() -> String {
    let quote_all = |names: &[&str]| {
        names
            .iter()
            .map(|n| crate::json::quote(n))
            .collect::<Vec<_>>()
            .join(",")
    };
    format!(
        "{{\"legend\":{{\"tokenTypes\":[{}],\"tokenModifiers\":[{}]}},\"range\":false,\"full\":true}}",
        quote_all(&TOKEN_TYPES),
        quote_all(&TOKEN_MODIFIERS)
    )
}

/// One classed piece of the text.
struct Piece {
    span: Span,
    class: u32,
}

/// The pieces the lexer classes, in source order. `None` when the text
/// does not lex.
fn pieces(text: &str) -> Option<Vec<Piece>> {
    let (tokens, comments) = oska_syntax::lex_with_comments(text).ok()?;
    let mut pieces: Vec<Piece> = Vec::new();
    for token in tokens {
        let class = match token.kind {
            TokenKind::Keyword(_) => KEYWORD,
            TokenKind::Str(_) | TokenKind::SinkStr { .. } => STRING,
            TokenKind::Int(_) | TokenKind::Float(_) => NUMBER,
            TokenKind::Ident(_) | TokenKind::Punct(_) | TokenKind::Newline => continue,
        };
        pieces.push(Piece {
            span: token.span,
            class,
        });
    }
    pieces.extend(comments.into_iter().map(|c| Piece {
        span: c.span,
        class: COMMENT,
    }));
    pieces.sort_by_key(|p| p.span.start);
    Some(pieces)
}

/// The flat `data` array of a reply: five numbers per token (line and
/// start relative to the token before, length, type, modifiers). A token
/// that spans lines is cut at each line break, because a client need not
/// support a multiline token.
pub(super) fn data(text: &str, encoding: Encoding) -> Vec<u32> {
    let mut data = Vec::new();
    let (mut last_line, mut last_start) = (0usize, 0usize);
    for piece in pieces(text).unwrap_or_default() {
        let mut at = piece.span.start;
        let end = piece.span.end.min(text.len());
        while at < end {
            let line_end = text[at..end].find('\n').map_or(end, |n| at + n);
            let line = text[at..line_end].trim_end_matches('\r');
            if !line.is_empty() {
                let start = position_of(text, at, encoding);
                let length: usize = line
                    .chars()
                    .map(|c| match encoding {
                        Encoding::Utf8 => c.len_utf8(),
                        Encoding::Utf16 => c.len_utf16(),
                    })
                    .sum();
                let delta_start = if start.line == last_line {
                    start.character.saturating_sub(last_start)
                } else {
                    start.character
                };
                data.extend([
                    to_u32(start.line.saturating_sub(last_line)),
                    to_u32(delta_start),
                    to_u32(length),
                    piece.class,
                    0,
                ]);
                last_line = start.line;
                last_start = start.character;
            }
            at = line_end + 1;
        }
    }
    data
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl Workspace {
    /// The reply to `textDocument/semanticTokens/full` for an open
    /// document: `null` for a document the server does not hold.
    pub(crate) fn semantic_tokens(&self, uri_text: &str) -> String {
        let Some(document) = self
            .path_of(uri_text)
            .ok()
            .and_then(|path| self.documents.get(&path))
        else {
            return "null".to_string();
        };
        let numbers: Vec<String> = data(&document.text, self.encoding)
            .iter()
            .map(u32::to_string)
            .collect();
        format!("{{\"data\":[{}]}}", numbers.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_each_kind_and_encodes_positions_relative() {
        // `let` keyword, `1` number, comment, then a string on line 1.
        let text = "let x = 1 // note\n\"é\"";
        let got = data(text, Encoding::Utf16);
        assert_eq!(
            got,
            [
                0, 0, 3, KEYWORD, 0, // let
                0, 8, 1, NUMBER, 0, // 1
                0, 2, 7, COMMENT, 0, // // note
                1, 0, 3, STRING, 0, // "é"
            ]
        );
    }

    #[test]
    fn a_multiline_string_is_cut_at_the_line_break() {
        let got = data("\"a\nb\"", Encoding::Utf16);
        assert_eq!(got, [0, 0, 2, STRING, 0, 1, 0, 2, STRING, 0]);
    }

    #[test]
    fn a_file_that_does_not_lex_has_no_tokens() {
        assert!(data("\"unterminated", Encoding::Utf16).is_empty());
    }

    #[test]
    fn the_capability_names_the_legend() {
        let cap = capability();
        assert!(cap.contains("\"tokenTypes\":[\"keyword\",\"string\",\"number\",\"comment\"]"));
        assert!(cap.contains("\"full\":true"));
        assert!(cap.contains("\"range\":false"));
    }
}
