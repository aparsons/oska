// SPDX-License-Identifier: Apache-2.0
//! Privacy below the item, across a package's modules: a struct's field
//! without `pub`, an inherent method without `pub(pkg)` or `pub`, and a
//! private trait's methods are for the module that declares them.
//! Linking (`link.rs`) checks every name a module writes; these are
//! reached through a value's type instead, so the body checks them where
//! it resolves a field, a method or a constructor. Each is reported as a
//! private item is (`E0206`), with a fix in the declaring file.
//!
//! A single file is one module, so nothing here applies to it.

use oska_syntax::ast::Visibility;
use oska_syntax::{Diagnostic, Edit, Span};

use super::Body;
use crate::codes;
use crate::items::{Declared, FnSig};
use crate::link;

impl Body<'_, '_, '_> {
    /// The module of the code being checked.
    fn here(&self) -> &str {
        &self.out.module
    }

    /// The module that declares what starts at `offset`, when it is not
    /// the module being checked.
    fn foreign(&self, offset: usize) -> Option<String> {
        let module = self.out.modules.at(offset);
        (module != self.here()).then(|| module.to_string())
    }

    /// Where a visibility marker goes in `declared`: after its attributes.
    fn marker_at(&self, declared: &Declared) -> usize {
        declared.marker_at(self.src)
    }

    /// Report the use at `span` of `what`, private to `module`, with a fix
    /// that inserts `marker` at `at`.
    fn private(&mut self, what: &str, module: &str, marker: &str, at: usize, span: Span) {
        if link::is_std_path(module) {
            // A `std` module's privacy is not the program's to change.
            self.out.diagnostics.push(Diagnostic::new(
                codes::PRIVATE_TO_MODULE,
                format!("{what} is private to `{module}`"),
                span,
            ));
            return;
        }
        let shown = marker.trim_end();
        let diagnostic = Diagnostic::new(
            codes::PRIVATE_ITEM,
            format!(
                "{what} is private to `{}.{module}`; mark it `{shown}` to use it from other \
                 modules of the package",
                link::PKG
            ),
            span,
        )
        .with_fix(format!("mark it `{shown}`"), vec![Edit::insert(at, marker)]);
        self.out.diagnostics.push(diagnostic);
    }

    /// Report the use at `span` of `what`, declared in `module` of another
    /// package without `pub`. That package's file is not the user's to
    /// edit, so there is no fix.
    fn not_public(&mut self, what: &str, module: &str, span: Span) {
        self.out.diagnostics.push(Diagnostic::new(
            codes::PRIVATE_ITEM,
            format!(
                "{what} is not `pub` in `{module}`: a package can use only the `pub` items \
                 of a package it depends on"
            ),
            span,
        ));
    }

    /// Whether `sig`, a method of `type_name` called at `span`, may be
    /// called here: an inherent method must be `pub(pkg)` or `pub`, or in
    /// this module; a trait's method needs the trait to be. Reports one
    /// that may not.
    pub(super) fn method_visible(&mut self, sig: &FnSig, type_name: &str, span: Span) -> bool {
        let declared = match &sig.trait_name {
            None => sig.declared,
            Some(trait_name) => self.items.traits.get(trait_name).and_then(|t| t.declared),
        };
        let Some(declared) = declared else {
            return true;
        };
        let Some(module) = self.foreign(declared.start) else {
            return true;
        };
        // A dependency's methods and traits are for its users only when
        // `pub`: `pub(pkg)` is for the package that declares them.
        let other_package = !self.out.modules.same_package(&module, self.here());
        let needed = if other_package {
            Visibility::Public
        } else {
            Visibility::Package
        };
        if declared.visibility >= needed {
            return true;
        }
        // The message is made only for a method it refuses (#572).
        let what = match &sig.trait_name {
            None => format!("the method `{}` of `{}`", sig.name, type_name),
            Some(trait_name) => format!("the trait `{}` of the method `{}`", trait_name, sig.name),
        };
        if other_package {
            self.not_public(&what, &module, span);
            return false;
        }
        let at = self.marker_at(&declared);
        self.private(&what, &module, "pub(pkg) ", at, span);
        false
    }

    /// Whether field `index` of the struct `type_name` may be used here:
    /// it is `pub`, or the struct is this module's. Reports one that may
    /// not, as the field `name` at `span`.
    pub(super) fn field_visible(
        &mut self,
        type_name: &str,
        index: usize,
        name: &str,
        span: Span,
    ) -> bool {
        let Some((declared, private)) = self
            .items
            .structs
            .get(type_name)
            .and_then(|s| s.declared.clone())
        else {
            return true;
        };
        let Some(&(_, at)) = private.iter().find(|(i, _)| *i == index) else {
            return true;
        };
        let Some(module) = self.foreign(declared.start) else {
            return true;
        };
        let what = format!("the field `{name}` of `{}`", type_name);
        self.private(&what, &module, "pub ", at, span);
        false
    }

    /// Whether the struct `type_name` may be built or taken apart here,
    /// at `span`: every field is `pub`, or the struct is this module's.
    /// Reports one that may not, with a fix that marks each private field
    /// `pub`.
    pub(super) fn fields_visible(&mut self, type_name: &str, span: Span) -> bool {
        let Some((declared, private)) = self
            .items
            .structs
            .get(type_name)
            .and_then(|s| s.declared.clone())
        else {
            return true;
        };
        if private.is_empty() {
            return true;
        }
        let Some(module) = self.foreign(declared.start) else {
            return true;
        };
        if link::is_std_path(&module) {
            // A `std` module's privacy is not the program's to change.
            self.out.diagnostics.push(Diagnostic::new(
                codes::PRIVATE_TO_MODULE,
                format!(
                    "`{type_name}` has fields private to `{module}`, so only that module can \
                     build it or match its fields"
                ),
                span,
            ));
            return false;
        }
        let diagnostic = Diagnostic::new(
            codes::PRIVATE_ITEM,
            format!(
                "`{}` has fields private to `{}.{module}`, so only that module can build it or \
                 match its fields; mark them `pub` to do so from other modules of the package",
                type_name,
                link::PKG
            ),
            span,
        )
        .with_fix(
            "mark its fields `pub`",
            private
                .iter()
                .map(|&(_, at)| Edit::insert(at, "pub "))
                .collect(),
        );
        self.out.diagnostics.push(diagnostic);
        false
    }
}
