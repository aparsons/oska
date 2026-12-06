// SPDX-License-Identifier: Apache-2.0
//! What the checker knows about the prelude's built-in types and traits,
//! for backends: the one source of which types are capabilities, which
//! `std` modules exist, what a `TestContext` holds, and the names of the
//! types and trait methods a backend treats specially. The integer types
//! are [`crate::program::IntType`].
//!
//! Everything here is read from the prelude and `std` sources the checker
//! embeds, or is one of the checker's own name constants, so a backend
//! never keeps a list of its own that could drift from the language.

use std::sync::OnceLock;

use oska_syntax::ast::{ItemKind, TypeKind};

use crate::collect::field_types;
use crate::prelude;

pub use crate::ty::{
    ARGS, BOOL, DISPLAY, EQ, FLOAT, FROM, HASH, INT, LIST, OPTION, ORD, RANGE, RESULT, SCOPE,
    SECRET, STRING, TEST_CONTEXT,
};

/// The prelude's `Ordering`, which `cmp` returns (ADR 0034).
pub const ORDERING: &str = "Ordering";

/// The prelude's `Task`, which `Scope.spawn` returns.
pub const TASK: &str = "Task";

/// The prelude's `Bytes`, a packed buffer laid out by each backend.
pub const BYTES: &str = "Bytes";

/// `std.approval`'s `Approver`, a `cap struct` of `Stdin` and `Stderr`:
/// `t.approver` is one, which each backend builds for a test.
pub const APPROVER: &str = "Approver";

/// The prelude's `Declassify`, the capability that lowers a classification
/// (ADR 0029), and `ClassLevel`, the enum of the level it lowers to.
pub const DECLASSIFY: &str = "Declassify";
pub const CLASS_LEVEL: &str = "ClassLevel";

/// `std.sched`'s `Sched`, which `t.sched` is.
pub const SCHED: &str = "Sched";

/// `std.approval`'s `Approval`: each backend keeps whether it was used in
/// its runtime, and `dbg` shows `<approval>`.
pub const APPROVAL: &str = "Approval";

/// The prelude's `Reservation`, a `Budget`'s reservation: each backend
/// keeps what it holds in its runtime, and `dbg` shows `<reservation>`.
pub const RESERVATION: &str = "Reservation";

/// The prelude's `Path`.
pub const PATH: &str = "Path";
/// The prelude's `IoError`, the error of every I/O operation.
pub const IO_ERROR: &str = "IoError";

/// The variants of `Option` and `Result`.
pub const SOME: &str = "Some";
pub const NONE: &str = "None";
pub const OK: &str = "Ok";
pub const ERR: &str = "Err";

/// A trait's method, by name: what generic code calls on a value whose
/// type only the runtime knows (`program::Callee::Trait`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraitMethod {
    pub trait_name: &'static str,
    pub method: &'static str,
}

/// `Eq.eq`: `==` on a type that is not built in.
pub const EQ_EQ: TraitMethod = TraitMethod {
    trait_name: EQ,
    method: "eq",
};

/// `Ord.cmp`: what the `Ord` of an `Option` or a `List` calls on each item.
pub const ORD_CMP: TraitMethod = TraitMethod {
    trait_name: ORD,
    method: "cmp",
};

/// `Hash.hash`: what a derived `Hash`, and the `Hash` of an `Option` or a
/// `List`, call on each field or item.
pub const HASH_HASH: TraitMethod = TraitMethod {
    trait_name: HASH,
    method: "hash",
};

/// `Display.to_string`: interpolation, and `main`'s error on failure.
pub const DISPLAY_TO_STRING: TraitMethod = TraitMethod {
    trait_name: DISPLAY,
    method: "to_string",
};

/// The name of every built-in capability, the structs of the prelude and
/// the `std` modules marked `#[capability]`, in declaration order.
pub fn capabilities() -> &'static [&'static str] {
    static CAPABILITIES: OnceLock<Vec<&'static str>> = OnceLock::new();
    CAPABILITIES.get_or_init(|| {
        prelude::capability_items()
            .filter(|item| item.attributes.iter().any(|a| a.name.name == "capability"))
            .filter_map(prelude::item_name)
            .collect()
    })
}

/// How many `std` modules this process has parsed so far: a check parses
/// only the ones it needs, and a test holds it to that.
#[doc(hidden)]
pub fn parsed_std_modules() -> usize {
    prelude::parsed_std_modules()
}

/// Whether the type named `name` is a built-in capability.
pub fn is_capability(name: &str) -> bool {
    capabilities().contains(&name)
}

/// The `std` modules written in Oska whose `pub` names are prelude names,
/// each with those names: `("std.map", ["Map", "Entry"])`. A program
/// writes them with no `use`.
pub fn prelude_std_names() -> &'static [(&'static str, &'static [&'static str])] {
    prelude::PRELUDE_STD
}

/// The path of every `std` module a program can import, such as
/// `std.sql`.
pub fn std_modules() -> impl Iterator<Item = &'static str> {
    prelude::STD_MODULES.iter().map(|m| m.path)
}

/// The `std` module that the imported path `path` is in: `std.sql` for
/// `std.sql` itself or for `std.sql.Db`.
pub fn std_module_of(path: &str) -> Option<&'static str> {
    std_modules().find(|m| {
        path == *m
            || path
                .strip_prefix(m)
                .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// The type of each field of `std.test`'s `TestContext`, `t` in a test,
/// in declaration order: its built-in capabilities, such as `Fs`, and
/// the [`APPROVER`] `t.approver`.
pub fn test_context_fields() -> &'static [&'static str] {
    static FIELDS: OnceLock<Vec<&'static str>> = OnceLock::new();
    FIELDS.get_or_init(|| {
        #[expect(
            clippy::expect_used,
            reason = "the prelude is compiled in and declares `TestContext`, so it is never untrusted input"
        )]
        let decl = prelude::std_module("std.test")
            .expect("`std.test` exists")
            .module()
            .items
            .iter()
            .find_map(|item| match &item.kind {
                ItemKind::Struct(s) if s.name.name == TEST_CONTEXT => Some(s),
                _ => None,
            })
            .expect("`std.test` declares `TestContext`");
        field_types(&decl.fields)
            .into_iter()
            .map(|ty| match &ty.kind {
                #[expect(
                    clippy::expect_used,
                    reason = "a path type has at least one segment, and the prelude is compiled in"
                )]
                TypeKind::Path { segments, .. } => segments
                    .last()
                    .map(|s| s.name.as_str())
                    .expect("a path has a segment"),
                #[expect(
                    clippy::panic,
                    reason = "the prelude is compiled in, and a test pins that every `TestContext` field is a path type"
                )]
                other => panic!("`TestContext` holds a field of type {other:?}"),
            })
            .collect()
    })
}

/// Whether the prelude method `type_name.method` is written in Oska in
/// `std.core` (ADR 0034): a call of it is a call of a function of the
/// program, so no backend has an intrinsic for it.
pub fn is_core_method(type_name: &str, method: &str) -> bool {
    crate::prelude::core_function(type_name, method).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_capabilities_are_the_preludes_marked_structs() {
        let found = capabilities();
        for expected in ["Stdin", "Stdout", "Fs", "FsRead", "Net", "Spawn", "Sched"] {
            assert!(found.contains(&expected), "{expected} in {found:?}");
        }
        assert!(!found.contains(&"Connection"), "a `cap struct` is not one");
        for host in ["HostConnect", "LoopbackListen"] {
            assert!(found.contains(&host), "{host} in {found:?}");
        }
        assert!(!found.contains(&ARGS));
    }

    #[test]
    fn a_path_names_the_std_module_it_is_in() {
        assert_eq!(std_module_of("std.sql"), Some("std.sql"));
        assert_eq!(std_module_of("std.sql.Db"), Some("std.sql"));
        assert_eq!(std_module_of("std.sqlite"), None);
    }

    #[test]
    fn a_test_context_holds_its_capabilities_in_order() {
        assert_eq!(
            test_context_fields(),
            ["Fs", "Clock", "Random", "Stdout", "Budget", "Approver", "Net", "Sched"]
        );
    }
}
