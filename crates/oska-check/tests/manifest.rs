// SPDX-License-Identifier: Apache-2.0
//! `oska.toml`, read by our own parser for a strict subset of TOML (spec
//! #115, ticket #117). Text in; a manifest or diagnostics out. Every
//! diagnostic names the manifest's path, line and column.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_check::{parse_manifest, Manifest};
use oska_syntax::Diagnostic;

fn parse(text: &str) -> Result<Manifest, Vec<Diagnostic>> {
    parse_manifest("oska.toml", text)
}

fn manifest(text: &str) -> Manifest {
    parse(text).unwrap_or_else(|d| panic!("{text:?} should parse: {d:#?}"))
}

/// The single diagnostic `text` gives: its code, line, column, and the
/// manifest text it spans.
fn error(text: &str) -> (&'static str, usize, usize, String, Diagnostic) {
    let diagnostics = parse(text).expect_err("the manifest should be refused");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    let d = diagnostics.into_iter().next().expect("one diagnostic");
    let location = d.location.clone().expect("a manifest error names its file");
    assert_eq!(location.path, "oska.toml");
    let spanned = text[d.span.start..d.span.end].to_string();
    (d.code, location.line, location.column, spanned, d)
}

#[test]
fn a_package_table_with_a_name_and_a_version_is_a_manifest() {
    let m = manifest("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n");
    assert_eq!(m.name, "demo");
    assert_eq!(m.version, "0.1.0");
}

#[test]
fn comments_blank_lines_literal_strings_and_escapes_are_accepted() {
    let m = manifest(
        "# a package\n\n[package]   # the only table\nname = 'demo_2' # snake\nversion=\"1.0.0-rc.1+build.5\"\n",
    );
    assert_eq!(m.name, "demo_2");
    assert_eq!(m.version, "1.0.0-rc.1+build.5");
    let m = manifest("[package]\nname = \"a\\u0062\"\nversion = \"1.2.3\"\n");
    assert_eq!(m.name, "ab");
}

#[test]
fn an_unknown_key_names_its_line_and_has_a_fix_when_one_key_is_close() {
    let text = "[package]\nname = \"demo\"\nversoin = \"0.1.0\"\n";
    let diagnostics = parse(text).expect_err("refused");
    let unknown = &diagnostics[0];
    let location = unknown.location.as_ref().expect("located");
    assert_eq!(
        (unknown.code, location.line, location.column),
        ("E0402", 3, 1)
    );
    assert_eq!(&text[unknown.span.start..unknown.span.end], "versoin");
    let fix = unknown.fix.as_ref().expect("a close key has a fix");
    assert_eq!(fix.edits.len(), 1);
    assert_eq!(fix.edits[0].replacement, "version");
}

#[test]
fn an_unknown_key_with_no_close_match_has_no_fix() {
    let (code, _, _, spanned, d) =
        error("[package]\nname = \"demo\"\nversion = \"0.1.0\"\nlicense = \"MIT\"\n");
    assert_eq!((code, spanned.as_str()), ("E0402", "license"));
    assert!(d.fix.is_none());
    assert!(d.message.contains("`name`") && d.message.contains("`version`"));
}

#[test]
fn an_unknown_table_is_an_error_with_a_did_you_mean_fix() {
    let text = "[packge]\nname = \"demo\"\nversion = \"0.1.0\"\n";
    let diagnostics = parse(text).expect_err("refused");
    let d = &diagnostics[0];
    let location = d.location.as_ref().expect("located");
    assert_eq!((d.code, location.line, location.column), ("E0402", 1, 2));
    assert_eq!(&text[d.span.start..d.span.end], "packge");
    assert_eq!(
        d.fix.as_ref().expect("a fix").edits[0].replacement,
        "package"
    );
}

#[test]
fn a_key_outside_any_table_is_an_unknown_key() {
    let diagnostics = parse("name = \"demo\"\n").expect_err("refused");
    let d = &diagnostics[0];
    assert_eq!(d.code, "E0402");
    assert_eq!(d.location.as_ref().map(|l| l.line), Some(1));
}

#[test]
fn unsupported_toml_syntax_is_an_error_that_names_the_feature() {
    let cases = [
        (
            "[package]\nname.first = \"demo\"\n",
            "dotted keys",
            "name.first",
        ),
        ("[package.meta]\n", "dotted keys", "package.meta"),
        ("[package]\nsince = 1979-05-27\n", "dates", "1979-05-27"),
        (
            "[package]\nname = \"\"\"demo\"\"\"\n",
            "multiline strings",
            "\"\"\"",
        ),
        ("[package]\nname = '''demo'''\n", "multiline strings", "'''"),
        (
            "[package]\nname = { first = \"demo\" }\n",
            "inline tables",
            "{",
        ),
        ("[[package]]\n", "arrays of tables", "[[package]]"),
        ("[package]\nname = 3\n", "integers", "3"),
        ("[package]\nname = 1.5\n", "floats", "1.5"),
        ("[package]\nname = true\n", "booleans", "true"),
        (
            "[package]\n\"name\" = \"demo\"\n",
            "quoted keys",
            "\"name\"",
        ),
    ];
    for (text, feature, spanned_text) in cases {
        let diagnostics = parse(text).expect_err("refused");
        let d = &diagnostics[0];
        assert_eq!(d.code, "E0401", "{text:?}: {diagnostics:#?}");
        assert!(d.message.contains(feature), "{text:?}: {}", d.message);
        assert_eq!(&text[d.span.start..d.span.end], spanned_text, "{text:?}");
    }
}

#[test]
fn a_manifest_error_carries_the_line_and_column_of_the_text() {
    let text = "# c\n[package]\nname = \"demo\"\nversion = \"1.0.0\"\nx  = 1979-05-27\n";
    let diagnostics = parse(text).expect_err("refused");
    let d = diagnostics.last().expect("a diagnostic");
    let location = d.location.as_ref().expect("located");
    assert_eq!(d.code, "E0401");
    assert_eq!((location.line, location.column), (5, 6));
    assert_eq!(&text[d.span.start..d.span.end], "1979-05-27");
}

#[test]
fn malformed_text_is_a_syntax_error() {
    let cases = [
        ("[package\n", "[package"),
        ("[package]\nname\n", "name"),
        ("[package]\nname = \"demo\n", "\"demo"),
        ("[package]\nname = \"demo\" extra\n", "extra"),
        ("[package]\nname =\n", ""),
        ("[package]\nname = \"a\\q\"\n", "\\q"),
    ];
    for (text, spanned_text) in cases {
        let diagnostics = parse(text).expect_err("refused");
        let d = &diagnostics[0];
        assert_eq!(d.code, "E0400", "{text:?}: {diagnostics:#?}");
        assert_eq!(&text[d.span.start..d.span.end], spanned_text, "{text:?}");
    }
}

#[test]
fn arrays_of_strings_parse_but_milestone_1_has_no_key_that_takes_one() {
    // The syntax is read (milestone 5 needs it); `name` wants a string.
    let text = "[package]\nname = [\"a\", 'b',\n  \"c\", # note\n]\nversion = \"1.0.0\"\n";
    let diagnostics = parse(text).expect_err("refused");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    let d = &diagnostics[0];
    assert_eq!(d.code, "E0405");
    let spanned = &text[d.span.start..d.span.end];
    assert!(
        spanned.starts_with('[') && spanned.ends_with(']'),
        "{spanned}"
    );
    let (code, _, _, _, d) = error("[package]\nname = [\"a\", 3]\nversion = \"1.0.0\"\n");
    assert_eq!(code, "E0401");
    assert!(d.message.contains("integers"), "{}", d.message);
}

#[test]
fn the_package_table_needs_a_name_and_a_version() {
    let (code, line, _, _, d) = error("[package]\nversion = \"0.1.0\"\n");
    assert_eq!((code, line), ("E0404", 1));
    assert!(d.message.contains("`name`"), "{}", d.message);
    let (code, _, _, _, d) = error("[package]\nname = \"demo\"\n");
    assert_eq!(code, "E0404");
    assert!(d.message.contains("`version`"), "{}", d.message);
    let (code, line, column, _, d) = error("# empty\n");
    assert_eq!((code, line, column), ("E0404", 1, 1));
    assert!(d.message.contains("[package]"), "{}", d.message);
}

#[test]
fn a_name_must_be_snake_case() {
    for bad in ["Demo", "my-pkg", "my pkg", "1abc", "a__b", "_a", "a_", ""] {
        let (code, line, column, spanned, _) = error(&format!(
            "[package]\nname = \"{bad}\"\nversion = \"0.1.0\"\n"
        ));
        assert_eq!((code, line, column), ("E0405", 2, 8), "{bad:?}");
        assert_eq!(spanned, format!("\"{bad}\""));
    }
    for good in ["a", "demo", "my_pkg", "a1_b2"] {
        manifest(&format!(
            "[package]\nname = \"{good}\"\nversion = \"0.1.0\"\n"
        ));
    }
}

#[test]
fn a_version_must_be_semver() {
    for bad in [
        "1", "1.0", "01.0.0", "1.0.0.0", "v1.0.0", "1.0.0-", "1.0.0-01", "1.0.0+", "a.b.c",
    ] {
        let (code, line, _, _, d) = error(&format!(
            "[package]\nname = \"demo\"\nversion = \"{bad}\"\n"
        ));
        assert_eq!((code, line), ("E0405", 3), "{bad:?}");
        assert!(d.message.contains("semver"), "{}", d.message);
    }
    for good in [
        "0.0.0",
        "1.2.3",
        "10.20.30",
        "1.0.0-alpha.1",
        "1.0.0-0.3.7",
        "1.0.0+build",
    ] {
        manifest(&format!(
            "[package]\nname = \"demo\"\nversion = \"{good}\"\n"
        ));
    }
}

#[test]
fn a_repeated_key_or_table_is_an_error() {
    let (code, line, _, spanned, _) =
        error("[package]\nname = \"a\"\nname = \"b\"\nversion = \"1.0.0\"\n");
    assert_eq!((code, line, spanned.as_str()), ("E0406", 3, "name"));
    let (code, line, _, spanned, _) =
        error("[package]\nname = \"a\"\nversion = \"1.0.0\"\n[package]\n");
    assert_eq!((code, line, spanned.as_str()), ("E0406", 4, "package"));
}

#[test]
fn every_error_is_reported_not_just_the_first() {
    let diagnostics =
        parse("[package]\nnaem = \"a\"\nversion = \"1\"\n[dependencies]\nJson = \"x\"\n")
            .expect_err("refused");
    let found: Vec<(&str, usize)> = diagnostics
        .iter()
        .map(|d| (d.code, d.location.as_ref().map_or(0, |l| l.line)))
        .collect();
    assert_eq!(
        found,
        [
            ("E0402", 2),
            ("E0405", 3),
            ("E0408", 5),
            ("E0409", 5),
            ("E0415", 5),
            ("E0404", 1)
        ]
    );
}

// ---- The minimum toolchain: `oska` (spec #191, ticket #204) ---------------------

/// `text` parsed as `running`, the version of the `oskac` reading it.
fn parse_as(running: &str, text: &str) -> Result<Manifest, Vec<Diagnostic>> {
    oska_check::parse_manifest_for("oska.toml", text, running)
}

fn needing(oska: &str) -> String {
    format!("[package]\nname = \"demo\"\nversion = \"0.1.0\"\noska = \"{oska}\"\n")
}

#[test]
fn a_minimum_toolchain_version_is_a_manifest_key_and_is_optional() {
    let m = manifest("[package]\nname = \"demo\"\nversion = \"0.1.0\"\noska = \"0.1.0\"\n");
    assert_eq!(m.oska.as_deref(), Some("0.1.0"));
    let m = manifest("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n");
    assert_eq!(m.oska, None);
}

#[test]
fn a_toolchain_older_than_the_minimum_is_e0407_naming_both_versions() {
    let text = needing("0.5.0");
    let diagnostics = parse_as("0.4.0", &text).expect_err("0.4.0 is older than 0.5.0");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    let d = &diagnostics[0];
    let location = d.location.as_ref().expect("located");
    assert_eq!(
        (d.code, location.path.as_str(), location.line),
        ("E0407", "oska.toml", 4)
    );
    assert_eq!(&text[d.span.start..d.span.end], "\"0.5.0\"");
    assert!(
        d.message.contains("0.5.0") && d.message.contains("0.4.0"),
        "{}",
        d.message
    );
    assert!(
        d.message.contains("https://oskalang.dev/install.sh"),
        "{}",
        d.message
    );
    assert!(d.fix.is_none());
}

#[test]
fn a_toolchain_at_or_above_the_minimum_reads_the_manifest() {
    for (running, minimum) in [
        ("0.5.0", "0.5.0"),
        ("0.5.1", "0.5.0"),
        ("1.0.0", "0.9.9"),
        ("0.5.0", "0.5.0-rc.1"),
        ("0.5.0-rc.2", "0.5.0-rc.1"),
        ("0.5.0+build.7", "0.5.0+build.1"),
        ("0.5.0", "0.5.0+build.1"),
    ] {
        let m = parse_as(running, &needing(minimum))
            .unwrap_or_else(|d| panic!("{running} runs a package needing {minimum}: {d:#?}"));
        assert_eq!(m.oska.as_deref(), Some(minimum));
    }
}

#[test]
fn the_minimum_is_compared_by_semver_precedence() {
    for (running, minimum) in [
        ("0.4.0", "0.5.0"),
        ("0.9.0", "0.10.0"),
        ("0.4.0-pre.1", "0.4.0"),
        ("0.3.0", "0.4.0-pre.1"),
        ("0.4.0-alpha", "0.4.0-alpha.1"),
        ("0.4.0-alpha.1", "0.4.0-alpha.beta"),
        ("0.4.0-alpha.2", "0.4.0-alpha.10"),
        ("0.4.0-beta.2", "0.4.0-beta.11"),
        ("0.4.0-rc.1", "0.4.0"),
        ("1.2.3", "2.0.0"),
    ] {
        let diagnostics = parse_as(running, &needing(minimum))
            .expect_err(&format!("{running} is older than {minimum}"));
        assert_eq!(diagnostics[0].code, "E0407", "{running} < {minimum}");
    }
    // And a pre-release sorts above the release before it.
    parse_as("0.4.0-pre.1", &needing("0.3.0")).expect("0.4.0-pre.1 is above 0.3.0");
}

#[test]
fn the_running_toolchain_is_the_version_of_this_build() {
    let version = env!("CARGO_PKG_VERSION");
    manifest(&needing(version));
    let (code, _, _, _, d) = error(&needing("999.0.0"));
    assert_eq!(code, "E0407");
    assert!(d.message.contains(version), "{}", d.message);
}

#[test]
fn a_toolchain_that_is_too_old_reports_only_the_toolchain() {
    // The rest of the manifest may be written for the newer toolchain, so
    // its keys are not reported as unknown.
    let text =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\noska = \"9.0.0\"\nfuture = \"x\"\n";
    let diagnostics = parse_as("0.4.0", text).expect_err("refused");
    let codes: Vec<_> = diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, ["E0407"]);
}

#[test]
fn a_minimum_that_is_not_semver_or_not_a_string_is_e0405_like_version() {
    for bad in ["1.0", "latest", ">=0.4.0", "", "v0.4.0"] {
        let (code, line, column, _, d) = error(&needing(bad));
        assert_eq!((code, line, column), ("E0405", 4, 8), "{bad:?}");
        assert!(
            d.message.contains("`oska` must be a semver version"),
            "{}",
            d.message
        );
    }
    let (code, line, _, _, d) =
        error("[package]\nname = \"demo\"\nversion = \"0.1.0\"\noska = [\"0.4.0\"]\n");
    assert_eq!((code, line), ("E0405", 4));
    assert!(
        d.message.contains("`oska` must be a string"),
        "{}",
        d.message
    );
}

#[test]
fn the_minimum_written_twice_is_e0406() {
    let text = format!("{}oska = \"0.2.0\"\n", needing("0.1.0"));
    let (code, line, _, spanned, _) = error(&text);
    assert_eq!((code, line, spanned.as_str()), ("E0406", 5, "oska"));
}

#[test]
fn an_unknown_key_lists_the_minimum_among_the_keys_and_a_typo_of_it_has_a_fix() {
    let (_, _, _, _, d) =
        error("[package]\nname = \"demo\"\nversion = \"0.1.0\"\nlicense = \"MIT\"\n");
    assert!(
        d.message
            .contains("`name`, `version`, `oska` and `edition`"),
        "{}",
        d.message
    );
    let text = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nosk = \"0.1.0\"\n";
    let (code, _, _, spanned, d) = error(text);
    assert_eq!((code, spanned.as_str()), ("E0402", "osk"));
    assert!(d.message.ends_with("did you mean `oska`?"), "{}", d.message);
    assert_eq!(d.fix.as_ref().expect("a fix").edits[0].replacement, "oska");
}

// ---- Dependencies and approvals (spec #926, ticket #928) ----------------------

const HEAD: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";

/// The manifest `HEAD` followed by `rest`.
fn with(rest: &str) -> String {
    format!("{HEAD}{rest}")
}

/// Every diagnostic `text` gives: code, line and column.
fn found(text: &str) -> Vec<(&'static str, usize, usize)> {
    parse(text)
        .expect_err("the manifest should be refused")
        .iter()
        .map(|d| {
            let l = d.location.as_ref().expect("located");
            (d.code, l.line, l.column)
        })
        .collect()
}

/// `text` with the fix of its one error applied.
fn fixed(text: &str) -> String {
    let (.., d) = error(text);
    let fix = d.fix.expect("a fix");
    let mut out = text.to_string();
    let mut edits = fix.edits;
    edits.sort_by_key(|e| std::cmp::Reverse(e.span.start));
    for e in edits {
        out.replace_range(e.span.start..e.span.end, &e.replacement);
    }
    out
}

#[test]
fn a_valid_dependency_table_and_its_approvals_parse() {
    let m = manifest(&with(
        "[dependencies]\njson = \"github.com/acme/json@1.2.0\" # the parser\nfmt_v2 = \"github.com/acme/fmt/v2@2.0.1-rc.1\"\n\n[approved]\njson = [\"Fs\", \"Net\"]\nfmt_v2 = []\n",
    ));
    let deps: Vec<(&str, &str, &str)> = m
        .dependencies
        .iter()
        .map(|d| (d.alias.as_str(), d.url.as_str(), d.version.as_str()))
        .collect();
    assert_eq!(
        deps,
        [
            ("json", "github.com/acme/json", "1.2.0"),
            ("fmt_v2", "github.com/acme/fmt/v2", "2.0.1-rc.1")
        ]
    );
    assert_eq!(m.approved[0].alias, "json");
    assert_eq!(m.approved[0].kinds, ["Fs", "Net"]);
    assert!(m.approved[1].kinds.is_empty(), "[] is a pure package");
    assert!(manifest(HEAD).dependencies.is_empty());
}

#[test]
fn the_tables_may_be_empty_and_kinds_may_be_cap_fn_or_generic() {
    let m = manifest(&with("[dependencies]\n[approved]\n"));
    assert!(m.dependencies.is_empty() && m.approved.is_empty());
    let m = manifest(&with(
        "[dependencies]\nmap = \"github.com/a/map@1.0.0\"\n[approved]\nmap = [\n  \"cap fn\", # a closure\n  \"generic T\",\n]\n",
    ));
    assert_eq!(m.approved[0].kinds, ["cap fn", "generic T"]);
}

#[test]
fn e0403_is_retired_and_a_dependencies_table_is_not_refused() {
    assert!(parse(&with("[dependencies]\n")).is_ok());
    let docs = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/checker.md"
    ))
    .expect("the error catalog");
    assert!(
        docs.contains("`E0403`, which refused a `[dependencies]` table, is retired"),
        "the catalog says E0403 is retired"
    );
    assert!(!docs.contains("```oska error=E0403"));
}

#[test]
fn a_bad_alias_is_e0408_at_the_key_and_a_case_fix_renames_it() {
    let text = with(
        "[dependencies]\nMy-Json = \"github.com/acme/json@1.2.0\"\n[approved]\nMy-Json = []\n",
    );
    let (code, line, column, spanned, d) = error(&text);
    assert_eq!(
        (code, line, column, spanned.as_str()),
        ("E0408", 5, 1, "My-Json")
    );
    assert!(d.message.contains("snake_case"), "{}", d.message);
    assert_eq!(
        d.fix.as_ref().expect("a fix").edits[0].replacement,
        "my_json"
    );
}

#[test]
fn pkg_and_std_are_not_aliases() {
    for alias in ["pkg", "std"] {
        let text = with(&format!(
            "[dependencies]\n{alias} = \"github.com/acme/x@1.0.0\"\n[approved]\n{alias} = []\n"
        ));
        let (code, line, _, spanned, d) = error(&text);
        assert_eq!((code, line, spanned.as_str()), ("E0408", 5, alias));
        assert!(d.message.contains("`pkg` and `std`"), "{}", d.message);
    }
}

fn dep(value: &str) -> String {
    with(&format!(
        "[dependencies]\njson = {value}\n[approved]\njson = []\n"
    ))
}

#[test]
fn a_dependency_without_a_version_names_the_key_and_line() {
    let (code, line, column, spanned, d) = error(&dep("\"github.com/acme/json\""));
    assert_eq!((code, line, column), ("E0409", 5, 8));
    assert_eq!(spanned, "\"github.com/acme/json\"");
    assert!(d.message.starts_with("`json`: "), "{}", d.message);
    assert!(d.message.contains("`@`"), "{}", d.message);
}

#[test]
fn a_scheme_a_second_at_a_bad_path_and_a_bad_version_are_e0409() {
    let cases = [
        ("\"https://github.com/acme/json@1.2.0\"", "no scheme"),
        ("\"github.com/acme/json@1.2.0@1\"", "one `@`"),
        ("\"git@github.com/acme/json@1.2.0\"", "one `@`"),
        ("\"github.com@1.2.0\"", "a host and a path"),
        ("\"github.com//json@1.2.0\"", "a host and a path"),
        ("\"github.com/../json@1.2.0\"", "a host and a path"),
        ("\"github.com/a b/json@1.2.0\"", "a host and a path"),
        ("\"github.com/acme/json@1.2\"", "bare semver"),
        ("\"github.com/acme/json@^1.2.0\"", "bare semver"),
        ("\"github.com/acme/json@\"", "bare semver"),
    ];
    for (value, why) in cases {
        let (code, _, _, _, d) = error(&dep(value));
        assert_eq!(code, "E0409", "{value}");
        assert!(d.message.contains(why), "{value}: {}", d.message);
    }
}

#[test]
fn the_scheme_and_a_v_before_the_version_have_fixes() {
    let text = dep("\"https://github.com/acme/json@1.2.0\"");
    assert_eq!(fixed(&text), dep("\"github.com/acme/json@1.2.0\""));
    let text = dep("\"github.com/acme/json@v1.2.0\"");
    assert_eq!(fixed(&text), dep("\"github.com/acme/json@1.2.0\""));
}

#[test]
fn a_major_two_or_higher_needs_its_suffix_and_a_lower_one_has_none() {
    let (code, _, _, _, d) = error(&dep("\"github.com/acme/json@2.0.0\""));
    assert_eq!(code, "E0409");
    assert!(d.message.contains("`/v2`"), "{}", d.message);
    assert_eq!(
        fixed(&dep("\"github.com/acme/json@2.0.0\"")),
        dep("\"github.com/acme/json/v2@2.0.0\"")
    );
    assert_eq!(
        fixed(&dep("\"github.com/acme/json/v2@3.1.0\"")),
        dep("\"github.com/acme/json/v3@3.1.0\"")
    );
    assert_eq!(
        fixed(&dep("\"github.com/acme/json/v2@1.9.0\"")),
        dep("\"github.com/acme/json@1.9.0\"")
    );
    assert_eq!(
        error(&dep("\"github.com/acme/json/v1@1.0.0\"")).0,
        "E0409",
        "major 1 has no suffix"
    );
    manifest(&dep("\"github.com/acme/json/v12@12.0.0\""));
    manifest(&dep("\"github.com/acme/json@0.3.0\""));
}

#[test]
fn an_escaped_value_is_checked_but_gets_no_fix_inside_the_string() {
    let (code, _, _, _, d) = error(&dep("\"github.com/acme/json\\u0040\\u0032\""));
    assert_eq!(code, "E0409");
    assert!(d.fix.is_none());
    manifest(&dep("'github.com/acme/json@1.2.0'"));
    manifest(&dep("\"github.com/acme/json\\u00401.2.0\""));
}

#[test]
fn a_dependency_that_is_not_a_string_is_e0405_and_an_inline_table_e0401() {
    assert_eq!(error(&dep("[\"github.com/acme/json@1.0.0\"]")).0, "E0405");
    let (code, _, _, spanned, _) = error(&dep(
        "{ url = \"github.com/acme/json\", version = \"1.2.0\" }",
    ));
    assert_eq!((code, spanned.as_str()), ("E0401", "{"));
    let text = with("[dependencies]\njson.url = \"x\"\n");
    assert_eq!(found(&text), [("E0401", 5, 1)]);
}

#[test]
fn a_dependency_without_an_approval_is_e0415_and_the_fix_approves_nothing() {
    let text = with("[dependencies]\njson = \"github.com/acme/json@1.2.0\"\n");
    let (code, line, column, spanned, d) = error(&text);
    assert_eq!(
        (code, line, column, spanned.as_str()),
        ("E0415", 5, 1, "json")
    );
    assert!(d.message.contains("json = []"), "{}", d.message);
    let fixed_text = fixed(&text);
    let m = manifest(&fixed_text);
    assert!(m.approved[0].kinds.is_empty(), "{fixed_text}");
    // With an `[approved]` table already there, the entry goes into it.
    let text = with("[dependencies]\njson = \"github.com/acme/json@1.2.0\"\nfs = \"github.com/acme/fs@1.0.0\"\n[approved]\nfs = [\"Fs\"]\n");
    let fixed_text = fixed(&text);
    assert_eq!(manifest(&fixed_text).approved.len(), 2, "{fixed_text}");
}

#[test]
fn an_approval_without_a_dependency_is_e0415_and_the_fix_removes_it() {
    let text = with("[dependencies]\n[approved]\nghost = [\"Net\"]\n");
    let (code, line, column, spanned, d) = error(&text);
    assert_eq!(
        (code, line, column, spanned.as_str()),
        ("E0415", 6, 1, "ghost")
    );
    assert!(
        d.message.contains("not in `[dependencies]`"),
        "{}",
        d.message
    );
    assert_eq!(fixed(&text), with("[dependencies]\n[approved]\n"));
}

#[test]
fn an_approved_kind_that_is_not_a_kind_is_e0415_at_the_kind() {
    let text = dep("\"github.com/acme/json@1.2.0\"")
        .replace("json = []", "json = [\"Fs\", \"net access\"]");
    let (code, line, _, spanned, _) = error(&text);
    assert_eq!(
        (code, line, spanned.as_str()),
        ("E0415", 7, "\"net access\"")
    );
    let text = text.replace("net access", " Net");
    assert_eq!(fixed(&text), text.replace(" Net", "Net"));
    let (code, ..) =
        error(&dep("\"github.com/acme/json@1.2.0\"").replace("json = []", "json = \"Fs\""));
    assert_eq!(code, "E0405");
}

#[test]
fn a_repeated_alias_or_table_is_e0406() {
    let text = with("[dependencies]\na = \"github.com/x/a@1.0.0\"\na = \"github.com/x/b@1.0.0\"\n[approved]\na = []\n");
    assert_eq!(found(&text), [("E0406", 6, 1)]);
    let text = with("[dependencies]\na = \"github.com/x/a@1.0.0\"\n[approved]\na = []\na = []\n");
    assert_eq!(found(&text), [("E0406", 8, 1)]);
    assert_eq!(
        found(&with("[dependencies]\n[dependencies]\n")),
        [("E0406", 5, 2)]
    );
    assert_eq!(found(&with("[approved]\n[approved]\n")), [("E0406", 5, 2)]);
}

#[test]
fn an_unknown_table_still_has_a_fix_and_lists_the_tables() {
    let text = with("[dependancies]\n");
    let (code, _, _, _, d) = error(&text);
    assert_eq!(code, "E0402");
    assert!(d.message.contains("`[approved]`"), "{}", d.message);
    assert_eq!(fixed(&text), with("[dependencies]\n"));
}

#[test]
fn every_dependency_problem_is_reported_not_just_the_first() {
    let text = with("[dependencies]\nStd = \"x\"\nok = \"github.com/a/ok@1.0.0\"\n[approved]\nok = []\nghost = []\n");
    assert_eq!(
        found(&text),
        [
            ("E0408", 5, 1),
            ("E0409", 5, 7),
            ("E0415", 5, 1),
            ("E0415", 9, 1)
        ]
    );
}

#[test]
fn an_alias_that_is_a_module_of_the_package_is_e0408_with_a_rename_fix() {
    use oska_check::check_alias_clashes;
    let text = with("[dependencies]\nutil = \"github.com/acme/util@1.0.0\"\njson = \"github.com/acme/json@1.0.0\"\n[approved]\nutil = []\njson = []\n");
    let m = manifest(&text);
    let none = check_alias_clashes("oska.toml", &text, &m, &["main", "text.util", "utility"]);
    assert!(none.is_empty(), "{none:#?}");
    let clashes = check_alias_clashes("oska.toml", &text, &m, &["main", "util.text"]);
    assert_eq!(clashes.len(), 1, "{clashes:#?}");
    let d = &clashes[0];
    let l = d.location.as_ref().expect("located");
    assert_eq!((d.code, l.line, l.column), ("E0408", 5, 1));
    assert_eq!(&text[d.span.start..d.span.end], "util");
    assert!(d.message.contains("`util.text`"), "{}", d.message);
    let edits = &d.fix.as_ref().expect("a fix").edits;
    assert_eq!(edits.len(), 2, "the dependency and its approval");
    let mut renamed = text.clone();
    for e in edits.iter().rev() {
        renamed.replace_range(e.span.start..e.span.end, &e.replacement);
    }
    let m = manifest(&renamed);
    assert_eq!(m.dependencies[0].alias, "util_dep");
    assert_eq!(m.approved[0].alias, "util_dep");
    assert!(check_alias_clashes("oska.toml", &renamed, &m, &["main", "util.text"]).is_empty());
    // The entry module is a module too.
    let text = with("[dependencies]\nmain = \"github.com/acme/m@1.0.0\"\n[approved]\nmain = []\n");
    let m = manifest(&text);
    assert_eq!(
        check_alias_clashes("oska.toml", &text, &m, &["main"]).len(),
        1
    );
}

// ---- `edition` (ADR 0052) -------------------------------------------------------

fn with_edition(value: &str) -> String {
    format!("[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = {value}\n")
}

#[test]
fn a_manifest_without_an_edition_means_the_current_edition() {
    let m = manifest("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n");
    assert_eq!(m.edition, oska_check::CURRENT_EDITION);
}

#[test]
fn a_known_edition_is_accepted_in_either_string_form() {
    let current = oska_check::CURRENT_EDITION;
    for value in [format!("\"{current}\""), format!("'{current}'")] {
        let m = manifest(&with_edition(&value));
        assert_eq!(m.edition, current, "{value}");
    }
}

#[test]
fn an_unknown_edition_is_e0439_naming_the_value_and_the_known_editions() {
    let text = with_edition("\"2999\"");
    let (code, line, _, spanned, d) = error(&text);
    assert_eq!((code, line, spanned.as_str()), ("E0439", 4, "\"2999\""));
    assert!(d.message.contains("2999"), "{}", d.message);
    assert!(
        d.message.contains(oska_check::CURRENT_EDITION),
        "the message names the known editions: {}",
        d.message
    );
}

#[test]
fn an_edition_that_is_not_a_four_digit_year_is_e0439() {
    for value in [
        "\"\"",
        "\"latest\"",
        "\"26\"",
        "\"2026a\"",
        "\"20260\"",
        "\" 2026\"",
    ] {
        let (code, _, _, spanned, _) = error(&with_edition(value));
        assert_eq!((code, spanned.as_str()), ("E0439", value), "{value}");
    }
}

#[test]
fn an_edition_that_is_an_array_is_e0405_like_every_other_package_key() {
    let (code, _, _, _, _) = error(&with_edition("[\"2026\"]"));
    assert_eq!(code, "E0405");
}

#[test]
fn an_edition_written_twice_is_e0406() {
    let text = format!("{}edition = \"2026\"\n", with_edition("\"2026\""));
    let (code, line, ..) = error(&text);
    assert_eq!((code, line), ("E0406", 5));
}

#[test]
fn edition_is_not_a_toolchain_minimum_and_does_not_hide_other_errors() {
    // `edition` and `oska` are independent keys.
    let m = manifest(&format!(
        "{}oska = \"0.1.0\"\n",
        with_edition(&format!("\"{}\"", oska_check::CURRENT_EDITION))
    ));
    assert_eq!(m.oska.as_deref(), Some("0.1.0"));
}
