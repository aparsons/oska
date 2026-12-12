// SPDX-License-Identifier: Apache-2.0
//! The checker's type representation, used while checking bodies.
//!
//! Signatures are lowered from syntax into [`Ty`] once (see `items.rs`);
//! bodies are then checked against them with unification (`infer.rs`).

use std::fmt;
use std::ops::Deref;
use std::rc::Rc;

use crate::program::IntType;

/// A type, as the body checker sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    /// A named type with its arguments: a primitive (`Int`, `String`), a
    /// prelude or user struct or enum, or a built-in capability. Its
    /// [`Label`] (trust and classification) matters only for the types
    /// that carry the flags (see [`Ty::carries_trust_flag`]); every other
    /// type is always trusted and [`Class::Public`].
    Named(Name, Vec<Ty>, Label),
    /// `()`.
    Unit,
    /// `fn(T) -> U`, or `cap fn(T) -> U` when `cap` is [`Cap::Bearing`].
    ///
    /// `scoped` marks a closure that captures a `Scope` handle, or a value
    /// holding one: like the handle, it cannot outlive its `scope` block.
    /// It has no syntax. A slot whose type is written in a signature or a
    /// field is unscoped, except a function-typed parameter of a prelude
    /// or `std` function, which accepts a scoped closure (see
    /// [`crate::items::Lower::signature`]).
    Fn {
        cap: Cap,
        scoped: bool,
        params: Vec<Ty>,
        ret: Box<Ty>,
    },
    /// A generic parameter of the enclosing declaration, or `Self` inside
    /// a trait. Rigid: it only unifies with itself.
    Param(Name),
    /// An inference variable, solved by unification within one body.
    Var(u32),
    /// The type of an expression that never produces a value, such as a
    /// block ending in `return`. It fits wherever a value is expected.
    Never,
    /// The type of an expression that failed to check. It unifies with
    /// everything and suppresses follow-on errors.
    Error,
}

/// The name in a [`Ty::Named`] or [`Ty::Param`]. Copies of a type share
/// it: cloning a name does not copy its text.
#[derive(Clone, PartialEq, Eq)]
pub struct Name(Rc<str>);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for Name {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Name {
    fn from(name: &str) -> Name {
        Name(Rc::from(name))
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<Name> for String {
    fn eq(&self, other: &Name) -> bool {
        self.as_str() == other.as_str()
    }
}

/// Shown as its text, as a `String` name was.
impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The trust flag on a text type (ADR 0006). `Untrusted<String>` is
/// written syntax for an untrusted `String`, not a generic type. Trusted
/// text may flow into an untrusted slot; untrusted text never flows into
/// a trusted one (see `infer.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Trust {
    #[default]
    Trusted,
    Untrusted,
    /// A **trust variable**, solved within one body (see `infer.rs`). It
    /// stands for the join of the trust of everything that flows into it:
    /// untrusted as soon as any untrusted text does. Inference variables
    /// and trust-polymorphic prelude operations introduce them.
    Var(u32),
}

/// The classification flag on text and bytes (ADR 0029): the four fixed
/// names in order, `Public < Internal < Confidential < Restricted`. A
/// value flows into a slot of the same or a higher classification, never a
/// lower one (see `infer.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Class {
    #[default]
    Public,
    Internal,
    Confidential,
    Restricted,
    /// A **classification variable**, solved within one body (see
    /// `infer.rs`). It stands for the join of the classification of
    /// everything that flows into it. Inference variables and
    /// classification-following prelude operations introduce them.
    Var(u32),
}

/// The levels of [`Class`] in order, with their names as written.
pub const CLASSES: [(&str, Class); 4] = [
    ("Public", Class::Public),
    ("Internal", Class::Internal),
    ("Confidential", Class::Confidential),
    ("Restricted", Class::Restricted),
];

impl Class {
    /// The level named `name`, such as `Internal`.
    pub fn named(name: &str) -> Option<Class> {
        CLASSES.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
    }

    /// The position in the order, 0 for `Public`; `None` for a variable.
    pub fn level(self) -> Option<usize> {
        CLASSES.iter().position(|(_, c)| *c == self)
    }

    /// The level at `level` in the order, saturating at `Restricted`.
    pub fn at(level: usize) -> Class {
        CLASSES[level.min(CLASSES.len() - 1)].1
    }

    /// The name as written; a variable reads as `Public`, as an unreached
    /// flag does.
    pub fn name(self) -> &'static str {
        CLASSES[self.level().unwrap_or(0)].0
    }

    /// The higher of two fixed levels.
    pub fn join(self, other: Class) -> Class {
        Class::at(self.level().unwrap_or(0).max(other.level().unwrap_or(0)))
    }
}

/// The flags of a text or bytes type: its trust (ADR 0006) and its
/// classification (ADR 0029). Two independent flags that travel together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Label {
    pub trust: Trust,
    pub class: Class,
}

impl Label {
    /// A label of trust `trust` and classification `Public`.
    pub fn of_trust(trust: Trust) -> Label {
        Label {
            trust,
            class: Class::Public,
        }
    }
}

/// The capability flag on a function type: a plain `fn` may flow into a
/// `cap fn` slot; a `cap fn` never flows into a plain `fn` one (see
/// `infer.rs`). Inference treats it like [`Trust`], so a plain `fn` and a
/// `cap fn` meeting in one position join to `cap fn`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cap {
    /// A plain `fn`: pure.
    #[default]
    Plain,
    /// A `cap fn`: it may carry authority.
    Bearing,
    /// A **capability variable**, solved within one body (see
    /// `infer.rs`). It stands for the join of everything that flows into
    /// it: a `cap fn` as soon as any `cap fn` does. Inference variables
    /// introduce them.
    Var(u32),
}

impl Cap {
    /// `Bearing` when `bearing`, otherwise `Plain`.
    pub fn of(bearing: bool) -> Cap {
        if bearing {
            Cap::Bearing
        } else {
            Cap::Plain
        }
    }
}

// Prelude types and traits the checker gives special treatment, by name.
// Every comparison with one of these names goes through a constant here.

pub const BOOL: &str = "Bool";
pub const INT: &str = "Int";
/// IEEE 754 binary64 (ADR 0027).
pub const FLOAT: &str = "Float";
pub const STRING: &str = "String";
/// The syntax for untrusted text, as in `Untrusted<String>`.
pub const UNTRUSTED: &str = "Untrusted";
/// The syntax for classified text, as in `Classified<String, Confidential>`.
pub const CLASSIFIED: &str = "Classified";
/// The classification written as the second argument of `Classified`, such
/// as `Confidential`: a single name of one of the four levels.
pub fn class_written(level: &oska_syntax::ast::Type) -> Option<Class> {
    match &level.kind {
        oska_syntax::ast::TypeKind::Path { segments, args } if args.is_empty() => {
            match segments.as_slice() {
                [name] => Class::named(&name.name),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The types that carry a trust flag: text, and bytes (#223). They carry
/// the classification flag too (ADR 0029).
const TRUST_FLAGGED: &[&str] = &[STRING, crate::builtins::BYTES];

/// Whether the type named `name` carries a trust flag.
pub fn carries_trust_flag(name: &str) -> bool {
    TRUST_FLAGGED.contains(&name)
}

/// The capability types that carry a **ceiling** (ADR 0029): the highest
/// classification a send through them accepts, written
/// `HostConnect<Confidential>`. The ceiling is the type's `Label::class`,
/// `Public` when it is not written. It runs the other way from the flag on
/// text: a capability flows into a slot of the same or a *lower* ceiling,
/// never a higher one, so no code raises a ceiling (see `infer.rs`).
const CEILING_TYPES: &[&str] = &["HostConnect", "Connection"];

/// Whether the type named `name` carries a ceiling.
pub fn carries_ceiling(name: &str) -> bool {
    CEILING_TYPES.contains(&name)
}
pub const OPTION: &str = "Option";
pub const RESULT: &str = "Result";
pub const LIST: &str = "List";
/// `Array<T, N>`: exactly `N` items (ADR 0071).
pub const ARRAY: &str = "Array";
pub const RANGE: &str = "Range";
/// The only non-capability type `main` may take.
pub const ARGS: &str = "Args";
/// The handle `scope |s| { ... }` binds, which cannot outlive its block.
pub const SCOPE: &str = "Scope";
/// The prelude's `Sched`, which a `scope(sched)` block holds (ADR 0046).
pub const SCHED: &str = "Sched";
/// The type of `t` in a test body.
pub const TEST_CONTEXT: &str = "TestContext";
/// `==` and `!=` need it.
pub const EQ: &str = "Eq";
/// `<`, `<=`, `>` and `>=` need it, or an integer or `Float` operand.
pub const ORD: &str = "Ord";
/// `?` converts errors with it.
pub const FROM: &str = "From";
/// `main`'s error type needs it.
pub const DISPLAY: &str = "Display";
/// A hash key's trait, which no secret implements.
pub const HASH: &str = "Hash";
/// A secret value: no `Display`, no `Eq`, no interpolation.
pub const SECRET: &str = "Secret";
/// The name of `Self`, inside a trait or `impl`.
pub const SELF: &str = "Self";

/// The type of a written length: a numeral type such as `32`, equal only
/// to itself, so two array types unify exactly when their lengths are the
/// same (ADR 0071). Underscores are dropped and leading zeros are folded,
/// so `0032` and `3_2` are `32`.
pub fn length(digits: &str) -> Ty {
    let plain: String = digits.chars().filter(|c| *c != '_').collect();
    match plain.parse::<u64>() {
        Ok(value) => Ty::named(&value.to_string()),
        Err(_) => Ty::named(&plain),
    }
}

impl Ty {
    /// The value of a length type (see [`length`]), or `None`.
    pub fn length_value(&self) -> Option<u64> {
        crate::length::value(self)
    }

    /// `Array<element, len>`.
    pub fn array(element: Ty, len: Ty) -> Ty {
        Ty::generic(ARRAY, vec![element, len])
    }

    /// A named type without arguments, such as `Int`.
    pub fn named(name: &str) -> Ty {
        Ty::Named(name.into(), Vec::new(), Label::default())
    }

    /// A named type with arguments, such as `Result<T, E>`. Trusted.
    pub fn generic(name: &str, args: Vec<Ty>) -> Ty {
        Ty::Named(name.into(), args, Label::default())
    }

    pub fn int() -> Ty {
        Ty::named(INT)
    }

    pub fn bool() -> Ty {
        Ty::named(BOOL)
    }

    pub fn float() -> Ty {
        Ty::named(FLOAT)
    }

    /// `Float`.
    pub fn is_float(&self) -> bool {
        matches!(self, Ty::Named(name, _, _) if name == FLOAT)
    }

    /// Trusted `String`.
    pub fn string() -> Ty {
        Ty::named(STRING)
    }

    /// A type that carries a trust flag.
    pub fn carries_trust_flag(&self) -> bool {
        matches!(self, Ty::Named(name, _, _) if carries_trust_flag(name))
    }

    /// Text: `String`, of either trust.
    pub fn is_text(&self) -> bool {
        matches!(self, Ty::Named(name, _, _) if name == STRING)
    }

    /// This text type with trust `trust`; any other type unchanged.
    pub fn with_trust(self, trust: Trust) -> Ty {
        match self {
            Ty::Named(name, args, label) if carries_trust_flag(&name) => {
                Ty::Named(name, args, Label { trust, ..label })
            }
            other => other,
        }
    }

    /// This text type with classification `class`; any other type
    /// unchanged.
    pub fn with_class(self, class: Class) -> Ty {
        match self {
            Ty::Named(name, args, label) if carries_trust_flag(&name) => {
                Ty::Named(name, args, Label { class, ..label })
            }
            other => other,
        }
    }

    /// The ceiling of this capability type, `None` for any other type.
    pub fn ceiling(&self) -> Option<Class> {
        match self {
            Ty::Named(name, _, label) if carries_ceiling(name) => Some(label.class),
            _ => None,
        }
    }

    /// This type with the ceiling `class` on every capability type in it
    /// that carries one, at any depth: what a call on a capability with
    /// that ceiling gives back, as `connect` gives a `Connection`.
    pub fn with_ceiling(&self, class: Class) -> Ty {
        match self {
            Ty::Named(name, args, label) => Ty::Named(
                name.clone(),
                args.iter().map(|a| a.with_ceiling(class)).collect(),
                if carries_ceiling(name) {
                    Label { class, ..*label }
                } else {
                    *label
                },
            ),
            other => other.clone(),
        }
    }

    /// The label of this type when it carries the flags.
    pub fn label(&self) -> Option<Label> {
        match self {
            Ty::Named(name, _, label) if carries_trust_flag(name) => Some(*label),
            _ => None,
        }
    }

    /// This type with the trust flag of every text type in it, at any
    /// depth, replaced by `map` of it.
    pub fn map_trust(&self, map: &mut impl FnMut(Trust) -> Trust) -> Ty {
        self.map_label(&mut |label| Label {
            trust: map(label.trust),
            ..label
        })
    }

    /// This type with the classification flag of every text type in it, at
    /// any depth, replaced by `map` of it.
    pub fn map_class(&self, map: &mut impl FnMut(Class) -> Class) -> Ty {
        self.map_label(&mut |label| Label {
            class: map(label.class),
            ..label
        })
    }

    /// This type with the label of every text type in it, at any depth,
    /// replaced by `map` of it. The one walk over trust and
    /// classification flags: type arguments are mapped before the type
    /// that holds them.
    pub fn map_label(&self, map: &mut impl FnMut(Label) -> Label) -> Ty {
        match self {
            Ty::Named(name, args, label) => {
                let args = args.iter().map(|a| a.map_label(map)).collect();
                let label = if carries_trust_flag(name) {
                    map(*label)
                } else {
                    *label
                };
                Ty::Named(name.clone(), args, label)
            }
            Ty::Fn {
                cap,
                scoped,
                params,
                ret,
            } => Ty::Fn {
                cap: *cap,
                scoped: *scoped,
                params: params.iter().map(|p| p.map_label(map)).collect(),
                ret: Box::new(ret.map_label(map)),
            },
            other => other.clone(),
        }
    }

    /// This type with the capability flag of every function type in it, at
    /// any depth, replaced by `map` of it. The one walk over capability
    /// flags.
    pub fn map_cap(&self, map: &mut impl FnMut(Cap) -> Cap) -> Ty {
        match self {
            Ty::Named(name, args, label) => Ty::Named(
                name.clone(),
                args.iter().map(|a| a.map_cap(map)).collect(),
                *label,
            ),
            Ty::Fn {
                cap,
                scoped,
                params,
                ret,
            } => Ty::Fn {
                cap: map(*cap),
                scoped: *scoped,
                params: params.iter().map(|p| p.map_cap(map)).collect(),
                ret: Box::new(ret.map_cap(map)),
            },
            other => other.clone(),
        }
    }

    /// This type with every trusted text flag in it, at any depth,
    /// replaced by `label`'s trust, and every `Public` one by its
    /// classification: the text follows what flows into `label`.
    pub fn follows(&self, label: Label) -> Ty {
        self.map_label(&mut |l| Label {
            trust: match l.trust {
                Trust::Trusted => label.trust,
                other => other,
            },
            class: match l.class {
                Class::Public => label.class,
                other => other,
            },
        })
    }

    /// The names of the types that carry an untrusted flag in this type,
    /// at any depth, such as `String` for `Option<Untrusted<String>>`.
    pub fn untrusted_names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        self.collect_untrusted(&mut names);
        names
    }

    fn collect_untrusted<'a>(&'a self, names: &mut Vec<&'a str>) {
        match self {
            Ty::Named(name, args, label) => {
                if self.carries_trust_flag() && label.trust == Trust::Untrusted {
                    names.push(name);
                }
                args.iter().for_each(|a| a.collect_untrusted(names));
            }
            Ty::Fn { params, ret, .. } => {
                params.iter().for_each(|p| p.collect_untrusted(names));
                ret.collect_untrusted(names);
            }
            Ty::Unit | Ty::Param(_) | Ty::Var(_) | Ty::Never | Ty::Error => {}
        }
    }

    /// The classifications of the text types in this type, at any depth.
    pub fn classes(&self) -> Vec<Class> {
        let mut classes = Vec::new();
        self.collect_classes(&mut classes);
        classes
    }

    fn collect_classes(&self, classes: &mut Vec<Class>) {
        match self {
            Ty::Named(_, args, label) => {
                if self.carries_trust_flag() {
                    classes.push(label.class);
                }
                args.iter().for_each(|a| a.collect_classes(classes));
            }
            Ty::Fn { params, ret, .. } => {
                params.iter().for_each(|p| p.collect_classes(classes));
                ret.collect_classes(classes);
            }
            Ty::Unit | Ty::Param(_) | Ty::Var(_) | Ty::Never | Ty::Error => {}
        }
    }

    /// Holds a text type with a flag that is fixed low (trusted, or
    /// `Public`), at any depth: one [`Ty::follows`] would change.
    pub fn has_low_text(&self) -> bool {
        match self {
            Ty::Named(_, args, label) => {
                (self.carries_trust_flag()
                    && (label.trust == Trust::Trusted || label.class == Class::Public))
                    || args.iter().any(Ty::has_low_text)
            }
            Ty::Fn { params, ret, .. } => params.iter().any(Ty::has_low_text) || ret.has_low_text(),
            Ty::Unit | Ty::Param(_) | Ty::Var(_) | Ty::Never | Ty::Error => false,
        }
    }

    /// `List<element>`.
    pub fn list(element: Ty) -> Ty {
        Ty::generic(LIST, vec![element])
    }

    /// `Range<element>`.
    pub fn range(element: Ty) -> Ty {
        Ty::generic(RANGE, vec![element])
    }

    /// The arguments of this type when it is the named type `name` with
    /// `arity` arguments, such as `[T, E]` for `Result<T, E>`.
    pub fn args_of(&self, name: &str, arity: usize) -> Option<&[Ty]> {
        match self {
            Ty::Named(n, args, _) if n == name && args.len() == arity => Some(args),
            _ => None,
        }
    }

    /// The name of a named type, such as `List` for `List<Int>`.
    pub fn head(&self) -> Option<&str> {
        match self {
            Ty::Named(name, _, _) => Some(name),
            _ => None,
        }
    }

    /// The integer type this is, or `None` for any other type.
    pub fn integer_type(&self) -> Option<IntType> {
        IntType::named(self.head()?)
    }

    /// The inclusive range of an integer type, or `None` for any other.
    pub fn integer_range(&self) -> Option<(i128, i128)> {
        self.integer_type().map(|t| (t.min(), t.max()))
    }

    pub fn is_integer(&self) -> bool {
        self.integer_range().is_some()
    }

    /// `U8`, `U32` or `U64`: an integer type with the bitwise and shift
    /// operators and the rotations.
    pub fn has_bitwise_operators(&self) -> bool {
        matches!(
            self.integer_type(),
            Some(IntType::U8 | IntType::U32 | IntType::U64)
        )
    }

    /// An integer type that can hold negative values.
    pub fn is_signed_integer(&self) -> bool {
        self.integer_range().is_some_and(|(min, _)| min < 0)
    }

    /// Absorbs errors: no diagnostic should be reported about it.
    pub fn is_error(&self) -> bool {
        matches!(self, Ty::Error)
    }

    /// A value of this type may hold a `Scope` handle, so it cannot
    /// outlive its `scope` block: it is a `Scope`, a scoped closure, or
    /// names one in a type argument or a function type's result.
    pub fn holds_scope(&self) -> bool {
        match self {
            Ty::Named(n, args, _) => n == SCOPE || args.iter().any(Ty::holds_scope),
            Ty::Fn { scoped, ret, .. } => *scoped || ret.holds_scope(),
            Ty::Unit | Ty::Param(_) | Ty::Var(_) | Ty::Never | Ty::Error => false,
        }
    }

    /// Contains an unsolved inference variable.
    pub fn has_vars(&self) -> bool {
        match self {
            Ty::Var(_) => true,
            Ty::Named(_, args, _) => args.iter().any(Ty::has_vars),
            Ty::Fn { params, ret, .. } => params.iter().any(Ty::has_vars) || ret.has_vars(),
            Ty::Unit | Ty::Param(_) | Ty::Never | Ty::Error => false,
        }
    }

    /// Contains a generic parameter of the enclosing declaration.
    pub fn has_param(&self) -> bool {
        match self {
            Ty::Param(_) => true,
            Ty::Named(_, args, _) => args.iter().any(Ty::has_param),
            Ty::Fn { params, ret, .. } => params.iter().any(Ty::has_param) || ret.has_param(),
            Ty::Unit | Ty::Var(_) | Ty::Never | Ty::Error => false,
        }
    }

    /// Replace each generic parameter named in `subst` with its type.
    pub fn substitute(&self, subst: &[(String, Ty)]) -> Ty {
        match self {
            Ty::Param(name) => subst
                .iter()
                .find(|(n, _)| n == name)
                .map_or_else(|| self.clone(), |(_, ty)| ty.clone()),
            Ty::Named(name, args, label) => {
                let ty = Ty::Named(
                    name.clone(),
                    args.iter().map(|a| a.substitute(subst)).collect(),
                    *label,
                );
                // A length with a parameter replaced is normalized again:
                // `2 * N` with `N` as 3 is 6.
                crate::length::normalize_compound(ty)
            }
            Ty::Fn {
                cap,
                scoped,
                params,
                ret,
            } => Ty::Fn {
                cap: *cap,
                scoped: *scoped,
                params: params.iter().map(|p| p.substitute(subst)).collect(),
                ret: Box::new(ret.substitute(subst)),
            },
            Ty::Unit | Ty::Var(_) | Ty::Never | Ty::Error => self.clone(),
        }
    }
}

/// Type arguments as written after a name, `<Int, String>`, or nothing
/// for none.
pub fn args_text(args: &[Ty]) -> String {
    if args.is_empty() {
        return String::new();
    }
    let args: Vec<String> = args.iter().map(Ty::to_string).collect();
    format!("<{}>", args.join(", "))
}

/// Renders a type as it would be written in Oska source. An unsolved
/// inference variable is shown as `_`.
impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(text) = crate::length::display(self) {
            return f.write_str(&text);
        }
        match self {
            Ty::Named(name, args, label) => {
                let untrusted = label.trust == Trust::Untrusted;
                let level = label.class.level().filter(|l| *l > 0);
                if carries_ceiling(name) {
                    write!(f, "{name}")?;
                    return match level {
                        Some(_) => write!(f, "<{}>", label.class.name()),
                        None => Ok(()),
                    };
                }
                if untrusted {
                    write!(f, "{UNTRUSTED}<")?;
                }
                if level.is_some() {
                    write!(f, "{CLASSIFIED}<")?;
                }
                write!(f, "{name}{}", args_text(args))?;
                if level.is_some() {
                    write!(f, ", {}>", label.class.name())?;
                }
                if untrusted {
                    write!(f, ">")?;
                }
                Ok(())
            }
            Ty::Unit => write!(f, "()"),
            Ty::Fn {
                cap, params, ret, ..
            } => {
                if *cap == Cap::Bearing {
                    write!(f, "cap ")?;
                }
                write!(f, "fn(")?;
                for (i, param) in params.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{param}")?;
                }
                write!(f, ")")?;
                if **ret != Ty::Unit {
                    write!(f, " -> {ret}")?;
                }
                Ok(())
            }
            Ty::Param(name) => write!(f, "{name}"),
            Ty::Var(_) => write!(f, "_"),
            Ty::Never => write!(f, "!"),
            Ty::Error => write!(f, "{{error}}"),
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use super::*;

    /// Where a named type's name is stored.
    fn name_at(ty: &Ty) -> *const u8 {
        ty.head().expect("a named type").as_ptr()
    }

    #[test]
    fn copies_of_a_named_type_share_its_name() {
        let ty = Ty::generic("Result", vec![Ty::int(), Ty::string()]);
        let copies = [
            ty.clone(),
            ty.substitute(&[]),
            ty.follows(Label::of_trust(Trust::Untrusted)),
            ty.map_cap(&mut |cap| cap),
        ];
        for copy in &copies {
            assert_eq!(copy.head(), Some("Result"));
            assert_eq!(name_at(copy), name_at(&ty), "{copy} copied its name");
        }
    }
}
