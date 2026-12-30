// SPDX-License-Identifier: Apache-2.0
//! Lengths at run time: specializing the functions that depend on one.
//!
//! An array's or a key's length exists only in its type (ADR 0071), and the
//! checked program carries types as [`Type`]s that the interpreter ignores
//! (ADR 0007). A generic function may still need a length as a number:
//! `Array.from_bytes` in a function generic over `A: Kem` takes `A.EK`
//! bytes, a length no caller of the function states. Lowering writes such a
//! length as [`ExprKind::Length`] with the type that names it.
//!
//! This pass gives each such function one copy per instantiation that a
//! program runs, with the type arguments put in its types, so every
//! `Length` becomes a number and a trait call becomes a call of the impl for
//! the receiver's type. A function is *length dependent* when it holds a
//! `Length`, calls a length-dependent function, or calls a trait method that
//! a length-dependent impl defines. Every other function runs as it is, so
//! a program that has no `Length` is not changed, and the interpreter and
//! the native backend pay nothing for the pass.
//!
//! The copies start from the program's functions that are not generic. A
//! generic length-dependent function that nothing instantiates stays as it
//! is, with its `Length`s, and a backend refuses it if it ever runs it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use super::{
    trait_method, walk, Arm, Callee, Expr, ExprKind, Function, IntType, Part, Pattern, Program,
    Stmt, Type, Visit,
};
use crate::ty::{self, Name, Ty};

/// The type arguments of the generic parameters in scope: name and type.
type Env = [(String, Type)];

/// The interpreter's type tag of values of the concrete type `ty`, which
/// names the impls that apply to them.
pub fn type_tag(ty: &Type) -> Option<&str> {
    match ty {
        Type::Unit => Some("()"),
        Type::Bool => Some(crate::builtins::BOOL),
        Type::Int(int) => Some(int.name()),
        Type::Float => Some(crate::builtins::FLOAT),
        Type::String => Some(crate::builtins::STRING),
        Type::Named { name, .. } => Some(name),
        _ => None,
    }
}

/// The type arguments of `function`, an impl's method, for a receiver of
/// the concrete type `ty`: the impl's generics bound by matching its
/// `Self` type against `ty`, then `own`, the method's own.
pub fn impl_type_args(function: &Function, ty: &Type, own: Vec<Type>) -> Vec<Type> {
    let mut bound = Vec::new();
    if let Some(self_ty) = &function.self_ty {
        self_ty.bind(ty, &mut bound);
    }
    let impl_generics = function.generics.len().saturating_sub(own.len());
    let mut args: Vec<Type> = function.generics[..impl_generics]
        .iter()
        .map(|g| {
            bound
                .iter()
                .find(|(name, _)| name == g)
                .map_or(Type::Unit, |(_, t)| t.clone())
        })
        .collect();
    args.extend(own);
    args
}

/// The length `ty` names as a number, when it is concrete: an integer, or a
/// sum, a product, or an associated length of concrete types.
pub fn length_value(ty: &Type) -> Option<i128> {
    crate::length::value(&length_ty(ty)?).map(i128::from)
}

/// `ty` as the checker's type, for the length arithmetic.
fn length_ty(ty: &Type) -> Option<Ty> {
    Some(match ty {
        Type::Named { name, args } => Ty::generic(
            name,
            args.iter().map(length_ty).collect::<Option<Vec<_>>>()?,
        ),
        Type::Int(int) => Ty::named(int.name()),
        Type::Float => Ty::named(ty::FLOAT),
        Type::Bool => Ty::named(ty::BOOL),
        Type::String => Ty::named(ty::STRING),
        Type::Unit => Ty::Unit,
        Type::Param(name) => Ty::Param(Name::from(name.as_str())),
        Type::Fn { .. } | Type::Never => return None,
    })
}

/// Specialize the length-dependent functions of `program`.
pub fn run(program: &mut Program) {
    let dependent = dependent_functions(program);
    if dependent.is_empty() {
        return;
    }
    let methods = dependent
        .iter()
        .filter_map(|name| name.strip_prefix('<')?.split_once(" as "))
        .map(|(_, rest)| rest.to_string())
        .collect();
    let generics: Vec<String> = program
        .functions
        .iter()
        .filter(|(name, f)| !f.generics.is_empty() && dependent.contains(*name))
        .map(|(name, _)| name.clone())
        .collect();
    let mut pass = Pass {
        functions: std::mem::take(&mut program.functions),
        dependent,
        methods,
        instances: HashMap::new(),
        pending: Vec::new(),
    };
    let roots: Vec<String> = pass
        .functions
        .iter()
        .filter(|(name, f)| f.generics.is_empty() && pass.dependent.contains(*name))
        .map(|(name, _)| name.clone())
        .collect();
    for name in roots {
        if let Some(mut function) = pass.functions.remove(&name) {
            pass.function(&mut function, &[]);
            pass.functions.insert(name, function);
        }
    }
    for test in &mut program.tests {
        pass.expr(&mut test.body, &[]);
    }
    while let Some((mut function, env)) = pass.pending.pop() {
        pass.function(&mut function, &env);
        pass.functions.insert(function.name.clone(), function);
    }
    program.functions = pass.functions;
    drop_unused_generics(program, &generics);
}

/// Remove the generic length-dependent functions `generics` that nothing
/// calls any more, now that every call is of a copy: they hold `Length`s a
/// backend cannot run, and a backend refuses a program that has one.
fn drop_unused_generics(program: &mut Program, generics: &[String]) {
    let mut called: HashSet<String> = HashSet::new();
    let mut note = |expr: &Expr| {
        let _ = walk(expr, &mut |visit| {
            if let Visit::Callee(Callee::Function(name), _) = visit {
                called.insert(name.clone());
            }
            ControlFlow::<()>::Continue(())
        });
    };
    for (name, function) in &program.functions {
        if !generics.contains(name) {
            function.code().for_each(&mut note);
        }
    }
    for test in &program.tests {
        note(&test.body);
    }
    for name in generics {
        if !called.contains(name) {
            program.functions.remove(name);
        }
    }
}

/// The names of the length-dependent functions.
fn dependent_functions(program: &Program) -> HashSet<String> {
    let mut dependent: HashSet<String> = HashSet::new();
    loop {
        let methods: HashSet<&str> = dependent
            .iter()
            .filter_map(|name| name.strip_prefix('<')?.split_once(" as "))
            .map(|(_, rest)| rest)
            .collect();
        let found: Vec<String> = program
            .functions
            .iter()
            .filter(|(name, _)| !dependent.contains(*name))
            .filter(|(_, f)| f.code().any(|e| depends(e, &dependent, &methods)))
            .map(|(name, _)| name.clone())
            .collect();
        if found.is_empty() {
            return dependent;
        }
        dependent.extend(found);
    }
}

/// Whether `expr` holds a `Length` or a call of a dependent function.
fn depends(expr: &Expr, dependent: &HashSet<String>, methods: &HashSet<&str>) -> bool {
    walk(expr, &mut |visit| {
        let hit = match visit {
            Visit::Expr(e) => matches!(e.kind, ExprKind::Length(_)),
            Visit::Callee(Callee::Function(name), _) => dependent.contains(name),
            Visit::Callee(Callee::Trait { trait_name, method }, _) => {
                methods.contains(format!("{trait_name}>.{method}").as_str())
            }
            Visit::Callee(Callee::Intrinsic(_), _) => false,
        };
        if hit {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .is_break()
}

struct Pass {
    functions: BTreeMap<String, Function>,
    dependent: HashSet<String>,
    /// `Trait>.method` of each trait method a dependent impl defines.
    methods: HashSet<String>,
    /// The copy made of a function for type arguments.
    instances: HashMap<(String, Vec<Type>), String>,
    /// Copies made and not yet specialized, with their type arguments.
    pending: Vec<(Function, Vec<(String, Type)>)>,
}

impl Pass {
    /// Specialize `function` for `env`: its types and its body.
    fn function(&mut self, function: &mut Function, env: &Env) {
        if !env.is_empty() {
            for param in &mut function.params {
                param.ty = param.ty.substitute(env);
            }
            function.ret = function.ret.substitute(env);
            function.self_ty = function.self_ty.as_ref().map(|t| t.substitute(env));
        }
        for clause in &mut function.contracts.requires {
            self.expr(&mut clause.cond, env);
        }
        for ensures in &mut function.contracts.ensures {
            self.expr(&mut ensures.clause.cond, env);
        }
        self.expr(&mut function.body, env);
    }

    /// The copy of the generic function `name` for `args`, made if it is
    /// not yet.
    fn instance(&mut self, name: &str, args: &[Type]) -> Option<String> {
        let key = (name.to_string(), args.to_vec());
        if let Some(copy) = self.instances.get(&key) {
            return Some(copy.clone());
        }
        let generic = self.functions.get(name)?;
        if generic.generics.len() != args.len() || !args.iter().all(Type::is_concrete) {
            return None;
        }
        let text: Vec<String> = args.iter().map(ToString::to_string).collect();
        let copy_name = format!("{name}<{}>", text.join(", "));
        let env: Vec<(String, Type)> = generic
            .generics
            .iter()
            .cloned()
            .zip(args.to_vec())
            .collect();
        let mut copy = generic.clone();
        copy.name = copy_name.clone();
        copy.generics = Vec::new();
        self.instances.insert(key, copy_name.clone());
        self.pending.push((copy, env));
        Some(copy_name)
    }

    /// What a call of `callee` with `type_args` and a receiver of the type
    /// `receiver` calls once its types are known, when that is a copy or an
    /// impl's method that depends on a length.
    fn target(
        &mut self,
        callee: &Callee,
        type_args: &[Type],
        receiver: Option<&Type>,
    ) -> Option<Callee> {
        match callee {
            Callee::Function(name) if self.dependent.contains(name) => {
                if self.functions.get(name)?.generics.is_empty() {
                    return None;
                }
                self.instance(name, type_args).map(Callee::Function)
            }
            Callee::Trait { trait_name, method } => {
                if !self.methods.contains(&format!("{trait_name}>.{method}")) {
                    return None;
                }
                let ty = receiver?;
                let name = trait_method(type_tag(ty)?, trait_name, method);
                if !self.dependent.contains(&name) {
                    return None;
                }
                let function = self.functions.get(&name)?;
                if function.generics.is_empty() {
                    return Some(Callee::Function(name));
                }
                let args = impl_type_args(function, ty, type_args.to_vec());
                self.instance(&name, &args).map(Callee::Function)
            }
            _ => None,
        }
    }

    fn exprs(&mut self, exprs: &mut [Expr], env: &Env) {
        for expr in exprs {
            self.expr(expr, env);
        }
    }

    fn expr(&mut self, expr: &mut Expr, env: &Env) {
        if !env.is_empty() {
            expr.ty = expr.ty.substitute(env);
        }
        if let ExprKind::Length(ty) = &expr.kind {
            expr.kind = match length_value(&ty.substitute(env)) {
                Some(value) => ExprKind::Int(value, IntType::Int),
                None => ExprKind::Unsupported("a length that is not known".to_string()),
            };
            return;
        }
        match &mut expr.kind {
            ExprKind::Unit
            | ExprKind::Str(_)
            | ExprKind::Int(..)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Local(_)
            | ExprKind::SelfValue
            | ExprKind::Length(_)
            | ExprKind::Unsupported(_) => {}
            ExprKind::Interpolated(parts) => {
                for part in parts {
                    if let Part::Hole {
                        value, type_args, ..
                    } = part
                    {
                        self.expr(value, env);
                        substitute_all(type_args, env);
                    }
                }
            }
            ExprKind::Binary { lhs, rhs, .. }
            | ExprKind::FloatBinary { lhs, rhs, .. }
            | ExprKind::Range {
                start: lhs,
                end: rhs,
            } => {
                self.expr(lhs, env);
                self.expr(rhs, env);
            }
            ExprKind::Select {
                cond,
                if_true,
                if_false,
            } => {
                self.expr(cond, env);
                self.expr(if_true, env);
                self.expr(if_false, env);
            }
            ExprKind::Neg { operand, .. }
            | ExprKind::BitNot { operand, .. }
            | ExprKind::Not(operand)
            | ExprKind::FloatNeg(operand)
            | ExprKind::Scope(operand)
            | ExprKind::Field { base: operand, .. } => self.expr(operand, env),
            ExprKind::SchedScope { sched, body } => {
                self.expr(sched, env);
                self.expr(body, env);
            }
            ExprKind::Try {
                operand, type_args, ..
            } => {
                self.expr(operand, env);
                substitute_all(type_args, env);
            }
            ExprKind::FnValue { callee, type_args } => {
                substitute_all(type_args, env);
                if let Some(target) = self.target(callee, type_args, None) {
                    *callee = target;
                    type_args.clear();
                }
            }
            ExprKind::Construct { fields: items, .. } | ExprKind::List(items) => {
                self.exprs(items, env);
            }
            ExprKind::Closure(closure) => {
                let closure = Arc::make_mut(closure);
                if !env.is_empty() {
                    for param in &mut closure.params {
                        param.ty = param.ty.substitute(env);
                    }
                }
                self.expr(&mut closure.body, env);
            }
            ExprKind::CallValue { callee, args } => {
                self.expr(callee, env);
                self.exprs(args, env);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.expr(cond, env);
                self.expr(then_branch, env);
                if let Some(else_branch) = else_branch {
                    self.expr(else_branch, env);
                }
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                self.exprs(args, env);
                substitute_all(type_args, env);
                let receiver = args.first().map(|a| &a.ty);
                if let Some(target) = self.target(callee, type_args, receiver) {
                    *callee = target;
                    type_args.clear();
                }
            }
            ExprKind::MutatingCall {
                callee,
                type_args,
                args,
                ..
            } => {
                self.exprs(args, env);
                substitute_all(type_args, env);
                if matches!(callee, Callee::Function(_)) {
                    if let Some(target) = self.target(callee, type_args, None) {
                        *callee = target;
                        type_args.clear();
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.expr(scrutinee, env);
                for arm in arms {
                    self.arm(arm, env);
                }
            }
            ExprKind::Block { stmts, value } => {
                for stmt in stmts {
                    self.stmt(stmt, env);
                }
                if let Some(value) = value {
                    self.expr(value, env);
                }
            }
        }
    }

    fn arm(&mut self, arm: &mut Arm, env: &Env) {
        self.pattern(&mut arm.pattern, env);
        if let Some(guard) = &mut arm.guard {
            self.expr(guard, env);
        }
        self.expr(&mut arm.body, env);
    }

    fn pattern(&mut self, pattern: &mut Pattern, env: &Env) {
        match pattern {
            Pattern::Wildcard => {}
            Pattern::Bind(ty) => *ty = ty.substitute(env),
            Pattern::Literal(literal) => self.expr(literal, env),
            Pattern::Construct { fields, .. } => {
                for field in fields {
                    self.pattern(field, env);
                }
            }
        }
    }

    fn stmt(&mut self, stmt: &mut Stmt, env: &Env) {
        match stmt {
            Stmt::Expr(value) | Stmt::Assign { value, .. } => self.expr(value, env),
            Stmt::Let { ty, value, .. } => {
                *ty = ty.substitute(env);
                self.expr(value, env);
            }
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    self.expr(value, env);
                }
            }
            Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::While { cond, body, .. } => {
                self.expr(cond, env);
                self.expr(body, env);
            }
            Stmt::For { ty, iter, body, .. } => {
                *ty = ty.substitute(env);
                self.expr(iter, env);
                self.expr(body, env);
            }
        }
    }
}

fn substitute_all(types: &mut [Type], env: &Env) {
    if env.is_empty() {
        return;
    }
    for ty in types {
        *ty = ty.substitute(env);
    }
}
