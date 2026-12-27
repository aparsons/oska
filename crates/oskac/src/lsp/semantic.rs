// SPDX-License-Identifier: Apache-2.0
//! Semantic tokens (spec #1224): `textDocument/semanticTokens/full`. The
//! lexer classes the words of a file: keywords (and the constants `true`
//! and `false`), strings, numbers and comments. The server reads the
//! document's text and nothing else, so the request adds no authority.
//!
//! Names are classed from the checker's position index (kind, definition,
//! authority), never from the text of a name: a name in a comment or a
//! string is not a name at all, because the lexer has already taken it.
//!
//! The legend below is the one place that names the token types and
//! modifiers. A client reads it from the `initialize` result and maps the
//! indexes in each reply to its own colours; a new type goes at the end,
//! so an index never changes meaning.

use super::navigate::OffsetMap;
use super::position::Encoding;
use super::workspace::Workspace;
use oska_check::position::{Entry, Kind, Role};
use oska_syntax::{Span, TokenKind};
use std::collections::HashMap;
use std::path::Path;

/// The token types the server uses, in the order of their index. Names are
/// the standard LSP 3.17 ones.
pub(super) const TOKEN_TYPES: [&str; 14] = [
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

/// The token modifiers the server uses, in the order of their bit.
/// `authority` is the server's own: the name's value holds a capability.
pub(super) const TOKEN_MODIFIERS: [&str; 2] = ["definition", "authority"];

const KEYWORD: u32 = 0;
const STRING: u32 = 1;
const NUMBER: u32 = 2;
const COMMENT: u32 = 3;
const FUNCTION: u32 = 4;
const TYPE: u32 = 5;
const INTERFACE: u32 = 6;
const PROPERTY: u32 = 7;
const VARIABLE: u32 = 8;
const PARAMETER: u32 = 9;
const CAPABILITY: u32 = 10;
const ENUM_MEMBER: u32 = 11;
const TYPE_PARAMETER: u32 = 12;
const METHOD: u32 = 13;

const DEFINITION: u32 = 1;
const AUTHORITY: u32 = 2;

/// What the index says about a name at a span of the document: its type
/// index and modifier bits.
pub(super) type Names<'a> = &'a dyn Fn(Span) -> Option<(u32, u32)>;

/// The token type of an index entry's kind.
fn class_of(kind: Kind) -> u32 {
    match kind {
        Kind::Local => VARIABLE,
        Kind::Param => PARAMETER,
        Kind::Function => FUNCTION,
        Kind::Method => METHOD,
        Kind::Const => VARIABLE,
        Kind::Type => TYPE,
        Kind::Trait => INTERFACE,
        Kind::TypeParam => TYPE_PARAMETER,
        Kind::Variant => ENUM_MEMBER,
        Kind::Field => PROPERTY,
    }
}

/// The class and modifiers of one index entry.
fn of_entry(entry: &Entry) -> (u32, u32) {
    let mut modifiers = 0;
    if entry.role == Role::Definition {
        modifiers |= DEFINITION;
    }
    if entry.authority {
        modifiers |= AUTHORITY;
    }
    (class_of(entry.kind), modifiers)
}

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
    modifiers: u32,
}

/// The most tokens a reply carries. At most about 60 bytes each as JSON,
/// so a reply stays far under the 32 MiB a client reads (`frame.rs`), and a
/// file built to have millions of tokens gets the first of them.
const MAX_TOKENS: usize = 400_000;

/// The largest document the server lexes for tokens. A bigger one gets an
/// empty reply: its lexed tokens alone would take more memory than the
/// feature is worth.
const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;

/// How many broken lines the lexer skips in one document before the rest
/// of it goes uncoloured. Each one costs a lex of the text after it.
const MAX_RECOVERIES: usize = 256;

/// The tokens and comments of `text`, whether or not it lexes. A line the
/// lexer cannot read keeps the tokens before the error on it, and the text
/// after that line is lexed again, so one unfinished line does not take
/// the colour of the rest of the file.
fn lex_lossy(text: &str) -> (Vec<oska_syntax::Token>, Vec<oska_syntax::Comment>) {
    let mut tokens = Vec::new();
    let mut comments = Vec::new();
    let mut base = 0;
    let shift = |span: Span, base: usize| Span {
        start: span.start + base,
        end: span.end + base,
    };
    let mut add = |lexed: (Vec<oska_syntax::Token>, Vec<oska_syntax::Comment>),
                   base: usize,
                   tokens: &mut Vec<oska_syntax::Token>| {
        for mut token in lexed.0 {
            token.span = shift(token.span, base);
            tokens.push(token);
        }
        for mut comment in lexed.1 {
            comment.span = shift(comment.span, base);
            comments.push(comment);
        }
    };
    for _ in 0..=MAX_RECOVERIES {
        let rest = &text[base..];
        let error = match oska_syntax::lex_with_comments(rest) {
            Ok(lexed) => {
                add(lexed, base, &mut tokens);
                break;
            }
            Err(error) => error,
        };
        let mut at = error.span.start.min(rest.len());
        while !rest.is_char_boundary(at) {
            at -= 1;
        }
        let line_start = rest[..at].rfind('\n').map_or(0, |n| n + 1);
        let line_end = rest[at..].find('\n').map_or(rest.len(), |n| at + n);
        // The tokens before the error on its line, or failing that the
        // lines before it.
        match oska_syntax::lex_with_comments(&rest[..at]) {
            Ok(lexed) => add(lexed, base, &mut tokens),
            Err(_) => {
                if let Ok(lexed) = oska_syntax::lex_with_comments(&rest[..line_start]) {
                    add(lexed, base, &mut tokens);
                }
            }
        }
        base += line_end.max(1).min(rest.len());
        if base >= text.len() {
            break;
        }
    }
    (tokens, comments)
}

/// The pieces the lexer classes, in source order, at most [`MAX_TOKENS`].
fn pieces(text: &str, names: Names) -> Vec<Piece> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Vec::new();
    }
    let (tokens, comments) = lex_lossy(text);
    let mut pieces: Vec<Piece> = Vec::new();
    for token in tokens {
        let (class, modifiers) = match &token.kind {
            TokenKind::Keyword(_) => (KEYWORD, 0),
            TokenKind::Str(_) | TokenKind::SinkStr { .. } => (STRING, 0),
            TokenKind::Int(_) | TokenKind::Float(_) => (NUMBER, 0),
            TokenKind::Ident(word) => match names(token.span) {
                Some(found) => found,
                // The prelude's own capability types have no entry in the
                // package's index; the checker's table of them names them.
                None if oska_check::builtins::is_capability(word) => (CAPABILITY, AUTHORITY),
                // `Array` is the prelude's own type (ADR 0071), with no
                // entry in the package's index.
                None if word == oska_check::ARRAY_TYPE_NAME => (TYPE, 0),
                None => continue,
            },
            TokenKind::Punct(_) | TokenKind::Newline | TokenKind::Error => continue,
        };
        pieces.push(Piece {
            span: token.span,
            class,
            modifiers,
        });
    }
    pieces.extend(comments.into_iter().map(|c| Piece {
        span: c.span,
        class: COMMENT,
        modifiers: 0,
    }));
    pieces.sort_by_key(|p| p.span.start);
    pieces.truncate(MAX_TOKENS);
    pieces
}

/// The flat `data` array of a reply: five numbers per token (line and
/// start relative to the token before, length, type, modifiers). A token
/// that spans lines is cut at each line break, because a client need not
/// support a multiline token.
pub(super) fn data(text: &str, encoding: Encoding, names: Names) -> Vec<u32> {
    let mut data = Vec::new();
    let (mut last_line, mut last_start) = (0usize, 0usize);
    // Pieces are in source order, so the position is carried forward from
    // the last one rather than counted from the start of the text each
    // time, which would make a long file quadratic.
    let mut cursor = Cursor::default();
    for piece in pieces(text, names) {
        let mut at = piece.span.start;
        let end = piece.span.end.min(text.len());
        while at < end {
            let line_end = text[at..end].find('\n').map_or(end, |n| at + n);
            let line = text[at..line_end].trim_end_matches('\r');
            if !line.is_empty() && at >= cursor.byte {
                cursor.advance(text, at, encoding);
                let length: usize = line.chars().map(|c| encoding.width(c)).sum();
                let delta_start = if cursor.line == last_line {
                    cursor.character.saturating_sub(last_start)
                } else {
                    cursor.character
                };
                data.extend([
                    to_u32(cursor.line.saturating_sub(last_line)),
                    to_u32(delta_start),
                    to_u32(length),
                    piece.class,
                    piece.modifiers,
                ]);
                last_line = cursor.line;
                last_start = cursor.character;
            }
            at = line_end + 1;
        }
    }
    data
}

/// A position that only moves forward through a text.
#[derive(Default)]
struct Cursor {
    byte: usize,
    line: usize,
    character: usize,
}

impl Cursor {
    /// Move to byte `to`, a character boundary at or after the cursor.
    fn advance(&mut self, text: &str, to: usize, encoding: Encoding) {
        for c in text[self.byte..to].chars() {
            if c == '\n' {
                self.line += 1;
                self.character = 0;
            } else {
                self.character += encoding.width(c);
            }
        }
        self.byte = to;
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The index entries of one file, with the offsets moved from the text now
/// to the text the index was made from.
struct NameLookup<'a> {
    entries: HashMap<(usize, usize), &'a Entry>,
    map: OffsetMap,
}

impl NameLookup<'_> {
    fn find(&self, span: Span) -> Option<(u32, u32)> {
        let start = self.map.map(span.start)?;
        let entry = self
            .entries
            .get(&(start, start + (span.end - span.start)))?;
        Some(of_entry(entry))
    }
}

impl Workspace {
    /// The names the last check of the package found in the file at
    /// `path`. After an edit the index is older than the text: a name is
    /// found only where the edit left its line alone.
    fn name_lookup(&self, path: &Path, text: &str) -> Option<NameLookup<'_>> {
        let snapshot = self.snapshots.get(&self.key_of(path))?;
        let old = snapshot.texts.get(path)?;
        let name = snapshot.index_name(path)?;
        let file = snapshot.index.files.iter().position(|f| *f == name)?;
        let entries = snapshot
            .index
            .entries
            .iter()
            .filter(|e| e.file == file)
            .map(|e| ((e.span.start, e.span.end), e))
            .collect();
        Some(NameLookup {
            entries,
            map: OffsetMap::new(text, old),
        })
    }

    /// The reply to `textDocument/semanticTokens/full` for an open
    /// document: `null` for a document the server does not hold.
    pub(crate) fn semantic_tokens(&self, uri_text: &str) -> String {
        let Some(path) = self.path_of(uri_text).ok() else {
            return "null".to_string();
        };
        let Some(document) = self.documents.get(&path) else {
            return "null".to_string();
        };
        let index = self.name_lookup(&path, &document.text);
        let names = |span: Span| index.as_ref().and_then(|index| index.find(span));
        let numbers: Vec<String> = data(&document.text, self.encoding, &names)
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
        let got = data(text, Encoding::Utf16, &|_| None);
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
        let got = data("\"a\nb\"", Encoding::Utf16, &|_| None);
        assert_eq!(got, [0, 0, 2, STRING, 0, 1, 0, 2, STRING, 0]);
    }

    #[test]
    fn a_line_that_does_not_lex_costs_only_its_own_tokens() {
        let text = "let a = 1\nlet b = \"unterminated\nlet c = 2\n";
        let got = data(text, Encoding::Utf16, &|_| None);
        // Line 0 whole, line 1 up to the string, line 2 whole.
        assert_eq!(
            got,
            [
                0, 0, 3, KEYWORD, 0, 0, 8, 1, NUMBER, 0, // let a = 1
                1, 0, 3, KEYWORD, 0, // let b =, the string is lost
                1, 0, 3, KEYWORD, 0, 0, 8, 1, NUMBER, 0, // let c = 2
            ]
        );
    }

    #[test]
    fn the_capability_names_the_legend() {
        let cap = capability();
        assert!(cap.contains("\"tokenTypes\":[\"keyword\",\"string\",\"number\",\"comment\","));
        assert!(cap.contains("\"tokenModifiers\":[\"definition\",\"authority\"]"));
        assert!(cap.contains("\"full\":true"));
        assert!(cap.contains("\"range\":false"));
    }
}
