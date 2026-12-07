// SPDX-License-Identifier: Apache-2.0
//! Checking a package with dependencies as one program (spec #926, ticket
//! #930): `use <alias>.x` reaches module `x` of the dependency, only its
//! `pub` items are visible, and every report entry names its package and
//! file. The dependencies are built in memory from a resolution.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::collections::BTreeMap;

use oska_check::{
    check_package, CachedFile, CheckOptions, Dependencies, ModuleSource, Package, PackageFiles,
    Resolution, ResolvedDependency, ResolvedPackage,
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

fn files(sources: &[(&str, &str)]) -> PackageFiles {
    PackageFiles::new(
        "0".repeat(40),
        sources
            .iter()
            .map(|(path, text)| CachedFile {
                path: path.to_string(),
                contents: text.as_bytes().to_vec(),
            })
            .collect(),
    )
}

/// The root's `main`, and the dependency `json` with `json_files`.
fn with_json(main: &str, json_files: &[(&str, &str)]) -> Package {
    let root_modules = vec![ModuleSource::in_package("main", main)];
    let resolution = Resolution {
        root: vec![edge("json", JSON)],
        packages: vec![ResolvedPackage {
            url: JSON.into(),
            version: "1.0.0".into(),
            edition: "2026".to_string(),
            dependencies: vec![],
        }],
    };
    let cached = BTreeMap::from([(JSON.to_string(), files(json_files))]);
    let dependencies = Dependencies::build(&["main"], &resolution, &cached).expect("built");
    Package {
        manifest: None,
        modules: root_modules,
        dependencies,
    }
}

fn codes_and_files(package: &Package) -> Vec<(String, String)> {
    check_package(package, CheckOptions::default())
        .diagnostics
        .iter()
        .map(|d| {
            (
                d.code.to_string(),
                d.location
                    .as_deref()
                    .map(|l| l.path.clone())
                    .unwrap_or_default(),
            )
        })
        .collect()
}

const PARSE: &str = "pub fn double(n: Int) -> Int {\n    n * 2\n}\n\n\
                     fn secret() -> Int {\n    1\n}\n\n\
                     pub(pkg) fn shared() -> Int {\n    2\n}\n";

#[test]
fn a_pub_item_of_a_dependency_is_used_through_its_alias() {
    let package = with_json(
        "use json.parse.{double}\n\nfn main() {\n    let n = double(2)\n}\n",
        &[("oska.toml", ""), ("src/parse.osk", PARSE)],
    );
    let report = check_package(&package, CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    assert!(report.program.is_some());
}

#[test]
fn a_module_qualifier_of_a_dependency_reaches_its_pub_items() {
    let package = with_json(
        "use json.parse\n\nfn main() {\n    let n = parse.double(2)\n}\n",
        &[("src/parse.osk", PARSE)],
    );
    let report = check_package(&package, CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
}

#[test]
fn a_private_or_pub_pkg_item_of_a_dependency_is_refused_with_no_fix() {
    for name in ["secret", "shared"] {
        let package = with_json(
            &format!("use json.parse.{{{name}}}\n\nfn main() {{}}\n"),
            &[("src/parse.osk", PARSE)],
        );
        let report = check_package(&package, CheckOptions::default());
        assert!(report.program.is_none());
        let [d] = report.diagnostics.as_slice() else {
            panic!("{:#?}", report.diagnostics)
        };
        assert_eq!(d.code, "E0206", "{name}");
        assert!(
            d.message.contains("`pub`") && d.message.contains(name),
            "{}",
            d.message
        );
        assert!(d.fix.is_none(), "a dependency's file is not ours to edit");
        assert_eq!(d.location.as_deref().expect("located").path, "src/main.osk");
    }
}

#[test]
fn a_private_item_reached_through_a_qualifier_is_refused() {
    let package = with_json(
        "use json.parse\n\nfn main() {\n    let n = parse.secret()\n}\n",
        &[("src/parse.osk", PARSE)],
    );
    assert_eq!(
        codes_and_files(&package),
        [("E0206".to_string(), "src/main.osk".to_string())]
    );
}

#[test]
fn a_pub_pkg_method_of_a_dependency_is_refused() {
    let shapes = "pub struct Box {\n    pub n: Int\n}\n\nimpl Box {\n    pub fn get(self) -> Int {\n        self.n\n    }\n\n    \
                  pub(pkg) fn hidden(self) -> Int {\n        self.n\n    }\n}\n\n\
                  pub fn make() -> Box {\n    Box(n: 1)\n}\n";
    let ok = with_json(
        "use json.shapes\n\nfn main() {\n    let n = shapes.make().get()\n}\n",
        &[("src/shapes.osk", shapes)],
    );
    assert_eq!(codes_and_files(&ok), []);
    let refused = with_json(
        "use json.shapes\n\nfn main() {\n    let n = shapes.make().hidden()\n}\n",
        &[("src/shapes.osk", shapes)],
    );
    assert_eq!(
        codes_and_files(&refused),
        [("E0206".to_string(), "src/main.osk".to_string())]
    );
}

#[test]
fn a_report_entry_in_a_dependency_names_its_package_version_and_file() {
    let broken = "pub fn bad() -> Int {\n    \"text\"\n}\n";
    let package = with_json(
        "use json.parse.{bad}\n\nfn main() {\n    let n = bad()\n}\n",
        &[("src/parse.osk", broken)],
    );
    let found = codes_and_files(&package);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].1, "github.com/acme/json@1.0.0/src/parse.osk");
    assert!(oska_check::is_dependency_path(&found[0].1));
    assert!(!oska_check::is_dependency_path("src/parse.osk"));
    assert!(!oska_check::is_dependency_path("oska.toml"));
}

#[test]
fn an_unknown_module_of_a_dependency_is_reported_with_a_suggestion() {
    let package = with_json(
        "use json.pars\n\nfn main() {}\n",
        &[("src/parse.osk", PARSE)],
    );
    let report = check_package(&package, CheckOptions::default());
    let [d] = report.diagnostics.as_slice() else {
        panic!("{:#?}", report.diagnostics)
    };
    assert_eq!(d.code, "E0204");
    assert!(d.message.contains("`json.pars`"), "{}", d.message);
}

#[test]
fn pkg_in_a_dependency_means_the_dependencys_own_modules() {
    // `json.api` imports `pkg.parse`, which is `json`'s, though the root
    // has a module of its own with that name.
    let api = "use pkg.parse.{double}\n\npub fn quad(n: Int) -> Int {\n    double(double(n))\n}\n";
    let mut package = with_json(
        "use pkg.parse\nuse json.api.{quad}\n\nfn main() {\n    let n = quad(parse.local())\n}\n",
        &[("src/parse.osk", PARSE), ("src/api.osk", api)],
    );
    package.modules.push(ModuleSource::in_package(
        "parse",
        "pub(pkg) fn local() -> Int {\n    3\n}\n",
    ));
    let report = check_package(&package, CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
}

#[test]
fn a_dependency_of_a_dependency_is_reached_by_the_name_its_requirer_gives_it() {
    let resolution = Resolution {
        root: vec![edge("json", JSON)],
        packages: vec![
            ResolvedPackage {
                url: JSON.into(),
                version: "1.0.0".into(),
                edition: "2026".to_string(),
                dependencies: vec![edge("words", TEXT)],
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
        (
            JSON.to_string(),
            files(&[(
                "src/api.osk",
                "use words.shout.{loud}\n\npub fn call() -> Int {\n    loud()\n}\n",
            )]),
        ),
        (
            TEXT.to_string(),
            files(&[("src/shout.osk", "pub fn loud() -> Int {\n    7\n}\n")]),
        ),
    ]);
    let dependencies = Dependencies::build(&["main"], &resolution, &cached).expect("built");
    let package = Package {
        manifest: None,
        modules: vec![ModuleSource::in_package(
            "main",
            "use json.api.{call}\n\nfn main() {\n    let n = call()\n}\n",
        )],
        dependencies,
    };
    let report = check_package(&package, CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);

    // The root never named `words`, so it cannot reach it.
    let reached = Package {
        modules: vec![ModuleSource::in_package(
            "main",
            "use words.shout.{loud}\n\nfn main() {}\n",
        )],
        ..package
    };
    let report = check_package(&reached, CheckOptions::default());
    assert!(!report.diagnostics.is_empty());
}

#[test]
fn a_dependencys_tests_are_not_part_of_the_program() {
    let with_test = format!("{PARSE}\ntest \"inside the dependency\" {{\n    assert(1 == 2)\n}}\n");
    let package = with_json(
        "use json.parse.{double}\n\nfn main() {\n    let n = double(2)\n}\n",
        &[("src/parse.osk", &with_test)],
    );
    let report = check_package(&package, CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    let program = report.program.expect("checked");
    assert!(program.tests.is_empty());
}

#[test]
fn a_namespace_never_clashes_with_a_module_of_the_root() {
    // `words`, a dependency of `json` only, is also a module of the root.
    let resolution = Resolution {
        root: vec![edge("json", JSON)],
        packages: vec![
            ResolvedPackage {
                url: JSON.into(),
                version: "1.0.0".into(),
                edition: "2026".to_string(),
                dependencies: vec![edge("words", TEXT)],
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
        (JSON.to_string(), files(&[("src/a.osk", "")])),
        (TEXT.to_string(), files(&[("src/x.osk", "pub fn f() {}\n")])),
    ]);
    let built = Dependencies::build(&["main", "words.x"], &resolution, &cached).expect("built");
    let spaces: Vec<&str> = built
        .packages
        .iter()
        .map(|p| p.namespace.as_str())
        .collect();
    assert_eq!(spaces, ["json", "words_2"]);
}
