// SPDX-License-Identifier: Apache-2.0
//! Recursive-descent parser for Oska modules, expressions, statements, and
//! types.
//!
//! Operator precedence, loosest first:
//!
//! | Level | Operators | Associativity |
//! |---|---|---|
//! | 1 | `implies` | right |
//! | 2 | `..` | none |
//! | 3 | `\|\|` | left |
//! | 4 | `&&` | left |
//! | 5 | `==` `!=` `<` `<=` `>` `>=` | none (chaining is error E0105) |
//! | 6 | `\|` | left |
//! | 7 | `^` | left |
//! | 8 | `&` | left |
//! | 9 | `<<` `>>` | none (chaining is error E0108) |
//! | 10 | `+` `-` | left |
//! | 11 | `*` `/` `%` | left |
//! | 12 | prefix `-` `!` `~` | prefix |
//! | 13 | call `f(..)`, field `.name`, `?` | postfix |
//!
//! The bitwise and shift levels (6 to 9) follow Rust's order, but a
//! bitwise or shift operator whose operand, or whose parent, is a
//! different binary operator (or a range) without parentheses is error
//! `E0108`, so the order never decides what such code means. A chain of
//! one associative operator, such as `a ^ b ^ c`, needs none; shifts do
//! not associate, so `a << b << c` needs them too. `<<` and `>>` are two
//! adjacent `<` or `>` tokens in expression position: the lexer emits
//! them singly, so `List<List<U8>>` still closes both arguments. `|` in
//! prefix position starts a closure, and in infix position is bitwise
//! or.
//!
//! Diagnostic codes:
//!
//! - `E0100`: expected an expression, type, or pattern, found something else
//! - `E0101`: expected a specific token
//! - `E0102`: string interpolation holds something other than a name or
//!   field path
//! - `E0103`: a bare `{ ... }` block used as a statement
//! - `E0104`: `let` or `var` without an initializer
//! - `E0105`: chained comparison such as `a < b < c`
//! - `E0106`: invalid assignment target
//! - `E0107`: a statement at module level, where only items are allowed
//! - `E0108`: a bitwise or shift operator mixed with a different binary
//!   operator without parentheses, such as `x & mask == 0`
//! - `E0110`: `ensures` without a `|r|` binding for the return value
//! - `E0111`: a `self` or `var self` receiver that is not the first parameter
//! - `E0112`: `var` on a parameter other than the `self` receiver
//! - `E0113`: a `where` clause; bounds are written inline
//! - `E0120`: a missing comma between declared fields or enum variants
//! - `E0130`: a glob import such as `use a.*`
//! - `E0131`: a renaming import such as `use a.b as c`
//! - `E0132`: an attribute name outside the fixed set (only `integration`)
//! - `E0133`: `unsafe`, which v0 does not have
//! - `E0140`: an or-pattern such as `A | B`, which v0 does not support
//! - `E0141`: a range pattern such as `1..5`, which v0 does not support
//! - `E0142`: an `@` binding such as `v @ Some(_)`, which v0 does not support
//! - `E0143`: a comma between `match` arms
//! - `E0150`: a `self` or `var self` receiver on a function outside an
//!   `impl` or `trait` block
//! - `E0151`: `pub` on an `impl` block; mark methods `pub` instead
//! - `E0160`: a string pattern with an interpolation hole; patterns are
//!   plain literals
//! - `E0161`: a test name with an interpolation hole
//! - `E0162`: `pub` on a trait method, which takes its visibility from the
//!   trait
//! - `E0163`: `pub test`; tests are never exported
//! - `E0164`: `pub use`; re-exports are not defined in v0
//! - `E0165`: `#[integration]` on an item other than `test`
//! - `E0170`: `#[capability]` on an item other than `struct`, in the
//!   prelude ([`parse_prelude`]); in user code the attribute is `E0132`
//!
//! Diagnostics `E0005`, `E0108`, `E0112`, `E0120`, `E0143`, `E0151`,
//! `E0162`–`E0164`, and `E0170` can carry a machine-applicable
//! [`Fix`](crate::Fix). `E0102`'s fix is the checker's, which can tell
//! whether the hole's expression is pure (`oska-check`'s `hoist.rs`).

use crate::ast::{
    Arg, AssocLength, Attribute, BinaryOp, Block, ClosureParam, ConstDecl, Ensures, EnumDecl, Expr,
    ExprKind, Field, Fields, FnDecl, GenericParam, Ident, ImplDecl, Item, ItemKind, MatchArm,
    Module, Param, Pattern, PatternArg, PatternKind, Requires, SelfParam, Stmt, StmtKind, StrPart,
    StructDecl, TestDecl, TraitDecl, Type, TypeKind, UnaryOp, UseDecl, UseOnce, Variant,
    Visibility,
};
use crate::{
    join, lex_from, lex_recovering, resolve_escape, Diagnostic, Edit, Keyword, Punct, Span, Token,
    TokenKind, MAX_SYNTAX_ERRORS,
};

/// What the parser read from a source file: the tree and every syntax
/// error (ADR 0066, spec #1222).
///
/// The parser recovers at item level: it skips a broken item to the next
/// top-level item at a line start, and the tree holds one [error
/// node](crate::ast::ItemKind::Error) for the skipped text and one error
/// for the break. Code that builds or runs a program takes the tree only
/// when `errors` is empty and [`Module::has_error_node`] is false.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseResult {
    pub module: Module,
    pub errors: Vec<Diagnostic>,
}

impl ParseResult {
    /// The tree when the source has no syntax error, else the first error.
    /// A tree with an error node is refused even when `errors` is empty
    /// (defence in depth, ADR 0066).
    pub fn into_result(self) -> Result<Module, Diagnostic> {
        match self.errors.into_iter().next() {
            Some(first) => Err(first),
            None => match self.module.error_node_spans().first() {
                Some(&span) => Err(missing_error(span)),
                None => Ok(self.module),
            },
        }
    }
}

/// The error for an error node that has no error beside it.
fn missing_error(span: Span) -> Diagnostic {
    Diagnostic::new(
        "E0001",
        "the tree holds an error node with no syntax error",
        span,
    )
}

impl ParseResult {
    /// The tree when the source has no syntax error, else every error (an
    /// error node with no error beside it counts, as in `into_result`).
    pub fn into_result_all(self) -> Result<Module, Vec<Diagnostic>> {
        if !self.errors.is_empty() {
            Err(self.errors)
        } else if let Some(&span) = self.module.error_node_spans().first() {
            Err(vec![missing_error(span)])
        } else {
            Ok(self.module)
        }
    }
}

/// Parse a whole source file, as [`parse_module`] does, and return the
/// tree together with all syntax errors. At most `MAX_SYNTAX_ERRORS`
/// (100) errors are listed; past that, the rest of the file is one error
/// node.
pub fn parse_module_result(src: &str) -> ParseResult {
    recovering(src, 0, Mode::User)
}

/// [`parse_module_result`] for `src[start..]`, with every span an offset
/// into all of `src`: one module of a text that joins a package's modules
/// end to end.
pub fn parse_module_result_at(src: &str, start: usize) -> ParseResult {
    recovering(src, start, Mode::User)
}

/// [`parse_module_result_at`] for a `std` module written in Oska, which
/// may write the std-only attributes (`#[algorithm(..)]`).
pub fn parse_std_module_result_at(src: &str, start: usize) -> ParseResult {
    recovering(src, start, Mode::Std)
}

/// The keywords and `#` that start an item.
fn starts_item(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Keyword(
            Keyword::Fn
                | Keyword::Use
                | Keyword::Const
                | Keyword::Test
                | Keyword::Struct
                | Keyword::Enum
                | Keyword::Impl
                | Keyword::Trait
                | Keyword::Pub
                | Keyword::Cap
        ) | TokenKind::Punct(Punct::Hash)
    )
}

fn recovering(src: &str, start: usize, mode: Mode) -> ParseResult {
    let (tokens, _, lex_errors) = lex_recovering(src, start);
    let mut parser = Parser {
        src,
        tokens,
        pos: 0,
        prev_end: start,
        mode,
        recover: true,
        errors: Vec::new(),
        lex_errors,
        handled: Vec::new(),
        in_body: 0,
        stmt_start: 0,
        repaired: None,
        virtual_break: None,
    };
    let mut items = Vec::new();
    loop {
        parser.skip_newlines();
        if parser.peek().is_none() {
            break;
        }
        let first = parser.pos;
        let outcome = parser.item().and_then(|item| {
            if parser.at_item_end(&item) {
                Ok(item)
            } else {
                Err(parser.expected("a line break after the item"))
            }
        });
        let parse_error = match outcome {
            Ok(item) if !parser.any_unreadable(first..parser.pos) => {
                parser.handled.clear();
                items.push(item);
                continue;
            }
            Ok(_) => None,
            Err(error) => Some(error),
        };
        // Skip to the next item that starts at the beginning of a line.
        let resume_from = if parse_error.is_some() {
            first + 1
        } else {
            (first + 1).max(parser.pos)
        };
        let past_cap = parser.errors.len() >= MAX_SYNTAX_ERRORS;
        let target = if past_cap {
            parser.tokens.len()
        } else {
            (resume_from..parser.tokens.len())
                .find(|&i| {
                    let token = &parser.tokens[i];
                    let at_line_start = token.span.start == start
                        || src.as_bytes().get(token.span.start.wrapping_sub(1)) == Some(&b'\n');
                    at_line_start && starts_item(&token.kind)
                })
                .unwrap_or(parser.tokens.len())
        };
        let end = target.max(first + 1).min(parser.tokens.len());
        let found = parser.broken_errors(first..end, parse_error);
        parser.errors.extend(found);
        let broken = &parser.tokens[first..end];
        let last = broken
            .iter()
            .rev()
            .find(|t| t.kind != TokenKind::Newline)
            .map_or(broken[0].span, |t| t.span);
        items.push(Item {
            visibility: Visibility::Private,
            attributes: Vec::new(),
            kind: ItemKind::Error,
            span: Span {
                start: broken[0].span.start,
                end: last.end,
            },
        });
        parser.pos = target;
        parser.prev_end = last.end;
        parser.handled.clear();
        // A broken item can leave the lexer's bracket depth wrong, which
        // decides where it puts line breaks: lex the rest again from here.
        parser.relex_from(target);
    }
    let mut errors = std::mem::take(&mut parser.errors);
    // An error inside text that an earlier error's fix removes (the closing
    // line of a Markdown fence) is that error's follow-on, not a second one.
    let mut removed: Vec<Span> = Vec::new();
    errors.retain(|e| {
        if removed
            .iter()
            .any(|s| s.start <= e.span.start && e.span.end <= s.end)
        {
            return false;
        }
        if let Some(fix) = &e.fix {
            removed.extend(fix.edits.iter().map(|edit| edit.span));
        }
        true
    });
    errors.truncate(MAX_SYNTAX_ERRORS);
    crate::foreign::explain(src, start, &mut errors);
    ParseResult {
        module: Module {
            items,
            span: Span {
                start,
                end: src.len(),
            },
        },
        errors,
    }
}

/// Parse a whole source file: a sequence of items separated by line
/// breaks. The error is the first syntax error of the file (the parser
/// recovers past it, as [`parse_module_result`] does, and the rest are
/// dropped).
pub fn parse_module(src: &str) -> Result<Module, Diagnostic> {
    parse_module_result(src).into_result()
}

/// Parse the source of the **prelude**, which declares what user code
/// cannot: functions without bodies, whose behavior is built in, and
/// built-in capabilities, marked `#[capability]`. Otherwise it is the
/// same grammar as [`parse_module`].
pub fn parse_prelude(src: &str) -> Result<Module, Diagnostic> {
    module(src, Mode::Prelude)
}

/// Parse `src[start..]` as a whole source file, as [`parse_module`]
/// does, with every span an offset into all of `src`: one module of a
/// text that joins a package's modules end to end.
pub fn parse_module_at(src: &str, start: usize) -> Result<Module, Diagnostic> {
    let mut parser = Parser::new_at(src, start)?;
    let items = parser.items()?;
    Ok(Module {
        items,
        span: Span {
            start,
            end: src.len(),
        },
    })
}

/// [`parse_module_at`] for the source of the toolchain's own `std.rt`,
/// which, like the prelude, has functions without bodies.
pub fn parse_prelude_at(src: &str, start: usize) -> Result<Module, Diagnostic> {
    let mut parser = Parser::new_at(src, start)?;
    parser.mode = Mode::Prelude;
    let items = parser.items()?;
    Ok(Module {
        items,
        span: Span {
            start,
            end: src.len(),
        },
    })
}

fn module(src: &str, mode: Mode) -> Result<Module, Diagnostic> {
    let mut parser = Parser::new(src)?;
    parser.mode = mode;
    let items = parser.items()?;
    Ok(Module {
        items,
        span: Span {
            start: 0,
            end: src.len(),
        },
    })
}

/// Parse a single expression that spans the whole input.
pub fn parse_expr(src: &str) -> Result<Expr, Diagnostic> {
    let mut parser = Parser::new(src)?;
    let expr = parser.expr()?;
    parser.expect_end()?;
    Ok(expr)
}

/// Parse a sequence of statements, as they would appear inside a block.
pub fn parse_stmts(src: &str) -> Result<Vec<Stmt>, Diagnostic> {
    let mut parser = Parser::new(src)?;
    parser.stmts_until(None)
}

/// Parse a single type that spans the whole input.
pub fn parse_type(src: &str) -> Result<Type, Diagnostic> {
    let mut parser = Parser::new(src)?;
    let ty = parser.ty()?;
    parser.expect_end()?;
    Ok(ty)
}

/// The closed set of attribute names. There are no user macros
/// (ADR 0003), so any other name is a typo or unsupported.
const ATTRIBUTES: &[&str] = &["integration"];

/// The attribute that marks a built-in capability. Only the prelude may
/// declare one, so user code gets the unknown-attribute error for it.
const CAPABILITY: &str = "capability";

/// The attributes only the prelude may write: `#[capability]`, and
/// `#[follows_trust]`, which marks a trust-polymorphic text operation
/// (ADR 0006). User code gets the unknown-attribute error for them.
const PRELUDE_ATTRIBUTES: &[&str] = &[CAPABILITY, "follows_trust"];

/// The attributes only a `std` module written in Oska may write:
/// `#[algorithm("ML-KEM", "768")]`, which says what a function implements
/// for the algorithm policy (ADR 0061). User code gets the unknown-attribute
/// error for it.
const STD_ATTRIBUTES: &[&str] = &["algorithm"];

/// Whether the source is user code or the embedded prelude.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    User,
    /// A `std` module written in Oska: user rules, and the std-only
    /// attributes are allowed.
    Std,
    /// Functions may omit their bodies, and the prelude-only attributes
    /// are allowed.
    Prelude,
}

/// Where a function is declared, which decides whether it may take a
/// receiver and whether it may omit its body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FnContext {
    /// A module-level function: no receiver, body required.
    Free,
    /// A method in an `impl` block: body required.
    Impl,
    /// A method in a `trait`: the body is an optional default.
    Trait,
}

/// Whether a `struct` or `enum` was declared with `cap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapMarker {
    Plain,
    Cap,
}

/// Whether declared fields may each be marked `pub`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldPub {
    /// Struct fields: each has its own visibility.
    Allowed,
    /// Enum variant fields: visible wherever the enum is.
    Forbidden,
}

/// The attributes and optional `pub` written before an item or method.
struct ItemPrefix {
    /// Where the item starts: its first attribute, else `pub`, else its
    /// keyword.
    start: Span,
    attributes: Vec<Attribute>,
    /// The `pub` keyword, or all of `pub(pkg)`, if written.
    pub_span: Option<Span>,
    /// What `pub_span` declares.
    visibility: Visibility,
}

struct Parser<'a> {
    src: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    /// End of the most recently consumed token.
    prev_end: usize,
    mode: Mode,
    /// Recover inside bodies (`recovering` only): a broken statement
    /// becomes an error node and its error goes to `errors`.
    recover: bool,
    /// Every syntax error recovered so far, of the whole parse.
    errors: Vec<Diagnostic>,
    /// The lexer's errors, one for each [`TokenKind::Error`] token.
    lex_errors: Vec<Diagnostic>,
    /// Token ranges already turned into statement error nodes, whose
    /// unreadable tokens already have their errors.
    handled: Vec<(usize, usize)>,
    /// How many bodies the parser is inside: expression repairs apply
    /// only there, where a statement can take their place on failure.
    in_body: usize,
    /// Token index where the statement being parsed starts.
    stmt_start: usize,
    /// The last expression repair: the statement it is in and the token
    /// index it happened at. A statement gets one repair (so one break
    /// gives one error); a second break in it fails the whole statement.
    repaired: Option<(usize, usize)>,
    /// Token index where a bracket was closed by the parser: a statement
    /// may end there with no line break, because the lexer hid it.
    virtual_break: Option<usize>,
}

fn error(code: &'static str, message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::new(code, message, span)
}

fn bare_block(span: Span) -> Diagnostic {
    error(
        "E0103",
        "a bare `{ ... }` block cannot be a statement; \
         bind it with `let x = { ... }` or remove the braces",
        span,
    )
}

fn describe(kind: Option<&TokenKind>) -> String {
    match kind {
        None => "end of input".into(),
        Some(TokenKind::Ident(name)) => format!("`{name}`"),
        Some(TokenKind::Keyword(kw)) => format!("`{}`", kw.text()),
        Some(TokenKind::Int(digits) | TokenKind::Float(digits)) => format!("`{digits}`"),
        Some(TokenKind::Str(_)) => "a string".into(),
        Some(TokenKind::SinkStr { tag, .. }) => format!("a `{tag}` sink literal"),
        Some(TokenKind::Punct(p)) => format!("`{}`", p.text()),
        Some(TokenKind::Newline) => "a line break".into(),
        Some(TokenKind::Error) => "text that cannot be read".into(),
    }
}

/// `a.b.c` for a path of identifiers.
fn dotted(path: &[Ident]) -> String {
    let names: Vec<&str> = path.iter().map(|i| i.name.as_str()).collect();
    names.join(".")
}

fn comparison_op(kind: Option<&TokenKind>) -> Option<BinaryOp> {
    match kind {
        Some(TokenKind::Punct(p)) => match p {
            Punct::EqEq => Some(BinaryOp::Eq),
            Punct::BangEq => Some(BinaryOp::Ne),
            Punct::Lt => Some(BinaryOp::Lt),
            Punct::Le => Some(BinaryOp::Le),
            Punct::Gt => Some(BinaryOp::Gt),
            Punct::Ge => Some(BinaryOp::Ge),
            _ => None,
        },
        _ => None,
    }
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Result<Self, Diagnostic> {
        Self::new_at(src, 0)
    }

    /// A parser of `src[start..]`, with spans in all of `src`.
    fn new_at(src: &'a str, start: usize) -> Result<Self, Diagnostic> {
        let tokens = lex_from(src, start)?;
        // `unsafe` is reserved but has no meaning in v0, wherever it is
        // written, so reject it before parsing.
        if let Some(token) = tokens
            .iter()
            .find(|t| t.kind == TokenKind::Keyword(Keyword::Unsafe))
        {
            return Err(error(
                "E0133",
                "v0 has no `unsafe`: the safety baseline cannot be suspended; \
                 remove `unsafe` and write the code with safe operations and \
                 capabilities passed as parameters",
                token.span,
            ));
        }
        Ok(Self {
            src,
            tokens,
            pos: 0,
            prev_end: start,
            mode: Mode::User,
            recover: false,
            errors: Vec::new(),
            lex_errors: Vec::new(),
            handled: Vec::new(),
            in_body: 0,
            stmt_start: 0,
            repaired: None,
            virtual_break: None,
        })
    }

    // ----- token helpers -----

    fn peek(&self) -> Option<&TokenKind> {
        self.tokens.get(self.pos).map(|t| &t.kind)
    }

    fn peek_at(&self, offset: usize) -> Option<&TokenKind> {
        self.tokens.get(self.pos + offset).map(|t| &t.kind)
    }

    /// Span of the next token, or an empty span at end of input.
    fn peek_span(&self) -> Span {
        self.tokens.get(self.pos).map_or(
            Span {
                start: self.src.len(),
                end: self.src.len(),
            },
            |t| t.span,
        )
    }

    /// Consume the next token, and give its span.
    fn bump(&mut self) -> Option<Span> {
        let span = self.tokens.get(self.pos)?.span;
        self.pos += 1;
        self.prev_end = span.end;
        Some(span)
    }

    /// Consume the next token, and give its kind: moved out, not cloned,
    /// as nothing reads a token again once it is consumed (#572).
    fn bump_kind(&mut self) -> Option<TokenKind> {
        let token = self.tokens.get_mut(self.pos)?;
        let kind = std::mem::replace(&mut token.kind, TokenKind::Newline);
        self.pos += 1;
        self.prev_end = token.span.end;
        Some(kind)
    }

    fn at_punct(&self, p: Punct) -> bool {
        self.peek() == Some(&TokenKind::Punct(p))
    }

    fn at_kw(&self, kw: Keyword) -> bool {
        self.peek() == Some(&TokenKind::Keyword(kw))
    }

    fn eat_punct(&mut self, p: Punct) -> bool {
        let found = self.at_punct(p);
        if found {
            self.bump();
        }
        found
    }

    fn expected(&self, what: &str) -> Diagnostic {
        error(
            "E0101",
            format!("expected {what}, found {}", describe(self.peek())),
            self.peek_span(),
        )
    }

    fn expect_punct(&mut self, p: Punct) -> Result<Span, Diagnostic> {
        if self.at_punct(p) {
            Ok(self.bump().unwrap_or_else(|| self.peek_span()))
        } else {
            Err(self.expected(&format!("`{}`", p.text())))
        }
    }

    fn expect_kw(&mut self, kw: Keyword) -> Result<Span, Diagnostic> {
        if self.at_kw(kw) {
            Ok(self.bump().unwrap_or_else(|| self.peek_span()))
        } else {
            Err(self.expected(&format!("`{}`", kw.text())))
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<Ident, Diagnostic> {
        match self.peek() {
            Some(TokenKind::Ident(_)) => {
                let span = self.peek_span();
                #[expect(
                    clippy::unreachable,
                    reason = "`peek` just showed an identifier, and `bump_kind` takes that same token"
                )]
                let Some(TokenKind::Ident(name)) = self.bump_kind() else {
                    unreachable!("the next token is an identifier");
                };
                Ok(Ident { name, span })
            }
            _ => Err(self.expected(what)),
        }
    }

    /// A member name: an identifier, or the keyword `scope`, which is a
    /// method name after `.` and in a method declaration. A bare `scope`
    /// still opens a task scope (ADR 0046); every other keyword stays refused.
    fn expect_member_name(&mut self, what: &str) -> Result<Ident, Diagnostic> {
        if self.at_kw(Keyword::Scope) {
            let span = self.peek_span();
            self.bump();
            return Ok(Ident {
                name: "scope".to_string(),
                span,
            });
        }
        self.expect_ident(what)
    }

    fn expect_end(&self) -> Result<(), Diagnostic> {
        match self.peek() {
            None => Ok(()),
            Some(_) => Err(self.expected("end of input")),
        }
    }

    /// Attach a fix to `err` that deletes the keyword `word` at `err.span`,
    /// with the whitespace up to the next token.
    fn remove_word(&self, err: Diagnostic, word: &str) -> Diagnostic {
        let end = self
            .tokens
            .iter()
            .find(|t| t.span.start >= err.span.end)
            .map_or(err.span.end, |t| t.span.start);
        let span = Span {
            start: err.span.start,
            end,
        };
        err.with_fix(format!("remove `{word}`"), vec![Edit::delete(span)])
    }

    fn span_from(&self, start: Span) -> Span {
        Span {
            start: start.start,
            end: self.prev_end,
        }
    }

    // ----- recovery -----

    /// Whether an expression repair is allowed here: in a recovering
    /// parse, inside a body, after the statement's first token, under the
    /// error cap.
    fn can_repair(&self) -> bool {
        self.recover
            && self.in_body > 0
            && self.pos > self.stmt_start
            && self.errors.len() < MAX_SYNTAX_ERRORS
    }

    /// Whether the statement already holds a repair, other than one at
    /// the current token.
    fn repair_taken(&self) -> bool {
        matches!(self.repaired, Some((stmt, at)) if stmt == self.stmt_start && at != self.pos)
    }

    /// Whether the next token ends the statement that holds an unclosed
    /// bracket: the end of input, a `}`, or a statement keyword that
    /// starts its line.
    fn closes_statement(&self) -> bool {
        match self.peek() {
            None | Some(TokenKind::Punct(Punct::RBrace)) => true,
            Some(TokenKind::Keyword(
                Keyword::Let
                | Keyword::Var
                | Keyword::Return
                | Keyword::For
                | Keyword::While
                | Keyword::Break
                | Keyword::Continue,
            )) => self.starts_line(self.pos),
            _ => false,
        }
    }

    /// Whether a bracketed list stops here with its closer missing, so
    /// the parser reads no further element.
    fn can_close_early(&self) -> bool {
        self.can_repair() && !self.repair_taken() && self.closes_statement()
    }

    /// The span of the last token before the parser, not a line break.
    fn last_token_span(&self) -> Span {
        self.tokens[..self.pos]
            .iter()
            .rev()
            .find(|t| !self.is_line_break(t))
            .map_or(Span { start: 0, end: 0 }, |t| t.span)
    }

    /// The missing operand at the next token: record the error and
    /// return an error node on the token before it (the operator that
    /// lacks its operand). Consumes nothing; the caller's own token
    /// handling makes progress.
    fn missing_operand(&mut self, err: &Diagnostic) -> Option<Expr> {
        if !self.can_repair()
            || self.repair_taken()
            || self
                .tokens
                .get(self.pos)
                .is_some_and(|_| self.unreadable_at(self.pos))
        {
            return None;
        }
        let span = self.last_token_span();
        if span.start >= span.end {
            return None;
        }
        if self.repaired != Some((self.stmt_start, self.pos)) {
            self.errors.push(err.clone());
        }
        self.repaired = Some((self.stmt_start, self.pos));
        if self.closes_statement() {
            // The lexer ends no statement after an operator.
            self.virtual_break = Some(self.pos);
        }
        Some(Expr {
            kind: ExprKind::Error,
            span,
        })
    }

    /// Expect the closer `close` of a bracket. When it is missing where
    /// the statement ends, close the bracket here, record the error and
    /// return `Ok(false)`: the holder of the bracket is then an error
    /// node.
    fn close_bracket(&mut self, close: Punct) -> Result<bool, Diagnostic> {
        if self.eat_punct(close) {
            return Ok(true);
        }
        let err = self.expected(&format!("`{}`", close.text()));
        if !(self.can_repair() && self.closes_statement()) || self.repair_taken() {
            return Err(err);
        }
        if self.repaired != Some((self.stmt_start, self.pos)) {
            self.errors.push(err);
        }
        self.repaired = Some((self.stmt_start, self.pos));
        self.virtual_break = Some(self.pos);
        // The lexer hid the line breaks after the open bracket.
        self.relex_from(self.pos);
        Ok(false)
    }

    /// Whether token `i` is text the lexer or the rules cannot accept and
    /// no statement error node has taken yet.
    fn unreadable_at(&self, i: usize) -> bool {
        matches!(
            self.tokens[i].kind,
            TokenKind::Error | TokenKind::Keyword(Keyword::Unsafe)
        ) && !self.handled.iter().any(|&(a, b)| a <= i && i < b)
    }

    fn any_unreadable(&self, range: std::ops::Range<usize>) -> bool {
        range.into_iter().any(|i| self.unreadable_at(i))
    }

    /// The errors of the broken token range: the error of each unreadable
    /// token, then the parse error unless it is the follow-on of one.
    fn broken_errors(
        &self,
        range: std::ops::Range<usize>,
        parse_error: Option<Diagnostic>,
    ) -> Vec<Diagnostic> {
        let mut found: Vec<Diagnostic> = Vec::new();
        let mut first_found = usize::MAX;
        for i in range {
            if !self.unreadable_at(i) {
                continue;
            }
            let token = &self.tokens[i];
            first_found = first_found.min(token.span.start);
            match token.kind {
                TokenKind::Error => found.extend(
                    self.lex_errors
                        .iter()
                        .find(|e| {
                            e.span.start >= token.span.start
                                && e.span.start < token.span.end.max(token.span.start + 1)
                        })
                        .cloned(),
                ),
                _ => found.push(error(
                    "E0133",
                    "v0 has no `unsafe`: the safety baseline cannot be suspended; \
                     remove `unsafe` and write the code with safe operations and \
                     capabilities passed as parameters",
                    token.span,
                )),
            }
        }
        // The parse error of text that holds unreadable text is the
        // follow-on of that text, unless it starts before it.
        let mut out: Vec<Diagnostic> = parse_error
            .filter(|e| e.span.start < first_found)
            .into_iter()
            .collect();
        out.extend(found);
        out
    }

    /// Lex `src` again from token `target` on: a broken region can leave
    /// the lexer's bracket depth wrong, which decides where it puts line
    /// breaks.
    fn relex_from(&mut self, target: usize) {
        if let Some(next) = self.tokens.get(target) {
            let at = next.span.start;
            let (tail, _, tail_errors) = lex_recovering(self.src, at);
            self.tokens.truncate(target);
            self.tokens.extend(tail);
            self.lex_errors.retain(|e| e.span.start < at);
            self.lex_errors.extend(tail_errors);
        }
    }

    /// Where to resume after the statement that starts at token `first`
    /// failed with its error at byte `error_at`: the closing `}` of the
    /// block (`close`), or the next token that starts a line after the
    /// error's line (or is the error's own token, when that starts a line),
    /// outside any `{ }` the statement opened. Always after `first`.
    fn resume_after_statement(&self, first: usize, error_at: usize, close: Option<Punct>) -> usize {
        let bytes = self.src.as_bytes();
        let error_at = error_at.min(bytes.len());
        let line_end = bytes[error_at..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |n| error_at + n);
        let mut depth = 0usize;
        for i in first..self.tokens.len() {
            let token = &self.tokens[i];
            match token.kind {
                TokenKind::Punct(Punct::LBrace) => depth += 1,
                TokenKind::Punct(Punct::RBrace) => {
                    if depth > 0 {
                        depth -= 1;
                    } else if i > first && close == Some(Punct::RBrace) {
                        return i;
                    }
                }
                _ => {}
            }
            if i == first || depth > 0 || !self.starts_line(i) {
                continue;
            }
            let continues = matches!(
                token.kind,
                TokenKind::Newline
                    | TokenKind::Punct(
                        Punct::LBrace | Punct::RBrace | Punct::RParen | Punct::RBracket
                    )
                    | TokenKind::Keyword(Keyword::Else | Keyword::Requires | Keyword::Ensures)
            );
            if !continues && (token.span.start > line_end || token.span.start >= error_at) {
                return i;
            }
        }
        self.tokens.len()
    }

    /// Whether `token` is a line break, not a token whose kind was moved
    /// out and replaced by `Newline` (`Parser::bump_kind`).
    fn is_line_break(&self, token: &Token) -> bool {
        token.kind == TokenKind::Newline
            && matches!(
                self.src.as_bytes().get(token.span.start),
                Some(b'\n' | b'\r')
            )
    }

    /// Whether token `i` is the first on its source line. Read from the
    /// source: a consumed token's kind is gone (`Parser::bump_kind`).
    fn starts_line(&self, i: usize) -> bool {
        let before = &self.src.as_bytes()[..self.tokens[i].span.start.min(self.src.len())];
        match before
            .iter()
            .rev()
            .find(|b| !matches!(**b, b' ' | b'\t' | b'\r'))
        {
            None => true,
            Some(b) => *b == b'\n',
        }
    }

    /// The statement that starts at token `first` is broken: record its
    /// errors and return the error node, with the parser at the resume
    /// point. `parse_error` is `None` when the statement parsed but holds
    /// unreadable text.
    fn recover_statement(
        &mut self,
        first: usize,
        parse_error: Option<Diagnostic>,
        close: Option<Punct>,
    ) -> Stmt {
        let target = match &parse_error {
            None => self.pos.max(first + 1),
            Some(e) => self
                .resume_after_statement(first, e.span.start, close)
                .max(first + 1),
        }
        .min(self.tokens.len());
        let found = self.broken_errors(first..target, parse_error);
        self.errors.extend(found);
        let last = self.tokens[first..target]
            .iter()
            .rev()
            .find(|t| !self.is_line_break(t))
            .map_or(self.tokens[first].span, |t| t.span);
        let span = Span {
            start: self.tokens[first].span.start,
            end: last.end,
        };
        let balance = self.tokens[first..target]
            .iter()
            .fold(0i64, |n, t| match t.kind {
                TokenKind::Punct(Punct::LParen | Punct::LBracket | Punct::LBrace) => n + 1,
                TokenKind::Punct(Punct::RParen | Punct::RBracket | Punct::RBrace) => n - 1,
                _ => n,
            });
        // A failed `let` or `var` still names its variable, so later uses
        // of it are not reported as unknown.
        // (A consumed identifier's kind was moved out, `Parser::bump_kind`,
        // so read its text from the source.)
        let binds = self
            .tokens
            .get(first + 1)
            .filter(|_| first + 1 < target)
            .and_then(|t| {
                let name = self.src.get(t.span.start..t.span.end)?;
                let mut chars = name.chars();
                let plain = chars
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && Keyword::lookup(name).is_none();
                (plain
                    && matches!(
                        self.tokens[first].kind,
                        TokenKind::Keyword(Keyword::Let | Keyword::Var)
                    ))
                .then(|| Ident {
                    name: name.to_string(),
                    span: t.span,
                })
            });
        self.handled.push((first, target));
        self.pos = target;
        self.prev_end = last.end;
        if balance != 0 {
            self.relex_from(target);
        }
        Stmt {
            kind: StmtKind::Error { binds },
            span,
        }
    }

    // ----- items -----

    fn skip_newlines(&mut self) {
        while self.peek() == Some(&TokenKind::Newline) {
            self.bump();
        }
    }

    /// Whether the next token ends the current line or block: a line
    /// break, a `}`, or the end of input.
    fn at_line_end(&self) -> bool {
        matches!(
            self.peek(),
            None | Some(TokenKind::Newline | TokenKind::Punct(Punct::RBrace))
        )
    }

    /// Whether a body-less signature ends before the next token. A
    /// signature ending in a generic type's `>` emits no line break, so the
    /// signature also ends when the next line starts a new item or method
    /// (`fn`, `pub`, `#`) or closes the block (`}`).
    fn at_signature_end(&self) -> bool {
        if self.at_line_end() {
            return true;
        }
        let next = self.peek_span().start;
        let line_break = self
            .src
            .get(self.prev_end..next)
            .is_some_and(|gap| gap.contains('\n'));
        line_break
            && matches!(
                self.peek(),
                Some(
                    TokenKind::Keyword(Keyword::Fn | Keyword::Pub)
                        | TokenKind::Punct(Punct::Hash | Punct::RBrace)
                )
            )
    }

    /// Whether `item` ends here: at a line end, or, for a body-less
    /// function, wherever its signature ends.
    fn at_item_end(&self, item: &Item) -> bool {
        match &item.kind {
            ItemKind::Fn(decl) if decl.body.is_none() => self.at_signature_end(),
            _ => self.at_line_end(),
        }
    }

    /// Consume an optional `pub` before a field, where `pub(pkg)` is not
    /// written.
    fn eat_pub_keyword(&mut self) -> bool {
        let public = self.at_kw(Keyword::Pub);
        if public {
            self.bump();
        }
        public
    }

    /// Consume an optional `pub` or `pub(pkg)`, returning its span and
    /// what it declares.
    fn eat_pub(&mut self) -> (Option<Span>, Visibility) {
        let start = self.peek_span();
        if !self.at_kw(Keyword::Pub) {
            return (None, Visibility::Private);
        }
        self.bump();
        let package = self.at_punct(Punct::LParen)
            && matches!(self.peek_at(1), Some(TokenKind::Ident(name)) if name == "pkg")
            && self.peek_at(2) == Some(&TokenKind::Punct(Punct::RParen));
        if !package {
            return (Some(start), Visibility::Public);
        }
        for _ in 0..3 {
            self.bump();
        }
        (Some(self.span_from(start)), Visibility::Package)
    }

    /// The word a rejected visibility marker is removed as.
    fn visibility_word(visibility: Visibility) -> &'static str {
        match visibility {
            Visibility::Package => "pub(pkg)",
            Visibility::Private | Visibility::Public => "pub",
        }
    }

    /// Attributes, each on the item's line or a line above, then an
    /// optional `pub`.
    fn item_prefix(&mut self) -> Result<ItemPrefix, Diagnostic> {
        let start = self.peek_span();
        let mut attributes = Vec::new();
        while self.at_punct(Punct::Hash) {
            attributes.push(self.attribute()?);
            // An attribute may sit on its own line above the item.
            self.skip_newlines();
        }
        let (pub_span, visibility) = self.eat_pub();
        Ok(ItemPrefix {
            start,
            attributes,
            pub_span,
            visibility,
        })
    }

    /// Items separated by line breaks, up to end of input.
    fn items(&mut self) -> Result<Vec<Item>, Diagnostic> {
        let mut items = Vec::new();
        loop {
            self.skip_newlines();
            if self.peek().is_none() {
                return Ok(items);
            }
            let item = self.item()?;
            let ended = self.at_item_end(&item);
            items.push(item);
            if !ended {
                return Err(self.expected("a line break after the item"));
            }
        }
    }

    fn item(&mut self) -> Result<Item, Diagnostic> {
        let prefix = self.item_prefix()?;
        self.check_attributes(&prefix.attributes)?;
        if let Some(pub_span) = prefix.pub_span {
            let rejected = match self.peek() {
                Some(TokenKind::Keyword(Keyword::Impl)) => Some((
                    "E0151",
                    "an `impl` block cannot be `pub`; remove `pub` here and mark each \
                     method that should be public as `pub fn`",
                )),
                Some(TokenKind::Keyword(Keyword::Test)) => Some((
                    "E0163",
                    "a `test` cannot be `pub`, because tests are run by the test \
                     runner, never referenced by name; remove `pub`",
                )),
                Some(TokenKind::Keyword(Keyword::Use)) => Some((
                    "E0164",
                    "a `use` cannot be `pub`: re-exports are not defined in v0, so \
                     an import is visible only in its own module; remove `pub`, \
                     and import the name from its defining module where it is needed",
                )),
                _ => None,
            };
            if let Some((code, message)) = rejected {
                let word = Self::visibility_word(prefix.visibility);
                return Err(self.remove_word(error(code, message, pub_span), word));
            }
        }
        let kind = match self.peek() {
            Some(TokenKind::Keyword(Keyword::Fn)) => ItemKind::Fn(self.fn_decl(FnContext::Free)?),
            Some(TokenKind::Keyword(Keyword::Use)) => ItemKind::Use(self.use_decl()?),
            Some(TokenKind::Keyword(Keyword::Const)) => ItemKind::Const(self.const_decl()?),
            Some(TokenKind::Keyword(Keyword::Test)) => ItemKind::Test(self.test_decl()?),
            Some(TokenKind::Keyword(Keyword::Struct)) => {
                ItemKind::Struct(self.struct_decl(CapMarker::Plain)?)
            }
            Some(TokenKind::Keyword(Keyword::Enum)) => {
                ItemKind::Enum(self.enum_decl(CapMarker::Plain)?)
            }
            Some(TokenKind::Keyword(Keyword::Impl)) => ItemKind::Impl(self.impl_decl()?),
            Some(TokenKind::Keyword(Keyword::Trait)) => ItemKind::Trait(self.trait_decl()?),
            Some(TokenKind::Keyword(Keyword::Cap)) => {
                self.bump();
                match self.peek() {
                    Some(TokenKind::Keyword(Keyword::Struct)) => {
                        ItemKind::Struct(self.struct_decl(CapMarker::Cap)?)
                    }
                    Some(TokenKind::Keyword(Keyword::Enum)) => {
                        ItemKind::Enum(self.enum_decl(CapMarker::Cap)?)
                    }
                    _ => return Err(self.expected("`struct` or `enum` after `cap`")),
                }
            }
            Some(TokenKind::Ident(word))
                if (word == "affine" || word == "linear")
                    && matches!(
                        self.peek_at(1),
                        Some(TokenKind::Keyword(Keyword::Struct | Keyword::Enum))
                    ) =>
            {
                let marker = if word == "affine" {
                    UseOnce::Affine
                } else {
                    UseOnce::Linear
                };
                self.bump();
                if self.at_kw(Keyword::Struct) {
                    let mut decl = self.struct_decl(CapMarker::Plain)?;
                    decl.use_once = Some(marker);
                    ItemKind::Struct(decl)
                } else {
                    let mut decl = self.enum_decl(CapMarker::Plain)?;
                    decl.use_once = Some(marker);
                    ItemKind::Enum(decl)
                }
            }
            _ => return Err(self.not_an_item()),
        };
        Ok(Item {
            visibility: prefix.visibility,
            attributes: prefix.attributes,
            kind,
            span: self.span_from(prefix.start),
        })
    }

    /// Reject `#[integration]` unless the next token starts a `test`, and
    /// `#[capability]` unless it starts a `struct`.
    fn check_attributes(&self, attributes: &[Attribute]) -> Result<(), Diagnostic> {
        if !self.at_kw(Keyword::Struct) {
            if let Some(attribute) = attributes.iter().find(|a| a.name.name == CAPABILITY) {
                // The fix deletes the attribute and the line break and
                // indentation after it, up to the next real token.
                let end = self
                    .tokens
                    .iter()
                    .find(|t| t.span.start >= attribute.span.end && t.kind != TokenKind::Newline)
                    .map_or(attribute.span.end, |t| t.span.start);
                let err = error(
                    "E0170",
                    "`#[capability]` declares a built-in capability, which is an \
                     opaque `struct`, so it can only be written on a `struct` item; \
                     remove it here",
                    attribute.span,
                );
                return Err(err.with_fix(
                    "remove `#[capability]`",
                    vec![Edit::delete(Span {
                        start: attribute.span.start,
                        end,
                    })],
                ));
            }
        }
        if self.at_kw(Keyword::Test) {
            return Ok(());
        }
        match attributes.iter().find(|a| a.name.name == "integration") {
            Some(attribute) => Err(error(
                "E0165",
                "`#[integration]` marks an integration test, so it can only be \
                 written on a `test` item; remove it here",
                attribute.span,
            )),
            None => Ok(()),
        }
    }

    /// `#[name]` or `#[name(args)]`.
    fn attribute(&mut self) -> Result<Attribute, Diagnostic> {
        let start = self.expect_punct(Punct::Hash)?;
        self.expect_punct(Punct::LBracket)?;
        let name = self.expect_ident("an attribute name")?;
        let prelude_only = (self.mode == Mode::Prelude
            && PRELUDE_ATTRIBUTES.contains(&name.name.as_str()))
            || (matches!(self.mode, Mode::Std | Mode::Prelude)
                && STD_ATTRIBUTES.contains(&name.name.as_str()));
        if !prelude_only && !ATTRIBUTES.contains(&name.name.as_str()) {
            let known: Vec<String> = ATTRIBUTES.iter().map(|a| format!("`#[{a}]`")).collect();
            return Err(error(
                "E0132",
                format!(
                    "unknown attribute `{}`; attribute names come from a fixed set, \
                     currently only {}",
                    name.name,
                    known.join(", ")
                ),
                name.span,
            ));
        }
        let args = if self.at_punct(Punct::LParen) {
            self.args()?.0
        } else {
            Vec::new()
        };
        self.expect_punct(Punct::RBracket)?;
        Ok(Attribute {
            name,
            args,
            span: self.span_from(start),
        })
    }

    /// The error for something at module level that is not an item. If it
    /// parses as a statement, the error covers that whole statement.
    fn not_an_item(&mut self) -> Diagnostic {
        let expected = self.expected("an item such as `fn`");
        match self.stmt() {
            Ok(stmt) => error(
                "E0107",
                "statements are not allowed at module level, because no code runs \
                 when a module loads; move this into a function such as `main`, \
                 or declare a constant with `const`",
                stmt.span,
            ),
            Err(_) => expected,
        }
    }

    /// `use a.b` or `use a.b.{X, y}`.
    fn use_decl(&mut self) -> Result<UseDecl, Diagnostic> {
        self.expect_kw(Keyword::Use)?;
        let mut path = vec![self.use_segment(&[], "a module path")?];
        let mut names = None;
        while self.eat_punct(Punct::Dot) {
            if self.eat_punct(Punct::LBrace) {
                // Line breaks inside the group are not terminators.
                let mut group = Vec::new();
                self.skip_newlines();
                while !self.at_punct(Punct::RBrace) {
                    group.push(self.use_segment(&path, "a name to import")?);
                    self.skip_newlines();
                    if !self.eat_punct(Punct::Comma) {
                        break;
                    }
                    self.skip_newlines();
                }
                self.expect_punct(Punct::RBrace)?;
                names = Some(group);
                break;
            }
            let segment = self.use_segment(&path, "a module path segment or `{`")?;
            path.push(segment);
        }
        Ok(UseDecl { path, names })
    }

    /// A name in a `use` path or brace group, rejecting a glob `*` and a
    /// renaming `as`. `path` is the path before this name.
    fn use_segment(&mut self, path: &[Ident], what: &str) -> Result<Ident, Diagnostic> {
        if self.at_punct(Punct::Star) {
            let example = match path {
                [] => "`use module.{Name, other}`".to_string(),
                _ => format!("`use {}.{{Name, other}}`", dotted(path)),
            };
            return Err(error(
                "E0130",
                format!(
                    "glob imports are not allowed, because every imported name must be \
                     written out; list the names you need, as in {example}"
                ),
                self.peek_span(),
            ));
        }
        // `test` is a keyword, and `std.test` is a module (ADR 0052): a path
        // names it after its first segment, as in `use std.test.{TestContext}`.
        let name = if !path.is_empty() && self.at_kw(Keyword::Test) {
            let span = self.peek_span();
            self.bump();
            Ident {
                name: "test".to_string(),
                span,
            }
        } else {
            self.expect_ident(what)?
        };
        if matches!(self.peek(), Some(TokenKind::Ident(word)) if word == "as") {
            let start = self.peek_span();
            self.bump();
            if matches!(self.peek(), Some(TokenKind::Ident(_))) {
                self.bump();
            }
            let fix = match path.last() {
                None => format!("import it with `use {0}` and write `{0}`", name.name),
                Some(module) => format!(
                    "import the module with `use {}` and write `{}.{}`",
                    dotted(path),
                    module.name,
                    name.name
                ),
            };
            return Err(error(
                "E0131",
                format!(
                    "renaming imports are not allowed, so every name stays traceable to \
                     its source; {fix}"
                ),
                self.span_from(start),
            ));
        }
        Ok(name)
    }

    /// `const NAME: T = expr`.
    fn const_decl(&mut self) -> Result<ConstDecl, Diagnostic> {
        self.expect_kw(Keyword::Const)?;
        let name = self.expect_ident("a constant name")?;
        self.expect_punct(Punct::Colon)?;
        let ty = self.ty()?;
        self.expect_punct(Punct::Eq)?;
        let value = self.expr()?;
        Ok(ConstDecl { name, ty, value })
    }

    /// `test "name" { body }`.
    fn test_decl(&mut self) -> Result<TestDecl, Diagnostic> {
        self.expect_kw(Keyword::Test)?;
        let span = self.peek_span();
        if !matches!(self.peek(), Some(TokenKind::Str(_))) {
            return Err(self.expected("a test name as a string, as in `test \"adds\" { ... }`"));
        }
        self.bump();
        let parts = self.str_parts(span)?;
        if let Some(hole) = parts.iter().find_map(|part| match part {
            StrPart::Hole { span, .. } => Some(*span),
            StrPart::Text { .. } => None,
        }) {
            return Err(error(
                "E0161",
                "a test name cannot interpolate, because it must be known without \
                 running the test; write the name as plain text, or write `\\{` \
                 for a literal brace",
                hole,
            ));
        }
        let name = Expr {
            kind: ExprKind::Str(parts),
            span,
        };
        let body = self.block()?;
        Ok(TestDecl { name, body })
    }

    /// `impl<generics> Type { methods }` or `impl<generics> Trait for Type
    /// { methods }`.
    fn impl_decl(&mut self) -> Result<ImplDecl, Diagnostic> {
        self.expect_kw(Keyword::Impl)?;
        let generics = self.generics()?;
        let first = self.ty()?;
        let (trait_ref, target) = if self.at_kw(Keyword::For) {
            self.bump();
            (Some(first), self.ty()?)
        } else {
            (None, first)
        };
        let (methods, lengths) = self.methods(FnContext::Impl)?;
        Ok(ImplDecl {
            generics,
            trait_ref,
            target,
            methods,
            lengths,
        })
    }

    /// `trait Name<generics> { methods }`.
    fn trait_decl(&mut self) -> Result<TraitDecl, Diagnostic> {
        self.expect_kw(Keyword::Trait)?;
        let name = self.expect_ident("a trait name")?;
        let generics = self.generics()?;
        let (methods, lengths) = self.methods(FnContext::Trait)?;
        Ok(TraitDecl {
            name,
            generics,
            methods,
            lengths,
        })
    }

    /// `{ methods }` of an `impl` or `trait`: `fn` items, each optionally
    /// `pub` and with attributes, separated by line breaks.
    fn methods(&mut self, context: FnContext) -> Result<(Vec<Item>, Vec<AssocLength>), Diagnostic> {
        self.expect_punct(Punct::LBrace)?;
        let mut methods = Vec::new();
        let mut lengths = Vec::new();
        loop {
            self.skip_newlines();
            if self.eat_punct(Punct::RBrace) {
                return Ok((methods, lengths));
            }
            if self.at_kw(Keyword::Const) {
                lengths.push(self.assoc_length(context)?);
                if !self.at_line_end() {
                    return Err(self.expected("a line break after the associated length"));
                }
                continue;
            }
            let prefix = self.item_prefix()?;
            self.check_attributes(&prefix.attributes)?;
            if !self.at_kw(Keyword::Fn) {
                return Err(self.expected("a method declared with `fn`"));
            }
            if let (FnContext::Trait, Some(pub_span)) = (context, prefix.pub_span) {
                return Err(self.remove_word(
                    error(
                        "E0162",
                        "a trait method cannot be `pub`: trait methods take their \
                         visibility from the trait; remove `pub`, and mark the \
                         trait `pub` to export its methods",
                        pub_span,
                    ),
                    Self::visibility_word(prefix.visibility),
                ));
            }
            let decl = self.fn_decl(context)?;
            let method = Item {
                visibility: prefix.visibility,
                attributes: prefix.attributes,
                kind: ItemKind::Fn(decl),
                span: self.span_from(prefix.start),
            };
            let ended = self.at_item_end(&method);
            methods.push(method);
            if !ended {
                return Err(self.expected("a line break after the method"));
            }
        }
    }

    /// An associated length (ADR 0071, amendment): `const EK: Int` in a
    /// trait, `const EK = <length>` in an impl.
    fn assoc_length(&mut self, context: FnContext) -> Result<AssocLength, Diagnostic> {
        let start = self.peek_span();
        let at = self.pos;
        self.expect_kw(Keyword::Const)?;
        let name = self.expect_ident("an associated length name")?;
        // `const LIMIT: Int = 10` in an impl is the habit of other languages,
        // not an associated length (`const EK = ...`): refuse it at the
        // `const`, as before associated lengths, so the foreign-habit hint
        // says where a constant goes.
        if !matches!(context, FnContext::Trait) && self.at_punct(Punct::Colon) {
            self.pos = at;
            return Err(self.expected("a method declared with `fn`"));
        }
        let value = if matches!(context, FnContext::Trait) {
            self.expect_punct(Punct::Colon)?;
            let ty = self.ty()?;
            let is_int = matches!(&ty.kind, TypeKind::Path { segments, args }
                if args.is_empty() && segments.len() == 1 && segments[0].name == "Int");
            if !is_int {
                return Err(error(
                    "E0443",
                    "an associated length is declared `const NAME: Int`",
                    ty.span,
                ));
            }
            None
        } else {
            self.expect_punct(Punct::Eq)?;
            Some(self.type_argument()?)
        };
        Ok(AssocLength {
            name,
            value,
            span: self.span_from(start),
        })
    }

    fn fn_decl(&mut self, context: FnContext) -> Result<FnDecl, Diagnostic> {
        self.expect_kw(Keyword::Fn)?;
        let name = match context {
            FnContext::Free => self.expect_ident("a function name")?,
            FnContext::Impl | FnContext::Trait => self.expect_member_name("a function name")?,
        };
        let generics = self.generics()?;
        self.expect_punct(Punct::LParen)?;
        let receiver = self.receiver(context)?;
        if receiver.is_some() && !self.at_punct(Punct::RParen) {
            self.expect_punct(Punct::Comma)?;
        }
        let mut params = Vec::new();
        while !self.at_punct(Punct::RParen) {
            if let Some(late) = self.receiver(context)? {
                return Err(error(
                    "E0111",
                    "the receiver must be the first parameter; \
                     move it to the start of the parameter list",
                    late.span,
                ));
            }
            if self.at_kw(Keyword::Var) {
                return Err(self.remove_word(
                    error(
                        "E0112",
                        "only the `self` receiver can be `var`; remove `var`, \
                         and bind a mutable copy in the body with `var name = name`",
                        self.peek_span(),
                    ),
                    "var",
                ));
            }
            let param_start = self.peek_span();
            let by_ref = matches!(self.peek(), Some(TokenKind::Ident(word)) if word == "ref")
                && matches!(self.peek_at(1), Some(TokenKind::Ident(_)));
            if by_ref {
                self.bump();
            }
            let name = self.expect_ident("a parameter name")?;
            self.expect_punct(Punct::Colon)?;
            let ty = self.ty()?;
            params.push(Param {
                by_ref,
                span: join(param_start, ty.span),
                name,
                ty,
            });
            if !self.eat_punct(Punct::Comma) {
                break;
            }
        }
        self.expect_punct(Punct::RParen)?;
        let return_type = if self.eat_punct(Punct::Arrow) {
            Some(self.ty()?)
        } else {
            None
        };
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        loop {
            let start = self.peek_span();
            if self.at_kw(Keyword::Requires) {
                self.bump();
                let cond = self.expr()?;
                requires.push(Requires {
                    cond,
                    span: self.span_from(start),
                });
            } else if self.at_kw(Keyword::Ensures) {
                self.bump();
                if !self.eat_punct(Punct::Pipe) {
                    return Err(error(
                        "E0110",
                        "`ensures` must name the return value; \
                         write `ensures |r| cond`, using `r` for the result",
                        start,
                    ));
                }
                let binding = self.expect_ident("a name for the return value")?;
                self.expect_punct(Punct::Pipe)?;
                let cond = self.expr()?;
                ensures.push(Ensures {
                    binding,
                    cond,
                    span: self.span_from(start),
                });
            } else {
                break;
            }
        }
        if matches!(self.peek(), Some(TokenKind::Ident(word)) if word == "where") {
            return Err(self.where_clause());
        }
        // Only a trait method, or any function in the prelude, may stop
        // after its signature.
        let may_omit_body = context == FnContext::Trait || self.mode == Mode::Prelude;
        let body = if may_omit_body && self.at_signature_end() {
            None
        } else {
            Some(self.block()?)
        };
        Ok(FnDecl {
            name,
            generics,
            receiver,
            params,
            return_type,
            requires,
            ensures,
            body,
        })
    }

    /// The error for a `where` clause, covering it up to the body's `{`.
    fn where_clause(&mut self) -> Diagnostic {
        let start = self.peek_span();
        while !matches!(
            self.peek(),
            None | Some(TokenKind::Newline | TokenKind::Punct(Punct::LBrace))
        ) {
            self.bump();
        }
        error(
            "E0113",
            "`where` clauses are not supported; write bounds inline on the \
             generic parameter, as in `fn f<T: Eq + Hash>(x: T)`",
            self.span_from(start),
        )
    }

    /// An optional `self` or `var self` receiver. Only methods take one.
    fn receiver(&mut self, context: FnContext) -> Result<Option<SelfParam>, Diagnostic> {
        let start = self.peek_span();
        let mutable = self.at_kw(Keyword::Var)
            && self.peek_at(1) == Some(&TokenKind::Keyword(Keyword::SelfValue));
        let consuming = matches!(self.peek(), Some(TokenKind::Ident(word)) if word == "own")
            && self.peek_at(1) == Some(&TokenKind::Keyword(Keyword::SelfValue));
        if mutable || consuming {
            self.bump();
        }
        if !self.at_kw(Keyword::SelfValue) {
            return Ok(None);
        }
        self.bump();
        let span = self.span_from(start);
        if context == FnContext::Free {
            return Err(error(
                "E0150",
                "a `self` receiver is only allowed on methods in `impl` or `trait` \
                 blocks; move this function into `impl Type { ... }`, or replace \
                 the receiver with an ordinary parameter such as `value: Type`",
                span,
            ));
        }
        Ok(Some(SelfParam {
            mutable,
            consuming,
            span,
        }))
    }

    /// Optional generic parameters with inline bounds: `<T: Eq + Hash, U>`.
    fn generics(&mut self) -> Result<Vec<GenericParam>, Diagnostic> {
        let mut generics = Vec::new();
        if !self.eat_punct(Punct::Lt) {
            return Ok(generics);
        }
        while !self.at_punct(Punct::Gt) {
            let start = self.peek_span();
            let is_const = self.at_kw(Keyword::Const);
            if is_const {
                self.bump();
            }
            let name = self.expect_ident("a generic parameter name")?;
            let mut bounds = Vec::new();
            if is_const {
                // A length parameter: `const N: Int`, the kind and nothing
                // else (ADR 0071).
                self.expect_punct(Punct::Colon)?;
                let kind = self.ty()?;
                let is_int = matches!(&kind.kind, TypeKind::Path { segments, args }
                    if args.is_empty() && matches!(segments.as_slice(), [only] if only.name == "Int"));
                if !is_int {
                    return Err(error(
                        "E0100",
                        "a length parameter has the type `Int`, as in `const N: Int`",
                        kind.span,
                    ));
                }
            } else if self.eat_punct(Punct::Colon) {
                bounds.push(self.ty()?);
                while self.eat_punct(Punct::Plus) {
                    bounds.push(self.ty()?);
                }
            }
            generics.push(GenericParam {
                span: self.span_from(start),
                name,
                is_const,
                bounds,
            });
            if !self.eat_punct(Punct::Comma) {
                break;
            }
        }
        self.expect_punct(Punct::Gt)?;
        Ok(generics)
    }

    /// `struct Name { fields }` or `struct Name(fields)`, after any `cap`.
    fn struct_decl(&mut self, cap: CapMarker) -> Result<StructDecl, Diagnostic> {
        self.expect_kw(Keyword::Struct)?;
        let name = self.expect_ident("a struct name")?;
        let generics = self.generics()?;
        let fields = if self.at_punct(Punct::LParen) {
            Fields::Positional(self.positional_fields(FieldPub::Allowed)?)
        } else if self.at_punct(Punct::LBrace) {
            Fields::Named(self.named_fields(FieldPub::Allowed)?)
        } else {
            return Err(self.expected("`{` or `(` after the struct name"));
        };
        Ok(StructDecl {
            cap: cap == CapMarker::Cap,
            use_once: None,
            name,
            generics,
            fields,
        })
    }

    /// `enum Name { variants }`, after any `cap`.
    fn enum_decl(&mut self, cap: CapMarker) -> Result<EnumDecl, Diagnostic> {
        self.expect_kw(Keyword::Enum)?;
        let name = self.expect_ident("an enum name")?;
        let generics = self.generics()?;
        if !self.at_punct(Punct::LBrace) {
            return Err(self.expected("`{` after the enum name"));
        }
        self.bump();
        let variants = self.comma_list(Punct::RBrace, |p| {
            let name = p.expect_ident("a variant name")?;
            let fields = if p.at_punct(Punct::LParen) {
                Fields::Positional(p.positional_fields(FieldPub::Forbidden)?)
            } else if p.at_punct(Punct::LBrace) {
                Fields::Named(p.named_fields(FieldPub::Forbidden)?)
            } else {
                Fields::Unit
            };
            Ok(Variant {
                span: p.span_from(name.span),
                name,
                fields,
            })
        })?;
        Ok(EnumDecl {
            cap: cap == CapMarker::Cap,
            use_once: None,
            name,
            generics,
            variants,
        })
    }

    /// The error for two declared entries with no comma between them. The
    /// span is empty, at `end`, where the comma belongs.
    fn missing_comma(&self, end: usize, close: Punct) -> Diagnostic {
        error(
            "E0120",
            format!(
                "expected `,` or `{}`, found {}; add a comma after this entry, \
                 because fields and variants are separated by commas, even on \
                 separate lines",
                close.text(),
                describe(self.peek()),
            ),
            Span { start: end, end },
        )
        .with_fix("insert `,`", vec![Edit::insert(end, ",")])
    }

    /// `{ a: T, pub b: U }`.
    fn named_fields(&mut self, field_pub: FieldPub) -> Result<Vec<Field>, Diagnostic> {
        self.expect_punct(Punct::LBrace)?;
        self.comma_list(Punct::RBrace, |p| {
            let start = p.peek_span();
            let public = field_pub == FieldPub::Allowed && p.eat_pub_keyword();
            let name = p.expect_ident("a field name")?;
            p.expect_punct(Punct::Colon)?;
            let ty = p.ty()?;
            Ok(Field {
                public,
                name: Some(name),
                ty,
                span: p.span_from(start),
            })
        })
    }

    /// `(T, pub U)`.
    fn positional_fields(&mut self, field_pub: FieldPub) -> Result<Vec<Field>, Diagnostic> {
        self.expect_punct(Punct::LParen)?;
        self.comma_list(Punct::RParen, |p| {
            let start = p.peek_span();
            let public = field_pub == FieldPub::Allowed && p.eat_pub_keyword();
            let ty = p.ty()?;
            Ok(Field {
                public,
                name: None,
                ty,
                span: p.span_from(start),
            })
        })
    }

    /// Declared fields or variants up to `close`, which this consumes.
    /// Entries must be separated by commas, even across lines; a trailing
    /// comma is allowed.
    fn comma_list<T>(
        &mut self,
        close: Punct,
        mut entry: impl FnMut(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<Vec<T>, Diagnostic> {
        let mut entries = Vec::new();
        loop {
            self.skip_newlines();
            if self.eat_punct(close) {
                return Ok(entries);
            }
            entries.push(entry(self)?);
            let end = self.prev_end;
            self.skip_newlines();
            if !self.eat_punct(Punct::Comma) && !self.at_punct(close) {
                return Err(self.missing_comma(end, close));
            }
        }
    }

    // ----- statements -----

    /// Statements separated by newlines, up to `close` (or end of input).
    /// In a recovering parse, a broken statement becomes an error node and
    /// the parse resumes at the next statement line.
    fn stmts_until(&mut self, close: Option<Punct>) -> Result<Vec<Stmt>, Diagnostic> {
        let outer_start = self.stmt_start;
        self.in_body += 1;
        let result = self.stmts_until_inner(close);
        self.in_body -= 1;
        self.stmt_start = outer_start;
        result
    }

    fn stmts_until_inner(&mut self, close: Option<Punct>) -> Result<Vec<Stmt>, Diagnostic> {
        let mut stmts = Vec::new();
        loop {
            while self.peek() == Some(&TokenKind::Newline) {
                self.bump();
            }
            let at_close = match close {
                Some(p) => self.at_punct(p) || self.peek().is_none(),
                None => self.peek().is_none(),
            };
            if at_close {
                return Ok(stmts);
            }
            let first = self.pos;
            self.stmt_start = first;
            let marked = self.errors.len();
            let outcome = self.stmt_line(close);
            let recovering = self.recover && self.errors.len() < MAX_SYNTAX_ERRORS;
            match outcome {
                Ok(stmt) if !(recovering && self.any_unreadable(first..self.pos)) => {
                    stmts.push(stmt);
                }
                Ok(_) => {
                    // The statement becomes one error node, so the errors
                    // of the repairs inside it go.
                    self.errors.truncate(marked);
                    let node = self.recover_statement(first, None, close);
                    stmts.push(node);
                }
                Err(error) if recovering => {
                    // The statement becomes one error node. The errors of
                    // repairs inside it stay, and the parse error that
                    // follows them goes: it is their follow-on.
                    let repairs = self.errors.split_off(marked);
                    let (code, span) = (error.code, error.span);
                    let node = self.recover_statement(first, Some(error), close);
                    if !repairs.is_empty() {
                        let mut found = self.errors.split_off(marked);
                        found.retain(|e| !(e.code == code && e.span == span));
                        self.errors.extend(repairs);
                        self.errors.extend(found);
                    }
                    stmts.push(node);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// One statement and the line break, `}` or end of input after it. A
    /// line break is consumed.
    fn stmt_line(&mut self, close: Option<Punct>) -> Result<Stmt, Diagnostic> {
        let stmt = self.stmt()?;
        match self.peek() {
            Some(TokenKind::Newline) => {
                self.bump();
            }
            None => {}
            Some(TokenKind::Punct(p)) if Some(*p) == close => {}
            // A `{` at the start of a line continues the previous line,
            // so a bare block written on its own line lands here.
            Some(TokenKind::Punct(Punct::LBrace)) => return Err(bare_block(self.peek_span())),
            // The parser closed a bracket here; the lexer had hidden the
            // line break.
            Some(_) if self.virtual_break == Some(self.pos) => {}
            Some(_) => {
                return Err(self.expected(match close {
                    Some(_) => "a line break or `}` after the statement",
                    None => "a line break after the statement",
                }))
            }
        }
        Ok(stmt)
    }

    fn stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let start = self.peek_span();
        let kind = match self.peek() {
            Some(TokenKind::Keyword(kw @ (Keyword::Let | Keyword::Var))) => {
                let mutable = *kw == Keyword::Var;
                let keyword = kw.text();
                self.bump();
                let name = self.expect_ident("a name")?;
                let ty = if self.eat_punct(Punct::Colon) {
                    Some(self.ty()?)
                } else {
                    None
                };
                if !self.eat_punct(Punct::Eq) {
                    return Err(error(
                        "E0104",
                        format!(
                            "`{keyword}` needs an initializer: write `{keyword} {} = <value>`",
                            name.name
                        ),
                        self.span_from(start),
                    ));
                }
                let value = self.expr()?;
                StmtKind::Let {
                    mutable,
                    name,
                    ty,
                    value,
                }
            }
            Some(TokenKind::Keyword(Keyword::Return)) => {
                self.bump();
                let ends = matches!(
                    self.peek(),
                    None | Some(TokenKind::Newline | TokenKind::Punct(Punct::RBrace))
                );
                StmtKind::Return(if ends { None } else { Some(self.expr()?) })
            }
            Some(TokenKind::Keyword(Keyword::Break)) => {
                self.bump();
                StmtKind::Break
            }
            Some(TokenKind::Keyword(Keyword::Continue)) => {
                self.bump();
                StmtKind::Continue
            }
            Some(TokenKind::Keyword(Keyword::For)) => {
                self.bump();
                let binding = self.expect_ident("a loop variable")?;
                self.expect_kw(Keyword::In)?;
                let iter = self.expr()?;
                let body = self.block()?;
                StmtKind::For {
                    binding,
                    iter,
                    body,
                }
            }
            Some(TokenKind::Keyword(Keyword::While)) => {
                self.bump();
                let cond = self.expr()?;
                let body = self.block()?;
                StmtKind::While { cond, body }
            }
            Some(TokenKind::Punct(Punct::LBrace)) => return Err(bare_block(start)),
            _ => {
                let expr = self.expr()?;
                if self.at_punct(Punct::Eq) {
                    if !matches!(
                        expr.kind,
                        ExprKind::Name(_) | ExprKind::SelfValue | ExprKind::Field { .. }
                    ) {
                        return Err(error(
                            "E0106",
                            "only a name, `self`, or a field can be assigned to",
                            expr.span,
                        ));
                    }
                    self.bump();
                    let value = self.expr()?;
                    StmtKind::Assign {
                        target: expr,
                        value,
                    }
                } else {
                    StmtKind::Expr(expr)
                }
            }
        };
        Ok(Stmt {
            kind,
            span: self.span_from(start),
        })
    }

    fn block(&mut self) -> Result<Block, Diagnostic> {
        let start = self.expect_punct(Punct::LBrace)?;
        let stmts = self.stmts_until(Some(Punct::RBrace))?;
        self.expect_punct(Punct::RBrace)?;
        Ok(Block {
            stmts,
            span: self.span_from(start),
        })
    }

    // ----- expressions -----

    fn expr(&mut self) -> Result<Expr, Diagnostic> {
        self.implies()
    }

    fn binary(op: BinaryOp, lhs: Expr, rhs: Expr) -> Expr {
        Expr {
            span: join(lhs.span, rhs.span),
            kind: ExprKind::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            },
        }
    }

    fn implies(&mut self) -> Result<Expr, Diagnostic> {
        let lhs = self.range()?;
        if self.at_kw(Keyword::Implies) {
            self.bump();
            let rhs = self.implies()?;
            return self.checked_binary(BinaryOp::Implies, lhs, rhs);
        }
        Ok(lhs)
    }

    fn range(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.or()?;
        if self.eat_punct(Punct::DotDot) {
            let end = self.or()?;
            self.unmixed("..", false, &start, &end)?;
            return Ok(Expr {
                span: join(start.span, end.span),
                kind: ExprKind::Range {
                    start: Box::new(start),
                    end: Box::new(end),
                },
            });
        }
        Ok(start)
    }

    fn or(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.and()?;
        while self.eat_punct(Punct::OrOr) {
            let rhs = self.and()?;
            lhs = self.checked_binary(BinaryOp::Or, lhs, rhs)?;
        }
        Ok(lhs)
    }

    fn and(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.comparison()?;
        while self.eat_punct(Punct::AndAnd) {
            let rhs = self.comparison()?;
            lhs = self.checked_binary(BinaryOp::And, lhs, rhs)?;
        }
        Ok(lhs)
    }

    fn comparison(&mut self) -> Result<Expr, Diagnostic> {
        let lhs = self.bit_or()?;
        let Some(op) = comparison_op(self.peek()) else {
            return Ok(lhs);
        };
        self.bump();
        let rhs = self.bit_or()?;
        if comparison_op(self.peek()).is_some() {
            return Err(error(
                "E0105",
                "comparisons cannot be chained; combine them with `&&`, \
                 e.g. `a < b && b < c`",
                join(lhs.span, self.peek_span()),
            ));
        }
        self.checked_binary(op, lhs, rhs)
    }

    /// `|` in infix position: bitwise or.
    fn bit_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.bit_xor()?;
        while self.eat_punct(Punct::Pipe) {
            let rhs = self.bit_xor()?;
            lhs = self.checked_binary(BinaryOp::BitOr, lhs, rhs)?;
        }
        Ok(lhs)
    }

    fn bit_xor(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.bit_and()?;
        while self.eat_punct(Punct::Caret) {
            let rhs = self.bit_and()?;
            lhs = self.checked_binary(BinaryOp::BitXor, lhs, rhs)?;
        }
        Ok(lhs)
    }

    fn bit_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.shift()?;
        while self.eat_punct(Punct::Amp) {
            let rhs = self.shift()?;
            lhs = self.checked_binary(BinaryOp::BitAnd, lhs, rhs)?;
        }
        Ok(lhs)
    }

    fn shift(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.additive()?;
        while let Some(op) = self.at_shift() {
            self.bump();
            self.bump();
            let rhs = self.additive()?;
            lhs = self.checked_binary(op, lhs, rhs)?;
        }
        Ok(lhs)
    }

    /// `<<` or `>>` when the next two tokens are `<` `<` or `>` `>` with
    /// nothing between them. The lexer emits each singly, so that nested
    /// generic arguments close.
    fn at_shift(&self) -> Option<BinaryOp> {
        let (first, second) = (self.tokens.get(self.pos)?, self.tokens.get(self.pos + 1)?);
        if first.span.end != second.span.start {
            return None;
        }
        match (&first.kind, &second.kind) {
            (TokenKind::Punct(Punct::Lt), TokenKind::Punct(Punct::Lt)) => Some(BinaryOp::Shl),
            (TokenKind::Punct(Punct::Gt), TokenKind::Punct(Punct::Gt)) => Some(BinaryOp::Shr),
            _ => None,
        }
    }

    /// `lhs op rhs`, unless a bitwise or shift operator meets a different
    /// binary operator there without parentheses (`E0108`).
    fn checked_binary(&self, op: BinaryOp, lhs: Expr, rhs: Expr) -> Result<Expr, Diagnostic> {
        self.unmixed(op.text(), op.is_bitwise(), &lhs, &rhs)?;
        Ok(Self::binary(op, lhs, rhs))
    }

    /// `E0108` when `lhs` or `rhs`, the operands of `op` (bitwise or a
    /// shift when `bitwise`), is a binary operation without parentheses
    /// that mixes a bitwise or shift operator with a different one, or
    /// chains a shift. Its
    /// fix puts parentheses around each such operand, which keeps the
    /// meaning the parser gave it: Rust's precedence.
    fn unmixed(&self, op: &str, bitwise: bool, lhs: &Expr, rhs: &Expr) -> Result<(), Diagnostic> {
        let mixed: Vec<(&Expr, BinaryOp)> = [lhs, rhs]
            .into_iter()
            .filter_map(|operand| match &operand.kind {
                ExprKind::Binary {
                    op: inner,
                    lhs: a,
                    rhs: b,
                } if operand.span == join(a.span, b.span)
                    && (inner.text() != op || inner.is_shift())
                    && (bitwise || inner.is_bitwise()) =>
                {
                    Some((operand, *inner))
                }
                _ => None,
            })
            .collect();
        let Some(&(_, inner)) = mixed.first() else {
            return Ok(());
        };
        let span = join(lhs.span, rhs.span);
        let mut fixed = String::new();
        let mut at = span.start;
        let mut edits = Vec::new();
        for (operand, _) in &mixed {
            fixed.push_str(&self.src[at..operand.span.start]);
            fixed.push('(');
            fixed.push_str(&self.src[operand.span.start..operand.span.end]);
            fixed.push(')');
            at = operand.span.end;
            edits.push(Edit::insert(operand.span.start, "("));
            edits.push(Edit::insert(operand.span.end, ")"));
        }
        fixed.push_str(&self.src[at..span.end]);
        let (bit, other) = if bitwise {
            (op, inner.text())
        } else {
            (inner.text(), op)
        };
        let mut message = if bit == other {
            format!("`{bit}` does not chain without parentheses")
        } else {
            format!("`{bit}` cannot be mixed with `{other}` without parentheses")
        };
        if !fixed.contains('\n') {
            message.push_str(&format!("; write `{fixed}` to say which applies first"));
        }
        Err(error("E0108", message, span).with_fix("add parentheses", edits))
    }

    fn additive(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.multiplicative()?;
        loop {
            let op = match self.peek() {
                Some(TokenKind::Punct(Punct::Plus)) => BinaryOp::Add,
                Some(TokenKind::Punct(Punct::Minus)) => BinaryOp::Sub,
                _ => return Ok(lhs),
            };
            self.bump();
            let rhs = self.multiplicative()?;
            lhs = Self::binary(op, lhs, rhs);
        }
    }

    fn multiplicative(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(TokenKind::Punct(Punct::Star)) => BinaryOp::Mul,
                Some(TokenKind::Punct(Punct::Slash)) => BinaryOp::Div,
                Some(TokenKind::Punct(Punct::Percent)) => BinaryOp::Rem,
                _ => return Ok(lhs),
            };
            self.bump();
            let rhs = self.unary()?;
            lhs = Self::binary(op, lhs, rhs);
        }
    }

    fn unary(&mut self) -> Result<Expr, Diagnostic> {
        let op = match self.peek() {
            Some(TokenKind::Punct(Punct::Minus)) => UnaryOp::Neg,
            Some(TokenKind::Punct(Punct::Bang)) => UnaryOp::Not,
            Some(TokenKind::Punct(Punct::Tilde)) => UnaryOp::BitNot,
            _ => return self.postfix(),
        };
        let start = self.peek_span();
        self.bump();
        let operand = self.unary()?;
        Ok(Expr {
            span: join(start, operand.span),
            kind: ExprKind::Unary {
                op,
                operand: Box::new(operand),
            },
        })
    }

    fn postfix(&mut self) -> Result<Expr, Diagnostic> {
        let mut expr = self.primary()?;
        loop {
            let start = expr.span;
            if self.at_punct(Punct::LParen) {
                let (args, closed) = self.args()?;
                expr = Expr {
                    kind: if closed {
                        ExprKind::Call {
                            callee: Box::new(expr),
                            args,
                        }
                    } else {
                        ExprKind::Error
                    },
                    span: self.span_from(start),
                };
            } else if self.eat_punct(Punct::Dot) {
                let name = self.expect_member_name("a name after `.`")?;
                expr = Expr {
                    kind: ExprKind::Field {
                        base: Box::new(expr),
                        name,
                    },
                    span: self.span_from(start),
                };
            } else if self.eat_punct(Punct::Question) {
                expr = Expr {
                    kind: ExprKind::Try(Box::new(expr)),
                    span: self.span_from(start),
                };
            } else {
                return Ok(expr);
            }
        }
    }

    /// The arguments of a call, and whether its `)` was there.
    fn args(&mut self) -> Result<(Vec<Arg>, bool), Diagnostic> {
        self.expect_punct(Punct::LParen)?;
        let mut args = Vec::new();
        while !self.at_punct(Punct::RParen) && !self.can_close_early() {
            let label = match (self.peek(), self.peek_at(1)) {
                (Some(TokenKind::Ident(_)), Some(TokenKind::Punct(Punct::Colon))) => {
                    let label = self.expect_ident("an argument label")?;
                    self.bump();
                    Some(label)
                }
                _ => None,
            };
            let value = self.expr()?;
            args.push(Arg { label, value });
            if !self.eat_punct(Punct::Comma) {
                break;
            }
        }
        let closed = self.close_bracket(Punct::RParen)?;
        Ok((args, closed))
    }

    fn primary(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.peek_span();
        // A token whose kind holds text is moved out ([`Parser::bump_kind`]),
        // so matching on it copies no text (#572).
        let kind = match self.peek() {
            Some(
                TokenKind::Int(_)
                | TokenKind::Float(_)
                | TokenKind::SinkStr { .. }
                | TokenKind::Ident(_),
            ) => match self.bump_kind() {
                Some(TokenKind::Int(digits)) => ExprKind::Int(digits),
                Some(TokenKind::Float(text)) => ExprKind::Float(text),
                Some(TokenKind::SinkStr { tag, value }) => ExprKind::SinkStr { tag, value },
                Some(TokenKind::Ident(name)) => ExprKind::Name(Ident { name, span: start }),
                #[expect(
                    clippy::unreachable,
                    reason = "`peek` just showed one of the four kinds above, and `bump_kind` takes that same token"
                )]
                _ => unreachable!("the token peeked at"),
            },
            Some(TokenKind::Str(_)) => {
                self.bump();
                ExprKind::Str(self.str_parts(start)?)
            }
            Some(TokenKind::Keyword(Keyword::True)) => {
                self.bump();
                ExprKind::Bool(true)
            }
            Some(TokenKind::Keyword(Keyword::False)) => {
                self.bump();
                ExprKind::Bool(false)
            }
            Some(TokenKind::Keyword(Keyword::SelfValue)) => {
                self.bump();
                ExprKind::SelfValue
            }
            Some(TokenKind::Punct(Punct::LParen)) => {
                self.bump();
                if self.eat_punct(Punct::RParen) {
                    ExprKind::Unit
                } else {
                    let inner = self.expr()?;
                    let closed = self.close_bracket(Punct::RParen)?;
                    // Parentheses only group; keep the inner node but widen
                    // its span to include them.
                    return Ok(Expr {
                        kind: if closed { inner.kind } else { ExprKind::Error },
                        span: self.span_from(start),
                    });
                }
            }
            Some(TokenKind::Punct(Punct::LBracket)) => {
                self.bump();
                let mut items = Vec::new();
                while !self.at_punct(Punct::RBracket) && !self.can_close_early() {
                    items.push(self.expr()?);
                    if !self.eat_punct(Punct::Comma) {
                        break;
                    }
                }
                if self.close_bracket(Punct::RBracket)? {
                    ExprKind::List(items)
                } else {
                    ExprKind::Error
                }
            }
            Some(TokenKind::Punct(Punct::LBrace)) => ExprKind::Block(self.block()?),
            Some(TokenKind::Punct(Punct::Pipe | Punct::OrOr)) => self.closure()?,
            Some(TokenKind::Keyword(Keyword::If)) => self.if_expr()?,
            Some(TokenKind::Keyword(Keyword::Match)) => self.match_expr()?,
            Some(TokenKind::Keyword(Keyword::Scope)) => {
                self.bump();
                let sched = if self.eat_punct(Punct::LParen) {
                    let sched = self.expr()?;
                    self.expect_punct(Punct::RParen)?;
                    Some(Box::new(sched))
                } else {
                    None
                };
                self.expect_punct(Punct::Pipe)?;
                let handle = self.expect_ident("a scope handle name")?;
                self.expect_punct(Punct::Pipe)?;
                let body = self.block()?;
                ExprKind::Scope {
                    sched,
                    handle,
                    body,
                }
            }
            other => {
                let err = error(
                    "E0100",
                    format!("expected an expression, found {}", describe(other)),
                    start,
                );
                return match self.missing_operand(&err) {
                    Some(operand) => Ok(operand),
                    None => Err(err),
                };
            }
        };
        Ok(Expr {
            kind,
            span: self.span_from(start),
        })
    }

    fn closure(&mut self) -> Result<ExprKind, Diagnostic> {
        let mut params = Vec::new();
        if !self.eat_punct(Punct::OrOr) {
            self.expect_punct(Punct::Pipe)?;
            while !self.at_punct(Punct::Pipe) {
                let name = self.expect_ident("a closure parameter")?;
                let ty = if self.eat_punct(Punct::Colon) {
                    Some(self.ty()?)
                } else {
                    None
                };
                params.push(ClosureParam { name, ty });
                if !self.eat_punct(Punct::Comma) {
                    break;
                }
            }
            self.expect_punct(Punct::Pipe)?;
        }
        let body = self.expr()?;
        Ok(ExprKind::Closure {
            params,
            body: Box::new(body),
        })
    }

    fn if_expr(&mut self) -> Result<ExprKind, Diagnostic> {
        self.expect_kw(Keyword::If)?;
        let cond = self.expr()?;
        let then_block = self.block()?;
        let else_branch = if self.at_kw(Keyword::Else) {
            self.bump();
            let start = self.peek_span();
            let kind = if self.at_kw(Keyword::If) {
                self.if_expr()?
            } else {
                ExprKind::Block(self.block()?)
            };
            Some(Box::new(Expr {
                kind,
                span: self.span_from(start),
            }))
        } else {
            None
        };
        Ok(ExprKind::If {
            cond: Box::new(cond),
            then_block,
            else_branch,
        })
    }

    fn match_expr(&mut self) -> Result<ExprKind, Diagnostic> {
        self.expect_kw(Keyword::Match)?;
        let scrutinee = self.expr()?;
        self.expect_punct(Punct::LBrace)?;
        let mut arms = Vec::new();
        loop {
            self.skip_newlines();
            if self.at_punct(Punct::RBrace) || self.peek().is_none() {
                break;
            }
            arms.push(self.match_arm()?);
            if self.at_line_end() {
                continue;
            }
            match self.peek() {
                Some(TokenKind::Punct(Punct::Comma)) => {
                    let comma = self.peek_span();
                    let err = error(
                        "E0143",
                        "match arms are separated by line breaks, not commas; \
                         remove the `,` and put each arm on its own line",
                        comma,
                    );
                    // Deleting the comma is enough only when the next arm
                    // already starts on its own line.
                    let next = self.tokens.get(self.pos + 1);
                    let gap_end = next.map_or(self.src.len(), |t| t.span.start);
                    let own_line = self.src[comma.end..gap_end].contains('\n')
                        || matches!(
                            next,
                            None | Some(Token {
                                kind: TokenKind::Punct(Punct::RBrace),
                                ..
                            })
                        );
                    return Err(if own_line {
                        err.with_fix("remove `,`", vec![Edit::delete(comma)])
                    } else {
                        err
                    });
                }
                _ => return Err(self.expected("a line break or `}` after the match arm")),
            }
        }
        self.expect_punct(Punct::RBrace)?;
        Ok(ExprKind::Match {
            scrutinee: Box::new(scrutinee),
            arms,
        })
    }

    fn match_arm(&mut self) -> Result<MatchArm, Diagnostic> {
        let pattern = self.pattern()?;
        let guard = if self.at_kw(Keyword::If) {
            self.bump();
            Some(self.expr()?)
        } else {
            None
        };
        self.expect_punct(Punct::FatArrow)?;
        let body = self.expr()?;
        Ok(MatchArm {
            span: join(pattern.span, body.span),
            pattern,
            guard,
            body,
        })
    }

    // ----- patterns -----

    /// A pattern. Or-patterns, range patterns, and `@` bindings are
    /// rejected here, each with its own code.
    fn pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let atom = self.pattern_atom()?;
        let (code, form, hint) = match self.peek() {
            Some(TokenKind::Punct(Punct::Pipe | Punct::OrOr)) => (
                "E0140",
                "or-patterns are",
                "write a separate arm for each alternative",
            ),
            Some(TokenKind::Punct(Punct::DotDot)) => (
                "E0141",
                "range patterns are",
                "bind the value and test it in a guard, e.g. `n if n >= 1 && n < 5 => ...`",
            ),
            Some(TokenKind::Punct(Punct::At)) => (
                "E0142",
                "`@` bindings are",
                "bind the value with a plain name, or bind the fields you need \
                 inside the constructor pattern",
            ),
            _ => return Ok(atom),
        };
        // Cover the whole unsupported form, `lhs op rhs`, when the right-hand
        // side is itself a pattern; otherwise stop at the operator.
        let op = self.peek_span();
        self.bump();
        let end = self.pattern_atom().map_or(op, |rhs| rhs.span);
        Err(error(
            code,
            format!("{form} not supported in v0; {hint}"),
            join(atom.span, end),
        ))
    }

    /// A pattern without any trailing operator.
    fn pattern_atom(&mut self) -> Result<Pattern, Diagnostic> {
        let start = self.peek_span();
        let kind = match self.peek() {
            Some(TokenKind::Ident(name)) if name == "_" => {
                self.bump();
                PatternKind::Wildcard
            }
            Some(
                TokenKind::Int(_)
                | TokenKind::Str(_)
                | TokenKind::Keyword(Keyword::True | Keyword::False),
            ) => {
                let literal = self.primary()?;
                if let ExprKind::Str(parts) = &literal.kind {
                    if parts.iter().any(|p| matches!(p, StrPart::Hole { .. })) {
                        return Err(error(
                            "E0160",
                            "a string pattern must be a plain literal, without \
                             interpolation; match a fixed string, or bind the \
                             value and compare it in a guard, as in \
                             `s if s == greeting => ...`",
                            literal.span,
                        ));
                    }
                }
                PatternKind::Literal(literal)
            }
            Some(TokenKind::Punct(Punct::Minus))
                if matches!(self.peek_at(1), Some(TokenKind::Int(_))) =>
            {
                PatternKind::Literal(self.unary()?)
            }
            Some(TokenKind::Punct(Punct::LParen))
                if self.peek_at(1) == Some(&TokenKind::Punct(Punct::RParen)) =>
            {
                PatternKind::Literal(self.primary()?)
            }
            Some(TokenKind::Ident(_)) => {
                let mut path = vec![self.expect_ident("a pattern")?];
                while self.eat_punct(Punct::Dot) {
                    path.push(self.expect_ident("a name after `.`")?);
                }
                if self.at_punct(Punct::LParen) {
                    PatternKind::Constructor {
                        path,
                        args: self.pattern_args()?,
                    }
                } else if path.len() == 1 {
                    // A bare name always binds. Name resolution decides
                    // whether it instead names a unit variant such as `None`.
                    PatternKind::Binding(path.remove(0))
                } else {
                    PatternKind::Constructor {
                        path,
                        args: Vec::new(),
                    }
                }
            }
            other => {
                return Err(error(
                    "E0100",
                    format!("expected a pattern, found {}", describe(other)),
                    start,
                ));
            }
        };
        Ok(Pattern {
            kind,
            span: self.span_from(start),
        })
    }

    /// `(args)` of a constructor pattern.
    fn pattern_args(&mut self) -> Result<Vec<PatternArg>, Diagnostic> {
        self.expect_punct(Punct::LParen)?;
        let mut args = Vec::new();
        while !self.at_punct(Punct::RParen) {
            let label = match (self.peek(), self.peek_at(1)) {
                (Some(TokenKind::Ident(_)), Some(TokenKind::Punct(Punct::Colon))) => {
                    let label = self.expect_ident("a field label")?;
                    self.bump();
                    Some(label)
                }
                _ => None,
            };
            let pattern = self.pattern()?;
            args.push(PatternArg {
                span: join(
                    label.as_ref().map_or(pattern.span, |l| l.span),
                    pattern.span,
                ),
                label,
                pattern,
            });
            if !self.eat_punct(Punct::Comma) {
                break;
            }
        }
        self.expect_punct(Punct::RParen)?;
        Ok(args)
    }

    /// Split a string literal into text and interpolation holes. The token
    /// value has escapes resolved, which loses the difference between `\{`
    /// and `{`, so this re-reads the raw source.
    fn str_parts(&self, span: Span) -> Result<Vec<StrPart>, Diagnostic> {
        let base = span.start + 1;
        let raw = &self.src[base..span.end - 1];
        let mut parts = Vec::new();
        let mut text = String::new();
        // Source offset where the pending `text` starts.
        let mut text_start = base;
        let mut chars = raw.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '\\' => {
                    if let Some(resolved) = chars.next().and_then(|(_, e)| resolve_escape(e)) {
                        text.push(resolved);
                    }
                }
                '{' => {
                    let hole_start = base + i;
                    let Some(len) = raw[i + 1..].find('}') else {
                        return Err(error(
                            "E0102",
                            "unclosed `{` in string; write `\\{` for a literal brace",
                            Span {
                                start: hole_start,
                                end: span.end - 1,
                            },
                        ));
                    };
                    let inner = &raw[i + 1..i + 1 + len];
                    let hole_span = Span {
                        start: hole_start,
                        end: hole_start + len + 2,
                    };
                    let path = hole_path(inner, hole_start + 1).ok_or_else(|| {
                        error(
                            "E0102",
                            format!(
                                "string interpolation only accepts a name or field path \
                                 such as `{{user.name}}`, found `{{{inner}}}`; \
                                 compute the value with `let` first"
                            ),
                            hole_span,
                        )
                    })?;
                    if !text.is_empty() {
                        parts.push(StrPart::Text {
                            value: std::mem::take(&mut text),
                            span: Span {
                                start: text_start,
                                end: hole_start,
                            },
                        });
                    }
                    text_start = hole_span.end;
                    parts.push(StrPart::Hole {
                        path,
                        span: hole_span,
                    });
                    // Skip the hole's contents and closing brace.
                    for _ in 0..=inner.chars().count() {
                        chars.next();
                    }
                }
                '}' => {
                    return Err(error(
                        "E0102",
                        "unmatched `}` in string; write `\\}` for a literal brace",
                        Span {
                            start: base + i,
                            end: base + i + 1,
                        },
                    ));
                }
                c => text.push(c),
            }
        }
        if !text.is_empty() || parts.is_empty() {
            parts.push(StrPart::Text {
                value: text,
                span: Span {
                    start: text_start,
                    end: span.end - 1,
                },
            });
        }
        Ok(parts)
    }

    // ----- types -----

    /// A type argument: a type, or a length (`Array<U8, 32>`,
    /// `Array<U8, 2 * K + 2>`): integers, names and the operators `+ - * / %`
    /// with parentheses. The checker decides which are lengths.
    fn type_argument(&mut self) -> Result<Type, Diagnostic> {
        self.length_binary(
            &[(Punct::Plus, BinaryOp::Add), (Punct::Minus, BinaryOp::Sub)],
            Self::length_product,
        )
    }

    /// `* / %`, which bind tighter than `+ -`.
    fn length_product(&mut self) -> Result<Type, Diagnostic> {
        self.length_binary(
            &[
                (Punct::Star, BinaryOp::Mul),
                (Punct::Slash, BinaryOp::Div),
                (Punct::Percent, BinaryOp::Rem),
            ],
            Self::length_atom,
        )
    }

    /// Operands joined by `ops`, left to right.
    fn length_binary(
        &mut self,
        ops: &[(Punct, BinaryOp)],
        operand: fn(&mut Self) -> Result<Type, Diagnostic>,
    ) -> Result<Type, Diagnostic> {
        let start = self.peek_span();
        let mut lhs = operand(self)?;
        while let Some(op) = ops
            .iter()
            .find(|(punct, _)| self.at_punct(*punct))
            .map(|(_, op)| *op)
        {
            self.bump();
            let rhs = operand(self)?;
            lhs = Type {
                kind: TypeKind::LengthExpr {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span: self.span_from(start),
            };
        }
        Ok(lhs)
    }

    /// An integer, a parenthesised length, or a type.
    fn length_atom(&mut self) -> Result<Type, Diagnostic> {
        let start = self.peek_span();
        if let Some(TokenKind::Int(digits)) = self.peek() {
            let digits = digits.clone();
            self.bump();
            return Ok(Type {
                kind: TypeKind::Length(digits),
                span: self.span_from(start),
            });
        }
        if self.at_punct(Punct::LParen) && self.peek_at(1) != Some(&TokenKind::Punct(Punct::RParen))
        {
            self.bump();
            let inner = self.type_argument()?;
            self.expect_punct(Punct::RParen)?;
            return Ok(inner);
        }
        self.ty()
    }

    fn ty(&mut self) -> Result<Type, Diagnostic> {
        let start = self.peek_span();
        let kind = match self.peek() {
            Some(TokenKind::Punct(Punct::LParen)) => {
                self.bump();
                self.expect_punct(Punct::RParen)?;
                TypeKind::Unit
            }
            Some(TokenKind::Keyword(Keyword::Cap | Keyword::Fn)) => {
                let cap = self.at_kw(Keyword::Cap);
                if cap {
                    self.bump();
                }
                self.expect_kw(Keyword::Fn)?;
                self.expect_punct(Punct::LParen)?;
                let mut params = Vec::new();
                while !self.at_punct(Punct::RParen) {
                    params.push(self.ty()?);
                    if !self.eat_punct(Punct::Comma) {
                        break;
                    }
                }
                self.expect_punct(Punct::RParen)?;
                let return_type = if self.eat_punct(Punct::Arrow) {
                    Some(Box::new(self.ty()?))
                } else {
                    None
                };
                TypeKind::Fn {
                    cap,
                    params,
                    return_type,
                }
            }
            Some(TokenKind::Ident(_)) => {
                let mut segments = vec![self.expect_ident("a type name")?];
                while self.eat_punct(Punct::Dot) {
                    segments.push(self.expect_ident("a type name after `.`")?);
                }
                let mut args = Vec::new();
                if self.eat_punct(Punct::Lt) {
                    loop {
                        args.push(self.type_argument()?);
                        if !self.eat_punct(Punct::Comma) || self.at_punct(Punct::Gt) {
                            break;
                        }
                    }
                    self.expect_punct(Punct::Gt)?;
                }
                TypeKind::Path { segments, args }
            }
            other => {
                return Err(error(
                    "E0100",
                    format!("expected a type, found {}", describe(other)),
                    start,
                ));
            }
        };
        Ok(Type {
            kind,
            span: self.span_from(start),
        })
    }
}

/// Parse the inside of an interpolation hole: `name` or `name.field...`,
/// with no whitespace. `offset` is the byte offset of `inner` in the source.
fn hole_path(inner: &str, offset: usize) -> Option<Vec<Ident>> {
    let mut path = Vec::new();
    let mut at = offset;
    for (n, segment) in inner.split('.').enumerate() {
        let mut chars = segment.chars();
        let valid_start = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        let valid_rest = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        let keyword = Keyword::lookup(segment);
        let allowed_keyword = n == 0 && keyword == Some(Keyword::SelfValue);
        if !valid_start || !valid_rest || (keyword.is_some() && !allowed_keyword) {
            return None;
        }
        path.push(Ident {
            name: segment.to_string(),
            span: Span {
                start: at,
                end: at + segment.len(),
            },
        });
        at += segment.len() + 1;
    }
    Some(path)
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#[expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
mod tests {
    use super::*;

    /// A result whose tree holds an error node but whose error list is
    /// empty: it cannot come from the parser, so a conversion that trusts
    /// `errors` alone would let an error node through (ADR 0066).
    fn error_node_without_errors() -> ParseResult {
        let mut result = parse_module_result("fn main() {\n}\n@@@ broken\n");
        assert!(result.module.has_error_node());
        result.errors.clear();
        result
    }

    #[test]
    fn a_tree_with_an_error_node_is_refused_even_with_no_errors() {
        assert!(error_node_without_errors().into_result().is_err());
        assert!(error_node_without_errors().into_result_all().is_err());
    }

    /// Render an expression as a compact S-expression.
    fn sexp(e: &Expr) -> String {
        match &e.kind {
            ExprKind::Error => "<error>".into(),
            ExprKind::Int(d) | ExprKind::Float(d) => d.clone(),
            ExprKind::Str(parts) => {
                let inner: Vec<String> = parts
                    .iter()
                    .map(|p| match p {
                        StrPart::Text { value, .. } => format!("{value:?}"),
                        StrPart::Hole { path, .. } => format!(
                            "{{{}}}",
                            path.iter()
                                .map(|i| i.name.as_str())
                                .collect::<Vec<_>>()
                                .join(".")
                        ),
                    })
                    .collect();
                format!("(str {})", inner.join(" "))
            }
            ExprKind::SinkStr { tag, value } => format!("({tag} {value:?})"),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Unit => "()".into(),
            ExprKind::Name(i) => i.name.clone(),
            ExprKind::SelfValue => "self".into(),
            ExprKind::Field { base, name } => format!("(. {} {})", sexp(base), name.name),
            ExprKind::Call { callee, args } => {
                let mut out = format!("(call {}", sexp(callee));
                for a in args {
                    out.push(' ');
                    if let Some(l) = &a.label {
                        out.push_str(&format!("{}:", l.name));
                    }
                    out.push_str(&sexp(&a.value));
                }
                out + ")"
            }
            ExprKind::Unary { op, operand } => {
                format!("({} {})", op.text(), sexp(operand))
            }
            ExprKind::Binary { op, lhs, rhs } => {
                format!("({} {} {})", op.text(), sexp(lhs), sexp(rhs))
            }
            ExprKind::Try(inner) => format!("(? {})", sexp(inner)),
            ExprKind::Range { start, end } => format!("(.. {} {})", sexp(start), sexp(end)),
            ExprKind::List(items) => {
                let items: Vec<String> = items.iter().map(sexp).collect();
                format!("[{}]", items.join(" "))
            }
            ExprKind::Closure { params, body } => {
                let params: Vec<String> = params
                    .iter()
                    .map(|p| match &p.ty {
                        Some(t) => format!("{}:{}", p.name.name, ty_str(t)),
                        None => p.name.name.clone(),
                    })
                    .collect();
                format!("(fn [{}] {})", params.join(" "), sexp(body))
            }
            ExprKind::If {
                cond,
                then_block,
                else_branch,
            } => {
                let mut out = format!("(if {} {}", sexp(cond), block_str(then_block));
                if let Some(e) = else_branch {
                    out.push(' ');
                    out.push_str(&sexp(e));
                }
                out + ")"
            }
            ExprKind::Block(b) => block_str(b),
            ExprKind::Scope {
                sched,
                handle,
                body,
            } => match sched {
                Some(sched) => format!(
                    "(scope {} {} {})",
                    sexp(sched),
                    handle.name,
                    block_str(body)
                ),
                None => format!("(scope {} {})", handle.name, block_str(body)),
            },
            ExprKind::Match { scrutinee, arms } => {
                let mut out = format!("(match {}", sexp(scrutinee));
                for arm in arms {
                    out.push_str(&format!(" [{}", pat_str(&arm.pattern)));
                    if let Some(guard) = &arm.guard {
                        out.push_str(&format!(" if {}", sexp(guard)));
                    }
                    out.push_str(&format!(" => {}]", sexp(&arm.body)));
                }
                out + ")"
            }
        }
    }

    fn pat_str(p: &Pattern) -> String {
        match &p.kind {
            PatternKind::Wildcard => "_".into(),
            PatternKind::Literal(value) => sexp(value),
            PatternKind::Binding(name) => name.name.clone(),
            PatternKind::Constructor { path, args } => {
                let mut out = String::from("(");
                let path: Vec<&str> = path.iter().map(|i| i.name.as_str()).collect();
                out.push_str(&path.join("."));
                for a in args {
                    out.push(' ');
                    if let Some(l) = &a.label {
                        out.push_str(&format!("{}:", l.name));
                    }
                    out.push_str(&pat_str(&a.pattern));
                }
                out + ")"
            }
        }
    }

    fn block_str(b: &Block) -> String {
        let stmts: Vec<String> = b.stmts.iter().map(stmt_str).collect();
        format!("{{{}}}", stmts.join("; "))
    }

    fn stmt_str(s: &Stmt) -> String {
        match &s.kind {
            StmtKind::Let {
                mutable,
                name,
                ty,
                value,
            } => {
                let kw = if *mutable { "var" } else { "let" };
                let ty = ty
                    .as_ref()
                    .map(|t| format!(":{}", ty_str(t)))
                    .unwrap_or_default();
                format!("({kw} {}{ty} {})", name.name, sexp(value))
            }
            StmtKind::Assign { target, value } => format!("(= {} {})", sexp(target), sexp(value)),
            StmtKind::Return(None) => "(return)".into(),
            StmtKind::Return(Some(e)) => format!("(return {})", sexp(e)),
            StmtKind::Break => "(break)".into(),
            StmtKind::Continue => "(continue)".into(),
            StmtKind::For {
                binding,
                iter,
                body,
            } => format!("(for {} {} {})", binding.name, sexp(iter), block_str(body)),
            StmtKind::While { cond, body } => {
                format!("(while {} {})", sexp(cond), block_str(body))
            }
            StmtKind::Expr(e) => sexp(e),
            StmtKind::Error { .. } => "(error)".into(),
        }
    }

    fn ty_str(t: &Type) -> String {
        match &t.kind {
            TypeKind::Unit => "()".into(),
            TypeKind::Length(digits) => digits.clone(),
            TypeKind::LengthExpr { op, lhs, rhs } => {
                format!("({} {op:?} {})", ty_str(lhs), ty_str(rhs))
            }
            TypeKind::Path { segments, args } => {
                let name = segments
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if args.is_empty() {
                    name
                } else {
                    let args: Vec<String> = args.iter().map(ty_str).collect();
                    format!("{name}<{}>", args.join(","))
                }
            }
            TypeKind::Fn {
                cap,
                params,
                return_type,
            } => {
                let params: Vec<String> = params.iter().map(ty_str).collect();
                let ret = return_type
                    .as_ref()
                    .map(|r| format!("->{}", ty_str(r)))
                    .unwrap_or_default();
                let cap = if *cap { "cap " } else { "" };
                format!("{cap}fn({}){ret}", params.join(","))
            }
        }
    }

    fn e(src: &str) -> String {
        match parse_expr(src) {
            Ok(expr) => sexp(&expr),
            Err(err) => panic!("{src:?} should parse: {err}"),
        }
    }

    fn s(src: &str) -> String {
        match parse_stmts(src) {
            Ok(stmts) => stmts.iter().map(stmt_str).collect::<Vec<_>>().join("; "),
            Err(err) => panic!("{src:?} should parse: {err}"),
        }
    }

    fn t(src: &str) -> String {
        match parse_type(src) {
            Ok(ty) => ty_str(&ty),
            Err(err) => panic!("{src:?} should parse: {err}"),
        }
    }

    fn expr_err(src: &str) -> Diagnostic {
        parse_expr(src).expect_err("should fail to parse")
    }

    fn stmts_err(src: &str) -> Diagnostic {
        parse_stmts(src).expect_err("should fail to parse")
    }

    // ----- precedence -----

    #[test]
    fn arithmetic_precedence() {
        assert_eq!(e("a + b * c"), "(+ a (* b c))");
        assert_eq!(e("a * b + c"), "(+ (* a b) c)");
        assert_eq!(e("a - b - c"), "(- (- a b) c)");
        assert_eq!(e("(a + b) * c"), "(* (+ a b) c)");
        assert_eq!(e("a % b / c"), "(/ (% a b) c)");
    }

    #[test]
    fn logical_precedence() {
        assert_eq!(e("a || b && c"), "(|| a (&& b c))");
        assert_eq!(e("a == b && c < d"), "(&& (== a b) (< c d))");
        assert_eq!(e("!a == b"), "(== (! a) b)");
    }

    #[test]
    fn a_trait_declares_associated_lengths_and_an_impl_gives_them() {
        let module = parse_module(
            "trait Kem {\n    const EK: Int\n    fn name(self) -> String\n}\n\
             impl Kem for One {\n    const EK = 2 * A.EK + 32\n    fn name(self) -> String {\n        \"x\"\n    }\n}\n",
        )
        .expect("it parses");
        let ItemKind::Trait(declared) = &module.items[0].kind else {
            panic!("a trait")
        };
        assert_eq!(declared.lengths.len(), 1);
        assert_eq!(declared.lengths[0].name.name, "EK");
        assert!(declared.lengths[0].value.is_none());
        let ItemKind::Impl(given) = &module.items[1].kind else {
            panic!("an impl")
        };
        assert_eq!(given.lengths.len(), 1);
        assert!(matches!(
            given.lengths[0].value.as_ref().map(|t| &t.kind),
            Some(TypeKind::LengthExpr { .. })
        ));
    }

    #[test]
    fn a_trait_length_must_be_an_int() {
        let Err(error) = parse_module("trait Kem {\n    const EK: String\n}\n") else {
            panic!("it is refused")
        };
        assert_eq!(error.code, "E0443");
    }

    #[test]
    fn implies_is_loosest_and_right_associative() {
        assert_eq!(e("a implies b implies c"), "(implies a (implies b c))");
        assert_eq!(e("a || b implies c"), "(implies (|| a b) c)");
        assert_eq!(
            e("r.is_ok() implies r.unwrap().balance >= 0"),
            "(implies (call (. r is_ok)) (>= (. (call (. r unwrap)) balance) 0))"
        );
    }

    #[test]
    fn range_binds_looser_than_arithmetic() {
        assert_eq!(e("0..n + 1"), "(.. 0 (+ n 1))");
    }

    #[test]
    fn prefix_and_postfix() {
        assert_eq!(e("-a.b()?"), "(- (? (call (. a b))))");
        assert_eq!(e("--a"), "(- (- a))");
        assert_eq!(
            e("fs.read_to_string(path)?"),
            "(? (call (. fs read_to_string) path))"
        );
    }

    #[test]
    fn rejects_chained_comparison() {
        let err = expr_err("a < b < c");
        assert_eq!(err.code, "E0105");
        assert_eq!(err.span, Span { start: 0, end: 7 });
    }

    // ----- primaries -----

    #[test]
    fn literals() {
        assert_eq!(e("1_000"), "1_000");
        assert_eq!(e("true"), "true");
        assert_eq!(e("()"), "()");
        assert_eq!(e("[1, 2, 3,]"), "[1 2 3]");
        assert_eq!(e("[]"), "[]");
        assert_eq!(e("sql\"SELECT ?\""), "(sql \"SELECT ?\")");
        assert_eq!(e("self.balance"), "(. self balance)");
    }

    #[test]
    fn calls_with_labels_and_multiline_args() {
        assert_eq!(e("copy(src: a, dst: b)"), "(call copy src:a dst:b)");
        assert_eq!(e("Point(x: 1, y: 2)"), "(call Point x:1 y:2)");
        assert_eq!(e("f(\n    a,\n    b,\n)"), "(call f a b)");
        assert_eq!(
            e("proc.run(\"git\", [\"log\", branch])"),
            "(call (. proc run) (str \"git\") [(str \"log\") branch])"
        );
    }

    #[test]
    fn closures() {
        assert_eq!(e("|x| x + 1"), "(fn [x] (+ x 1))");
        assert_eq!(e("|| work()"), "(fn [] (call work))");
        assert_eq!(e("|a: Int, b| { a }"), "(fn [a:Int b] {a})");
        assert_eq!(
            e("xs.map(|x| {\n    let y = x * 2\n    y\n})"),
            "(call (. xs map) (fn [x] {(let y (* x 2)); y}))"
        );
    }

    #[test]
    fn if_else_chains() {
        assert_eq!(
            e("if a { 1 } else if b { 2 } else { 3 }"),
            "(if a {1} (if b {2} {3}))"
        );
        assert_eq!(e("if a {\n    b\n}\nelse {\n    c\n}"), "(if a {b} {c})");
    }

    #[test]
    fn scope_blocks() {
        assert_eq!(
            e("scope |s| {\n    let h = s.spawn(|| work())\n    h.join()\n}"),
            "(scope s {(let h (call (. s spawn) (fn [] (call work)))); (call (. h join))})"
        );
    }

    // ----- strings -----

    #[test]
    fn string_interpolation() {
        assert_eq!(e("\"lines: {n}\""), "(str \"lines: \" {n})");
        assert_eq!(e("\"hi {user.name}!\""), "(str \"hi \" {user.name} \"!\")");
        assert_eq!(e("\"{self.id}\""), "(str {self.id})");
        assert_eq!(e("\"\""), "(str \"\")");
    }

    #[test]
    fn escaped_braces_are_text() {
        assert_eq!(e("\"a \\{b\\} \\n\""), "(str \"a {b} \\n\")");
    }

    #[test]
    fn hole_spans_point_into_source() {
        let expr = parse_expr("\"x {user.name}\"").expect("should parse");
        let ExprKind::Str(parts) = expr.kind else {
            panic!("expected a string")
        };
        let StrPart::Hole { path, span } = &parts[1] else {
            panic!("expected a hole")
        };
        assert_eq!(*span, Span { start: 3, end: 14 });
        assert_eq!(path[0].span, Span { start: 4, end: 8 });
        assert_eq!(path[1].span, Span { start: 9, end: 13 });
    }

    #[test]
    fn rejects_expressions_in_interpolation() {
        for (src, hole) in [
            ("\"{a + b}\"", "{a + b}"),
            ("\"x {f()}\"", "{f()}"),
            ("\"{ a }\"", "{ a }"),
            ("\"{}\"", "{}"),
            ("\"{a.}\"", "{a.}"),
            ("\"{if}\"", "{if}"),
        ] {
            let err = expr_err(src);
            assert_eq!(err.code, "E0102", "{src}");
            assert_eq!(&src[err.span.start..err.span.end], hole, "{src}");
        }
    }

    #[test]
    fn rejects_unbalanced_braces_in_strings() {
        assert_eq!(expr_err("\"a {b\"").code, "E0102");
        let err = expr_err("\"a } b\"");
        assert_eq!(err.code, "E0102");
        assert_eq!(err.span, Span { start: 3, end: 4 });
    }

    // ----- statements -----

    #[test]
    fn let_and_var() {
        assert_eq!(s("let x = 1"), "(let x 1)");
        assert_eq!(
            s("var xs: List<Int> = List.new()"),
            "(var xs:List<Int> (call (. List new)))"
        );
    }

    #[test]
    fn requires_initializer() {
        let err = stmts_err("let x: List<Int>");
        assert_eq!(err.code, "E0104");
        assert_eq!(err.span, Span { start: 0, end: 16 });
        assert_eq!(stmts_err("var count").code, "E0104");
    }

    #[test]
    fn assignment() {
        assert_eq!(s("x = 1"), "(= x 1)");
        assert_eq!(
            s("self.balance = self.balance + n"),
            "(= (. self balance) (+ (. self balance) n))"
        );
        let err = stmts_err("f() = 1");
        assert_eq!(err.code, "E0106");
        assert_eq!(err.span, Span { start: 0, end: 3 });
    }

    #[test]
    fn control_flow_statements() {
        assert_eq!(
            s("for i in 0..n {\n    if i == 3 { continue }\n    total = total + i\n}"),
            "(for i (.. 0 n) {(if (== i 3) {(continue)}); (= total (+ total i))})"
        );
        assert_eq!(s("while true {\n    break\n}"), "(while true {(break)})");
        assert_eq!(s("return"), "(return)");
        assert_eq!(s("return x?"), "(return (? x))");
        assert_eq!(s("if done {\n    return\n}"), "(if done {(return)})");
    }

    #[test]
    fn newlines_separate_statements() {
        assert_eq!(s("a()\n\n// gap\nb()\n"), "(call a); (call b)");
    }

    #[test]
    fn rejects_two_statements_on_one_line() {
        let err = stmts_err("a b");
        assert_eq!(err.code, "E0101");
        assert_eq!(err.span, Span { start: 2, end: 3 });
    }

    #[test]
    fn rejects_bare_block_statement() {
        let err = stmts_err("a()\n{ b() }");
        assert_eq!(err.code, "E0103");
        assert_eq!(err.span, Span { start: 4, end: 5 });
        assert_eq!(s("let x = { b() }"), "(let x {(call b)})");
    }

    #[test]
    fn rejects_missing_expression() {
        let err = expr_err("a +");
        assert_eq!(err.code, "E0100");
        assert_eq!(err.span, Span { start: 3, end: 3 });
    }

    // ----- match -----

    #[test]
    fn match_in_expression_positions() {
        assert_eq!(e("match x {\n_ => 0\n}"), "(match x [_ => 0])");
        assert_eq!(e("match x {}"), "(match x)");
        assert_eq!(e("1 + match x {\n_ => 2\n}"), "(+ 1 (match x [_ => 2]))");
        assert_eq!(
            s("let y = match f(x) {\n_ => 0\n}"),
            "(let y (match (call f x) [_ => 0]))"
        );
        assert_eq!(
            e("{\nlet a = 1\nmatch a {\n_ => a\n}\n}"),
            "{(let a 1); (match a [_ => a])}"
        );
    }

    #[test]
    fn match_patterns_guards_and_nesting() {
        assert_eq!(
            e("match r {\nOk(Some(v)) if v > 0 && ok => v\nErr(e: _) => -1\n}"),
            "(match r [(Ok (Some v)) if (&& (> v 0) ok) => v] [(Err e:_) => (- 1)])"
        );
        assert_eq!(
            e("|x| match x {\nn => match n {\n_ => n\n}\n}"),
            "(fn [x] (match x [n => (match n [_ => n])]))"
        );
        assert_eq!(
            e("match f()? {\nNone() => 0\n}"),
            "(match (? (call f)) [(None) => 0])"
        );
    }

    #[test]
    fn parses_example_bodies() {
        // The bodies of `count_lines` and `main` in examples/capabilities.osk.
        assert_eq!(
            s("let text = fs.read_to_string(path)?\nOk(text.lines().count())"),
            "(let text (? (call (. fs read_to_string) path))); \
             (call Ok (call (. (call (. text lines)) count)))"
        );
        let main = r#"
    let local = fs.restrict_to(".")
    let path = args.get(1).ok_or(AppError.usage("usage: capabilities <file>"))?
    let n = count_lines(local, Path.from(path))?
    io.println("lines: {n}")
"#;
        assert_eq!(parse_stmts(main).expect("main body should parse").len(), 4);
    }

    // ----- types -----

    #[test]
    fn types() {
        assert_eq!(t("Int"), "Int");
        assert_eq!(t("Result<(), IoError>"), "Result<(),IoError>");
        assert_eq!(t("List<List<Int>>"), "List<List<Int>>");
        assert_eq!(t("std.sql.Db"), "std.sql.Db");
        assert_eq!(t("fn(Int) -> Bool"), "fn(Int)->Bool");
        assert_eq!(t("cap fn(T)"), "cap fn(T)");
        assert_eq!(parse_type("1").expect_err("should fail").code, "E0100");
    }

    #[test]
    fn spans_cover_source_text() {
        let src = "a + f(b)";
        let expr = parse_expr(src).expect("should parse");
        assert_eq!(expr.span, Span { start: 0, end: 8 });
        let ExprKind::Binary { rhs, .. } = expr.kind else {
            panic!("expected binary")
        };
        assert_eq!(&src[rhs.span.start..rhs.span.end], "f(b)");
        let stmts = parse_stmts("let x = (1)").expect("should parse");
        assert_eq!(stmts[0].span, Span { start: 0, end: 11 });
    }
}
