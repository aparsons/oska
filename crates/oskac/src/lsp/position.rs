// SPDX-License-Identifier: Apache-2.0
//! Positions: the line and character a client names, and the byte offset
//! `oska-check` names. The client's `character` counts in the encoding the
//! server and client agreed on at `initialize`: `utf-8` (bytes) when the
//! client offers it, else `utf-16` (code units), the one every client
//! supports. Oska counts a line break as `\n` alone, so a `\r` stays at the
//! end of its line, and a lone `\r` is no line break at all (the protocol
//! would break a line there; the Oska lexer does not).

use oska_syntax::JsonValue;

/// How a client counts the characters of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Encoding {
    Utf8,
    #[default]
    Utf16,
}

impl Encoding {
    /// The encoding for a client that offers `offered` in
    /// `capabilities.general.positionEncodings`: `utf-8` when it is
    /// offered, else `utf-16`, which a client that offers nothing, or only
    /// encodings the server lacks, uses.
    pub(crate) fn negotiate(offered: Option<&JsonValue>) -> Encoding {
        let offers = offered.and_then(JsonValue::as_array).unwrap_or_default();
        if offers.iter().any(|o| o.as_str() == Some("utf-8")) {
            Encoding::Utf8
        } else {
            Encoding::Utf16
        }
    }

    /// The name the protocol gives it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Utf16 => "utf-16",
        }
    }

    /// How far a character is, in this encoding's units.
    pub(super) fn width(self, c: char) -> usize {
        match self {
            Encoding::Utf8 => c.len_utf8(),
            Encoding::Utf16 => c.len_utf16(),
        }
    }
}

/// A position in a document: both from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Position {
    pub(crate) line: usize,
    pub(crate) character: usize,
}

/// The line and character of byte `offset` of `text`. An offset past the
/// end is the end; one inside a character is that character's start.
pub(crate) fn position_of(text: &str, offset: usize, encoding: Encoding) -> Position {
    let mut end = offset.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let before = &text[..end];
    let line = before.matches('\n').count();
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let character = before[start..].chars().map(|c| encoding.width(c)).sum();
    Position { line, character }
}

/// The byte offset of `position` in `text`. A line past the end is the
/// end of the text; a character past the end of its line is the end of
/// the line (before its `\n`); one inside a character is that character's
/// start.
pub(crate) fn offset_of(text: &str, position: Position, encoding: Encoding) -> usize {
    let mut start = 0;
    for _ in 0..position.line {
        match text[start..].find('\n') {
            Some(at) => start += at + 1,
            None => return text.len(),
        }
    }
    let line = &text[start..];
    let line = &line[..line.find('\n').unwrap_or(line.len())];
    let mut units = 0;
    for (at, c) in line.char_indices() {
        let next = units + encoding.width(c);
        if next > position.character {
            return start + at;
        }
        units = next;
    }
    start + line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "let a = \"é😀\"\nlet b = 1\r\nend";

    #[test]
    fn counts_characters_in_the_negotiated_encoding() {
        // `é` is 2 bytes, 1 unit; `😀` is 4 bytes, 2 units.
        let after_emoji = TEXT.find('😀').unwrap_or(0) + '😀'.len_utf8();
        assert_eq!(
            position_of(TEXT, after_emoji, Encoding::Utf16),
            Position {
                line: 0,
                character: 12
            }
        );
        assert_eq!(
            position_of(TEXT, after_emoji, Encoding::Utf8),
            Position {
                line: 0,
                character: 15
            }
        );
    }

    #[test]
    fn offsets_and_positions_round_trip() {
        for encoding in [Encoding::Utf8, Encoding::Utf16] {
            for (offset, _) in TEXT.char_indices() {
                let position = position_of(TEXT, offset, encoding);
                assert_eq!(offset_of(TEXT, position, encoding), offset);
            }
        }
    }

    #[test]
    fn a_crlf_line_ends_at_the_line_feed() {
        let b = TEXT.find("let b").unwrap_or(0);
        assert_eq!(
            position_of(TEXT, b, Encoding::Utf16),
            Position {
                line: 1,
                character: 0
            }
        );
        let end = TEXT.find("end").unwrap_or(0);
        assert_eq!(position_of(TEXT, end, Encoding::Utf16).line, 2);
    }

    #[test]
    fn out_of_range_positions_clamp() {
        let at = |line, character| offset_of(TEXT, Position { line, character }, Encoding::Utf16);
        assert_eq!(at(9, 0), TEXT.len());
        assert_eq!(at(2, 99), TEXT.len());
        // Inside the emoji, the emoji's start.
        let emoji = TEXT.find('😀').unwrap_or(0);
        assert_eq!(at(0, 11), emoji);
    }

    #[test]
    fn negotiation_prefers_utf8_and_falls_back_to_utf16() {
        let parse = |s: &str| oska_syntax::parse_json(s).ok();
        let offered = parse("[\"utf-32\",\"utf-8\",\"utf-16\"]");
        assert_eq!(Encoding::negotiate(offered.as_ref()), Encoding::Utf8);
        let offered = parse("[\"utf-16\"]");
        assert_eq!(Encoding::negotiate(offered.as_ref()), Encoding::Utf16);
        let offered = parse("[\"utf-32\"]");
        assert_eq!(Encoding::negotiate(offered.as_ref()), Encoding::Utf16);
        assert_eq!(Encoding::negotiate(None), Encoding::Utf16);
    }
}
