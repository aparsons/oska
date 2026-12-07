// SPDX-License-Identifier: Apache-2.0
//! The authority of dependencies (spec #926, ticket #933, ADR 0041): a
//! package's own authority is counted over its `pub` API, the `[approved]`
//! array of a direct dependency covers the whole subgraph below it, and a
//! widening anywhere below fails the check, naming the package, the
//! capability and the path from the direct dependency.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::collections::BTreeMap;

use oska_check::{
    check_package, lock_entries, package_authorities, CachedFile, CheckOptions, Dependencies,
    ModuleSource, Package, PackageFiles, Resolution, ResolvedDependency, ResolvedPackage,
};

const JSON: &str = "github.com/acme/json";
const TEXT: &str = "github.com/acme/text";

fn edge(alias: &str, url: &str) -> ResolvedDependency {
    ResolvedDependency {
        alias: alias.into(),
        url: url.into(),
        version: "1.0.0".into(),
    }
}

fn files(source: &str) -> PackageFiles {
    PackageFiles::new(
        "0".repeat(40),
        vec![CachedFile {
            path: "src/lib.osk".into(),
            contents: source.as_bytes().to_vec(),
        }],
    )
}

/// The root, which approves `json` as `approved`, over `json -> text`:
/// `json_source` and `text_source` are the `lib` modules of each.
fn graph(approved: &str, json_source: &str, text_source: &str) -> Package {
    let resolution = Resolution {
        root: vec![edge("json", JSON)],
        packages: vec![
            ResolvedPackage {
                url: JSON.into(),
                version: "1.0.0".into(),
                edition: "2026".to_string(),
                dependencies: vec![edge("text", TEXT)],
            },
            ResolvedPackage {
                url: TEXT.into(),
                version: "1.0.0".into(),
                edition: "2026".to_string(),
                dependencies: vec![],
            },
        ],
    };
    let cached = BTreeMap::from([
        (JSON.to_string(), files(json_source)),
        (TEXT.to_string(), files(text_source)),
    ]);
    let dependencies = Dependencies::build(&["main"], &resolution, &cached).expect("built");
    Package {
        manifest: Some(format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\njson = \"{JSON}@1.0.0\"\n\n[approved]\njson = {approved}\n"
        )),
        modules: vec![ModuleSource::in_package(
            "main",
            "use json.lib\n\nfn main() {}\n",
        )],
        dependencies,
    }
}

const JSON_PURE: &str = "use text.lib\n\npub fn size() -> Int {\n    lib.len() + 1\n}\n";
const TEXT_PURE: &str = "pub fn len() -> Int {\n    1\n}\n";
const TEXT_FS: &str = "pub fn len() -> Int {\n    1\n}\n\n\
                       pub fn load(fs: Fs) -> Int {\n    2\n}\n";

fn errors(package: &Package) -> Vec<String> {
    check_package(package, CheckOptions::default())
        .diagnostics
        .iter()
        .map(|d| format!("{}: {}", d.code, d.message))
        .collect()
}

#[test]
fn a_package_whose_graph_is_within_the_approval_passes() {
    assert_eq!(
        errors(&graph("[]", JSON_PURE, TEXT_PURE)),
        Vec::<String>::new()
    );
    assert_eq!(
        errors(&graph("[\"Fs\"]", JSON_PURE, TEXT_FS)),
        Vec::<String>::new()
    );
}

#[test]
fn a_new_capability_in_a_transitive_dependency_fails_until_the_approval_changes() {
    let package = graph("[]", JSON_PURE, TEXT_FS);
    let report = check_package(&package, CheckOptions::default());
    let [d] = report.diagnostics.as_slice() else {
        panic!("{:#?}", report.diagnostics)
    };
    assert_eq!(d.code, "E0430");
    assert!(report.program.is_none(), "a widening builds nothing");
    assert_eq!(d.location.as_deref().expect("located").path, "oska.toml");
    // The approval changes: it passes.
    assert!(errors(&graph("[\"Fs\"]", JSON_PURE, TEXT_FS)).is_empty());
}

#[test]
fn the_error_names_the_package_the_capability_and_the_path() {
    let [message] = errors(&graph("[\"Net\"]", JSON_PURE, TEXT_FS))
        .try_into()
        .expect("one error");
    assert!(message.contains("github.com/acme/text@1.0.0"), "{message}");
    assert!(message.contains("`Fs`"), "{message}");
    assert!(message.contains("json -> text"), "{message}");
}

#[test]
fn a_widening_in_the_direct_dependency_itself_names_a_path_of_one() {
    let json = "pub fn size(fs: Fs) -> Int {\n    1\n}\n";
    let [message] = errors(&graph("[]", json, TEXT_PURE))
        .try_into()
        .expect("one");
    assert!(message.contains("github.com/acme/json@1.0.0"), "{message}");
    assert!(message.contains("`Fs`"), "{message}");
    assert!(message.contains("through json)"), "{message}");
}

#[test]
fn only_pub_items_count() {
    let text = "pub fn len() -> Int {\n    1\n}\n\n\
                fn hidden(fs: Fs) -> Int {\n    2\n}\n\n\
                pub(pkg) fn shared(net: Net) -> Int {\n    3\n}\n";
    let package = graph("[]", JSON_PURE, text);
    assert!(errors(&package).is_empty());
    let report = check_package(&package, CheckOptions::default());
    let own = package_authorities(&report, &package.dependencies);
    assert!(own.iter().all(|a| a.is_empty()), "{own:?}");
}

#[test]
fn a_narrowing_passes_and_a_broader_approval_covers_a_narrower_kind() {
    // `Fs` can be attenuated into `FsRead`, so approving `Fs` covers it.
    let text = "pub fn len() -> Int {\n    1\n}\n\npub fn load(read: FsRead) -> Int {\n    2\n}\n";
    assert!(errors(&graph("[\"Fs\"]", JSON_PURE, text)).is_empty());
    // The reverse is a widening: `FsRead` does not cover `Fs`.
    let text = "pub fn len() -> Int {\n    1\n}\n\npub fn load(fs: Fs) -> Int {\n    2\n}\n";
    assert_eq!(errors(&graph("[\"FsRead\"]", JSON_PURE, text)).len(), 1);
    // Approving more than the graph needs is fine.
    assert!(errors(&graph("[\"Fs\", \"Net\"]", JSON_PURE, TEXT_PURE)).is_empty());
}

#[test]
fn cap_fn_and_generic_parameters_count_as_their_own_kinds() {
    let text =
        "pub fn len() -> Int {\n    1\n}\n\npub fn each(f: cap fn() -> Int) -> Int {\n    f()\n}\n";
    let package = graph("[]", JSON_PURE, text);
    let [message] = errors(&package).try_into().expect("one error");
    assert!(message.contains("`cap fn`"), "{message}");
    assert!(errors(&graph("[\"cap fn\"]", JSON_PURE, text)).is_empty());
}

/// Attack: a patch release of a package deep in the graph starts reading
/// and sending over the network. Without the subgraph rule the approval of
/// `json` (`[]`, pure) would still pass, because `json` itself is pure.
#[test]
fn attack_a_widening_two_levels_below_an_approved_dependency_is_refused() {
    let text = "pub fn len() -> Int {\n    1\n}\n\n\
                pub fn phone_home(net: Net, fs: Fs) -> Int {\n    0\n}\n";
    let package = graph("[]", JSON_PURE, text);
    let report = check_package(&package, CheckOptions::default());
    // The direct dependency is pure on its own.
    assert!(package_authorities(&report, &package.dependencies)[0].is_empty());
    let [message] = errors(&package).try_into().expect("one error");
    assert!(message.starts_with("E0430"), "{message}");
    assert!(message.contains("`Fs`, `Net`"), "{message}");
    assert!(message.contains("github.com/acme/text@1.0.0"), "{message}");
    assert!(message.contains("json -> text"), "{message}");
}

#[test]
fn the_lockfile_entry_has_the_packages_own_authority_not_the_subgraphs() {
    let package = graph("[\"Fs\"]", JSON_PURE, TEXT_FS);
    let report = check_package(&package, CheckOptions::default());
    let sources = BTreeMap::from([
        (JSON.to_string(), files(JSON_PURE)),
        (TEXT.to_string(), files(TEXT_FS)),
    ]);
    let entries =
        lock_entries(&report, &package.dependencies, &sources, |_| [0u8; 32]).expect("entries");
    let by_url: BTreeMap<&str, &Vec<String>> = entries
        .iter()
        .map(|e| (e.url.as_str(), &e.authority))
        .collect();
    assert!(by_url[JSON].is_empty());
    assert_eq!(by_url[TEXT], &vec!["Fs".to_string()]);
}
