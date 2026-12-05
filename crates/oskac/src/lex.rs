// SPDX-License-Identifier: Apache-2.0
//! `oskac lex`: print a file's tokens.

use crate::cli::Flags;
use crate::source::read_source;
use oska_syntax::{Keyword, Punct};
use std::process::ExitCode;

pub(crate) fn command(path: &str, Flags { json, .. }: Flags) -> ExitCode {
    let Some(src) = read_source(path) else {
        return ExitCode::FAILURE;
    };
    match oska_syntax::lex(&src) {
        Ok(tokens) => {
            for token in tokens {
                outln!(
                    "{:>5}..{:<5} {:?}",
                    token.span.start,
                    token.span.end,
                    token.kind
                );
            }
            ExitCode::SUCCESS
        }
        Err(err) if json => {
            outln!("{}", err.locate(path, &src).to_json());
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("{path}: {err}");
            ExitCode::FAILURE
        }
    }
}

/// `oskac lex --tables`: print the lexer's keyword, operator and literal
/// tables as JSON, for the editor grammars (`editors/`). It reads no file
/// and writes none.
pub(crate) fn tables() -> ExitCode {
    outln!("{}", tables_json());
    ExitCode::SUCCESS
}

/// How an editor colours a punctuation token. The match has no `_` arm: a
/// new `Punct` does not compile until it is classified here.
fn punct_class(punct: Punct) -> &'static str {
    match punct {
        Punct::LParen
        | Punct::RParen
        | Punct::LBrace
        | Punct::RBrace
        | Punct::LBracket
        | Punct::RBracket => "delimiter",
        Punct::Comma | Punct::Dot | Punct::Colon | Punct::Hash | Punct::At => "separator",
        Punct::DotDot
        | Punct::Question
        | Punct::Arrow
        | Punct::FatArrow
        | Punct::Plus
        | Punct::Minus
        | Punct::Star
        | Punct::Slash
        | Punct::Percent
        | Punct::Eq
        | Punct::EqEq
        | Punct::Bang
        | Punct::BangEq
        | Punct::Lt
        | Punct::Le
        | Punct::Gt
        | Punct::Ge
        | Punct::AndAnd
        | Punct::OrOr
        | Punct::Pipe
        | Punct::Amp
        | Punct::Caret
        | Punct::Tilde => "operator",
    }
}

/// The tables as one JSON line per section, so a diff of the committed
/// copy names the changed table.
pub(crate) fn tables_json() -> String {
    let quote_all = |words: Vec<String>| {
        let items: Vec<String> = words.iter().map(|w| crate::json::quote(w)).collect();
        format!("[{}]", items.join(", "))
    };
    let keywords = |keep: fn(Keyword) -> bool| {
        quote_all(
            Keyword::ALL
                .into_iter()
                .filter(|kw| keep(*kw))
                .map(|kw| kw.text().to_string())
                .collect(),
        )
    };
    let puncts = |class: &str| {
        quote_all(
            Punct::ALL
                .into_iter()
                .filter(|p| punct_class(*p) == class)
                .map(|p| p.text().to_string())
                .collect(),
        )
    };
    let constant = |kw: Keyword| matches!(kw, Keyword::True | Keyword::False);
    format!(
        "{{\n  \"version\": 1,\n  \"keywords\": {},\n  \"constants\": {},\n  \
         \"operators\": {},\n  \"delimiters\": {},\n  \"separators\": {},\n  \
         \"literals\": {{\"comment\": \"//\", \"string\": \"\\\"\", \"escapes\": {}}}\n}}",
        keywords(|kw| !matches!(kw, Keyword::True | Keyword::False)),
        keywords(constant),
        puncts("operator"),
        puncts("delimiter"),
        puncts("separator"),
        quote_all(oska_syntax::ESCAPES.iter().map(char::to_string).collect()),
    )
}
