// SPDX-License-Identifier: Apache-2.0
//! `oska_check::obligations` on the `requires` a call must meet and on the
//! messages of the places that need a person (spec #1389, ticket #1407).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_check::obligations::{obligations, requirements, Kind};
use oska_check::{check_file, check_package, CheckOptions, ModuleSource, Package};

fn release() -> CheckOptions {
    CheckOptions {
        release: true,
        ..CheckOptions::default()
    }
}

fn package(modules: &[(&str, &str)]) -> Package {
    Package {
        manifest: None,
        modules: modules
            .iter()
            .map(|(module, source)| ModuleSource::in_package(module, source))
            .collect(),
        ..Default::default()
    }
}

fn callees(modules: &[(&str, &str)]) -> Vec<String> {
    let package = package(modules);
    let report = check_package(&package, release());
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    requirements(&package, &report)
        .into_iter()
        .map(|r| r.callee)
        .collect()
}

#[test]
fn a_requires_in_another_module_is_named_as_the_authority_report_names_it() {
    // `main` has its own `step` with no `requires`; only `util.step` has one.
    let found = callees(&[
        (
            "main",
            "use pkg.util\n\nfn step(n: Int) -> Int {\n    n\n}\n\n\
             fn main() {\n    let a = step(1)\n    let b = util.step(1)\n    let _ = a + b\n}\n",
        ),
        (
            "util",
            "pub(pkg) fn step(n: Int) -> Int\n    requires n > 0\n{\n    n - 1\n}\n",
        ),
    ]);
    assert_eq!(found, vec!["pkg.util.step".to_string()]);
}

#[test]
fn a_local_call_with_the_same_name_as_a_requires_elsewhere_is_not_listed() {
    let found = callees(&[
        (
            "main",
            "fn step(n: Int) -> Int {\n    n\n}\n\nfn main() {\n    let _ = step(1)\n}\n",
        ),
        (
            "util",
            "pub(pkg) fn step(n: Int) -> Int\n    requires n > 0\n{\n    n - 1\n}\n",
        ),
    ]);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_requires_on_a_method_is_listed_under_its_type() {
    let found = callees(&[(
        "main",
        "struct Box {\n    n: Int,\n}\n\nimpl Box {\n    fn take(self, k: Int) -> Int\n        requires k > 0\n    {\n        self.n - k\n    }\n}\n\n\
         fn main() {\n    let b = Box(n: 3)\n    let _ = b.take(1)\n}\n",
    )]);
    assert_eq!(found, vec!["Box.take".to_string()]);
}

fn trust_messages(fixture: &str) -> Vec<(String, String, bool)> {
    let path = format!(
        "{}/../oskac/tests/fixtures/{fixture}",
        env!("CARGO_MANIFEST_DIR")
    );
    let source = std::fs::read_to_string(&path).expect("the fixture should exist");
    let package = Package::single_file(&path, &source);
    let report = check_file(&path, &source, release());
    obligations(&package, &report)
        .into_iter()
        .map(|o| (o.code.to_string(), o.message, o.needs_human))
        .collect()
}

/// A message that offers a repair or a loosening of a boundary. Rewording a
/// source diagnostic so that one of these slips through fails here.
const OFFERS: [&str; 8] = [
    "assume_trusted",
    "Declassify",
    "validator",
    "lower this",
    "vouch",
    "use it in a slot",
    "send a `",
    "print a `",
];

#[test]
fn no_message_of_a_trust_obligation_offers_a_repair() {
    let mut seen = Vec::new();
    for fixture in [
        "obligations_trust.osk",
        "classification_sink.osk",
        "classification_net.osk",
    ] {
        for (code, message, needs_human) in trust_messages(fixture) {
            for offer in OFFERS {
                assert!(
                    !message.contains(offer),
                    "{code} message offers `{offer}`: {message}"
                );
            }
            if needs_human {
                assert!(!message.ends_with(['.', ',', ';']), "{message}");
            }
            seen.push(code);
        }
    }
    for code in ["E0300", "E0321", "E0323", "E0328"] {
        assert!(
            seen.iter().any(|c| c == code),
            "{code} not covered: {seen:?}"
        );
    }
}

#[test]
fn a_requirement_is_a_requires_entry_with_a_next_step() {
    let package = package(&[(
        "main",
        "fn step(n: Int) -> Int\n    requires n > 0\n{\n    n - 1\n}\n\nfn main() {\n    let _ = step(1)\n}\n",
    )]);
    let report = check_package(&package, release());
    let list = requirements(&package, &report);
    assert_eq!(list.len(), 1, "{list:?}");
    assert!(!list[0].next_step.is_empty());
    let json = oska_check::obligations::to_json(&[], &list);
    assert!(
        json.contains("{\"kind\":\"requires\",\"callee\":\"step\""),
        "{json}"
    );
    assert!(json.contains("\"next_step\":"), "{json}");
    let _ = Kind::Todo;
}
