// SPDX-License-Identifier: Apache-2.0
//! The checker tracer (#34): type names resolve against the prelude, and
//! every function gets an authority report.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_authority, assert_errors, assert_fix, assert_ok, assert_report_json, check};

#[test]
fn a_capability_parameter_is_the_functions_authority() {
    assert_authority(
        "fn count(fs: FsRead, path: Path) -> Int { 0 }",
        "count",
        &["FsRead"],
        false,
    );
}

#[test]
fn a_function_without_capability_parameters_is_pure() {
    assert_authority("fn add(a: Int, b: Int) -> Int { a + b }", "add", &[], true);
}

#[test]
fn plain_data_containers_stay_pure() {
    assert_authority(
        "fn total(xs: List<Int>, label: Option<String>) -> Int { 0 }",
        "total",
        &[],
        true,
    );
}

#[test]
fn a_methods_receiver_counts_towards_its_authority() {
    assert_authority(
        "cap struct Logger { out: Stdout }\n\
         impl Logger {\n    fn log(self, line: String) { }\n}",
        "Logger.log",
        &["Stdout"],
        false,
    );
}

#[test]
fn a_method_on_plain_data_is_pure() {
    assert_authority(
        "struct Point { x: Int, y: Int }\n\
         impl Point {\n    fn sum(self) -> Int { 0 }\n}",
        "Point.sum",
        &[],
        true,
    );
}

#[test]
fn a_list_of_capabilities_carries_them() {
    assert_authority(
        "fn broadcast(outs: List<Stdout>) { }",
        "broadcast",
        &["Stdout"],
        false,
    );
}

#[test]
fn a_user_generic_container_is_expanded_through_its_argument() {
    assert_authority(
        "struct Box<T> { value: T }\nfn f(b: Box<Option<Clock>>) { }",
        "f",
        &["Clock"],
        false,
    );
}

#[test]
fn a_cap_struct_is_expanded_to_the_capabilities_in_its_fields() {
    assert_authority(
        "cap struct Ctx { out: Stdout, log: Logger, net: NetConnect }\n\
         cap struct Logger { err: Stderr, out: Stdout }\n\
         fn run(ctx: Ctx, n: Int) { }",
        "run",
        &["Stdout", "Stderr", "NetConnect"],
        false,
    );
}

#[test]
fn a_cap_enum_is_expanded_through_every_variant() {
    assert_authority(
        "cap enum Sink {\n    Console(Stdout),\n    File(FsWrite),\n    Nowhere,\n}\n\
         fn emit(sink: Sink) { }",
        "emit",
        &["Stdout", "FsWrite"],
        false,
    );
}

#[test]
fn a_recursive_cap_type_is_expanded_once() {
    assert_authority(
        "cap struct Chain { out: Stdout, next: Option<Chain> }\nfn f(c: Chain) { }",
        "f",
        &["Stdout"],
        false,
    );
}

#[test]
fn attenuated_capabilities_keep_their_names() {
    assert_authority(
        "fn serve(fs: FsRead, net: NetListen, out: FsWrite) { }",
        "serve",
        &["FsRead", "NetListen", "FsWrite"],
        false,
    );
}

#[test]
fn authority_is_a_set_across_parameters() {
    assert_authority(
        "fn f(a: Stdout, b: List<Stdout>, c: Env) { }",
        "f",
        &["Stdout", "Env"],
        false,
    );
}

#[test]
fn a_cap_fn_parameter_makes_a_function_impure() {
    assert_authority(
        "fn each(xs: List<Int>, f: cap fn(Int)) { }",
        "each",
        &[],
        false,
    );
}

#[test]
fn a_plain_fn_parameter_stays_pure() {
    assert_authority(
        "fn each(xs: List<Int>, f: fn(Int) -> Int) { }",
        "each",
        &[],
        true,
    );
}

#[test]
fn a_generic_parameter_is_pure_until_instantiated() {
    assert_authority("fn id<T>(x: T) -> T { x }", "id", &[], true);
}

#[test]
fn authority_is_reported_even_with_errors() {
    assert_authority("fn f(out: Stdout, x: Widget) { }", "f", &["Stdout"], false);
}

// ---- Name resolution -------------------------------------------------------

#[test]
fn prelude_names_resolve_without_imports() {
    assert_ok(
        "fn f(a: Stdin, b: Stdout, c: Stderr, d: Fs, e: FsRead, f: FsWrite,\n\
         \x20     g: Net, h: NetConnect, i: NetListen, j: Env, k: Clock,\n\
         \x20     l: Random, m: Args, p: Path) { }\n\
         fn g(a: Int, b: I8, c: I16, d: I32, e: I64, f: U8, g: U16, h: U32,\n\
         \x20     i: U64, j: Bool, k: String, l: ()) -> Result<Option<List<Int>>, IoError> { Ok(None) }",
    );
}

/// The types of ADR 0052 that left the bare prelude, with their module.
const MOVED: &[(&str, &str)] = &[
    ("Budget", "std.budget"),
    ("Reservation", "std.budget"),
    ("Allowance", "std.budget"),
    ("Spending", "std.budget"),
    ("OverBudget", "std.budget"),
    ("Sched", "std.sched"),
    ("Spawn", "std.proc"),
];

#[test]
fn a_moved_type_is_unknown_without_a_use_and_the_message_names_the_use() {
    for (name, module) in MOVED {
        let src = format!("fn f(x: {name}) {{ }}\n");
        assert_errors(&src, &[("E0200", name)]);
        let message = &check(&src).diagnostics[0].message;
        assert!(
            message.contains(&format!("use {module}.{{{name}}}")),
            "{name}: {message}"
        );
    }
}

#[test]
fn a_moved_type_resolves_after_a_use() {
    for (name, module) in MOVED {
        assert_ok(&format!("use {module}.{{{name}}}\nfn f(x: {name}) {{ }}\n"));
    }
    assert_ok("use std.proc\nuse std.sched\nfn f(a: proc.Spawn, b: sched.Sched) { }\n");
    assert_ok("use std.budget\nfn f(a: budget.Budget, b: budget.OverBudget) { }\n");
}

#[test]
fn a_program_may_declare_a_moved_name_it_does_not_import() {
    assert_ok("struct Budget { tokens: Int }\nfn f(b: Budget) -> Int { b.tokens }\n");
}

#[test]
fn an_empty_module_checks_cleanly() {
    assert_ok("");
}

#[test]
fn user_types_and_generics_resolve() {
    assert_ok(
        "struct Pair<A, B> { a: A, b: B }\n\
         enum Shape { Circle(Int), Empty }\n\
         fn first<T: Eq + Display>(p: Pair<T, Shape>) -> T { p.a }",
    );
}

#[test]
fn self_resolves_in_impls_and_traits() {
    assert_ok(
        "trait Named {\n    fn same(self, other: Self) -> Bool\n}\n\
         struct User { id: Int }\n\
         impl Named for User {\n    fn same(self, other: Self) -> Bool { true }\n}\n\
         impl From<Int> for User {\n    fn from(id: Int) -> Self { User(id: id) }\n}",
    );
}

#[test]
fn an_unknown_type_name_is_an_error() {
    assert_errors("fn f(x: Widget) -> Int { 0 }", &[("E0200", "Widget")]);
}

#[test]
fn every_unknown_name_is_reported() {
    assert_errors(
        "struct S { a: Foo, b: List<Bar> }\n\
         enum E { V(Baz) }\n\
         fn f<T: Qux>(x: fn(Quux) -> Corge) { }\n\
         const C: Grault = 1",
        &[
            ("E0200", "Foo"),
            ("E0200", "Bar"),
            ("E0200", "Baz"),
            ("E0200", "Qux"),
            ("E0200", "Quux"),
            ("E0200", "Corge"),
            ("E0200", "Grault"),
        ],
    );
}

#[test]
fn names_in_impls_and_traits_are_resolved() {
    assert_errors(
        "trait T {\n    fn m(self) -> Missing\n}\n\
         impl Unknown for Nowhere {\n    fn m(self, x: Gone) { }\n}",
        &[
            ("E0200", "Missing"),
            ("E0200", "Unknown"),
            ("E0200", "Nowhere"),
            ("E0200", "Gone"),
        ],
    );
}

#[test]
fn self_outside_an_impl_is_unknown() {
    assert_errors("fn f(x: Self) { }", &[("E0200", "Self")]);
}

#[test]
fn a_generic_parameter_is_scoped_to_its_declaration() {
    assert_errors("fn f<T>(x: T) { }\nfn g(x: T) { }", &[("E0200", "T")]);
}

#[test]
fn a_qualified_type_path_is_unknown() {
    // A `use` brings a module's items in unqualified; no path resolves.
    assert_errors("fn f(q: sql.Query) { }", &[("E0200", "sql.Query")]);
}

#[test]
fn an_unknown_name_suggests_the_closest_one() {
    let report = common::check("fn f(path: Pth) { }");
    assert_eq!(
        report.diagnostics[0].message,
        "unknown type `Pth`; did you mean `Path`?"
    );
}

#[test]
fn the_fix_replaces_a_misspelled_type_with_the_closest_name() {
    assert_fix(
        "fn greet(out: Stdotu, name: Strng) { }",
        "E0200",
        "fn greet(out: Stdout, name: Strng) { }",
    );
    assert_fix(
        "struct Config { path: Path, retries: Itn }",
        "E0200",
        "struct Config { path: Path, retries: Int }",
    );
}

#[test]
fn the_fix_can_suggest_a_user_type_or_generic() {
    assert_fix(
        "struct Account { id: Int }\nfn load(a: Acount) { }",
        "E0200",
        "struct Account { id: Int }\nfn load(a: Account) { }",
    );
    assert_fix(
        "fn keep<Item>(x: Iten) { }",
        "E0200",
        "fn keep<Item>(x: Item) { }",
    );
}

#[test]
fn a_name_far_from_every_declaration_has_no_fix() {
    let report = common::check("fn f(x: Zzyzx) { }");
    assert_eq!(report.diagnostics[0].message, "unknown type `Zzyzx`");
    assert_eq!(report.diagnostics[0].fix, None);
}

#[test]
fn an_unknown_trait_suggests_a_trait() {
    assert_fix(
        "fn f<T: Dispaly>(x: T) { }",
        "E0200",
        "fn f<T: Display>(x: T) { }",
    );
}

#[test]
fn a_trait_is_not_a_type() {
    assert_errors("fn show(x: Display) { }", &[("E0201", "Display")]);
}

#[test]
fn a_type_is_not_a_trait() {
    assert_errors(
        "fn f<T: Int>(x: T) { }\nstruct P { }\nimpl String for P { }",
        &[("E0201", "Int"), ("E0201", "String")],
    );
}

#[test]
fn a_type_declared_twice_is_an_error() {
    assert_errors(
        "struct Point { x: Int }\nenum Point { A }",
        &[("E0202", "Point")],
    );
}

#[test]
fn a_prelude_name_cannot_be_redeclared() {
    // A user `Stdout` would otherwise shadow the built-in capability.
    assert_errors(
        "struct Stdout { fd: Int }\ntrait Display { }\nenum Bool { Yes, No }",
        &[("E0202", "Stdout"), ("E0202", "Display"), ("E0202", "Bool")],
    );
}

#[test]
fn a_parse_error_is_reported_with_no_functions() {
    let report = common::check("fn f( { }");
    assert_eq!(report.diagnostics.len(), 1);
    assert!(report.diagnostics[0].code.starts_with("E01"));
    assert!(report.functions.is_empty());
}

// ---- The JSON report: {"diagnostics", "functions", "audit", "attenuations"} ------------------

#[test]
fn a_clean_module_reports_only_authority() {
    assert_report_json(
        "cap struct Logger { out: Stdout }\n\
         impl Logger {\n    fn log(self, line: String) { }\n}\n\
         fn run(log: Logger, fs: FsRead, n: Int) { }\n\
         fn add(a: Int, b: Int) -> Int { a + b }",
        r#"{
            "diagnostics": [],
            "functions": [
                {"name": "Logger.log", "authority": ["Stdout"],
                 "via": [{"param": "self", "capabilities": ["Stdout"]}],
                 "pure": false},
                {"name": "run", "authority": ["Stdout", "FsRead"],
                 "via": [{"param": "log", "capabilities": ["Stdout"]},
                         {"param": "fs", "capabilities": ["FsRead"]}],
                 "pure": false},
                {"name": "add", "authority": [], "via": [], "pure": true}
            ],
            "audit": [],
            "attenuations": [],
            "contracts": [],
            "contract_counts": {"runtime-checked": 0, "proved": 0, "counterexample": 0}
        }"#,
    );
}

#[test]
fn diagnostics_use_the_shared_envelope_with_their_fix() {
    assert_report_json(
        "fn f(x: Strng) { }",
        r#"{
            "diagnostics": [
                {"code": "E0200",
                 "message": "unknown type `Strng`; did you mean `String`?",
                 "span": {"start": 8, "end": 13},
                 "severity": "error",
                 "url": "https://oskalang.dev/codes/E0200",
                 "fix": {"message": "replace with `String`",
                         "edits": [{"span": {"start": 8, "end": 13},
                                    "replacement": "String"}],
                         "applicability": "maybe"},
                 "related": [],
                 "suggestions": []}
            ],
            "functions": [
                {"name": "f", "authority": [], "via": [], "pure": true}
            ],
            "audit": [],
            "attenuations": [],
            "contracts": [],
            "contract_counts": {"runtime-checked": 0, "proved": 0, "counterexample": 0}
        }"#,
    );
}

#[test]
fn a_cap_fn_parameter_is_listed_in_via_without_capabilities() {
    assert_report_json(
        "fn each(f: cap fn(Int)) { }",
        r#"{
            "diagnostics": [],
            "functions": [
                {"name": "each", "authority": [],
                 "via": [{"param": "f", "capabilities": []}],
                 "pure": false}
            ],
            "audit": [],
            "attenuations": [],
            "contracts": [],
            "contract_counts": {"runtime-checked": 0, "proved": 0, "counterexample": 0}
        }"#,
    );
}

#[test]
fn a_trait_default_method_is_in_the_authority_report() {
    assert_authority(
        "trait Log {\n    fn log(self, out: Stdout) {\n        let _ = out.println(\"x\")\n    }\n    \
         fn level(self) -> Int\n}",
        "Log.log",
        &["Stdout"],
        false,
    );
}

// ---- The bare prelude (ADR 0052) -------------------------------------------

use oska_check::api::{module_items, toolchain_items, ApiItem, Kind, PRELUDE};
use oska_check::builtins::prelude_std_names;

/// The bare prelude names, read from the checker at run time: every `pub`
/// function, type and trait of `prelude.osk`, and the names of the `std`
/// modules that the prelude brings in (`Map`, `Set`, ...). A name that
/// leaves the bare prelude leaves this list with no edit here.
fn bare_names() -> Vec<ApiItem> {
    let all = toolchain_items();
    let top_level = |item: &ApiItem| {
        matches!(
            item.kind,
            Kind::Fn | Kind::Struct | Kind::Enum | Kind::Trait | Kind::Capability
        )
    };
    let mut bare: Vec<ApiItem> = all
        .iter()
        .filter(|i| i.module == PRELUDE && top_level(i))
        .cloned()
        .collect();
    for (module, names) in prelude_std_names() {
        for name in *names {
            let found = all
                .iter()
                .find(|i| i.module == *module && i.name == *name && top_level(i));
            bare.push(
                found
                    .unwrap_or_else(|| panic!("the prelude name {name} is not in {module}"))
                    .clone(),
            );
        }
    }
    bare
}

/// The bare names with no doc comment: the reference's description of an
/// item is the comment block directly above it.
fn undocumented(items: &[ApiItem]) -> Vec<String> {
    items
        .iter()
        .filter(|i| i.description.trim().is_empty())
        .map(|i| format!("{}::{}", i.module, i.name))
        .collect()
}

/// Bare free functions that do I/O. A function that reaches a capability
/// does I/O through it. A function the runtime implements (no body in
/// `prelude.osk`) can do I/O with no capability, so it must be listed in
/// `runtime_no_io` after its implementation is read.
fn io_functions(items: &[ApiItem], runtime_no_io: &[&str]) -> Vec<String> {
    let body_less = body_less_prelude_functions();
    items
        .iter()
        .filter(|i| i.kind == Kind::Fn)
        .filter(|i| {
            !i.capabilities.is_empty()
                || (i.module == PRELUDE
                    && body_less.contains(&i.name)
                    && !runtime_no_io.contains(&i.name.as_str()))
        })
        .map(|i| format!("{}::{}", i.module, i.name))
        .collect()
}

/// The names of the prelude's free functions that have no body: the
/// runtime implements them.
fn body_less_prelude_functions() -> Vec<String> {
    use oska_syntax::ast::ItemKind;
    let module =
        oska_syntax::parse_prelude(include_str!("../src/prelude.osk")).expect("the prelude parses");
    module
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Fn(f) if f.body.is_none() => Some(f.name.name.clone()),
            _ => None,
        })
        .collect()
}

/// Runtime-implemented bare functions that touch no system call and
/// reach no capability. `dbg` is the one exception to ADR 0052's "no I/O"
/// rule: it writes a debug line to stderr through the host (ADR 0002 makes
/// it an error under `--release`). Shrink this list, never grow it
/// without reading the function's implementation in `oska-run`.
const RUNTIME_NO_IO: &[&str] = &[
    "todo",
    "dbg",
    "map_entry_limit",
    "map_probe_limit",
    "deque_item_limit",
];

#[test]
fn the_bare_prelude_names_are_found() {
    let names: Vec<String> = bare_names().into_iter().map(|i| i.name).collect();
    for expected in ["Option", "List", "Stdout", "Eq", "Map", "SortedSet"] {
        assert!(names.iter().any(|n| n == expected), "{expected}: {names:?}");
    }
}

#[test]
fn every_bare_prelude_name_has_a_doc_comment() {
    let missing = undocumented(&bare_names());
    assert!(
        missing.is_empty(),
        "bare prelude names with no comment block directly above them: {missing:#?}"
    );
}

#[test]
fn a_bare_name_with_no_doc_comment_is_found() {
    let items = module_items(
        "fixture",
        "// Has one.\npub struct A { x: Int }\n\npub struct B { x: Int }\n\
         // Has a comment, but a blank line splits it off.\n\n\
         pub fn c() -> Int\n",
    )
    .expect("the fixture parses");
    let tops: Vec<ApiItem> = items
        .into_iter()
        .filter(|i| i.kind != Kind::Module)
        .collect();
    assert_eq!(undocumented(&tops), ["fixture::B", "fixture::c"]);
}

#[test]
fn no_bare_prelude_name_is_a_function_that_does_io() {
    let found = io_functions(&bare_names(), RUNTIME_NO_IO);
    assert!(found.is_empty(), "bare functions that do I/O: {found:#?}");
}

#[test]
fn a_bare_function_that_reaches_a_system_call_is_found() {
    let items = module_items(
        "fixture",
        "// Reads through a capability.\npub fn slurp(fs: FsRead) -> Int\n\
         // Pure.\npub fn add(a: Int, b: Int) -> Int { a + b }\n",
    )
    .expect("the fixture parses");
    assert_eq!(io_functions(&items, &[]), ["fixture::slurp"]);
}

#[test]
fn a_runtime_function_not_listed_as_free_of_io_is_found() {
    // `todo` has no body: the runtime implements it, so only the list
    // says that it does no I/O.
    let all = bare_names();
    assert_eq!(
        io_functions(
            &all,
            &[
                "dbg",
                "map_entry_limit",
                "map_probe_limit",
                "deque_item_limit"
            ]
        ),
        ["prelude::todo"]
    );
}

// ADR 0052: `TestContext` and the approval types leave the bare prelude.

#[test]
fn a_test_body_uses_t_and_its_approver_with_no_import() {
    assert_ok(
        "test \"t needs no use\" {\n    t.assert(true)\n    t.answer_approval(true)\n    \
         let asked = t.approvals_asked()\n    t.assert_eq(asked.len(), 0)\n    \
         let _ = t.approver.confirm(\"go\", [])\n}",
    );
}

#[test]
fn a_helper_that_takes_t_needs_the_import() {
    assert_ok(
        "use std.test.{TestContext}\nfn check(t: TestContext) {\n    t.assert(true)\n}\n\
         test \"helper\" {\n    check(t)\n}",
    );
    assert_errors(
        "fn check(t: TestContext) {\n    t.assert(true)\n}\ntest \"helper\" {\n    check(t)\n}",
        &[("E0340", "TestContext")],
    );
}

#[test]
fn an_approval_type_without_use_says_which_module_to_import() {
    for name in ["Approver", "Approval", "ApprovalRequest", "ApprovalError"] {
        let report = common::check(&format!("fn f(x: {name}) {{ }}"));
        let message = report
            .diagnostics
            .iter()
            .map(|d| d.message.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            message.contains("use std.approval"),
            "{name}: expected the module to import in {message:?}"
        );
    }
}

#[test]
fn an_approver_constructor_call_without_use_says_which_module_to_import() {
    assert_errors(
        "fn main(stdin: Stdin, stderr: Stderr) {\n    let _ = Approver.terminal(stdin, stderr)\n}",
        &[("E0221", "Approver")],
    );
}

#[test]
fn a_test_does_not_make_the_moved_names_bare() {
    assert_errors(
        "test \"bare\" {\n    let r: ApprovalRequest = t.approvals_asked().at(0)\n}",
        &[("E0340", "ApprovalRequest")],
    );
}

#[test]
fn use_std_test_and_std_approval_resolve() {
    assert_ok("use std.test.{TestContext}\nuse std.approval\nfn f(t: TestContext, a: approval.Approver) { }");
}

// ADR 0052: the limit functions of `std.map` and `std.deque` are named
// only by std modules. A user program that names one gets the unknown-name
// error, and the panic codes do not change.
#[test]
fn the_limit_names_are_unknown_in_a_user_program() {
    for name in ["map_entry_limit", "map_probe_limit", "deque_item_limit"] {
        let src = format!("fn f() {{\n    {name}()\n}}");
        assert_errors(&src, &[("E0221", name)]);
    }
}
