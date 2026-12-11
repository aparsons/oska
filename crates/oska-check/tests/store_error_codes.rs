// SPDX-License-Identifier: Apache-2.0
//! The codes of `std.store`'s `StoreError` (spec #1043, ticket #1046): each
//! variant has exactly one stable `S` code, in `code`, and the table in
//! `docs/guide/store.md` documents exactly those codes, the way
//! `docs/checker.md` documents the checker's. A variant added without a
//! code, or a code without a row, fails here.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::collections::BTreeMap;
use std::path::Path;

fn read(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The text of the braces that open at `start`, up to the matching `}`.
fn block(text: &str, start: &str) -> String {
    let from = text
        .find(start)
        .unwrap_or_else(|| panic!("{start} not found"));
    let rest = &text[from + start.len()..];
    let mut depth = 1;
    for (i, c) in rest.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return rest[..i].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("{start} does not end");
}

/// The variants of `pub enum StoreError`, in order.
fn variants(source: &str) -> Vec<String> {
    block(source, "pub enum StoreError {")
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .filter_map(|l| {
            let l = l.trim();
            let name: String = l.chars().take_while(|c| c.is_alphanumeric()).collect();
            (!name.is_empty() && name.chars().next().is_some_and(char::is_uppercase))
                .then_some(name)
        })
        .collect()
}

/// For each match arm `StoreError.Variant... => "<text>"` in the method
/// `name`, the variant and the text.
fn arms(source: &str, name: &str) -> BTreeMap<String, String> {
    let body = block(source, &format!("pub fn {name}(self) -> String {{"));
    body.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("StoreError.")?;
            let variant: String = rest.chars().take_while(|c| c.is_alphanumeric()).collect();
            let text = l.split_once("=> \"")?.1.strip_suffix('"')?;
            Some((variant, text.to_string()))
        })
        .collect()
}

#[test]
fn every_store_error_variant_has_one_code_and_one_title() {
    let source = read("src/std/store.osk");
    let variants = variants(&source);
    assert!(variants.len() >= 8, "{variants:?}");
    let codes = arms(&source, "code");
    let titles = arms(&source, "title");
    for variant in &variants {
        assert!(codes.contains_key(variant), "{variant} has no code");
        assert!(titles.contains_key(variant), "{variant} has no title");
    }
    assert_eq!(
        codes.len(),
        variants.len(),
        "a code for a variant that does not exist: {codes:?}"
    );
    assert_eq!(
        titles.len(),
        variants.len(),
        "a title for a variant that does not exist"
    );
    let mut seen = BTreeMap::new();
    for (variant, code) in &codes {
        let digits = code
            .strip_prefix('S')
            .unwrap_or_else(|| panic!("{code} is not an S code"));
        assert!(
            digits.len() == 4 && digits.chars().all(|c| c.is_ascii_digit()),
            "{code}"
        );
        if let Some(other) = seen.insert(code.clone(), variant.clone()) {
            panic!("{code} is the code of {other} and {variant}");
        }
    }
}

/// The rows of the table under "Error codes" in the guide: code, variant.
fn guide_rows() -> BTreeMap<String, String> {
    let guide = read("../../docs/guide/store.md");
    let section = guide
        .split("\n## ")
        .find(|s| s.starts_with("Error codes"))
        .expect("docs/guide/store.md has a section 'Error codes'");
    section
        .lines()
        .filter_map(|l| {
            let cells: Vec<&str> = l.split('|').map(str::trim).collect();
            let code = cells.get(1)?.strip_prefix('`')?.strip_suffix('`')?;
            let variant = cells.get(2)?.strip_prefix('`')?.strip_suffix('`')?;
            code.starts_with('S')
                .then(|| (code.to_string(), variant.to_string()))
        })
        .collect()
}

#[test]
fn the_guide_documents_exactly_the_store_error_codes() {
    let source = read("src/std/store.osk");
    let defined: BTreeMap<String, String> = arms(&source, "code")
        .into_iter()
        .map(|(variant, code)| (code, variant))
        .collect();
    assert_eq!(
        guide_rows(),
        defined,
        "docs/guide/store.md, 'Error codes', must list each code with its variant"
    );
}

// ---- the key schedule's cache lives only as long as the open store (#1049) ----------------

/// A `Reader` holds the state and nothing else, and the state holds key
/// material only in `fetcher`, which is `None` in every mode but the large
/// ones (`read_large`, `read_large_protected`, and `describe`, which keeps no
/// value): `Some(Fetcher(...))` is built in one place, under `if lazy`, and
/// the empty state, which every other open starts from, has `fetcher: None`.
#[test]
fn a_reader_holds_no_key_material_outside_the_large_modes() {
    let source = read("src/std/store.osk");
    let fields = block(&source, "pub cap struct Reader<T> {");
    assert_eq!(fields.trim(), "state: State<T>,", "{fields}");
    let state = block(&source, "cap struct State<T> {");
    assert!(!state.contains("Secret"), "{state}");
    assert!(source.contains("State(index: Map.new(), locs: Map.new(), fetcher: None,"));
    assert_eq!(source.matches("Some(Fetcher(").count(), 1);
    let at = source.find("Some(Fetcher(").expect("the one place");
    let before = &source[..at];
    let guard = before.rfind("if lazy {").expect("a guard");
    assert!(
        at - guard < 120 && !before[guard..].contains('}'),
        "the fetcher is set only under `if lazy`"
    );
}
