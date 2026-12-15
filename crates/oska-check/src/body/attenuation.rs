// SPDX-License-Identifier: Apache-2.0
//! Attenuations: calls that narrow a capability, listed in the report's
//! `attenuations` array.
//!
//! An attenuation is a call of one of the prelude's attenuation methods
//! ([`METHODS`]) on a built-in capability, returning a built-in capability.
//! Recording them by this rule, and not by listing each kind, means a new
//! capability kind with such a method shows up with no change here.

use oska_syntax::ast::{Arg, Expr, ExprKind};
use oska_syntax::Span;

use super::Body;
use crate::builtins;
use crate::collect::DeclKind;
use crate::items::{literal_text, FnSig};
use crate::{Attenuation, AttenuationRoot};

/// The attenuation methods, and whether each takes a root as its first
/// argument. `Budget.limit` takes amounts, which the report leaves out.
pub(crate) const METHODS: &[(&str, bool)] = &[
    ("restrict_to", true),
    ("restrict_to_file", true),
    ("restrict_to_loopback", true),
    ("read_only", false),
    ("write_only", false),
    ("connect_only", false),
    ("listen_only", false),
    ("limit", false),
    // `DirWrite.with_lock(f)` gives `f` the same capability, locked: the
    // result is a `Result`, so the report names the capability itself.
    ("with_lock", false),
    // A store handle narrowed for an agent (ADR 0081): `Store.read_only`
    // gives a `Reader`, `Store.within(prefix)` a `Scoped` handle and
    // `Store.inbox` an `Inbox`; each holds a subset of the store's authority.
    ("within", true),
    ("inbox", false),
];

/// The narrowings of a `std.store` handle (ADR 0081), by the checker's name
/// for the handle and the method: the handle's short name and the short name
/// of what it gives. Narrowing a `Scoped` handle again gives a `Scoped` one.
/// Each result holds a subset of the authority of its source, so the report
/// lists it as an attenuation and the diff never counts it as a widening
/// (`authority_diff::covers`).
fn store_narrowing(type_name: &str, method: &str) -> Option<(&'static str, &'static str)> {
    match (type_name, method) {
        ("pkg.std.store.Store", "read_only") => Some(("Store", "Reader")),
        ("pkg.std.store.Store", "within") => Some(("Store", "Scoped")),
        ("pkg.std.store.Store", "inbox") => Some(("Store", "Inbox")),
        ("pkg.std.store.Scoped", "within") => Some(("Scoped", "Scoped")),
        _ => None,
    }
}

impl Body<'_, '_, '_> {
    /// Record the call at `span` of the method `sig` on a value of the
    /// type named `type_name`, if it attenuates a capability.
    pub(super) fn attenuation_call(
        &mut self,
        type_name: &str,
        sig: &FnSig,
        args: &[Arg],
        span: Span,
    ) {
        let Some(&(method, takes_root)) = METHODS.iter().find(|(name, _)| *name == sig.name) else {
            return;
        };
        if let Some(store) = store_narrowing(type_name, method) {
            let root = if takes_root {
                match args.first().and_then(|arg| self.root_text(&arg.value)) {
                    Some(text) => AttenuationRoot::Literal(text),
                    None => AttenuationRoot::Computed,
                }
            } else {
                AttenuationRoot::Absent
            };
            self.out.attenuations.push(Attenuation {
                function: self.out.function.clone(),
                method: method.to_string(),
                span,
                source: store.0.to_string(),
                result: store.1.to_string(),
                root,
                location: None,
            });
            return;
        }
        let Some(result) = (match method {
            "with_lock" => Some(type_name),
            _ => sig.ret.head(),
        }) else {
            return;
        };
        if !(self.is_builtin_capability(type_name) && self.is_builtin_capability(result)) {
            return;
        }
        let root = if takes_root {
            match self.network_root(method, args) {
                Some(Some(text)) => AttenuationRoot::Literal(text),
                Some(None) => AttenuationRoot::Computed,
                None => match args.first().and_then(|arg| self.root_text(&arg.value)) {
                    Some(text) => AttenuationRoot::Literal(text),
                    None => AttenuationRoot::Computed,
                },
            }
        } else {
            AttenuationRoot::Absent
        };
        let attenuation = Attenuation {
            function: self.out.function.clone(),
            method: method.to_string(),
            span,
            source: type_name.to_string(),
            result: result.to_string(),
            root,
            location: None,
        };
        self.out.attenuations.push(attenuation);
    }

    /// The root of a network narrowing, which names a port as well as a
    /// host (ADR 0025): `host:port` for `restrict_to(host, port)`, with an
    /// IPv6 literal in brackets, and `loopback:port` for
    /// `restrict_to_loopback(port)`. `None` when the call is not one;
    /// `Some(None)` when the host or the port is not known before the
    /// program runs.
    fn network_root(&self, method: &str, args: &[Arg]) -> Option<Option<String>> {
        let port = |expr: &Expr| match &expr.kind {
            ExprKind::Int(digits) => Some(digits.replace('_', "")),
            _ => None,
        };
        match (method, args) {
            ("restrict_to_loopback", [port_arg]) => {
                Some(port(&port_arg.value).map(|port| format!("loopback:{port}")))
            }
            ("restrict_to", [host, port_arg]) => Some(
                self.root_text(&host.value).zip(port(&port_arg.value)).map(
                    |(host, port)| match host.contains(':') {
                        true => format!("[{host}]:{port}"),
                        false => format!("{host}:{port}"),
                    },
                ),
            ),
            _ => None,
        }
    }

    fn is_builtin_capability(&self, name: &str) -> bool {
        self.decls()
            .get(name)
            .is_some_and(|d| d.in_prelude && d.kind == DeclKind::Capability)
    }

    /// The text of a root argument that is known before the program runs:
    /// a string literal, a module constant holding one, or `Path.new` of
    /// either. `None` for anything else, such as a variable, an
    /// interpolated string, or `Path.from(untrusted)`.
    fn root_text(&self, expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Str(_) => literal_text(expr),
            ExprKind::Name(ident) if self.local(&ident.name).is_none() => {
                self.items.consts.get(&ident.name).cloned()
            }
            ExprKind::Call { callee, args } => {
                let ExprKind::Field { base, name } = &callee.kind else {
                    return None;
                };
                let ExprKind::Name(path) = &base.kind else {
                    return None;
                };
                let is_path_new = path.name == builtins::PATH
                    && name.name == "new"
                    && self.local(&path.name).is_none();
                match args.as_slice() {
                    [arg] if is_path_new => self.root_text(&arg.value),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
