// SPDX-License-Identifier: Apache-2.0
//! The canonical formatter: a pure function from source text to formatted
//! text, with one style and no options.
//!
//! The style: four spaces, at most 100 columns, a trailing comma where a
//! list, call, parameter list or field list breaks across lines (and none
//! where it fits on one), and at most one blank line between items,
//! statements, arms, fields and variants.
//!
//! The formatter prints the syntax tree, not the tokens, and takes every
//! literal (strings, sink literals, numbers) from the source text, so it
//! never changes one. Parentheses are kept exactly where the input has
//! them, so it never changes what an expression means. Before it returns,
//! it parses its own output and compares the two trees without spans, and
//! refuses to return text whose tree differs.
//!
//! Comments come from the lexer's list, never from a text search, and each
//! is printed exactly once, at the place its position in the source names:
//! an own-line comment above the entry (item, statement, arm, variant, field,
//! argument, list item) that follows it, at that entry's indentation; a
//! comment after code at the end of that line; an own-line comment with
//! nothing after it in its block, list or file just before the closer. A
//! trailing comment does not count toward the line width. A comment in any
//! other position (inside an expression or a header, before `else`, in an
//! empty `()` or `[]`, in a type) is refused with its line number, never
//! moved. A comment's trailing whitespace is dropped.

use crate::ast::{
    Arg, AssocLength, Attribute, BinaryOp, Block, Expr, ExprKind, Field, Fields, FnDecl,
    GenericParam, Item, ItemKind, MatchArm, Module, Pattern, PatternKind, Stmt, StmtKind, Type,
    TypeKind, Visibility,
};
use crate::{
    lex_with_comments, module_to_tree, parse_module, Comment, Diagnostic, Punct, Span, Token,
    TokenKind,
};
use std::cell::RefCell;

/// The maximum line width, in columns.
const WIDTH: usize = 100;
/// One level of indentation, in columns.
const INDENT: usize = 4;

/// Why a source text was not formatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The text does not parse. The formatter never guesses at it.
    Syntax(Diagnostic),
    /// A comment is in a position where printing it in the canonical place
    /// would change which token it describes, or where the construct has no
    /// line to put it on. `span` covers the first such comment and `line`
    /// is its line, counted from 1.
    Comment { span: Span, line: usize },
    /// The formatted text parsed to a different tree. This is a bug in the
    /// formatter; the output is withheld.
    ChangedTree,
    /// The tree holds an error node for text the parser could not read
    /// (ADR 0066). Printing it would drop or invent text, so the tree is
    /// for reading only. `span` covers the first error node.
    ErrorNode { span: Span },
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Syntax(diagnostic) => write!(f, "{diagnostic}"),
            Self::Comment { line, .. } => write!(
                f,
                "line {line}: cannot place this comment without changing which code it \
                 describes; move it above or to the end of a statement, item, argument or field"
            ),
            Self::ErrorNode { .. } => write!(
                f,
                "the syntax tree holds text the parser could not read, so it cannot be formatted"
            ),
            Self::ChangedTree => {
                write!(
                    f,
                    "the formatted text parses differently; this is a bug in the formatter"
                )
            }
        }
    }
}

impl std::error::Error for FormatError {}

/// Format the Oska module `src` in the canonical style.
///
/// The result parses to the same tree as `src` with spans removed, and
/// formatting it again returns it unchanged.
pub fn format_source(src: &str) -> Result<String, FormatError> {
    let module = parse_module(src).map_err(FormatError::Syntax)?;
    format_module(src, &module)
}

/// Format `module`, parsed from `src`, in the canonical style. A tree with
/// an error node is refused with [`FormatError::ErrorNode`] and nothing is
/// printed (ADR 0066).
pub fn format_module(src: &str, module: &Module) -> Result<String, FormatError> {
    if let Some(span) = module.error_node_spans().first() {
        return Err(FormatError::ErrorNode { span: *span });
    }
    let (tokens, comments) = lex_with_comments(src).unwrap_or_default();
    let printer = Printer {
        src,
        used: RefCell::new(vec![false; comments.len()]),
        tokens,
        comments,
    };
    let out = printer.module(module);
    if let Some(i) = printer.used.borrow().iter().position(|used| !used) {
        let span = printer.comments[i].span;
        let line = src[..span.start].matches('\n').count() + 1;
        return Err(FormatError::Comment { span, line });
    }
    match parse_module(&out) {
        Ok(again)
            if tree_without_spans(&again) == tree_without_spans(module)
                && comment_texts(&out) == comment_texts(src) =>
        {
            Ok(out)
        }
        _ => Err(FormatError::ChangedTree),
    }
}

/// The text of each comment of `src`, in order, without trailing whitespace.
fn comment_texts(src: &str) -> Vec<String> {
    match lex_with_comments(src) {
        Ok((_, comments)) => comments
            .iter()
            .map(|c| c.text(src).trim_end().to_string())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// The tree text of `module` with each node's span removed. The span is the
/// first ` N..M` on a line, after the node's kind.
fn tree_without_spans(module: &Module) -> String {
    let tree = module_to_tree(module);
    let mut out = String::with_capacity(tree.len());
    for line in tree.lines() {
        out.push_str(&strip_first_span(line));
        out.push('\n');
    }
    out
}

fn strip_first_span(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b' ' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && bytes.get(j) == Some(&b'.') && bytes.get(j + 1) == Some(&b'.') {
                let mut k = j + 2;
                while k < bytes.len() && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k > j + 2 {
                    return format!("{}{}", &line[..i], &line[k..]);
                }
            }
        }
        i += 1;
    }
    line.to_string()
}

// ----- the document model -----

/// A layout description: text, places where a line may break, and groups
/// that break all their lines or none.
enum Doc {
    Text(String),
    /// A space when its group is flat, a line break when it is broken.
    Line,
    /// Nothing when flat, a line break when broken.
    Soft,
    /// Always a line break, and so always breaks its groups.
    Hard,
    Cat(Vec<Doc>),
    Indent(Box<Doc>),
    Group(Box<Doc>),
    /// The first when the group is broken, the second when it is flat.
    IfBreak(Box<Doc>, Box<Doc>),
    /// A trailing comment: a space and the text. It ends its line, so a flat
    /// group that holds one does not fit, and its width is not counted.
    Comment(String),
}

fn text(s: impl Into<String>) -> Doc {
    Doc::Text(s.into())
}

fn cat(parts: Vec<Doc>) -> Doc {
    Doc::Cat(parts)
}

fn indent(doc: Doc) -> Doc {
    Doc::Indent(Box::new(doc))
}

fn group(doc: Doc) -> Doc {
    Doc::Group(Box::new(doc))
}

fn nil() -> Doc {
    Doc::Cat(Vec::new())
}

fn join(docs: Vec<Doc>, sep: impl Fn() -> Doc) -> Doc {
    let mut parts = Vec::new();
    for (i, doc) in docs.into_iter().enumerate() {
        if i > 0 {
            parts.push(sep());
        }
        parts.push(doc);
    }
    Doc::Cat(parts)
}

/// `open items close`, one item per line with a trailing comma when it
/// does not fit on one line.
fn delimited(open: &str, close: &str, items: Vec<Doc>) -> Doc {
    if items.is_empty() {
        return text(format!("{open}{close}"));
    }
    group(cat(vec![
        text(open),
        indent(cat(vec![
            Doc::Soft,
            join(items, || cat(vec![text(","), Doc::Line])),
        ])),
        Doc::IfBreak(Box::new(text(",")), Box::new(nil())),
        Doc::Soft,
        text(close),
    ]))
}

/// `{ items }` with the spaces kept when it fits on one line, else one item
/// per line with a trailing comma.
fn braces(open: &str, close: &str, items: Vec<Doc>) -> Doc {
    group(cat(vec![
        text(open),
        indent(cat(vec![
            Doc::Line,
            join(items, || cat(vec![text(","), Doc::Line])),
        ])),
        Doc::IfBreak(Box::new(text(",")), Box::new(nil())),
        Doc::Line,
        text(close),
    ]))
}

fn width(s: &str) -> usize {
    s.chars().count()
}

type Cmd<'a> = (usize, bool, &'a Doc);

fn render(doc: &Doc) -> String {
    let mut out = String::new();
    let mut col = 0usize;
    let mut pending = 0usize;
    let mut stack: Vec<Cmd> = vec![(0, false, doc)];
    while let Some((ind, flat, d)) = stack.pop() {
        match d {
            Doc::Text(s) => {
                if s.is_empty() {
                    continue;
                }
                if pending > 0 {
                    out.extend(std::iter::repeat_n(' ', pending));
                    pending = 0;
                }
                out.push_str(s);
                col = match s.rfind('\n') {
                    Some(i) => width(&s[i + 1..]),
                    None => col + width(s),
                };
            }
            Doc::Line if flat => {
                if pending > 0 {
                    out.extend(std::iter::repeat_n(' ', pending));
                    pending = 0;
                }
                out.push(' ');
                col += 1;
            }
            Doc::Soft if flat => {}
            Doc::Line | Doc::Soft | Doc::Hard => {
                out.push('\n');
                pending = ind;
                col = ind;
            }
            Doc::Cat(parts) => {
                for part in parts.iter().rev() {
                    stack.push((ind, flat, part));
                }
            }
            Doc::Indent(inner) => stack.push((ind + INDENT, flat, inner)),
            Doc::Group(inner) => {
                let fit = flat || fits(WIDTH.saturating_sub(col), inner, &stack);
                stack.push((ind, fit, inner));
            }
            Doc::IfBreak(broken, unbroken) => {
                stack.push((ind, flat, if flat { unbroken } else { broken }));
            }
            Doc::Comment(s) => {
                out.push(' ');
                out.push_str(s);
                col += 1 + width(s);
            }
        }
    }
    out
}

/// Whether `group`, printed flat, and then the rest of the line after it,
/// fit in `room` columns.
fn fits(room: usize, group: &Doc, rest: &[Cmd]) -> bool {
    let mut room = room as isize;
    let mut local: Vec<(bool, &Doc)> = vec![(true, group)];
    let mut next = rest.len();
    loop {
        let (flat, d) = match local.pop() {
            Some(item) => item,
            None => {
                if next == 0 {
                    return true;
                }
                next -= 1;
                (rest[next].1, rest[next].2)
            }
        };
        if room < 0 {
            return false;
        }
        match d {
            Doc::Text(s) => match s.find('\n') {
                Some(i) => return room - width(&s[..i]) as isize >= 0,
                None => room -= width(s) as isize,
            },
            Doc::Line => {
                if flat {
                    room -= 1;
                } else {
                    return true;
                }
            }
            Doc::Soft => {
                if !flat {
                    return true;
                }
            }
            Doc::Hard => return !flat,
            Doc::Cat(parts) => {
                for part in parts.iter().rev() {
                    local.push((flat, part));
                }
            }
            Doc::Indent(inner) | Doc::Group(inner) => local.push((flat, inner)),
            Doc::IfBreak(broken, unbroken) => {
                local.push((flat, if flat { unbroken } else { broken }))
            }
            Doc::Comment(_) => return !flat,
        }
    }
}

// ----- the syntax tree to a document -----

struct Printer<'a> {
    src: &'a str,
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    /// Which comments have been printed. A comment left over is refused.
    used: RefCell<Vec<bool>>,
}

/// Where a binary operator may be chained without nesting to the left.
fn chains(op: BinaryOp) -> bool {
    !matches!(
        op,
        BinaryOp::Implies
            | BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge
            | BinaryOp::Shl
            | BinaryOp::Shr
    )
}

impl Printer<'_> {
    fn module(&self, module: &Module) -> String {
        let items: Vec<(Span, Doc)> = module
            .items
            .iter()
            .map(|i| (i.span, self.item(i)))
            .collect();
        let (lo, hi) = self.bounds(&items, 0, self.src.len());
        let body = self.stack(items, lo, hi, false);
        let mut out = render(&body);
        if out.is_empty() {
            return out;
        }
        out.push('\n');
        out
    }

    // ----- comments -----

    /// [`delimited`] (or, with `spaced`, a brace group that keeps its spaces
    /// when flat) for items that carry spans, with the comments among them:
    /// an own-line comment above an item or before the closer, and a
    /// comment after an item's comma. A comment forces the one-item-per-line
    /// form. A comment after the opener on its line is not placed (refused).
    fn list(&self, open: &str, close: &str, items: Vec<(Span, Doc)>, spaced: bool) -> Doc {
        let (Some(first), Some(last)) = (items.first(), items.last()) else {
            return text(format!("{open}{close}"));
        };
        let lo = self.prev_token_end(first.0.start);
        let hi = self.next_token_start(last.0.end);
        if !self.has_comment(lo, hi) {
            let docs = items.into_iter().map(|(_, d)| d).collect();
            return if spaced {
                braces(open, close, docs)
            } else {
                delimited(open, close, docs)
            };
        }
        // Each item with the comments above it and the one after its comma.
        let mut slots: Vec<(Vec<String>, Doc, Option<String>)> = Vec::new();
        let mut dangling = Vec::new();
        let mut cursor = lo;
        for (index, (span, doc)) in items.into_iter().enumerate() {
            let mut leading = Vec::new();
            for c in self.take(cursor, span.start, |c| index > 0 || self.own_line(c)) {
                let body = self.comment_text(c);
                if self.own_line(c) {
                    leading.push(body);
                } else if let Some(prev) = slots.last_mut() {
                    prev.2 = Some(body);
                }
            }
            slots.push((leading, doc, None));
            cursor = span.end;
        }
        for c in self.take(cursor, hi, |_| true) {
            let body = self.comment_text(c);
            if self.own_line(c) {
                dangling.push(body);
            } else if let Some(prev) = slots.last_mut() {
                prev.2 = Some(body);
            }
        }
        let edge = || if spaced { Doc::Line } else { Doc::Soft };
        let count = slots.len();
        let mut parts = Vec::new();
        for (i, (leading, doc, trailing)) in slots.into_iter().enumerate() {
            if i > 0 {
                parts.push(Doc::Line);
            }
            for body in leading {
                parts.push(text(body));
                parts.push(Doc::Hard);
            }
            parts.push(doc);
            if i + 1 < count {
                parts.push(text(","));
            } else {
                parts.push(Doc::IfBreak(Box::new(text(",")), Box::new(nil())));
            }
            if let Some(body) = trailing {
                parts.push(Doc::Comment(body));
            }
        }
        for body in dangling {
            parts.push(Doc::Hard);
            parts.push(text(body));
        }
        group(cat(vec![
            text(open),
            indent(cat(vec![edge(), cat(parts)])),
            edge(),
            text(close),
        ]))
    }

    /// Whether only blank text precedes `comment` on its line.
    fn own_line(&self, comment: &Comment) -> bool {
        let before = &self.src[..comment.span.start];
        let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
        line.trim().is_empty()
    }

    fn comment_text(&self, comment: &Comment) -> String {
        comment.text(self.src).trim_end().to_string()
    }

    /// Whether a comment not yet printed starts in `lo..hi`.
    fn has_comment(&self, lo: usize, hi: usize) -> bool {
        let used = self.used.borrow();
        self.comments
            .iter()
            .enumerate()
            .any(|(i, c)| !used[i] && c.span.start >= lo && c.span.start < hi)
    }

    /// Take the unprinted comments that start in `lo..hi` and satisfy
    /// `want`, marking them printed.
    fn take(&self, lo: usize, hi: usize, want: impl Fn(&Comment) -> bool) -> Vec<&Comment> {
        let mut used = self.used.borrow_mut();
        let mut out = Vec::new();
        for (i, c) in self.comments.iter().enumerate() {
            if !used[i] && c.span.start >= lo && c.span.start < hi && want(c) {
                used[i] = true;
                out.push(c);
            }
        }
        out
    }

    /// The end of the last token that starts before `pos`, ignoring line
    /// breaks (the lexer puts a `Newline` after a trailing comment).
    fn prev_token_end(&self, pos: usize) -> usize {
        let at = self.tokens.partition_point(|t| t.span.start < pos);
        self.tokens[..at]
            .iter()
            .rev()
            .find(|t| t.kind != TokenKind::Newline)
            .map_or(0, |t| t.span.end)
    }

    /// The start of the first token at or after `pos` that is not a line
    /// break or a comma, or the end of the text.
    fn next_token_start(&self, pos: usize) -> usize {
        let at = self.tokens.partition_point(|t| t.span.start < pos);
        self.tokens[at..]
            .iter()
            .find(|t| !matches!(t.kind, TokenKind::Newline | TokenKind::Punct(Punct::Comma)))
            .map_or(self.src.len(), |t| t.span.start)
    }

    /// The range around `entries` in which comments belong to them: from
    /// the token before the first to the token after the last.
    fn bounds(&self, entries: &[(Span, Doc)], lo: usize, hi: usize) -> (usize, usize) {
        match (entries.first(), entries.last()) {
            (Some(first), Some(last)) => (
                self.prev_token_end(first.0.start),
                self.next_token_start(last.0.end),
            ),
            _ => (lo, hi),
        }
    }

    /// Entries one per line, with one blank line where the source has at
    /// least one between two entries, and the comments of `lo..hi` placed
    /// among them. With `leading_break` the result starts with a line break
    /// (after a trailing comment of the opening brace, if there is one).
    /// With no entry and no own-line comment, only that trailing comment.
    fn stack(&self, entries: Vec<(Span, Doc)>, lo: usize, hi: usize, leading_break: bool) -> Doc {
        let mut pieces: Vec<(Span, Doc)> = Vec::new();
        let mut open_trailing: Option<String> = None;
        let mut cursor = lo;
        let mut gaps: Vec<(usize, Option<(Span, Doc)>)> = Vec::new();
        for (span, doc) in entries {
            gaps.push((span.start, Some((span, doc))));
        }
        gaps.push((hi, None));
        for (stop, entry) in gaps {
            for c in self.take(cursor, stop, |_| true) {
                let text_doc = self.comment_text(c);
                if !self.own_line(c) {
                    match pieces.last_mut() {
                        Some(last) => {
                            let doc = std::mem::replace(&mut last.1, nil());
                            last.1 = cat(vec![doc, Doc::Comment(text_doc)]);
                        }
                        None => open_trailing = Some(text_doc),
                    }
                } else {
                    pieces.push((c.span, text(text_doc)));
                }
            }
            if let Some((span, doc)) = entry {
                cursor = span.end;
                pieces.push((span, doc));
            }
        }
        if pieces.is_empty() {
            return open_trailing.map_or_else(nil, Doc::Comment);
        }
        let mut parts = Vec::new();
        if leading_break {
            if let Some(comment) = open_trailing {
                parts.push(Doc::Comment(comment));
            }
            parts.push(Doc::Hard);
        }
        let mut prev_end = None;
        for (span, doc) in pieces {
            if let Some(end) = prev_end {
                parts.push(Doc::Hard);
                if self.blank_between(end, span.start) {
                    parts.push(Doc::Hard);
                }
            }
            parts.push(doc);
            prev_end = Some(span.end);
        }
        cat(parts)
    }

    fn blank_between(&self, end: usize, start: usize) -> bool {
        self.src
            .get(end..start)
            .is_some_and(|gap| gap.matches('\n').count() >= 2)
    }

    // ----- items -----

    fn item(&self, item: &Item) -> Doc {
        let mut parts = Vec::new();
        for attribute in &item.attributes {
            parts.push(self.attribute(attribute));
            parts.push(Doc::Hard);
        }
        match item.visibility {
            Visibility::Private => {}
            Visibility::Package => parts.push(text("pub(pkg) ")),
            Visibility::Public => parts.push(text("pub ")),
        }
        parts.push(match &item.kind {
            // `format_module` refuses a tree with an error node before
            // printing (ADR 0066), so this prints no text, never a guess.
            ItemKind::Error => text(""),
            ItemKind::Fn(decl) => self.fn_decl(decl),
            ItemKind::Use(decl) => {
                let path: Vec<&str> = decl.path.iter().map(|i| i.name.as_str()).collect();
                match &decl.names {
                    None => text(format!("use {}", path.join("."))),
                    Some(names) => {
                        let names = names.iter().map(|n| (n.span, text(&n.name))).collect();
                        self.list(&format!("use {}.{{", path.join(".")), "}", names, false)
                    }
                }
            }
            ItemKind::Const(decl) => cat(vec![
                text(format!("const {}: ", decl.name.name)),
                self.ty(&decl.ty),
                text(" = "),
                self.expr(&decl.value),
            ]),
            ItemKind::Test(decl) => cat(vec![
                text("test "),
                self.expr(&decl.name),
                text(" "),
                self.block(&decl.body, true),
            ]),
            ItemKind::Struct(decl) => {
                let mut parts = vec![
                    text(use_once_prefix(decl.use_once)),
                    text(if decl.cap { "cap struct " } else { "struct " }),
                    text(&decl.name.name),
                    self.generics(&decl.generics),
                ];
                match &decl.fields {
                    Fields::Named(fields) => {
                        parts.push(text(" "));
                        parts.push(self.named_fields(fields));
                    }
                    Fields::Positional(fields) => parts.push(self.positional_fields(fields)),
                    Fields::Unit => {}
                }
                cat(parts)
            }
            ItemKind::Enum(decl) => {
                let mut parts = vec![
                    text(use_once_prefix(decl.use_once)),
                    text(if decl.cap { "cap enum " } else { "enum " }),
                    text(&decl.name.name),
                    self.generics(&decl.generics),
                ];
                if decl.variants.is_empty() {
                    parts.push(text(" {}"));
                } else {
                    let variants: Vec<(Span, Doc)> = decl
                        .variants
                        .iter()
                        .map(|v| {
                            let mut doc = vec![text(&v.name.name)];
                            match &v.fields {
                                Fields::Named(fields) => {
                                    doc.push(text(" "));
                                    doc.push(self.named_fields(fields));
                                }
                                Fields::Positional(fields) => {
                                    doc.push(self.positional_fields(fields))
                                }
                                Fields::Unit => {}
                            }
                            doc.push(text(","));
                            (v.span, cat(doc))
                        })
                        .collect();
                    let (lo, hi) = self.bounds(&variants, 0, 0);
                    parts.push(text(" {"));
                    parts.push(indent(self.stack(variants, lo, hi, true)));
                    parts.push(Doc::Hard);
                    parts.push(text("}"));
                }
                cat(parts)
            }
            ItemKind::Impl(decl) => {
                let mut parts = vec![text("impl"), self.generics(&decl.generics), text(" ")];
                if let Some(trait_ref) = &decl.trait_ref {
                    parts.push(self.ty(trait_ref));
                    parts.push(text(" for "));
                }
                parts.push(self.ty(&decl.target));
                parts.push(text(" "));
                parts.push(self.methods(&decl.methods, &decl.lengths));
                cat(parts)
            }
            ItemKind::Trait(decl) => cat(vec![
                text(format!("trait {}", decl.name.name)),
                self.generics(&decl.generics),
                text(" "),
                self.methods(&decl.methods, &decl.lengths),
            ]),
        });
        cat(parts)
    }

    fn methods(&self, methods: &[Item], lengths: &[AssocLength]) -> Doc {
        if methods.is_empty() && lengths.is_empty() {
            return text("{}");
        }
        let mut entries: Vec<(Span, Doc)> =
            methods.iter().map(|m| (m.span, self.item(m))).collect();
        for length in lengths {
            let doc = match &length.value {
                None => text(format!("const {}: Int", length.name.name)),
                Some(value) => cat(vec![
                    text(format!("const {} = ", length.name.name)),
                    self.ty(value),
                ]),
            };
            entries.push((length.span, doc));
        }
        entries.sort_by_key(|(span, _)| span.start);
        let (lo, hi) = self.bounds(&entries, 0, 0);
        cat(vec![
            text("{"),
            indent(self.stack(entries, lo, hi, true)),
            Doc::Hard,
            text("}"),
        ])
    }

    fn attribute(&self, attribute: &Attribute) -> Doc {
        let mut parts = vec![text(format!("#[{}", attribute.name.name))];
        if !attribute.args.is_empty() {
            parts.push(self.args(&attribute.args));
        }
        parts.push(text("]"));
        cat(parts)
    }

    fn generics(&self, generics: &[GenericParam]) -> Doc {
        if generics.is_empty() {
            return nil();
        }
        let params: Vec<Doc> = generics
            .iter()
            .map(|g| {
                let mut parts = vec![];
                if g.is_const {
                    parts.push(text("const "));
                }
                parts.push(text(&g.name.name));
                if g.is_const {
                    parts.push(text(": Int"));
                }
                for (i, bound) in g.bounds.iter().enumerate() {
                    parts.push(text(if i == 0 { ": " } else { " + " }));
                    parts.push(self.ty(bound));
                }
                cat(parts)
            })
            .collect();
        cat(vec![text("<"), join(params, || text(", ")), text(">")])
    }

    fn named_fields(&self, fields: &[Field]) -> Doc {
        if fields.is_empty() {
            return text("{}");
        }
        let fields = fields.iter().map(|f| (f.span, self.field(f))).collect();
        self.list("{", "}", fields, true)
    }

    fn positional_fields(&self, fields: &[Field]) -> Doc {
        let fields = fields.iter().map(|f| (f.span, self.field(f))).collect();
        self.list("(", ")", fields, false)
    }

    fn field(&self, field: &Field) -> Doc {
        let mut parts = Vec::new();
        if field.public {
            parts.push(text("pub "));
        }
        if let Some(name) = &field.name {
            parts.push(text(format!("{}: ", name.name)));
        }
        parts.push(self.ty(&field.ty));
        cat(parts)
    }

    fn fn_decl(&self, decl: &FnDecl) -> Doc {
        let mut items = Vec::new();
        if let Some(receiver) = &decl.receiver {
            items.push((
                receiver.span,
                text(if receiver.consuming {
                    "own self"
                } else if receiver.mutable {
                    "var self"
                } else {
                    "self"
                }),
            ));
        }
        for param in &decl.params {
            items.push((
                param.span,
                cat(vec![
                    text(format!(
                        "{}{}: ",
                        if param.by_ref { "ref " } else { "" },
                        param.name.name
                    )),
                    self.ty(&param.ty),
                ]),
            ));
        }
        let mut parts = vec![
            text(format!("fn {}", decl.name.name)),
            self.generics(&decl.generics),
            self.list("(", ")", items, false),
        ];
        if let Some(ret) = &decl.return_type {
            parts.push(text(" -> "));
            parts.push(self.ty(ret));
        }
        let mut clauses: Vec<(usize, Doc)> = Vec::new();
        for r in &decl.requires {
            clauses.push((
                r.span.start,
                cat(vec![text("requires "), self.expr(&r.cond)]),
            ));
        }
        for e in &decl.ensures {
            clauses.push((
                e.span.start,
                cat(vec![
                    text(format!("ensures |{}| ", e.binding.name)),
                    self.expr(&e.cond),
                ]),
            ));
        }
        clauses.sort_by_key(|(start, _)| *start);
        let has_clauses = !clauses.is_empty();
        for (_, clause) in clauses {
            parts.push(indent(cat(vec![Doc::Hard, clause])));
        }
        if let Some(body) = &decl.body {
            parts.push(if has_clauses { Doc::Hard } else { text(" ") });
            parts.push(self.block(body, true));
        }
        cat(parts)
    }

    // ----- types -----

    fn ty(&self, ty: &Type) -> Doc {
        match &ty.kind {
            TypeKind::Unit => text("()"),
            TypeKind::Length(digits) => text(digits.clone()),
            TypeKind::LengthExpr { op, lhs, rhs } => {
                let own = length_precedence(*op);
                let side = |ty: &Type, tighter: bool| {
                    let doc = self.ty(ty);
                    match &ty.kind {
                        TypeKind::LengthExpr { op, .. }
                            if length_precedence(*op) < own
                                || (tighter && length_precedence(*op) == own) =>
                        {
                            cat(vec![text("("), doc, text(")")])
                        }
                        _ => doc,
                    }
                };
                cat(vec![
                    side(lhs, false),
                    text(format!(" {} ", op.text())),
                    side(rhs, true),
                ])
            }
            TypeKind::Path { segments, args } => {
                let path: Vec<&str> = segments.iter().map(|s| s.name.as_str()).collect();
                let mut parts = vec![text(path.join("."))];
                if !args.is_empty() {
                    parts.push(text("<"));
                    parts.push(join(args.iter().map(|a| self.ty(a)).collect(), || {
                        text(", ")
                    }));
                    parts.push(text(">"));
                }
                cat(parts)
            }
            TypeKind::Fn {
                cap,
                params,
                return_type,
            } => {
                let mut parts = vec![text(if *cap { "cap fn(" } else { "fn(" })];
                parts.push(join(params.iter().map(|p| self.ty(p)).collect(), || {
                    text(", ")
                }));
                parts.push(text(")"));
                if let Some(ret) = return_type {
                    parts.push(text(" -> "));
                    parts.push(self.ty(ret));
                }
                cat(parts)
            }
        }
    }

    // ----- statements -----

    fn block(&self, block: &Block, always_broken: bool) -> Doc {
        let (lo, hi) = (block.span.start + 1, block.span.end - 1);
        let commented = self.has_comment(lo, hi);
        if block.stmts.is_empty() && !commented {
            return text("{}");
        }
        if !always_broken && block.stmts.len() == 1 && !commented {
            return group(cat(vec![
                text("{"),
                indent(cat(vec![Doc::Line, self.stmt(&block.stmts[0])])),
                Doc::Line,
                text("}"),
            ]));
        }
        let entries = block.stmts.iter().map(|s| (s.span, self.stmt(s))).collect();
        cat(vec![
            text("{"),
            indent(self.stack(entries, lo, hi, true)),
            Doc::Hard,
            text("}"),
        ])
    }

    fn stmt(&self, stmt: &Stmt) -> Doc {
        match &stmt.kind {
            StmtKind::Let {
                mutable,
                name,
                ty,
                value,
            } => {
                let mut parts = vec![
                    text(if *mutable { "var " } else { "let " }),
                    text(&name.name),
                ];
                if let Some(ty) = ty {
                    parts.push(text(": "));
                    parts.push(self.ty(ty));
                }
                parts.push(text(" = "));
                parts.push(self.expr(value));
                cat(parts)
            }
            StmtKind::Assign { target, value } => {
                cat(vec![self.expr(target), text(" = "), self.expr(value)])
            }
            StmtKind::Return(None) => text("return"),
            StmtKind::Return(Some(value)) => cat(vec![text("return "), self.expr(value)]),
            StmtKind::Break => text("break"),
            StmtKind::Continue => text("continue"),
            StmtKind::For {
                binding,
                iter,
                body,
            } => cat(vec![
                text(format!("for {} in ", binding.name)),
                self.expr(iter),
                text(" "),
                self.block(body, true),
            ]),
            StmtKind::While { cond, body } => cat(vec![
                text("while "),
                self.expr(cond),
                text(" "),
                self.block(body, true),
            ]),
            StmtKind::Expr(expr) => self.expr(expr),
            // `format_module` refuses a tree with an error node (ADR 0066).
            StmtKind::Error { .. } => text(""),
        }
    }

    // ----- expressions -----

    /// Whether the source wrote `expr` inside parentheses. The parser keeps
    /// the inner node and widens its span over the parentheses.
    fn parenthesized(&self, expr: &Expr) -> bool {
        let start = expr.span.start;
        match &expr.kind {
            ExprKind::Binary { lhs, rhs, .. } => {
                start < lhs.span.start || expr.span.end > rhs.span.end
            }
            ExprKind::Range {
                start: lhs,
                end: rhs,
            } => start < lhs.span.start || expr.span.end > rhs.span.end,
            ExprKind::Call { callee, .. } => start < callee.span.start,
            ExprKind::Field { base, .. } => start < base.span.start,
            ExprKind::Try(inner) => start < inner.span.start,
            ExprKind::Unit => {
                let inner: String = self.src[expr.span.start..expr.span.end]
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                inner != "()"
            }
            _ => self.src.as_bytes().get(start) == Some(&b'('),
        }
    }

    /// A literal's source text, without any parentheses around it.
    fn literal(&self, expr: &Expr) -> &str {
        let mut raw = self.src[expr.span.start..expr.span.end].trim();
        while raw.starts_with('(') && raw.ends_with(')') {
            raw = raw[1..raw.len() - 1].trim();
        }
        raw
    }

    fn expr(&self, expr: &Expr) -> Doc {
        let doc = self.expr_inner(expr);
        if self.parenthesized(expr) {
            cat(vec![text("("), doc, text(")")])
        } else {
            doc
        }
    }

    fn expr_inner(&self, expr: &Expr) -> Doc {
        match &expr.kind {
            ExprKind::Int(digits) => text(digits),
            ExprKind::Float(digits) => text(digits),
            ExprKind::Str(_) | ExprKind::SinkStr { .. } => text(self.literal(expr)),
            ExprKind::Bool(value) => text(if *value { "true" } else { "false" }),
            ExprKind::Unit => text("()"),
            // `format_module` refuses a tree with an error node (ADR 0066).
            ExprKind::Error => text(""),
            ExprKind::Name(name) => text(&name.name),
            ExprKind::SelfValue => text("self"),
            ExprKind::Field { base, name } => {
                cat(vec![self.expr(base), text("."), text(&name.name)])
            }
            ExprKind::Call { callee, args } => cat(vec![self.expr(callee), self.args(args)]),
            ExprKind::Unary { op, operand } => cat(vec![text(op.text()), self.expr(operand)]),
            ExprKind::Binary { op, .. } => self.binary(expr, *op),
            ExprKind::Try(inner) => cat(vec![self.expr(inner), text("?")]),
            ExprKind::Range { start, end } => {
                cat(vec![self.expr(start), text(".."), self.expr(end)])
            }
            ExprKind::List(items) => self.list(
                "[",
                "]",
                items.iter().map(|e| (e.span, self.expr(e))).collect(),
                false,
            ),
            ExprKind::Closure { params, body } => {
                let mut parts = Vec::new();
                if params.is_empty() {
                    parts.push(text("||"));
                } else {
                    let params = params
                        .iter()
                        .map(|p| match &p.ty {
                            Some(ty) => cat(vec![text(format!("{}: ", p.name.name)), self.ty(ty)]),
                            None => text(&p.name.name),
                        })
                        .collect();
                    parts.push(text("|"));
                    parts.push(join(params, || text(", ")));
                    parts.push(text("|"));
                }
                parts.push(text(" "));
                parts.push(self.expr(body));
                cat(parts)
            }
            ExprKind::If { .. } => group(self.if_chain(expr)),
            ExprKind::Block(block) => self.block(block, false),
            ExprKind::Scope {
                handle,
                body,
                sched,
            } => {
                let mut parts = vec![text("scope")];
                if let Some(sched) = sched {
                    parts.push(text("("));
                    parts.push(self.expr(sched));
                    parts.push(text(")"));
                }
                parts.push(text(format!(" |{}| ", handle.name)));
                parts.push(self.block(body, true));
                cat(parts)
            }
            ExprKind::Match { scrutinee, arms } => {
                let head = cat(vec![text("match "), self.expr(scrutinee), text(" {")]);
                if arms.is_empty() {
                    return cat(vec![head, text("}")]);
                }
                let arms: Vec<(Span, Doc)> = arms.iter().map(|a| (a.span, self.arm(a))).collect();
                let (lo, hi) = self.bounds(&arms, 0, 0);
                cat(vec![
                    head,
                    indent(self.stack(arms, lo, hi, true)),
                    Doc::Hard,
                    text("}"),
                ])
            }
        }
    }

    /// An `if` with its `else` branches. All its blocks are flat or all are
    /// broken, so the branches never differ in layout.
    fn if_chain(&self, expr: &Expr) -> Doc {
        let ExprKind::If {
            cond,
            then_block,
            else_branch,
        } = &expr.kind
        else {
            return self.expr(expr);
        };
        let mut parts = vec![
            text("if "),
            self.expr(cond),
            text(" "),
            self.block_parts(then_block),
        ];
        if let Some(other) = else_branch {
            parts.push(text(" else "));
            match &other.kind {
                ExprKind::If { .. } if !self.parenthesized(other) => {
                    parts.push(self.if_chain(other))
                }
                ExprKind::Block(block) if !self.parenthesized(other) => {
                    parts.push(self.block_parts(block));
                }
                _ => parts.push(self.expr(other)),
            }
        }
        cat(parts)
    }

    /// A block whose layout the enclosing group decides.
    fn block_parts(&self, block: &Block) -> Doc {
        let (lo, hi) = (block.span.start + 1, block.span.end - 1);
        let commented = self.has_comment(lo, hi);
        if block.stmts.is_empty() && !commented {
            return text("{}");
        }
        let body = if block.stmts.len() == 1 && !commented {
            cat(vec![Doc::Line, self.stmt(&block.stmts[0])])
        } else {
            let entries = block.stmts.iter().map(|s| (s.span, self.stmt(s))).collect();
            self.stack(entries, lo, hi, true)
        };
        cat(vec![text("{"), indent(body), Doc::Line, text("}")])
    }

    /// A chain of one left-associative operator prints as one group, so it
    /// breaks after every operator or none.
    fn binary(&self, expr: &Expr, op: BinaryOp) -> Doc {
        let mut operands: Vec<&Expr> = Vec::new();
        let mut current = expr;
        loop {
            match &current.kind {
                ExprKind::Binary {
                    op: inner,
                    lhs,
                    rhs,
                } if *inner == op
                    && chains(op)
                    && (std::ptr::eq(current, expr) || !self.parenthesized(current)) =>
                {
                    operands.push(rhs);
                    current = lhs;
                }
                ExprKind::Binary {
                    op: inner,
                    lhs,
                    rhs,
                } if std::ptr::eq(current, expr) => {
                    debug_assert_eq!(*inner, op);
                    operands.push(rhs);
                    current = lhs;
                }
                _ => {
                    operands.push(current);
                    break;
                }
            }
        }
        operands.reverse();
        let mut rest = Vec::new();
        for operand in &operands[1..] {
            rest.push(text(format!(" {}", op.text())));
            rest.push(Doc::Line);
            rest.push(self.expr(operand));
        }
        group(cat(vec![self.expr(operands[0]), indent(cat(rest))]))
    }

    fn args(&self, args: &[Arg]) -> Doc {
        let docs: Vec<(Span, Doc)> = args
            .iter()
            .map(|a| match &a.label {
                Some(label) => (
                    Span {
                        start: label.span.start,
                        end: a.value.span.end,
                    },
                    cat(vec![text(format!("{}: ", label.name)), self.expr(&a.value)]),
                ),
                None => (a.value.span, self.expr(&a.value)),
            })
            .collect();
        // A closure with a block body as the last argument hugs the call:
        // `f(a, |x| {` ... `})`.
        if let Some(last) = args.last() {
            let hugs = matches!(
                &last.value.kind,
                ExprKind::Closure { body, .. }
                    if matches!(body.kind, ExprKind::Block(_)) && !self.parenthesized(body)
            ) && !self.parenthesized(&last.value);
            if hugs {
                let mut parts = vec![text("(")];
                parts.push(join(docs.into_iter().map(|(_, d)| d).collect(), || {
                    text(", ")
                }));
                parts.push(text(")"));
                return cat(parts);
            }
        }
        self.list("(", ")", docs, false)
    }

    fn arm(&self, arm: &MatchArm) -> Doc {
        let mut parts = vec![self.pattern(&arm.pattern)];
        if let Some(guard) = &arm.guard {
            parts.push(text(" if "));
            parts.push(self.expr(guard));
        }
        parts.push(text(" => "));
        parts.push(self.expr(&arm.body));
        cat(parts)
    }

    fn pattern(&self, pattern: &Pattern) -> Doc {
        match &pattern.kind {
            PatternKind::Wildcard => text("_"),
            PatternKind::Literal(expr) => self.expr(expr),
            PatternKind::Binding(name) => text(&name.name),
            PatternKind::Constructor { path, args } => {
                let names: Vec<&str> = path.iter().map(|i| i.name.as_str()).collect();
                let path = text(names.join("."));
                let written = self.src[pattern.span.start..pattern.span.end].ends_with(')');
                if args.is_empty() && !written {
                    return path;
                }
                let docs = args
                    .iter()
                    .map(|a| match &a.label {
                        Some(label) => cat(vec![
                            text(format!("{}: ", label.name)),
                            self.pattern(&a.pattern),
                        ]),
                        None => self.pattern(&a.pattern),
                    })
                    .collect();
                cat(vec![path, delimited("(", ")", docs)])
            }
        }
    }
}

/// How tightly a length operator binds: `* / %` over `+ -`.
fn length_precedence(op: BinaryOp) -> u8 {
    match op {
        BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => 2,
        _ => 1,
    }
}

/// The text that starts a declaration with a use-once marker (ADR 0082).
fn use_once_prefix(marker: Option<crate::ast::UseOnce>) -> &'static str {
    match marker {
        Some(crate::ast::UseOnce::Affine) => "affine ",
        Some(crate::ast::UseOnce::Linear) => "linear ",
        None => "",
    }
}
