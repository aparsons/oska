// SPDX-License-Identifier: Apache-2.0
//! Hints for code written in another language's habit, such as `def`, a
//! `for (;;)` loop or an f-string (ticket #1455).
//!
//! [`explain`] runs after parsing, over the syntax errors found. It only
//! rewrites the message of an error that already exists: it adds none,
//! removes none, and changes no code, span or fix. So it cannot change
//! what is accepted, and a valid program never sees it.
//!
//! Every Oska form a message suggests must itself compile
//! (`crates/oskac/tests/foreign_syntax.rs` checks each).

use crate::{lex_recovering, Diagnostic, Keyword, Punct, Token, TokenKind};

/// Rewrite the message of each of `errors`, the syntax errors of
/// `src[start..]`, that a foreign habit explains.
pub(crate) fn explain(src: &str, start: usize, errors: &mut [Diagnostic]) {
    if errors.is_empty() {
        return;
    }
    let (mut tokens, _, _) = lex_recovering(src, start);
    // Line breaks are read from the source: a broken file can leave the
    // lexer's bracket depth, which places `Newline` tokens, wrong.
    tokens.retain(|t| t.kind != TokenKind::Newline);
    let source = Source { src, tokens };
    for error in errors {
        if let Some(message) = source.hint(error) {
            error.message = message;
        }
    }
}

/// The words other languages declare a function with.
const FUNCTION_WORDS: [&str; 4] = ["def", "function", "func", "fun"];

/// Where a declaration stands.
enum Place {
    Module,
    /// Among the methods of an `impl` or `trait`.
    Member,
    /// In the body of a function or test.
    Body,
    Other,
}

struct Source<'a> {
    src: &'a str,
    tokens: Vec<Token>,
}

impl<'a> Source<'a> {
    /// The source text of token `i`, or `""` past the end.
    fn text(&self, i: usize) -> &'a str {
        self.tokens
            .get(i)
            .and_then(|t| self.src.get(t.span.start..t.span.end))
            .unwrap_or("")
    }

    fn punct(&self, i: usize, punct: Punct) -> bool {
        matches!(self.tokens.get(i), Some(t) if t.kind == TokenKind::Punct(punct))
    }

    fn ident(&self, i: usize) -> Option<&str> {
        match &self.tokens.get(i)?.kind {
            TokenKind::Ident(name) => Some(name),
            _ => None,
        }
    }

    /// Whether tokens `i` and `j`, `i` before `j`, are on one line.
    fn same_line(&self, i: usize, j: usize) -> bool {
        match (self.tokens.get(i), self.tokens.get(j)) {
            (Some(a), Some(b)) => self
                .src
                .get(a.span.end..b.span.start)
                .is_some_and(|gap| !gap.contains('\n')),
            _ => false,
        }
    }

    /// Whether tokens `i` and `i + 1` touch, as the two of `+=` do.
    fn touching(&self, i: usize) -> bool {
        matches!(
            (self.tokens.get(i), self.tokens.get(i + 1)),
            (Some(a), Some(b)) if a.span.end == b.span.start
        )
    }

    /// Whether token `i` begins a statement or item: the first on its
    /// line, or right after a brace or `pub`.
    fn begins(&self, i: usize) -> bool {
        i == 0
            || !self.same_line(i - 1, i)
            || self.punct(i - 1, Punct::LBrace)
            || self.punct(i - 1, Punct::RBrace)
            || self.text(i - 1) == "pub"
    }

    /// The first token of token `i`'s line.
    fn line_start(&self, i: usize) -> usize {
        let mut first = i;
        while first > 0 && self.same_line(first - 1, first) {
            first -= 1;
        }
        first
    }

    /// Whether token `i` can start an operand.
    fn operand(&self, i: usize) -> bool {
        matches!(
            self.tokens.get(i).map(|t| &t.kind),
            Some(
                TokenKind::Ident(_)
                    | TokenKind::Int(_)
                    | TokenKind::Float(_)
                    | TokenKind::Str(_)
                    | TokenKind::Keyword(Keyword::True | Keyword::False | Keyword::SelfValue)
                    | TokenKind::Punct(Punct::LParen | Punct::Bang)
            )
        )
    }

    /// Whether token `i` can end an operand.
    fn ends_operand(&self, i: usize) -> bool {
        matches!(
            self.tokens.get(i).map(|t| &t.kind),
            Some(
                TokenKind::Ident(_)
                    | TokenKind::Int(_)
                    | TokenKind::Float(_)
                    | TokenKind::Str(_)
                    | TokenKind::Keyword(Keyword::True | Keyword::False | Keyword::SelfValue)
                    | TokenKind::Punct(Punct::RParen | Punct::RBracket)
            )
        )
    }

    fn hint(&self, error: &Diagnostic) -> Option<String> {
        // The first token at or after the error.
        let at = self
            .tokens
            .partition_point(|t| t.span.start < error.span.start);
        match error.code {
            "E0001" => self.quote(error),
            "E0004" => self.f_string(at),
            "E0100" | "E0101" | "E0104" | "E0107" => self
                .declaration(at)
                .or_else(|| self.for_loop(at))
                .or_else(|| self.operator(at))
                .or_else(|| self.word(at))
                .or_else(|| self.colon_block(at))
                .or_else(|| self.arrow(at)),
            _ => None,
        }
    }

    /// Single quotes and backtick strings.
    fn quote(&self, error: &Diagnostic) -> Option<String> {
        let rest = self.src.get(error.span.start..)?;
        let before = self.src.get(..error.span.start)?;
        // A run of backticks is a Markdown fence, not a string.
        let lone_backtick =
            rest.starts_with('`') && !rest.starts_with("``") && !before.ends_with('`');
        (lone_backtick || rest.starts_with('\'')).then(|| {
            "Oska strings take double quotes only, and `{name}` interpolates without a \
             `$`: write `\"hello {name}\"`"
                .to_string()
        })
    }

    /// `f"...{x}..."`: the lexer refuses the `{` of a sink literal.
    fn f_string(&self, at: usize) -> Option<String> {
        // The error is inside the unreadable token, which starts before it.
        let token = self.tokens.get(at.checked_sub(1)?)?;
        self.src
            .get(token.span.start..)?
            .starts_with("f\"")
            .then(|| {
                "Oska has no f-strings: every plain string interpolates, so drop the `f` \
                 and write `\"n is {n}\"`"
                    .to_string()
            })
    }

    /// `def`, `function`, `class`, `import`, `var`, `const` and `let mut`.
    fn declaration(&self, at: usize) -> Option<String> {
        let named = |i: usize| self.ident(i + 1).is_some() && self.same_line(i, i + 1);
        // The error is on the word: at module level, or among methods.
        if self.begins(at) {
            if FUNCTION_WORDS.contains(&self.ident(at).unwrap_or("")) && named(at) {
                return Some(format!(
                    "Oska has no `{}`: declare a function with `fn`, giving each parameter \
                     a type, as `fn add(a: Int, b: Int) -> Int {{ return a + b }}`",
                    self.text(at)
                ));
            }
            match self.ident(at) {
                Some("class") if named(at) => {
                    return Some(
                        "Oska has no `class`: declare the data with \
                         `struct Point { x: Int }` and its methods with \
                         `impl Point { fn get(self) -> Int { return self.x } }`"
                            .to_string(),
                    )
                }
                Some("interface") if named(at) => {
                    return Some(
                        "Oska has no `interface`: declare a trait, as \
                         `trait Area { fn area(self) -> Int }`"
                            .to_string(),
                    )
                }
                Some("import") if named(at) => {
                    return Some(
                        "Oska has no `import`: bring a module into scope with `use`, as \
                         `use std.sql`"
                            .to_string(),
                    )
                }
                Some("from") if named(at) => {
                    return Some(
                        "Oska has no `from` imports: name what to import with `use`, as \
                         `use std.sql.{Db}`"
                            .to_string(),
                    )
                }
                _ => {}
            }
            let keyword = match self.tokens.get(at).map(|t| &t.kind) {
                Some(TokenKind::Keyword(k @ (Keyword::Var | Keyword::Const))) if named(at) => {
                    Some(*k)
                }
                _ => None,
            };
            if let Some(keyword) = keyword {
                let message = match (keyword, self.place(at)) {
                    (_, Place::Member) => {
                        return Some(format!(
                            "`{}` cannot stand in an `impl` or `trait`: declare a constant \
                             outside it, at module level, as `const LIMIT: Int = 10`",
                            self.text(at)
                        ))
                    }
                    // `var` is Oska inside a body.
                    (Keyword::Var, Place::Module) => {
                        "`var` declares a variable inside a function only; at module level, \
                         declare a constant, as `const LIMIT: Int = 10`"
                    }
                    (Keyword::Const, Place::Body) => {
                        "`const` declares a constant at module level only; inside a function, \
                         write `let x = 1`"
                    }
                    _ => return None,
                };
                return Some(message.to_string());
            }
            // `let mut x`: the error covers `let mut`.
            if self.text(at) == "let" && self.text(at + 1) == "mut" && named(at + 1) {
                return Some(
                    "Oska has no `let mut`: a variable that changes is declared with \
                     `var`, as `var x = 1`"
                        .to_string(),
                );
            }
        }
        // `def name` inside a body: the error is on the name.
        let word = at.checked_sub(1)?;
        (FUNCTION_WORDS.contains(&self.ident(word)?) && self.begins(word) && named(word)).then(
            || {
                format!(
                    "Oska has no `{}` and no nested functions: declare a function with `fn` \
                     outside this body, or bind a closure, as `let double = |n: Int| n * 2`",
                    self.text(word)
                )
            },
        )
    }

    /// What token `at` stands in, by the nearest enclosing brace that an
    /// item opens.
    fn place(&self, at: usize) -> Place {
        let mut open = Vec::new();
        for i in 0..at {
            if self.punct(i, Punct::LBrace) {
                open.push(i);
            } else if self.punct(i, Punct::RBrace) {
                open.pop();
            }
        }
        if open.is_empty() {
            return Place::Module;
        }
        for &brace in open.iter().rev() {
            // The item's keyword is between the brace before and this one.
            let item = (0..brace)
                .rev()
                .take_while(|&i| !self.punct(i, Punct::LBrace) && !self.punct(i, Punct::RBrace))
                .find_map(|i| match self.tokens.get(i)?.kind {
                    TokenKind::Keyword(Keyword::Impl | Keyword::Trait) => Some(Place::Member),
                    TokenKind::Keyword(Keyword::Fn | Keyword::Test) => Some(Place::Body),
                    TokenKind::Keyword(Keyword::Struct | Keyword::Enum) => Some(Place::Other),
                    _ => None,
                });
            if let Some(place) = item {
                return place;
            }
        }
        Place::Other
    }

    /// `for (;;)`, `for (x in xs)` and `for x of xs`.
    fn for_loop(&self, at: usize) -> Option<String> {
        let first = self.line_start(at.min(self.tokens.len().checked_sub(1)?));
        let head = (first..=at).find(|&i| {
            self.tokens.get(i).map(|t| &t.kind) == Some(&TokenKind::Keyword(Keyword::For))
        })?;
        // Only the head, before `{`: what follows is the body.
        let in_head: Vec<usize> = (head + 1..self.tokens.len())
            .take_while(|&i| self.same_line(i - 1, i) && !self.punct(i, Punct::LBrace))
            .collect();
        if at > in_head.last().map_or(head, |&i| i) + 1 {
            return None;
        }
        let semicolon = in_head.iter().any(|&i| self.text(i).starts_with(';'));
        if semicolon {
            return Some(
                "Oska has no C-style `for` loop: count with a range, as \
                 `for i in 0..10 { }`, or test a condition with `while`, as \
                 `while i < 10 { i = i + 1 }`"
                    .to_string(),
            );
        }
        let parenthesised = at == head + 1 && self.punct(at, Punct::LParen);
        let of = at == head + 2 && self.text(at) == "of";
        (parenthesised || of).then(|| {
            "an Oska `for` loop is written without parentheses and with `in`, as \
             `for x in xs { }`"
                .to_string()
        })
    }

    /// `x += 1`, `x++` and `===`.
    fn operator(&self, at: usize) -> Option<String> {
        let before = at.checked_sub(1)?;
        if self.punct(at, Punct::Eq) && self.touching(before) {
            if self.punct(before, Punct::EqEq) || self.punct(before, Punct::BangEq) {
                let op = self.text(before);
                return Some(format!("Oska has no `{op}=`: compare with `{op}`"));
            }
            let arithmetic = [
                Punct::Plus,
                Punct::Minus,
                Punct::Star,
                Punct::Slash,
                Punct::Percent,
            ];
            if arithmetic.iter().any(|&p| self.punct(before, p)) {
                let op = self.text(before);
                return Some(self.compound(op, before, at));
            }
        }
        // `i++` fails at its second `+`, and `i--`, two prefix minuses,
        // after it. `a ++ b` is not an increment: the line ends there.
        let first = [before, at.checked_sub(2)?].into_iter().find(|&i| {
            self.touching(i)
                && (!self.same_line(i + 1, i + 2) || self.punct(i + 2, Punct::RBrace))
                && [Punct::Plus, Punct::Minus]
                    .iter()
                    .any(|&p| self.punct(i, p) && self.punct(i + 1, p))
        })?;
        let op = self.text(first);
        Some(self.increment(op, first))
    }

    /// The target of the assignment whose operator starts at token
    /// `op_at`, when it is a plain name or field path on its own.
    fn target(&self, op_at: usize) -> Option<&'a str> {
        let mut first = op_at;
        while first > 0 && self.same_line(first - 1, first) && {
            let previous = first - 1;
            self.ident(previous).is_some()
                || self.punct(previous, Punct::Dot)
                || self.text(previous) == "self"
        } {
            first -= 1;
        }
        if first >= op_at || !self.begins(first) || self.punct(first, Punct::Dot) {
            return None;
        }
        let start = self.tokens.get(first)?.span.start;
        let end = self.tokens.get(op_at - 1)?.span.end;
        self.src.get(start..end)
    }

    /// The value after the `=` at token `eq`, when it is one name or
    /// integer on that line and the statement ends there.
    fn simple_value(&self, eq: usize) -> Option<&'a str> {
        let value = eq + 1;
        let simple = matches!(
            self.tokens.get(value).map(|t| &t.kind),
            Some(TokenKind::Ident(_) | TokenKind::Int(_))
        ) && self.same_line(eq, value);
        let next = value + 1;
        // A punctuation mark on a later line may continue the value.
        let ends = match self.tokens.get(next).map(|t| &t.kind) {
            None => true,
            _ if self.punct(next, Punct::RBrace) || self.text(next).starts_with(';') => true,
            Some(TokenKind::Punct(_)) => false,
            Some(_) => !self.same_line(value, next),
        };
        (simple && ends).then(|| self.text(value))
    }

    /// `x += 1`. The types are unknown here, so a form is shown only with
    /// the type it holds for, and only for a plain target and value.
    fn compound(&self, op: &str, op_at: usize, eq: usize) -> String {
        let full = match (self.target(op_at), self.simple_value(eq)) {
            (Some(target), Some(value)) => {
                format!("which for `Int` values is `{target} = {target} {op} {value}`")
            }
            _ => format!(
                "repeating the target to the right of `=`, then `{op}`, then the value, \
                 in parentheses if it has an operator"
            ),
        };
        // `+` is for numbers only.
        let strings = if op == "+" {
            "; strings are joined by interpolation, as `\"{a}{b}\"`"
        } else {
            ""
        };
        format!("Oska has no `{op}=`: write the assignment in full, {full}{strings}")
    }

    /// `x++` and `x--`.
    fn increment(&self, op: &str, op_at: usize) -> String {
        let full = match self.target(op_at) {
            Some(target) => format!(
                "as `{target} = {target} {op} 1` for an `Int` or \
                 `{target} = {target} {op} 1.0` for a `Float`"
            ),
            None => format!("repeating the target to the right of `=`, then `{op}` and one"),
        };
        format!("Oska has no `{op}{op}`: write the assignment in full, {full}")
    }

    /// `and`, `or`, `not`, `elif`, `switch` and `lambda`.
    fn word(&self, at: usize) -> Option<String> {
        // `a and b`: the error is on the word between two operands.
        if let Some(word @ ("and" | "or")) = self.ident(at) {
            if at > 0
                && self.ends_operand(at - 1)
                && self.same_line(at - 1, at)
                && self.operand(at + 1)
                && self.same_line(at, at + 1)
            {
                let (op, example) = match word {
                    "and" => ("&&", "a && b"),
                    _ => ("||", "a || b"),
                };
                return Some(format!("Oska writes `{word}` as `{op}`: `{example}`"));
            }
        }
        // `elif c`: the error is on `elif` or on the condition after it.
        let elif = [at, at.wrapping_sub(1)].into_iter().find(|&i| {
            matches!(self.ident(i), Some("elif" | "elsif" | "elseif"))
                && i > 0
                && self.punct(i - 1, Punct::RBrace)
                && self.operand(i + 1)
                && self.same_line(i, i + 1)
        });
        if let Some(i) = elif {
            return Some(format!(
                "Oska has no `{}`: write `else if` on the line of the closing brace",
                self.text(i)
            ));
        }
        // The rest are a word before an operand, with the error on the
        // operand.
        let i = at.checked_sub(1)?;
        if !(self.operand(at) && self.same_line(i, at)) {
            return None;
        }
        match self.ident(i)? {
            "not" if self.begins(i) || self.prefix_position(i) => {
                Some("Oska writes `not` as `!`: `!done`".to_string())
            }
            "switch" if self.begins(i) => Some(
                "Oska has no `switch`: use `match`, one arm to a line, with `_` for the \
                 rest, as `let y = match x { _ => 0 }`"
                    .to_string(),
            ),
            "lambda" => {
                Some("Oska has no `lambda`: write a closure, as `|n: Int| n * 2`".to_string())
            }
            _ => None,
        }
    }

    /// Whether only a prefix operator or operand can stand at token `i`.
    fn prefix_position(&self, i: usize) -> bool {
        i > 0
            && matches!(
                self.tokens.get(i - 1).map(|t| &t.kind),
                Some(
                    TokenKind::Keyword(Keyword::If | Keyword::While | Keyword::Return)
                        | TokenKind::Punct(Punct::Eq | Punct::LParen | Punct::AndAnd | Punct::OrOr)
                )
            )
    }

    /// `if x:`, a block opened with a colon.
    fn colon_block(&self, at: usize) -> Option<String> {
        if !self.punct(at, Punct::Colon) {
            return None;
        }
        let ends_line = !self.same_line(at, at + 1);
        let opens = (self.line_start(at)..at).any(|i| {
            matches!(
                self.tokens.get(i).map(|t| &t.kind),
                Some(TokenKind::Keyword(
                    Keyword::If | Keyword::Else | Keyword::While | Keyword::For | Keyword::Match
                ))
            )
        });
        (ends_line && opens)
            .then(|| "Oska opens a block with a brace, not `:`, as `if x > 0 { }`".to_string())
    }

    /// `(a) => a + 1` and `a => a + 1`.
    fn arrow(&self, at: usize) -> Option<String> {
        if !self.punct(at, Punct::FatArrow) {
            return None;
        }
        let mut first = at.checked_sub(1)?;
        if self.punct(first, Punct::RParen) {
            let mut depth = 0usize;
            loop {
                if self.punct(first, Punct::RParen) {
                    depth += 1;
                } else if self.punct(first, Punct::LParen) {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                first = first.checked_sub(1)?;
            }
        } else {
            self.ident(first)?;
        }
        let before = first.checked_sub(1)?;
        [Punct::Eq, Punct::LParen, Punct::Comma]
            .iter()
            .any(|&p| self.punct(before, p))
            .then(|| "Oska has no `=>` functions: write a closure, as `|n: Int| n * 2`".to_string())
    }
}
