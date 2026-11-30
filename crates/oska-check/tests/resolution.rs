// SPDX-License-Identifier: Apache-2.0
//! Dependency resolution by minimal version selection (spec #926, ticket
//! #931), over manifests held in memory.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::collections::BTreeMap;

use oska_check::{parse_manifest, resolve, Manifest, PackageManifests, Resolution};
use oska_syntax::Diagnostic;

/// A cache of manifests in memory, and a cache that refuses one package.
#[derive(Default)]
struct Fixture {
    packages: BTreeMap<(String, String), Manifest>,
    refused: Option<(String, String)>,
}

impl Fixture {
    /// Add `url` at `version`, requiring `deps` as (url, minimum version).
    fn add(mut self, url: &str, version: &str, deps: &[(&str, &str)]) -> Fixture {
        self.packages
            .insert((url.into(), version.into()), manifest(version, deps));
        self
    }
}

impl PackageManifests for Fixture {
    fn manifest(&self, url: &str, version: &str) -> Result<Option<Manifest>, Diagnostic> {
        if self.refused == Some((url.into(), version.into())) {
            return Err(Diagnostic::new(
                "E0418",
                "refused",
                oska_syntax::Span { start: 0, end: 0 },
            ));
        }
        Ok(self.packages.get(&(url.into(), version.into())).cloned())
    }

    fn location(&self, url: &str, version: &str) -> String {
        format!("/cache/v1/{url}/{version}")
    }
}

/// A manifest of version `version` that depends on `deps`, each approved
/// as pure and named by its last path segment (`/v2` is its own alias).
fn manifest(version: &str, deps: &[(&str, &str)]) -> Manifest {
    let mut text = format!("[package]\nname = \"pkg_under_test\"\nversion = \"{version}\"\n");
    if !deps.is_empty() {
        text.push_str("\n[dependencies]\n");
        for (url, min) in deps {
            text.push_str(&format!("{} = \"{url}@{min}\"\n", alias(url)));
        }
        text.push_str("\n[approved]\n");
        for (url, _) in deps {
            text.push_str(&format!("{} = []\n", alias(url)));
        }
    }
    parse_manifest("oska.toml", &text).unwrap_or_else(|d| panic!("{text}\n{d:#?}"))
}

fn alias(url: &str) -> String {
    let mut parts = url.rsplit('/');
    let last = parts.next().expect("some");
    match last.strip_prefix('v').filter(|n| n.parse::<u32>().is_ok()) {
        Some(_) => format!("{}_{last}", parts.next().expect("some")),
        None => last.to_string(),
    }
}

fn root(deps: &[(&str, &str)]) -> Manifest {
    manifest("0.1.0", deps)
}

fn resolved(fixture: &Fixture, deps: &[(&str, &str)]) -> Resolution {
    resolve(&root(deps), fixture).unwrap_or_else(|d| panic!("{}", d.message))
}

fn versions(r: &Resolution) -> Vec<(&str, &str)> {
    r.packages
        .iter()
        .map(|p| (p.url.as_str(), p.version.as_str()))
        .collect()
}

const A: &str = "github.com/acme/a";
const B: &str = "github.com/acme/b";
const B2: &str = "github.com/acme/b/v2";
const C: &str = "github.com/acme/c";

#[test]
fn no_dependencies_resolve_to_an_empty_graph() {
    let r = resolved(&Fixture::default(), &[]);
    assert!(r.root.is_empty() && r.packages.is_empty());
}

#[test]
fn a_dependency_resolves_to_its_minimum_version_not_a_newer_cached_one() {
    let f = Fixture::default().add(A, "1.2.0", &[]).add(A, "1.9.0", &[]);
    let r = resolved(&f, &[(A, "1.2.0")]);
    assert_eq!(versions(&r), [(A, "1.2.0")]);
    assert_eq!(r.root[0].alias, "a");
    assert_eq!(r.root[0].version, "1.2.0");
}

#[test]
fn the_highest_of_the_minimum_versions_anything_requires_is_chosen() {
    let f = Fixture::default()
        .add(A, "1.0.0", &[(C, "1.1.0")])
        .add(B, "1.0.0", &[(C, "1.3.0")])
        .add(C, "1.1.0", &[])
        .add(C, "1.3.0", &[]);
    let r = resolved(&f, &[(A, "1.0.0"), (B, "1.0.0")]);
    assert_eq!(
        versions(&r),
        [(A, "1.0.0"), (B, "1.0.0"), (C, "1.3.0")],
        "one copy of c, at the higher minimum"
    );
    let a = r.package(A).expect("a");
    assert_eq!(
        a.dependencies[0].version, "1.3.0",
        "a's edge points at the selected c"
    );
}

#[test]
fn the_root_can_raise_a_version_a_dependency_asks_for() {
    let f = Fixture::default()
        .add(A, "1.0.0", &[(C, "1.1.0")])
        .add(C, "1.1.0", &[])
        .add(C, "1.5.0", &[]);
    let r = resolved(&f, &[(A, "1.0.0"), (C, "1.5.0")]);
    assert_eq!(versions(&r), [(A, "1.0.0"), (C, "1.5.0")]);
}

#[test]
fn versions_compare_by_semver_not_by_text() {
    let f = Fixture::default()
        .add(A, "1.0.0", &[(C, "1.9.0")])
        .add(B, "1.0.0", &[(C, "1.10.0")])
        .add(C, "1.9.0", &[])
        .add(C, "1.10.0", &[]);
    let r = resolved(&f, &[(A, "1.0.0"), (B, "1.0.0")]);
    assert_eq!(r.package(C).expect("some").version, "1.10.0");
}

#[test]
fn two_major_versions_of_a_package_coexist_as_separate_packages() {
    let v2 = "github.com/acme/a/v2";
    let f = Fixture::default()
        .add(A, "1.4.0", &[])
        .add(v2, "2.0.0", &[])
        .add(B, "1.0.0", &[(v2, "2.0.0")]);
    let r = resolved(&f, &[(A, "1.4.0"), (B, "1.0.0")]);
    assert_eq!(
        versions(&r),
        [(A, "1.4.0"), (v2, "2.0.0"), (B, "1.0.0")],
        "sorted bytewise by URL: `a`, then `a/v2`, then `b`"
    );
}

#[test]
fn the_output_is_sorted_by_url_whatever_order_the_manifests_list_them() {
    let f = Fixture::default()
        .add(A, "1.0.0", &[])
        .add(B, "1.0.0", &[])
        .add(C, "1.0.0", &[]);
    let one = resolved(&f, &[(C, "1.0.0"), (A, "1.0.0"), (B, "1.0.0")]);
    let two = resolved(&f, &[(B, "1.0.0"), (C, "1.0.0"), (A, "1.0.0")]);
    assert_eq!(versions(&one), [(A, "1.0.0"), (B, "1.0.0"), (C, "1.0.0")]);
    assert_eq!(one.packages, two.packages);
    assert_eq!(one.root, two.root, "the root's edges are sorted too");
}

#[test]
fn the_same_inputs_give_the_same_graph_every_time() {
    let f = Fixture::default()
        .add(A, "1.0.0", &[(B, "1.0.0"), (C, "1.2.0")])
        .add(B, "1.0.0", &[(C, "1.4.0")])
        .add(C, "1.2.0", &[])
        .add(C, "1.4.0", &[]);
    let first = resolved(&f, &[(A, "1.0.0")]);
    for _ in 0..5 {
        assert_eq!(resolved(&f, &[(A, "1.0.0")]), first);
    }
}

#[test]
fn a_cycle_is_refused_with_its_packages_named() {
    let f = Fixture::default()
        .add(A, "1.0.0", &[(B, "1.0.0")])
        .add(B, "1.0.0", &[(C, "1.0.0")])
        .add(C, "1.0.0", &[(A, "1.0.0")]);
    let d = resolve(&root(&[(A, "1.0.0")]), &f).expect_err("a cycle");
    assert_eq!(d.code, "E0419");
    for url in [A, B, C] {
        assert!(d.message.contains(url), "{}", d.message);
    }
    assert!(
        d.message
            .contains(&format!("`{A}` -> `{B}` -> `{C}` -> `{A}`")),
        "{}",
        d.message
    );
}

#[test]
fn a_package_that_depends_on_itself_is_a_cycle() {
    let f = Fixture::default().add(A, "1.0.0", &[(A, "1.0.0")]);
    let d = resolve(&root(&[(A, "1.0.0")]), &f).expect_err("a cycle");
    assert_eq!(d.code, "E0419");
    assert!(
        d.message.contains(&format!("`{A}` -> `{A}`")),
        "{}",
        d.message
    );
}

#[test]
fn a_cycle_that_does_not_include_the_root_side_is_named_without_the_way_in() {
    let f = Fixture::default()
        .add(C, "1.0.0", &[(A, "1.0.0")])
        .add(A, "1.0.0", &[(B, "1.0.0")])
        .add(B, "1.0.0", &[(A, "1.0.0")]);
    let d = resolve(&root(&[(C, "1.0.0")]), &f).expect_err("a cycle");
    assert_eq!(d.code, "E0419");
    assert!(
        d.message.contains(&format!("`{A}` -> `{B}` -> `{A}`")),
        "{}",
        d.message
    );
    assert!(!d.message.contains(C), "{}", d.message);
}

#[test]
fn a_diamond_is_not_a_cycle() {
    let f = Fixture::default()
        .add(A, "1.0.0", &[(B, "1.0.0"), (C, "1.0.0")])
        .add(B, "1.0.0", &[(C, "1.0.0")])
        .add(C, "1.0.0", &[]);
    assert_eq!(resolved(&f, &[(A, "1.0.0")]).packages.len(), 3);
}

#[test]
fn a_requirement_above_every_cached_version_names_package_version_and_path() {
    let f = Fixture::default().add(A, "1.0.0", &[]).add(A, "1.1.0", &[]);
    let d = resolve(&root(&[(A, "1.2.0")]), &f).expect_err("not cached");
    assert_eq!(d.code, "E0420");
    for part in [
        A,
        "1.2.0",
        "/cache/v1/github.com/acme/a/1.2.0",
        "lower the minimum",
    ] {
        assert!(d.message.contains(part), "{part}: {}", d.message);
    }
}

#[test]
fn a_missing_package_below_the_root_names_who_required_it() {
    let f = Fixture::default().add(A, "1.0.0", &[(B2, "2.0.0")]);
    let d = resolve(&root(&[(A, "1.0.0")]), &f).expect_err("not cached");
    assert_eq!(d.code, "E0420");
    assert!(
        d.message.contains(&format!("`{A}` at `1.0.0` requires")),
        "{}",
        d.message
    );
    assert!(d.message.contains(B2), "{}", d.message);
}

#[test]
fn a_cached_package_for_another_version_is_refused() {
    let mut f = Fixture::default();
    f.packages
        .insert((A.into(), "1.0.0".into()), manifest("1.0.1", &[]));
    let d = resolve(&root(&[(A, "1.0.0")]), &f).expect_err("wrong version");
    assert_eq!(d.code, "E0421");
    assert!(
        d.message.contains("1.0.1") && d.message.contains("1.0.0"),
        "{}",
        d.message
    );
}

#[test]
fn the_caches_own_refusal_is_passed_on_unchanged() {
    let mut f = Fixture::default().add(A, "1.0.0", &[]);
    f.refused = Some((A.into(), "1.0.0".into()));
    let d = resolve(&root(&[(A, "1.0.0")]), &f).expect_err("refused");
    assert_eq!(d.code, "E0418");
}
