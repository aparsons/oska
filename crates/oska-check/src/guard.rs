// SPDX-License-Identifier: Apache-2.0
//! The **weakening guard** (ADR 0078): what made a program less checked
//! between a base and the tree, without widening its authority. It is
//! syntactic and pure: it reads the two sets of sources and nothing else.
//!
//! It finds tests that were removed or renamed, tests that lost
//! assertions, and tests newly marked `#[integration]`. A test is matched by its name in the same file, else by its
//! name in another file (it moved, and still runs), else by an identical
//! body under another name (renamed). An assertion is a call of an
//! asserting method of `t` written in the test's own body, so one moved
//! into a helper counts as lost.
//!
//! It also finds (#1316):
//!
//! - a `requires` or `ensures` condition of the base that the function no
//!   longer has: deleted or rewritten, replaced by `true`, or given another
//!   disjunct. A condition is split at its `&&`s, so adding a conjunct or
//!   splitting a clause in two is no weakening. A function is matched like
//!   a test: by name, else by identical contracts under another name.
//! - fewer clauses in the whole tree than the base had.
//! - an audit site of a kind of `AuditKind` that the item of this name in
//!   this module did not have: a call of an audited method
//!   (`assume_trusted`, `expose`, `lower`, a store opened by mode), a
//!   `scope(sched)`, or a `scope` with no `Sched` that spawns. They are
//!   found by name, since the guard does not type-check the base: a
//!   spawning `scope` counts whether or not its tasks hold a capability.
//!   Outside a test, a site in an item that was edited counts as new,
//!   since what it trusts or exposes may differ.
//! - an `[approved]` entry that is new or gained a kind.
//!
//! Text is compared as tokens, so layout and comments do not matter.

use std::collections::BTreeMap;

use oska_syntax::ast::{BinaryOp, Expr, ExprKind, FnDecl, Item, ItemKind, StrPart};
use oska_syntax::{json_escape, lex, parse_module, Keyword, Punct, Span, Token, TokenKind};

use crate::authority_diff::covers;
use crate::{parse_manifest, MANIFEST_PATH};

/// The methods of a test's `t` that can fail it.
const ASSERTIONS: [&str; 5] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "assert_snapshot",
    "fail",
];

/// The methods whose calls are audit sites, by name.
const AUDITED: [&str; 3] = ["assume_trusted", "expose", "lower"];

/// The store functions whose calls are audit sites. They can be imported
/// and called bare, so any mention but a declaration counts.
const STORE_OPENS: [&str; 2] = ["open_with_mode", "open_retaining_with_mode"];

/// The store modes an audited open can name.
const MODES: [&str; 3] = ["Sealed", "Authenticated", "Plain"];

/// What made the tree less checked than the base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WeakeningKind {
    /// No test of the tree has its name or its body.
    TestRemoved,
    /// The same body is now a test of this other name.
    TestRenamed { new_name: String },
    /// It has fewer assertions than it had.
    AssertionsLost { before: usize, after: usize },
    /// It is newly `#[integration]`, so `oskac test` skips it.
    TestMarkedIntegration,
    /// A condition of the base is gone or was rewritten.
    ContractRemoved { clause: &'static str, text: String },
    /// A condition of the base is gone, and the function now has a `true`
    /// one.
    ContractTrivial { clause: &'static str, text: String },
    /// A condition of the base is now one side of an `||`.
    ContractDisjunct {
        clause: &'static str,
        text: String,
        now: String,
    },
    /// The tree has fewer contract clauses than the base.
    ContractCountLower { before: usize, after: usize },
    /// An item has an audit site that it did not have in the base.
    NewAuditSite {
        call: String,
        before: usize,
        after: usize,
    },
    /// An `[approved]` entry is new, or gained these kinds.
    ApprovedGrown { gained: Vec<String> },
}

/// One entry of the guard's report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Weakening {
    pub kind: WeakeningKind,
    /// The test, function or `[approved]` alias, named as in the base
    /// (empty for the contract count).
    pub name: String,
    /// The file that held it in the base, or, for a new audit site, the
    /// file that holds it now (empty for the contract count).
    pub path: String,
    /// The text before and after that the entry is about, so that an
    /// approval of one change is not an approval of another.
    pub subject: String,
}

impl Weakening {
    /// One element of the `weakening` array.
    pub fn to_json(&self) -> String {
        let (kind, detail) = match &self.kind {
            WeakeningKind::TestRemoved => ("test_removed", String::new()),
            WeakeningKind::TestRenamed { new_name } => (
                "test_renamed",
                format!(",\"new_name\":\"{}\"", json_escape(new_name)),
            ),
            WeakeningKind::AssertionsLost { before, after } => (
                "assertions_lost",
                format!(",\"before\":{before},\"after\":{after}"),
            ),
            WeakeningKind::TestMarkedIntegration => ("test_marked_integration", String::new()),
            WeakeningKind::ContractRemoved { clause, text } => {
                ("contract_removed", contract_detail(clause, text))
            }
            WeakeningKind::ContractTrivial { clause, text } => {
                ("contract_trivial", contract_detail(clause, text))
            }
            WeakeningKind::ContractDisjunct { clause, text, now } => (
                "contract_disjunct",
                format!(
                    "{},\"now\":\"{}\"",
                    contract_detail(clause, text),
                    json_escape(now)
                ),
            ),
            WeakeningKind::ContractCountLower { before, after } => (
                "contract_count_lower",
                format!(",\"before\":{before},\"after\":{after}"),
            ),
            WeakeningKind::NewAuditSite {
                call,
                before,
                after,
            } => (
                "new_audit_site",
                format!(
                    ",\"call\":\"{}\",\"before\":{before},\"after\":{after}",
                    json_escape(call)
                ),
            ),
            WeakeningKind::ApprovedGrown { gained } => (
                "approved_grown",
                format!(",\"gained\":{}", crate::json_strings(gained)),
            ),
        };
        format!(
            "{{\"kind\":\"{kind}\",\"name\":\"{}\",\"path\":\"{}\"{detail}}}",
            json_escape(&self.name),
            json_escape(&self.path)
        )
    }

    /// One line of the human report.
    pub fn to_human(&self) -> String {
        let (path, name) = (&self.path, &self.name);
        match &self.kind {
            WeakeningKind::TestRemoved => format!("{path}: test {name:?} removed"),
            WeakeningKind::TestRenamed { new_name } => {
                format!("{path}: test {name:?} renamed to {new_name:?}")
            }
            WeakeningKind::AssertionsLost { before, after } => {
                format!("{path}: test {name:?} lost assertions: {before} before, {after} now")
            }
            WeakeningKind::TestMarkedIntegration => {
                format!("{path}: test {name:?} marked #[integration]")
            }
            WeakeningKind::ContractRemoved { clause, text } => {
                format!("{path}: `{name}` no longer {clause} `{text}`")
            }
            WeakeningKind::ContractTrivial { clause, text } => {
                format!("{path}: `{name}` {clause} `true` in place of `{text}`")
            }
            WeakeningKind::ContractDisjunct { clause, text, now } => {
                format!("{path}: `{name}` {clause} `{now}`, weaker than `{text}`")
            }
            WeakeningKind::ContractCountLower { before, after } => {
                format!("fewer contract clauses: {before} before, {after} now")
            }
            WeakeningKind::NewAuditSite {
                call,
                before,
                after,
            } => {
                let edited = if after > before { "" } else { ", and changed" };
                format!("{path}: `{name}` calls {call}{edited}: {before} before, {after} now")
            }
            WeakeningKind::ApprovedGrown { gained } => format!(
                "{path}: [approved] `{name}` grew: [{}] added",
                gained.join(", ")
            ),
        }
    }
}

fn contract_detail(clause: &str, text: &str) -> String {
    format!(
        ",\"clause\":\"{clause}\",\"text\":\"{}\"",
        json_escape(text)
    )
}

/// What one file holds that the guard compares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checks {
    tests: Vec<Test>,
    functions: Vec<Function>,
    sites: Vec<Site>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Test {
    path: String,
    name: String,
    /// The body's tokens without line breaks, so layout does not matter.
    body: Vec<TokenKind>,
    assertions: usize,
    integration: bool,
}

/// A function and its contracts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Function {
    path: String,
    name: String,
    /// The number of clauses written.
    clauses: usize,
    /// Each clause split at its `&&`s.
    conditions: Vec<Condition>,
    /// The tokens of the whole function, for the approval's subject.
    body: Vec<TokenKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Condition {
    clause: &'static str,
    /// Comparable tokens, `ensures` binders renamed to one name.
    tokens: Vec<TokenKind>,
    /// The tokens of each side of its `||`s; empty without one.
    disjuncts: Vec<Vec<TokenKind>>,
    /// The source text, one space between words.
    text: String,
}

/// One audit site of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Site {
    path: String,
    name: String,
    call: String,
    /// What tells this site from another of its kind: the tokens of its
    /// item. In a test, those of a `scope_in_order`, whose tasks an edit
    /// can change; else empty.
    at: Vec<TokenKind>,
    /// The tokens of the item, for the approval's subject.
    body: Vec<TokenKind>,
}

/// Reads one file's tokens.
struct Reader<'a> {
    path: &'a str,
    source: &'a str,
    tokens: Vec<Token>,
}

impl Reader<'_> {
    fn tokens_in(&self, span: Span) -> Vec<TokenKind> {
        self.tokens
            .iter()
            .filter(|Token { span: at, kind }| {
                at.start >= span.start && at.end <= span.end && *kind != TokenKind::Newline
            })
            .map(|token| token.kind.clone())
            .collect()
    }

    fn text_in(&self, span: Span) -> String {
        let text = self.source.get(span.start..span.end).unwrap_or_default();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The comparable tokens of a condition: no outer parentheses, and
    /// `binding`, the `ensures` name for the result, under one name.
    fn condition_tokens(&self, expr: &Expr, binding: Option<&str>) -> Vec<TokenKind> {
        let mut tokens = self.tokens_in(expr.span);
        while wrapped(&tokens) {
            tokens = tokens[1..tokens.len() - 1].to_vec();
        }
        let mut after_dot = false;
        for token in &mut tokens {
            if !after_dot && matches!(token, TokenKind::Ident(n) if Some(n.as_str()) == binding) {
                *token = TokenKind::Ident("$result".to_string());
            }
            after_dot = *token == TokenKind::Punct(Punct::Dot);
        }
        tokens
    }

    fn conditions(
        &self,
        clause: &'static str,
        expr: &Expr,
        binding: Option<&str>,
        out: &mut Vec<Condition>,
    ) {
        for part in operands(expr, BinaryOp::And) {
            let sides = operands(part, BinaryOp::Or);
            let disjuncts = if sides.len() > 1 {
                sides
                    .iter()
                    .flat_map(|side| operands(side, BinaryOp::And))
                    .map(|side| self.condition_tokens(side, binding))
                    .collect()
            } else {
                Vec::new()
            };
            out.push(Condition {
                clause,
                tokens: self.condition_tokens(part, binding),
                disjuncts,
                text: self.text_in(part.span),
            });
        }
    }

    fn function(&self, name: &str, f: &FnDecl, item: &Item) -> Function {
        let mut conditions = Vec::new();
        for r in &f.requires {
            self.conditions("requires", &r.cond, None, &mut conditions);
        }
        for e in &f.ensures {
            let binding = Some(e.binding.name.as_str());
            self.conditions("ensures", &e.cond, binding, &mut conditions);
        }
        Function {
            path: self.path.to_string(),
            name: name.to_string(),
            clauses: f.requires.len() + f.ensures.len(),
            conditions,
            body: self.tokens_in(item.span),
        }
    }

    fn sites(&self, name: &str, item: &Item, out: &mut Vec<Site>) {
        let body = self.tokens_in(item.span);
        // Outside a test the whole item tells a site from another: what an
        // edit anywhere in it trusts or exposes can differ.
        let test = matches!(item.kind, ItemKind::Test(_));
        let mut push = |call: String, at: Vec<TokenKind>| {
            let at = if test { at } else { body.clone() };
            out.push(Site {
                path: self.path.to_string(),
                name: name.to_string(),
                call,
                at,
                body: body.clone(),
            });
        };
        for (at, token) in body.iter().enumerate() {
            let before = at.checked_sub(1).and_then(|i| body.get(i));
            let after = body.get(at + 1..).unwrap_or_default();
            match token {
                TokenKind::Ident(method) if STORE_OPENS.contains(&method.as_str()) => {
                    if before == Some(&TokenKind::Keyword(Keyword::Fn)) {
                        continue;
                    }
                    let mode = match after.first() {
                        Some(TokenKind::Punct(Punct::LParen)) => mode_of(after),
                        _ => None,
                    };
                    push(
                        format!("{method}({})", mode.unwrap_or("computed")),
                        Vec::new(),
                    );
                }
                TokenKind::Ident(method)
                    if AUDITED.contains(&method.as_str())
                        && before == Some(&TokenKind::Punct(Punct::Dot)) =>
                {
                    push(method.clone(), Vec::new());
                }
                // `scope` after `.` or `fn` names a method, not a task scope.
                TokenKind::Keyword(Keyword::Scope)
                    if !matches!(
                        before,
                        Some(TokenKind::Punct(Punct::Dot) | TokenKind::Keyword(Keyword::Fn))
                    ) =>
                {
                    if after.first() == Some(&TokenKind::Punct(Punct::LParen)) {
                        push("scope_sched".to_string(), Vec::new());
                        continue;
                    }
                    let scope = &body[at..at + block_end(&body[at..])];
                    if scope
                        .iter()
                        .any(|t| matches!(t, TokenKind::Ident(n) if n == "spawn"))
                    {
                        push("scope_in_order".to_string(), scope.to_vec());
                    }
                }
                _ => {}
            }
        }
    }
}

/// How many of `tokens` run up to the `}` that closes its first `{`.
fn block_end(tokens: &[TokenKind]) -> usize {
    let mut depth = 0u32;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenKind::Punct(Punct::LBrace) => depth += 1,
            TokenKind::Punct(Punct::RBrace) if depth <= 1 => return at + 1,
            TokenKind::Punct(Punct::RBrace) => depth -= 1,
            _ => {}
        }
    }
    tokens.len()
}

/// The store mode named in the argument list `tokens` starts with.
fn mode_of(tokens: &[TokenKind]) -> Option<&'static str> {
    let mut depth = 0u32;
    for token in tokens {
        match token {
            TokenKind::Punct(Punct::LParen) => depth += 1,
            TokenKind::Punct(Punct::RParen) if depth <= 1 => break,
            TokenKind::Punct(Punct::RParen) => depth -= 1,
            TokenKind::Ident(name) if depth == 1 => {
                if let Some(mode) = MODES.iter().find(|m| **m == name) {
                    return Some(mode);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether one pair of parentheses holds all of `tokens`.
fn wrapped(tokens: &[TokenKind]) -> bool {
    let mut depth = 0u32;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenKind::Punct(Punct::LParen) => depth += 1,
            TokenKind::Punct(Punct::RParen) => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            return at > 0 && at + 1 == tokens.len();
        }
    }
    false
}

/// The operands of `expr` joined by `op`, or `expr` alone.
fn operands(expr: &Expr, op: BinaryOp) -> Vec<&Expr> {
    match &expr.kind {
        ExprKind::Binary {
            op: found,
            lhs,
            rhs,
        } if *found == op => {
            let mut out = operands(lhs, op);
            out.extend(operands(rhs, op));
            out
        }
        _ => vec![expr],
    }
}

impl Checks {
    /// What `source`, the text of the file `path`, checks. A file that
    /// does not parse is an error: its checks cannot be known.
    pub fn read(path: &str, source: &str) -> Result<Checks, String> {
        let unreadable = || format!("{path} does not parse");
        let module = parse_module(source).map_err(|_| unreadable())?;
        let tokens = lex(source).map_err(|_| unreadable())?;
        let reader = Reader {
            path,
            source,
            tokens,
        };
        let mut checks = Checks {
            tests: Vec::new(),
            functions: Vec::new(),
            sites: Vec::new(),
        };
        for item in &module.items {
            match &item.kind {
                ItemKind::Fn(f) => {
                    checks
                        .functions
                        .push(reader.function(&f.name.name, f, item));
                    reader.sites(&f.name.name, item, &mut checks.sites);
                }
                ItemKind::Impl(imp) => {
                    let mut owner = reader.text_in(imp.target.span);
                    if let Some(of) = &imp.trait_ref {
                        owner = format!("{} for {owner}", reader.text_in(of.span));
                    }
                    checks.methods(&reader, &owner, &imp.methods);
                }
                ItemKind::Trait(t) => checks.methods(&reader, &t.name.name, &t.methods),
                ItemKind::Test(test) => {
                    let ExprKind::Str(parts) = &test.name.kind else {
                        continue;
                    };
                    let name: String = parts
                        .iter()
                        .filter_map(|part| match part {
                            StrPart::Text { value, .. } => Some(value.as_str()),
                            StrPart::Hole { .. } => None,
                        })
                        .collect();
                    reader.sites(&format!("test {name:?}"), item, &mut checks.sites);
                    let body = reader.tokens_in(test.body.span);
                    let assertions = body.windows(4).filter(|w| is_assertion(w)).count();
                    checks.tests.push(Test {
                        path: path.to_string(),
                        name,
                        body,
                        assertions,
                        integration: item.attributes.iter().any(|a| a.name.name == "integration"),
                    });
                }
                _ => reader.sites("", item, &mut checks.sites),
            }
        }
        Ok(checks)
    }

    fn methods(&mut self, reader: &Reader<'_>, owner: &str, methods: &[Item]) {
        for method in methods {
            if let ItemKind::Fn(f) = &method.kind {
                let name = format!("{owner}.{}", f.name.name);
                self.functions.push(reader.function(&name, f, method));
                reader.sites(&name, method, &mut self.sites);
            }
        }
    }
}

/// Whether the four tokens are `t.<assertion>(`.
fn is_assertion(tokens: &[TokenKind]) -> bool {
    matches!(
        tokens,
        [
            TokenKind::Ident(receiver),
            TokenKind::Punct(Punct::Dot),
            TokenKind::Ident(method),
            TokenKind::Punct(Punct::LParen),
        ] if receiver == "t" && ASSERTIONS.contains(&method.as_str())
    )
}

/// How `head`, the tree, is less checked than `base`: tests, then
/// contracts, then audited calls, each in the order of the files.
pub fn weakening(base: &[Checks], head: &[Checks]) -> Vec<Weakening> {
    let mut found = tests(base, head);
    found.extend(contracts(base, head));
    found.extend(audit_sites(base, head));
    found
}

/// For each of `base`, its counterpart in `head`, by the first of `same`
/// that finds one not yet taken.
fn matched<'a, T>(base: &[&T], head: &[&'a T], same: &[fn(&T, &T) -> bool]) -> Vec<Option<&'a T>> {
    let mut taken = vec![false; head.len()];
    let mut matched: Vec<Option<&T>> = vec![None; base.len()];
    for same in same {
        for (old, slot) in base.iter().zip(&mut matched) {
            if slot.is_some() {
                continue;
            }
            let found = head
                .iter()
                .zip(&mut taken)
                .find(|(new, taken)| !**taken && same(old, new));
            if let Some((new, taken)) = found {
                *taken = true;
                *slot = Some(*new);
            }
        }
    }
    matched
}

fn tests(base: &[Checks], head: &[Checks]) -> Vec<Weakening> {
    let base: Vec<&Test> = base.iter().flat_map(|file| &file.tests).collect();
    let head: Vec<&Test> = head.iter().flat_map(|file| &file.tests).collect();
    let matched = matched(
        &base,
        &head,
        &[
            |a, b| a.path == b.path && a.name == b.name,
            |a, b| a.name == b.name,
            |a, b| a.body == b.body,
        ],
    );
    base.iter()
        .zip(matched)
        .flat_map(|(old, new)| {
            let changed = match new {
                None => Some(WeakeningKind::TestRemoved),
                Some(new) if new.name != old.name => Some(WeakeningKind::TestRenamed {
                    new_name: new.name.clone(),
                }),
                Some(new) if new.assertions < old.assertions => {
                    Some(WeakeningKind::AssertionsLost {
                        before: old.assertions,
                        after: new.assertions,
                    })
                }
                Some(_) => None,
            };
            let skipped = new
                .filter(|new| new.integration && !old.integration)
                .map(|_| WeakeningKind::TestMarkedIntegration);
            let subject = format!("{:?}{:?}", old.body, new.map(|new| &new.body));
            changed
                .into_iter()
                .chain(skipped)
                .map(move |kind| Weakening {
                    kind,
                    name: old.name.clone(),
                    path: old.path.clone(),
                    subject: subject.clone(),
                })
        })
        .collect()
}

/// The conditions of a function as comparable text.
fn written(function: &Function) -> String {
    function
        .conditions
        .iter()
        .map(|c| format!("{}{:?}", c.clause, c.tokens))
        .collect()
}

fn same_conditions(a: &Function, b: &Function) -> bool {
    !a.conditions.is_empty() && written(a) == written(b)
}

fn contracts(base: &[Checks], head: &[Checks]) -> Vec<Weakening> {
    let base: Vec<&Function> = base.iter().flat_map(|file| &file.functions).collect();
    let head: Vec<&Function> = head.iter().flat_map(|file| &file.functions).collect();
    let matched = matched(
        &base,
        &head,
        &[
            |a, b| a.path == b.path && a.name == b.name,
            |a, b| a.name == b.name,
            same_conditions,
        ],
    );
    let mut found = Vec::new();
    // Each function of the base that lost clauses, and what it is now.
    let mut stripped = Vec::new();
    for (old, new) in base.iter().zip(matched) {
        let now = new.map(|new| new.conditions.as_slice()).unwrap_or_default();
        // `None` for a deleted function, so that is not the change that
        // only strips its contracts; the tokens, so no later edit is.
        let after = new.map(|new| (&new.path, written(new), &new.body));
        if new.map_or(0, |new| new.clauses) < old.clauses {
            stripped.push(format!("{:?}{:?}{after:?}", old.path, old.name));
        }
        let subject = format!("{}>{after:?}", written(old));
        for lost in &old.conditions {
            let same_clause = || now.iter().filter(|c| c.clause == lost.clause);
            if same_clause().any(|c| c.tokens == lost.tokens) {
                continue;
            }
            let (clause, text) = (lost.clause, lost.text.clone());
            let kind =
                if let Some(wider) = same_clause().find(|c| c.disjuncts.contains(&lost.tokens)) {
                    WeakeningKind::ContractDisjunct {
                        clause,
                        text,
                        now: wider.text.clone(),
                    }
                } else if same_clause().any(|c| c.tokens == [TokenKind::Keyword(Keyword::True)]) {
                    WeakeningKind::ContractTrivial { clause, text }
                } else {
                    WeakeningKind::ContractRemoved { clause, text }
                };
            found.push(Weakening {
                kind,
                name: old.name.clone(),
                path: old.path.clone(),
                subject: subject.clone(),
            });
        }
    }
    let count = |functions: &[&Function]| functions.iter().map(|f| f.clauses).sum::<usize>();
    let (before, after) = (count(&base), count(&head));
    if after < before {
        let all = |functions: &[&Function]| -> String {
            functions
                .iter()
                .map(|f| format!("{:?}{:?}{}", f.path, f.name, written(f)))
                .collect()
        };
        found.push(Weakening {
            kind: WeakeningKind::ContractCountLower { before, after },
            name: String::new(),
            path: String::new(),
            subject: format!("{}>{}{}", all(&base), all(&head), stripped.concat()),
        });
    }
    found
}

fn audit_sites(base: &[Checks], head: &[Checks]) -> Vec<Weakening> {
    // By module, item and kind.
    let by_item = |files: &[Checks]| {
        let mut items: BTreeMap<(String, String, String), Vec<Site>> = BTreeMap::new();
        for site in files.iter().flat_map(|file| &file.sites) {
            let key = (site.path.clone(), site.name.clone(), site.call.clone());
            items.entry(key).or_default().push(site.clone());
        }
        items
    };
    let old = by_item(base);
    by_item(head)
        .into_iter()
        .filter_map(|(key, now)| {
            let mut left: Vec<&Site> = old.get(&key).into_iter().flatten().collect();
            let before = left.len();
            let new = now.iter().any(|site| {
                let found = left.iter().position(|old| old.at == site.at);
                found.map(|i| left.swap_remove(i)).is_none()
            });
            let after = now.len();
            let (path, name, call) = key;
            new.then(|| Weakening {
                kind: WeakeningKind::NewAuditSite {
                    call,
                    before,
                    after,
                },
                name,
                path,
                subject: now.iter().map(|c| format!("{:?}", c.body)).collect(),
            })
        })
        .collect()
}

/// How `[approved]` of the manifest `head` grew past that of `base`, the
/// base's manifest if it had one.
pub fn approved_growth(base: Option<&str>, head: &str) -> Result<Vec<Weakening>, String> {
    let read = |text: &str, which: &str| {
        parse_manifest(MANIFEST_PATH, text)
            .map_err(|_| format!("{which} {MANIFEST_PATH} is not valid"))
    };
    let old = match base {
        Some(text) => read(text, "in the base, the")?.approved,
        None => Vec::new(),
    };
    let new = read(head, "the")?.approved;
    Ok(new
        .iter()
        .filter_map(|entry| {
            let before = old.iter().find(|o| o.alias == entry.alias);
            let kinds = before.map(|o| o.kinds.as_slice()).unwrap_or_default();
            let gained: Vec<String> = entry
                .kinds
                .iter()
                .filter(|kind| !kinds.iter().any(|k| covers(k, kind)))
                .cloned()
                .collect();
            (before.is_none() || !gained.is_empty()).then(|| Weakening {
                subject: format!("{kinds:?}>{:?}", entry.kinds),
                kind: WeakeningKind::ApprovedGrown { gained },
                name: entry.alias.clone(),
                path: MANIFEST_PATH.to_string(),
            })
        })
        .collect())
}
