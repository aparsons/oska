// SPDX-License-Identifier: Apache-2.0
//! Length arithmetic for `Array<T, N>` (ADR 0071).
//!
//! A length is a [`Ty`] so it unifies where a type argument does: an integer
//! is the numeral type `32`, a length parameter is a [`Ty::Param`], and a sum
//! or product is `Named("+", terms)` or `Named("*", factors)`. Every length is
//! kept in one normal form, a sum of products of a constant and parameters,
//! so two lengths are the same type exactly when their forms are equal:
//! `2 * K + 2 * K` and `4 * K` are one length. No solver is needed, and
//! nothing runs a program.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use crate::ty::{Name, Ty};

/// The name of a sum in a length.
pub const SUM: &str = "+";
/// The name of a product in a length.
pub const PRODUCT: &str = "*";

/// Whether a type named `name` is a sum or a product of lengths, or an
/// associated length (`A.EK`, named `.EK`).
pub fn is_compound(name: &str) -> bool {
    name == SUM || name == PRODUCT || is_assoc(name)
}

/// Whether a type named `name` is an associated length: `.EK` with the type
/// it is read from as its one argument (ADR 0071, "associated lengths").
pub fn is_assoc(name: &str) -> bool {
    name.starts_with('.')
}

/// The associated length `name` of the type `of`: `A.EK`.
pub fn assoc(name: &str, of: Ty) -> Ty {
    normalize_compound(Ty::generic(&format!(".{name}"), vec![of]))
}

/// What an impl of a trait that declares a length gives, by the impl
/// target's head and the length's name: the target's type parameters, and
/// the length in terms of them.
type Given = HashMap<(String, String), (Vec<String>, Ty)>;

thread_local! {
    static GIVEN: RefCell<Given> = RefCell::new(HashMap::new());
}

/// Forget every given length, before the items of one check are collected.
pub fn forget_given() {
    GIVEN.with(|g| g.borrow_mut().clear());
}

/// Record that the impl for the type `head` gives `value` as its length
/// `name`, in terms of `params`, the type arguments of the impl's target.
pub fn give(head: &str, name: &str, params: Vec<String>, value: Ty) {
    GIVEN.with(|g| {
        g.borrow_mut()
            .entry((head.to_string(), name.to_string()))
            .or_insert((params, value));
    });
}

/// The associated length `name` of the type `head<args>`, from the impl that
/// gives it.
fn given(head: &str, name: &str, args: &[Ty]) -> Option<Poly> {
    let (params, value) = GIVEN.with(|g| {
        g.borrow()
            .get(&(head.to_string(), name.to_string()))
            .cloned()
    })?;
    if params.len() != args.len() {
        return None;
    }
    let subst: Vec<(String, Ty)> = params.into_iter().zip(args.iter().cloned()).collect();
    poly(&value.substitute(&subst))
}

/// A length that is a sum or a product.
pub fn is_compound_ty(ty: &Ty) -> bool {
    matches!(ty, Ty::Named(name, _, _) if is_compound(name))
}

/// What a length is built from besides its constant: a length parameter, or
/// an inference variable still to be solved.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Atom {
    Param(String),
    Var(u32),
    /// An associated length of a type parameter: `.EK` of `A`.
    Assoc(String, String),
}

/// A product of atoms, sorted: `K * K` is `[K, K]`, a constant is `[]`.
type Monomial = Vec<Atom>;

/// A sum of monomials with integer coefficients, none zero.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Poly(BTreeMap<Monomial, i128>);

/// The largest length: an `Int`.
const MAX: i128 = i64::MAX as i128;

impl Poly {
    fn constant(value: i128) -> Poly {
        let mut poly = Poly::default();
        poly.add_term(Vec::new(), value);
        poly
    }

    fn atom(atom: Atom) -> Poly {
        let mut poly = Poly::default();
        poly.add_term(vec![atom], 1);
        poly
    }

    fn add_term(&mut self, monomial: Monomial, coefficient: i128) {
        let total = self.0.get(&monomial).copied().unwrap_or(0) + coefficient;
        if total == 0 {
            self.0.remove(&monomial);
        } else {
            self.0.insert(monomial, total);
        }
    }

    /// `None` when a coefficient leaves the range of an `Int`.
    fn checked(self) -> Option<Poly> {
        self.0.values().all(|c| c.abs() <= MAX).then_some(self)
    }

    fn plus(&self, other: &Poly, sign: i128) -> Option<Poly> {
        let mut sum = self.clone();
        for (monomial, c) in &other.0 {
            sum.add_term(monomial.clone(), c * sign);
        }
        sum.checked()
    }

    fn times(&self, other: &Poly) -> Option<Poly> {
        let mut product = Poly::default();
        for (a, ca) in &self.0 {
            for (b, cb) in &other.0 {
                let mut monomial = a.clone();
                monomial.extend(b.iter().cloned());
                monomial.sort();
                product.add_term(monomial, ca.checked_mul(*cb)?);
                if product.0.values().any(|c| c.abs() > MAX) {
                    return None;
                }
            }
        }
        Some(product)
    }

    /// The value of a polynomial with no atoms.
    fn value(&self) -> Option<i128> {
        match self.0.len() {
            0 => Some(0),
            1 => self.0.get(&Vec::new()).copied(),
            _ => None,
        }
    }
}

/// The polynomial of a length, or `None` when `ty` is not a length (or one
/// outgrows an `Int`).
fn poly(ty: &Ty) -> Option<Poly> {
    match ty {
        Ty::Param(name) => Some(Poly::atom(Atom::Param(name.to_string()))),
        Ty::Var(v) => Some(Poly::atom(Atom::Var(*v))),
        Ty::Named(name, args, _) if args.is_empty() => {
            name.parse::<i128>().ok().map(Poly::constant)
        }
        Ty::Named(name, args, _) if is_assoc(name) => match args.as_slice() {
            [Ty::Param(p)] => Some(Poly::atom(Atom::Assoc(name.to_string(), p.to_string()))),
            [Ty::Named(head, targs, _)] => given(head, &name[1..], targs),
            _ => None,
        },
        Ty::Named(name, args, _) if name == SUM => args
            .iter()
            .try_fold(Poly::default(), |sum, a| sum.plus(&poly(a)?, 1)),
        Ty::Named(name, args, _) if name == PRODUCT => args
            .iter()
            .try_fold(Poly::constant(1), |product, a| product.times(&poly(a)?)),
        _ => None,
    }
}

/// The type of a polynomial with no negative coefficient.
fn to_ty(poly: &Poly) -> Option<Ty> {
    if poly.0.values().any(|c| *c < 0) {
        return None;
    }
    let numeral = |value: i128| Ty::named(&value.to_string());
    let mut terms: Vec<Ty> = Vec::new();
    for (monomial, coefficient) in poly.0.iter().filter(|(m, _)| !m.is_empty()) {
        let mut factors: Vec<Ty> = Vec::new();
        if *coefficient != 1 {
            factors.push(numeral(*coefficient));
        }
        for atom in monomial {
            factors.push(match atom {
                Atom::Param(name) => Ty::Param(Name::from(name.as_str())),
                Atom::Var(v) => Ty::Var(*v),
                Atom::Assoc(name, param) => {
                    Ty::generic(name, vec![Ty::Param(Name::from(param.as_str()))])
                }
            });
        }
        terms.push(match factors.len() {
            1 => factors.remove(0),
            _ => Ty::generic(PRODUCT, factors),
        });
    }
    if let Some(constant) = poly.0.get(&Vec::new()) {
        terms.push(numeral(*constant));
    }
    Some(match terms.len() {
        0 => numeral(0),
        1 => terms.remove(0),
        _ => Ty::generic(SUM, terms),
    })
}

/// `ty` in normal form; a type that is not a length is returned as it is.
pub fn normalize(ty: &Ty) -> Ty {
    poly(ty)
        .as_ref()
        .and_then(to_ty)
        .unwrap_or_else(|| ty.clone())
}

/// `ty` in normal form when it is a sum or product; any other type as it is.
pub fn normalize_compound(ty: Ty) -> Ty {
    if is_compound_ty(&ty) {
        normalize(&ty)
    } else {
        ty
    }
}

/// The sum (`+`) or product (`*`) of two lengths, in normal form.
pub fn combine(name: &str, lhs: Ty, rhs: Ty) -> Ty {
    normalize(&Ty::generic(name, vec![lhs, rhs]))
}

/// The value of a length that is an integer, or `None`.
pub fn value(ty: &Ty) -> Option<u64> {
    u64::try_from(poly(ty)?.value()?).ok()
}

/// The result of asking whether two lengths can be made the same.
#[derive(Debug, PartialEq, Eq)]
pub enum Solved {
    /// They are the same length already.
    Equal,
    /// They are the same when the inference variable is this length.
    Bind(u32, Ty),
    /// They differ, or neither can be solved from the other.
    Unequal,
}

/// Compare two lengths, solving at most one inference variable that stands
/// alone in a term: `3 * V + 2` against `11` makes `V` 3, and `V + 1`
/// against `K + 1` makes `V` the parameter `K`. A length in which a variable
/// meets another variable, or is multiplied by one, is left unsolved
/// (`Unequal`), as is a variable that would need a negative or fractional
/// length.
pub fn solve(a: &Ty, b: &Ty) -> Solved {
    let (Some(pa), Some(pb)) = (poly(a), poly(b)) else {
        return Solved::Unequal;
    };
    let Some(diff) = pa.plus(&pb, -1) else {
        return Solved::Unequal;
    };
    if diff.0.is_empty() {
        return Solved::Equal;
    }
    for (monomial, c) in &diff.0 {
        let [Atom::Var(v)] = monomial.as_slice() else {
            continue;
        };
        let occurrences = diff.0.keys().filter(|m| m.contains(&Atom::Var(*v))).count();
        if occurrences != 1 {
            continue;
        }
        let mut rest = diff.clone();
        rest.0.remove(monomial);
        if rest.0.values().any(|r| r % c != 0) {
            return Solved::Unequal;
        }
        let solution = Poly(rest.0.iter().map(|(m, r)| (m.clone(), -(r / c))).collect());
        return match to_ty(&solution) {
            Some(ty) => Solved::Bind(*v, ty),
            None => Solved::Unequal,
        };
    }
    Solved::Unequal
}

/// A length as written: `2 * K + 2`. A product inside a sum needs no
/// parentheses, and a sum is never inside a product in normal form.
pub fn display(ty: &Ty) -> Option<String> {
    let Ty::Named(name, args, _) = ty else {
        return None;
    };
    if is_assoc(name) {
        return Some(format!("{}{name}", args.first()?));
    }
    if !is_compound(name) {
        return None;
    }
    let sep = if name == SUM { " + " } else { " * " };
    Some(args.iter().map(Ty::to_string).collect::<Vec<_>>().join(sep))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(value: u64) -> Ty {
        Ty::named(&value.to_string())
    }

    fn k(name: &str) -> Ty {
        Ty::Param(Name::from(name))
    }

    #[test]
    fn like_terms_combine() {
        let twice = combine(PRODUCT, n(2), k("K"));
        let four = normalize(&Ty::generic(SUM, vec![twice.clone(), twice]));
        assert_eq!(four, combine(PRODUCT, n(4), k("K")));
        assert_eq!(four.to_string(), "4 * K");
    }

    #[test]
    fn terms_are_ordered_and_constants_fold() {
        let sum = normalize(&Ty::generic(SUM, vec![n(1), k("K"), n(1)]));
        assert_eq!(sum.to_string(), "K + 2");
        let product = combine(PRODUCT, n(2), n(3));
        assert_eq!(product, n(6));
    }

    #[test]
    fn a_sum_in_a_product_distributes() {
        let sum = combine(SUM, k("A"), n(1));
        let product = combine(PRODUCT, n(2), sum);
        assert_eq!(product.to_string(), "2 * A + 2");
    }

    #[test]
    fn a_variable_alone_in_a_term_is_solved() {
        let v = Ty::Var(0);
        let lhs = combine(SUM, combine(PRODUCT, n(3), v), n(2));
        assert_eq!(solve(&lhs, &n(11)), Solved::Bind(0, n(3)));
        assert_eq!(solve(&lhs, &n(12)), Solved::Unequal);
        let plus_one = combine(SUM, Ty::Var(1), n(1));
        let param = combine(SUM, k("K"), n(1));
        assert_eq!(solve(&plus_one, &param), Solved::Bind(1, k("K")));
    }

    #[test]
    fn a_length_cannot_go_negative_or_exceed_an_int() {
        assert_eq!(
            solve(&combine(SUM, Ty::Var(0), n(5)), &n(2)),
            Solved::Unequal
        );
        let big = combine(PRODUCT, n(i64::MAX as u64), n(2));
        assert_eq!(value(&big), None);
    }
}
