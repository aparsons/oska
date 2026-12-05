// SPDX-License-Identifier: Apache-2.0
//! Classification on text and bytes (#771, spec #770, ADR 0029): text is
//! `Public`, `Internal`, `Confidential` or `Restricted`, written
//! `Classified<String, Confidential>`. A classification flows one way, into
//! a slot of the same or a higher level (`E0321` otherwise). A prelude
//! operation gives its result the highest classification of its inputs,
//! so no route launders a label, and an `Int` or a `Bool` made by
//! inspecting classified text is unclassified. Trust is a separate flag.

mod common;

use common::{assert_errors, assert_ok, check};

/// Assert that `src` reports one `E0321` at `text`, whose message
/// contains each of `fragments`.
fn assert_lost(src: &str, text: &str, fragments: &[&str]) {
    assert_errors(src, &[("E0321", text)]);
    let message = &check(src).diagnostics[0].message;
    for fragment in fragments {
        assert!(message.contains(fragment), "{fragment} in {message}");
    }
}

/// A program with `fn keep(s: String)`, a `Public` slot, and `body`.
fn with_keep(body: &str) -> String {
    format!("fn keep(s: String) {{\n}}\n{body}")
}

// ---- The flow rule -----------------------------------------------------------

#[test]
fn plain_text_is_public_and_programs_without_a_level_check_unchanged() {
    assert_ok(&with_keep(
        "fn f(a: String, b: Untrusted<String>) -> Untrusted<String> {\n    keep(a)\n    \"{a} {b}\"\n}",
    ));
}

#[test]
fn text_flows_into_the_same_or_a_higher_classification() {
    assert_ok(
        "fn internal(s: Classified<String, Internal>) {\n}\n\
         fn confidential(s: Classified<String, Confidential>) {\n}\n\
         fn restricted(s: Classified<String, Restricted>) {\n}\n\
         fn f(p: String, i: Classified<String, Internal>, c: Classified<String, Confidential>) {\n    \
         internal(p)\n    internal(i)\n    confidential(p)\n    confidential(i)\n    confidential(c)\n    \
         restricted(p)\n    restricted(i)\n    restricted(c)\n}",
    );
}

#[test]
fn text_is_refused_in_a_lower_classification_and_the_error_names_both() {
    assert_lost(
        &with_keep("fn f(email: Classified<String, Confidential>) {\n    keep(email)\n}"),
        "email",
        &[
            "`email`",
            "`Confidential`",
            "`Public`",
            "Classified<String, Confidential>",
        ],
    );
    assert_lost(
        "fn keep(s: Classified<String, Internal>) {\n}\n\
         fn f(card: Classified<String, Restricted>) {\n    keep(card)\n}",
        "card",
        &["`card`", "`Restricted`", "`Internal`"],
    );
    assert_lost(
        "fn keep(s: Classified<String, Confidential>) {\n}\n\
         fn f(note: Classified<String, Restricted>) {\n    keep(note)\n}",
        "note",
        &["`Restricted`", "`Confidential`"],
    );
}

#[test]
fn a_return_type_and_a_let_annotation_are_slots_too() {
    assert_lost(
        "fn f(c: Classified<String, Confidential>) -> String {\n    c\n}",
        "c",
        &["`Confidential`", "`Public`"],
    );
    assert_lost(
        "fn f(c: Classified<String, Restricted>) {\n    let x: Classified<String, Internal> = c\n}",
        "c",
        &["`Restricted`", "`Internal`"],
    );
}

#[test]
fn bytes_carry_a_classification_too() {
    assert_ok(
        "fn keep(b: Classified<Bytes, Confidential>) {\n}\n\
         fn f(b: Bytes, c: Classified<Bytes, Confidential>) {\n    keep(b)\n    keep(c)\n}",
    );
    assert_lost(
        "fn keep(b: Bytes) {\n}\nfn f(c: Classified<Bytes, Internal>) {\n    keep(c)\n}",
        "c",
        &["`Internal`", "`Public`"],
    );
}

#[test]
fn an_if_joins_to_the_higher_classification() {
    assert_lost(
        &with_keep(
            "fn f(p: String, c: Classified<String, Confidential>, yes: Bool) {\n    \
             let x = if yes { p } else { c }\n    keep(x)\n}",
        ),
        "x",
        &["`Confidential`"],
    );
}

#[test]
fn a_var_assigned_classified_text_later_is_refused_in_a_lower_slot() {
    assert_lost(
        &with_keep(
            "fn f(c: Classified<String, Restricted>) {\n    var x = \"a\"\n    keep(x)\n    x = c\n}",
        ),
        "c",
        &["`Restricted`"],
    );
}

// ---- Operations follow classification ---------------------------------------

#[test]
fn a_text_operation_gives_the_highest_classification_of_its_inputs() {
    assert_lost(
        &with_keep("fn f(c: Classified<String, Confidential>) {\n    keep(c.trim())\n}"),
        "c.trim()",
        &["`Confidential`"],
    );
    assert_lost(
        &with_keep(
            "fn f(p: String, c: Classified<String, Internal>) {\n    keep(p.replace(\"a\", c))\n}",
        ),
        "p.replace(\"a\", c)",
        &["`Internal`"],
    );
    assert_ok(
        "fn keep(s: Classified<String, Confidential>) {\n}\n\
         fn f(p: String, c: Classified<String, Internal>) {\n    keep(p.replace(\"a\", c))\n}",
    );
}

#[test]
fn int_and_bool_results_of_inspecting_classified_text_are_unclassified() {
    assert_ok(
        "fn keep(n: Int, yes: Bool) {\n}\n\
         fn f(c: Classified<String, Restricted>) {\n    \
         keep(c.len(), c.contains(\"x\"))\n    \
         match c.parse_int() {\n        Some(n) => keep(n, c.is_empty())\n        None => {}\n    }\n}",
    );
}

#[test]
fn a_classified_value_stays_unclassified_in_an_option_of_its_length() {
    assert_ok(
        "fn keep(found: Option<Int>) {\n}\n\
         fn f(c: Classified<String, Confidential>) {\n    keep(c.find(\"@\"))\n}",
    );
}

// ---- Attacks: laundering a label ----------------------------------------------

#[test]
fn attack_a_slice_cannot_launder_a_label() {
    assert_lost(
        &with_keep("fn f(c: Classified<String, Confidential>) {\n    keep(c.slice(0, 3))\n}"),
        "c.slice(0, 3)",
        &["`Confidential`"],
    );
}

#[test]
fn attack_bytes_slices_and_text_cannot_launder_a_label() {
    assert_lost(
        "fn keep(b: Bytes) {\n}\nfn f(c: Classified<Bytes, Restricted>) {\n    keep(c.slice(0, 1))\n}",
        "c.slice(0, 1)",
        &["`Restricted`"],
    );
    assert_lost(
        &with_keep(
            "fn f(c: Classified<Bytes, Confidential>) {\n    match c.to_text() {\n        Some(t) => keep(t)\n        None => {}\n    }\n}",
        ),
        "t",
        &["`Confidential`"],
    );
    assert_lost(
        &with_keep(
            "fn f(c: Classified<String, Internal>) {\n    let b = c.to_bytes()\n    match b.to_text() {\n        Some(t) => keep(t)\n        None => {}\n    }\n}",
        ),
        "t",
        &["`Internal`"],
    );
}

#[test]
fn attack_a_list_cannot_launder_a_label() {
    assert_lost(
        &with_keep(
            "fn f(c: Classified<String, Confidential>) {\n    let items = [c]\n    keep(items.at(0))\n}",
        ),
        "items.at(0)",
        &["`Confidential`"],
    );
    assert_lost(
        &with_keep("fn f(items: List<Classified<String, Restricted>>) {\n    keep(items.at(0))\n}"),
        "items.at(0)",
        &["`Restricted`"],
    );
    assert_lost(
        &with_keep(
            "fn f(c: Classified<String, Confidential>) {\n    var items = [\"a\"]\n    items.push(c)\n    keep(items.at(1))\n}",
        ),
        "items.at(1)",
        &["`Confidential`"],
    );
}

#[test]
fn attack_a_split_cannot_launder_a_label() {
    assert_lost(
        &with_keep(
            "fn f(c: Classified<String, Confidential>) {\n    let parts = c.split(\",\")\n    keep(parts.at(0))\n}",
        ),
        "parts.at(0)",
        &["`Confidential`"],
    );
}

#[test]
fn attack_a_struct_cannot_launder_a_label() {
    let program = |read: &str| {
        with_keep(&format!(
            "struct User {{\n    email: Classified<String, Confidential>\n}}\n\
             fn f(c: Classified<String, Confidential>) {{\n    let u = User(email: c)\n    {read}\n}}"
        ))
    };
    assert_lost(&program("keep(u.email)"), "u.email", &["`Confidential`"]);
    // A field declared `Public` refuses the value at the constructor.
    assert_lost(
        &with_keep(
            "struct Open {\n    name: String\n}\n\
             fn f(c: Classified<String, Confidential>) {\n    let o = Open(name: c)\n    keep(o.name)\n}",
        ),
        "c",
        &["`Confidential`", "`Public`"],
    );
}

#[test]
fn attack_a_struct_that_holds_classified_text_cannot_launder_it_by_display() {
    assert_lost(
        &with_keep(
            "struct User {\n    email: Classified<String, Confidential>\n}\n\
             impl Display for User {\n    fn to_string(self) -> String {\n        \"user\"\n    }\n}\n\
             fn f(u: User) {\n    keep(\"{u}\")\n}",
        ),
        "\"{u}\"",
        &["`Confidential`"],
    );
}

#[test]
fn attack_a_generic_cannot_launder_a_label() {
    assert_lost(
        &with_keep(
            "fn show<T: Display>(x: T) -> Untrusted<String> {\n    \"{x}\"\n}\n\
             fn take(s: Untrusted<String>) {\n}\n\
             fn f(c: Classified<String, Confidential>) {\n    take(show(c))\n}",
        ),
        "show(c)",
        &["`Confidential`"],
    );
    assert_lost(
        &with_keep(
            "fn same<T>(x: T) -> T {\n    x\n}\n\
             fn f(c: Classified<String, Restricted>) {\n    keep(same(c))\n}",
        ),
        "c",
        &["`Restricted`"],
    );
}

#[test]
fn attack_string_interpolation_cannot_launder_a_label() {
    assert_lost(
        &with_keep("fn f(c: Classified<String, Confidential>) {\n    keep(\"user: {c}\")\n}"),
        "\"user: {c}\"",
        &["`Confidential`"],
    );
    assert_lost(
        &with_keep("fn f(p: String, c: Classified<String, Internal>) {\n    keep(\"{p} {c}\")\n}"),
        "\"{p} {c}\"",
        &["`Internal`"],
    );
    assert_ok(
        "fn keep(s: Classified<String, Confidential>) {\n}\n\
         fn f(c: Classified<String, Internal>) {\n    keep(\"user: {c}\")\n}",
    );
}

#[test]
fn attack_an_option_a_match_and_a_closure_cannot_launder_a_label() {
    assert_lost(
        &with_keep(
            "fn f(o: Option<Classified<String, Confidential>>) {\n    match o {\n        Some(x) => keep(x)\n        None => {}\n    }\n}",
        ),
        "x",
        &["`Confidential`"],
    );
    assert_lost(
        &with_keep(
            "fn f(c: Classified<String, Confidential>) {\n    let g = || c\n    keep(g())\n}",
        ),
        "g()",
        &["`Confidential`"],
    );
}

// ---- Trust and classification are independent ----------------------------------

#[test]
fn a_value_can_be_untrusted_and_classified_at_once_with_each_rule_its_own_code() {
    assert_errors(
        "fn keep(s: Classified<String, Confidential>) {\n}\n\
         fn f(a: Untrusted<Classified<String, Confidential>>) {\n    keep(a)\n}",
        &[("E0300", "a")],
    );
    assert_lost(
        "fn keep(s: Untrusted<String>) {\n}\n\
         fn f(a: Untrusted<Classified<String, Confidential>>) {\n    keep(a)\n}",
        "a",
        &["`Confidential`"],
    );
    assert_ok(
        "fn keep(s: Classified<Untrusted<String>, Restricted>) {\n}\n\
         fn f(a: Untrusted<Classified<String, Confidential>>) {\n    keep(a)\n}",
    );
}

#[test]
fn a_secret_behaves_as_before() {
    assert_ok("fn f(k: Secret<Bytes>) -> Int {\n    k.len()\n}");
    assert_errors(
        "fn f(k: Secret<String>) {\n    let s = \"{k}\"\n}",
        &[("E0350", "{k}")],
    );
}

// ---- Spelling ------------------------------------------------------------------

#[test]
fn classified_marks_text_and_bytes_with_one_of_four_levels() {
    assert_errors(
        "fn f(n: Classified<Int, Internal>) {\n}",
        &[("E0322", "Classified<Int, Internal>")],
    );
    assert_errors(
        "fn f(n: Classified<String, Secret>) {\n}",
        &[("E0322", "Classified<String, Secret>")],
    );
    assert_errors(
        "fn f(n: Classified<String>) {\n}",
        &[("E0322", "Classified<String>")],
    );
    assert_ok("fn f(n: List<Classified<String, Restricted>>) {\n}");
}

#[test]
fn the_level_names_stay_free_for_programs_to_declare() {
    assert_ok(
        "enum Tier {\n    Public,\n    Internal,\n}\nstruct Confidential {\n    n: Int\n}\n\
         fn f(t: Tier, c: Confidential) -> Int {\n    c.n\n}",
    );
}
