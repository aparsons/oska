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

use oska_syntax::ast::{ExprKind, ItemKind, StrPart};
use oska_syntax::{json_escape, lex, parse_module, Punct, Token, TokenKind};

/// The methods of a test's `t` that can fail it.
const ASSERTIONS: [&str; 5] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "assert_snapshot",
    "fail",
];

/// What happened to a test of the base.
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
}

/// One entry of the guard's report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Weakening {
    pub kind: WeakeningKind,
    /// The test's name in the base.
    pub name: String,
    /// The file that held it in the base.
    pub path: String,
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
        };
        format!(
            "{{\"kind\":\"{kind}\",\"name\":\"{}\",\"path\":\"{}\"{detail}}}",
            json_escape(&self.name),
            json_escape(&self.path)
        )
    }

    /// One line of the human report.
    pub fn to_human(&self) -> String {
        let what = match &self.kind {
            WeakeningKind::TestRemoved => "removed".to_string(),
            WeakeningKind::TestRenamed { new_name } => format!("renamed to {new_name:?}"),
            WeakeningKind::AssertionsLost { before, after } => {
                format!("lost assertions: {before} before, {after} now")
            }
            WeakeningKind::TestMarkedIntegration => "marked #[integration]".to_string(),
        };
        format!("{}: test {:?} {what}", self.path, self.name)
    }
}

/// The `test` blocks of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tests(Vec<Test>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Test {
    path: String,
    name: String,
    /// The body's tokens without line breaks, so layout does not matter.
    body: Vec<TokenKind>,
    assertions: usize,
    integration: bool,
}

impl Tests {
    /// The tests of `source`, the text of the file `path`. A file that
    /// does not parse is an error: its tests cannot be known.
    pub fn read(path: &str, source: &str) -> Result<Tests, String> {
        let unreadable = || format!("{path} does not parse");
        let module = parse_module(source).map_err(|_| unreadable())?;
        let tokens = lex(source).map_err(|_| unreadable())?;
        let tests = module.items.iter().filter_map(|item| {
            let ItemKind::Test(test) = &item.kind else {
                return None;
            };
            let ExprKind::Str(parts) = &test.name.kind else {
                return None;
            };
            let name = parts
                .iter()
                .filter_map(|part| match part {
                    StrPart::Text { value, .. } => Some(value.as_str()),
                    StrPart::Hole { .. } => None,
                })
                .collect();
            let body: Vec<TokenKind> = tokens
                .iter()
                .filter(|Token { span, kind }| {
                    span.start >= test.body.span.start
                        && span.end <= test.body.span.end
                        && *kind != TokenKind::Newline
                })
                .map(|token| token.kind.clone())
                .collect();
            let assertions = body.windows(4).filter(|w| is_assertion(w)).count();
            Some(Test {
                path: path.to_string(),
                name,
                body,
                assertions,
                integration: item.attributes.iter().any(|a| a.name.name == "integration"),
            })
        });
        Ok(Tests(tests.collect()))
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

/// How the tests of `head`, the tree, are weaker than those of `base`, in
/// the order of the base's files and tests.
pub fn weakening(base: &[Tests], head: &[Tests]) -> Vec<Weakening> {
    let base: Vec<&Test> = base.iter().flat_map(|tests| &tests.0).collect();
    let head: Vec<&Test> = head.iter().flat_map(|tests| &tests.0).collect();
    let mut taken = vec![false; head.len()];
    let mut matched: Vec<Option<usize>> = vec![None; base.len()];
    let same: [fn(&Test, &Test) -> bool; 3] = [
        |a, b| a.path == b.path && a.name == b.name,
        |a, b| a.name == b.name,
        |a, b| a.body == b.body,
    ];
    for same in same {
        for (old, slot) in base.iter().zip(&mut matched) {
            if slot.is_some() {
                continue;
            }
            let found = head
                .iter()
                .zip(&mut taken)
                .enumerate()
                .find(|(_, (new, taken))| !**taken && same(old, new));
            if let Some((index, (_, taken))) = found {
                *taken = true;
                *slot = Some(index);
            }
        }
    }
    base.iter()
        .zip(matched)
        .flat_map(|(old, found)| {
            let new = found.and_then(|index| head.get(index));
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
            changed.into_iter().chain(skipped).map(|kind| Weakening {
                kind,
                name: old.name.clone(),
                path: old.path.clone(),
            })
        })
        .collect()
}
