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
//! Input with a comment is refused for now: the comment rules are a later
//! step, and a formatter that dropped a comment would lose text.

use crate::ast::{
    Arg, Attribute, BinaryOp, Block, Expr, ExprKind, Field, Fields, FnDecl, GenericParam, Item,
    ItemKind, MatchArm, Module, Pattern, PatternKind, Stmt, StmtKind, Type, TypeKind, Visibility,
};
use crate::{lex_with_comments, module_to_tree, parse_module, Diagnostic, Span};

/// The maximum line width, in columns.
const WIDTH: usize = 100;
/// One level of indentation, in columns.
const INDENT: usize = 4;

/// Why a source text was not formatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The text does not parse. The formatter never guesses at it.
    Syntax(Diagnostic),
    /// The text has a comment, which the formatter does not place yet.
    /// `span` covers the first one.
    Comment { span: Span },
    /// The formatted text parsed to a different tree. This is a bug in the
    /// formatter; the output is withheld.
    ChangedTree,
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Syntax(diagnostic) => write!(f, "{diagnostic}"),
            Self::Comment { span } => write!(
                f,
                "cannot format a file with comments yet (first comment at byte {})",
                span.start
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
    if let Ok((_, comments)) = lex_with_comments(src) {
        if let Some(first) = comments.first() {
            return Err(FormatError::Comment { span: first.span });
        }
    }
    let out = Printer { src }.module(&module);
    match parse_module(&out) {
        Ok(again) if tree_without_spans(&again) == tree_without_spans(&module) => Ok(out),
        _ => Err(FormatError::ChangedTree),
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
        }
    }
}

// ----- the syntax tree to a document -----

struct Printer<'a> {
    src: &'a str,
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
        if module.items.is_empty() {
            return String::new();
        }
        let items = module
            .items
            .iter()
            .map(|i| (i.span, self.item(i)))
            .collect();
        let mut out = render(&self.stack(items));
        out.push('\n');
        out
    }

    /// Entries one per line, with one blank line where the source has at
    /// least one between two entries.
    fn stack(&self, entries: Vec<(Span, Doc)>) -> Doc {
        let mut parts = Vec::new();
        let mut prev_end = None;
        for (span, doc) in entries {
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
            ItemKind::Fn(decl) => self.fn_decl(decl),
            ItemKind::Use(decl) => {
                let path: Vec<&str> = decl.path.iter().map(|i| i.name.as_str()).collect();
                match &decl.names {
                    None => text(format!("use {}", path.join("."))),
                    Some(names) => {
                        let names = names.iter().map(|n| text(&n.name)).collect();
                        delimited(&format!("use {}.{{", path.join(".")), "}", names)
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
                    text(if decl.cap { "cap enum " } else { "enum " }),
                    text(&decl.name.name),
                    self.generics(&decl.generics),
                ];
                if decl.variants.is_empty() {
                    parts.push(text(" {}"));
                } else {
                    let variants = decl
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
                    parts.push(text(" {"));
                    parts.push(indent(cat(vec![Doc::Hard, self.stack(variants)])));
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
                parts.push(self.methods(&decl.methods));
                cat(parts)
            }
            ItemKind::Trait(decl) => cat(vec![
                text(format!("trait {}", decl.name.name)),
                self.generics(&decl.generics),
                text(" "),
                self.methods(&decl.methods),
            ]),
        });
        cat(parts)
    }

    fn methods(&self, methods: &[Item]) -> Doc {
        if methods.is_empty() {
            return text("{}");
        }
        let entries = methods.iter().map(|m| (m.span, self.item(m))).collect();
        cat(vec![
            text("{"),
            indent(cat(vec![Doc::Hard, self.stack(entries)])),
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
                let mut parts = vec![text(&g.name.name)];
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
        let fields = fields.iter().map(|f| self.field(f)).collect();
        group(cat(vec![
            text("{"),
            indent(cat(vec![
                Doc::Line,
                join(fields, || cat(vec![text(","), Doc::Line])),
            ])),
            Doc::IfBreak(Box::new(text(",")), Box::new(nil())),
            Doc::Line,
            text("}"),
        ]))
    }

    fn positional_fields(&self, fields: &[Field]) -> Doc {
        delimited("(", ")", fields.iter().map(|f| self.field(f)).collect())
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
            items.push(text(if receiver.mutable { "var self" } else { "self" }));
        }
        for param in &decl.params {
            items.push(cat(vec![
                text(format!("{}: ", param.name.name)),
                self.ty(&param.ty),
            ]));
        }
        let mut parts = vec![
            text(format!("fn {}", decl.name.name)),
            self.generics(&decl.generics),
            delimited("(", ")", items),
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
        if block.stmts.is_empty() {
            return text("{}");
        }
        if !always_broken && block.stmts.len() == 1 {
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
            indent(cat(vec![Doc::Hard, self.stack(entries)])),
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
            ExprKind::List(items) => {
                delimited("[", "]", items.iter().map(|e| self.expr(e)).collect())
            }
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
            ExprKind::Scope { handle, body } => cat(vec![
                text(format!("scope |{}| ", handle.name)),
                self.block(body, true),
            ]),
            ExprKind::Match { scrutinee, arms } => {
                let head = cat(vec![text("match "), self.expr(scrutinee), text(" {")]);
                if arms.is_empty() {
                    return cat(vec![head, text("}")]);
                }
                let arms = arms.iter().map(|a| (a.span, self.arm(a))).collect();
                cat(vec![
                    head,
                    indent(cat(vec![Doc::Hard, self.stack(arms)])),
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
        if block.stmts.is_empty() {
            return text("{}");
        }
        let entries = block.stmts.iter().map(|s| (s.span, self.stmt(s))).collect();
        let body = if block.stmts.len() == 1 {
            self.stmt(&block.stmts[0])
        } else {
            self.stack(entries)
        };
        let sep = if block.stmts.len() == 1 {
            Doc::Line
        } else {
            Doc::Hard
        };
        cat(vec![
            text("{"),
            indent(cat(vec![sep, body])),
            Doc::Line,
            text("}"),
        ])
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
        let docs: Vec<Doc> = args
            .iter()
            .map(|a| match &a.label {
                Some(label) => cat(vec![text(format!("{}: ", label.name)), self.expr(&a.value)]),
                None => self.expr(&a.value),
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
                parts.push(join(docs, || text(", ")));
                parts.push(text(")"));
                return cat(parts);
            }
        }
        delimited("(", ")", docs)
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
