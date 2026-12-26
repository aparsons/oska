// SPDX-License-Identifier: Apache-2.0
//! The ceiling of a `HostConnect` and its connections (ADR 0029): the
//! highest classification a send accepts, `Public` unless the capability's
//! type says more (`HostConnect<Internal>`). A send above it is `E0328`.
//! `restrict_classification` lowers it and never raises it (`E0329`), so
//! code cannot raise its own ceiling.

use oska_syntax::ast::{Arg, ExprKind};
use oska_syntax::Span;

use super::{Body, Callable};
use crate::codes;
use crate::ty::{Class, Ty};

/// The methods that send what the program gives them: the sends of a
/// `Connection`, and the datagram a `HostConnect` exchanges.
fn is_send(type_name: &str, method: &str) -> bool {
    match type_name {
        "Connection" => matches!(method, "send" | "send_bytes"),
        "HostConnect" => method == "exchange_datagram",
        _ => false,
    }
}

impl Body<'_, '_, '_> {
    /// The ceiling of the capability `receiver`, `Public` for a type that
    /// has none written.
    pub(super) fn ceiling_of(&mut self, receiver: &Ty) -> Class {
        let settled = self.infer.resolve(receiver);
        settled.ceiling().unwrap_or(Class::Public)
    }

    /// A call of `method` on a capability with a ceiling that needs more
    /// than the generic call: the sends, which are checked against the
    /// ceiling, and `restrict_classification`, which lowers it. `None`
    /// for any other call.
    pub(super) fn ceiling_call(
        &mut self,
        receiver: &Ty,
        type_name: &str,
        method: &str,
        callable: &Callable,
        args: &[Arg],
        span: Span,
    ) -> Option<Ty> {
        let ceiling = self.ceiling_of(receiver);
        match (type_name, method) {
            ("HostConnect", "restrict_classification") if args.len() == 1 => {
                Some(self.restrict_classification(ceiling, callable, args, span))
            }
            _ if is_send(type_name, method) && args.len() == 1 => {
                Some(self.send(ceiling, callable, args, span))
            }
            _ => None,
        }
    }

    /// `host.restrict_classification(level)`: the capability with the
    /// lower of its ceiling and `level`. A level above the ceiling is
    /// refused, not ignored, so a program never reads as if it raised one.
    fn restrict_classification(
        &mut self,
        ceiling: Class,
        callable: &Callable,
        args: &[Arg],
        span: Span,
    ) -> Ty {
        let level_ty = Ty::named("ClassLevel");
        let written = self.expr(&args[0].value, Some(&level_ty));
        self.expect(&written, &level_ty, args[0].value.span);
        let ret = callable.ret.with_ceiling(ceiling);
        let Some(level) = level_written(&args[0].value) else {
            if written != Ty::Error {
                self.error(
                    codes::CEILING_ATTENUATION,
                    "`restrict_classification` needs the level written out, as in \
                     `host.restrict_classification(Internal)`: the checker carries the \
                     ceiling in the capability's type",
                    args[0].value.span,
                );
            }
            return ret;
        };
        if level.level() > ceiling.level() {
            self.error(
                codes::CEILING_ATTENUATION,
                format!(
                    "`restrict_classification({})` would raise the ceiling of this capability \
                     from `{}` to `{}`: attenuation only lowers a ceiling, and code cannot \
                     raise its own (ADR 0029); a ceiling above `{}` is approved in the \
                     authority baseline, not written in code",
                    level.name(),
                    ceiling.name(),
                    level.name(),
                    ceiling.name(),
                ),
                span,
            );
            return ret;
        }
        callable.ret.with_ceiling(level)
    }

    /// A send of `args[0]` through a connection whose ceiling is
    /// `ceiling`: refused with `E0328` when it holds text or bytes above
    /// it.
    fn send(&mut self, ceiling: Class, callable: &Callable, args: &[Arg], span: Span) -> Ty {
        let value = &args[0].value;
        let Some((_, param)) = callable.params.first() else {
            return callable.ret.clone();
        };
        let ty = self.expr(value, Some(param));
        let settled = self.infer.settled(&ty);
        let highest = settled
            .classes()
            .into_iter()
            .max_by_key(|class| class.level().unwrap_or(0));
        if let Some(held) =
            highest.filter(|c| c.level().unwrap_or(0) > ceiling.level().unwrap_or(0))
        {
            self.refused_levels.push((value.span, held));
            let text = self
                .src
                .get(value.span.start..value.span.end)
                .unwrap_or("this value");
            self.error(
                codes::HOST_CEILING,
                format!(
                    "`{text}` is `{}`, above `{}`, the ceiling of this connection's \
                     host capability: a send accepts only text and bytes up to the ceiling, \
                     and code cannot raise its own; send a `{}` value, or lower this one \
                     with a `Declassify` that `main` passes down",
                    held.name(),
                    ceiling.name(),
                    ceiling.name(),
                ),
                value.span,
            );
            return callable.ret.clone();
        }
        // Up to the ceiling is accepted, so the parameter takes it.
        let relaxed = param.map_class(&mut |_| ceiling);
        self.expect(&ty, &relaxed, value.span);
        let _ = span;
        callable.ret.clone()
    }
}

/// The classification an expression writes out: `Public`, or
/// `ClassLevel.Public`, and likewise for the other three levels.
fn level_written(expr: &oska_syntax::ast::Expr) -> Option<Class> {
    match &expr.kind {
        ExprKind::Name(name) => Class::named(&name.name),
        ExprKind::Field { base, name } => match &base.kind {
            ExprKind::Name(ty) if ty.name == "ClassLevel" => Class::named(&name.name),
            _ => None,
        },
        _ => None,
    }
}
