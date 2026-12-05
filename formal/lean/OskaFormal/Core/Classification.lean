/-!
# Classification and the sink ceiling

ADR 0029: text and bytes carry a **classification**, one of
`Public < Internal < Confidential < Restricted`, and each sink has a
**ceiling**, the highest classification it accepts (`Public` by default:
`Stdout.println`, `Stderr.println` and `dbg`). The checker erases the
classification after checking, so, like the trust flag, it is not in the
core IR and not in the typing or the semantics of Oska Core. This module
models the two rules the checker applies to it, so they are proved apart
from the checker:

- the flow rule: a value flows into a slot of the same or a higher
  classification (`Flows`), and a prelude operation gives its result the
  highest classification of its inputs (`join`), as interpolation does;
- the ceiling check: a sink accepts a value that is not above its ceiling
  (`Accepts`), and attenuating a ceiling never raises it.
-/

namespace OskaFormal

/-- The four classifications, lowest first. -/
inductive Classification where
  | Public
  | Internal
  | Confidential
  | Restricted
  deriving DecidableEq, Repr

namespace Classification

/-- The place of a classification on the ladder. -/
def level : Classification → Nat
  | .Public => 0
  | .Internal => 1
  | .Confidential => 2
  | .Restricted => 3

/-- A value of classification `a` may flow into a slot of classification
`b`: the same or a higher one, never a lower one. -/
abbrev Flows (a b : Classification) : Prop := a.level ≤ b.level

/-- The classification of a result built from inputs of classifications
`a` and `b`: the highest of the two. -/
def join (a b : Classification) : Classification :=
  if a.level ≤ b.level then b else a

/-- A sink whose ceiling is `ceiling` accepts a value of classification
`v` when it is not above the ceiling. -/
abbrev Accepts (ceiling v : Classification) : Prop := v.level ≤ ceiling.level

/-- Attenuating a ceiling `c` by `d` gives the lower of the two. -/
def attenuate (c d : Classification) : Classification :=
  if d.level ≤ c.level then d else c

theorem flows_refl (a : Classification) : Flows a a := Nat.le_refl _

theorem flows_trans {a b c : Classification} (h : Flows a b) (h' : Flows b c) :
    Flows a c := Nat.le_trans h h'

/-- The join is above both inputs, so no operation lowers a label. -/
theorem flows_join_left (a b : Classification) : Flows a (join a b) := by
  cases a <;> cases b <;> decide

theorem flows_join_right (a b : Classification) : Flows b (join a b) := by
  cases a <;> cases b <;> decide

/-- The join is the least such classification. -/
theorem join_least (a b c : Classification) :
    Flows a c → Flows b c → Flows (join a b) c := by
  cases a <;> cases b <;> cases c <;> decide

/-- With the default ceiling, a sink accepts exactly `Public` values. -/
theorem accepts_public_iff (v : Classification) : Accepts .Public v ↔ v = .Public := by
  cases v <;> decide

/-- Interpolating or combining values is accepted exactly when each
part is: no route builds an acceptable value from an unacceptable one. -/
theorem accepts_join_iff (c a b : Classification) :
    Accepts c (join a b) ↔ Accepts c a ∧ Accepts c b := by
  cases a <;> cases b <;> cases c <;> decide

/-- Attenuation never raises a ceiling. -/
theorem attenuate_never_widens (c d : Classification) : Flows (attenuate c d) c := by
  cases c <;> cases d <;> decide

/-- A value an attenuated sink accepts, the original sink accepts. -/
theorem accepts_attenuate (c d v : Classification) (h : Accepts (attenuate c d) v) :
    Accepts c v :=
  Nat.le_trans h (attenuate_never_widens c d)

end Classification

end OskaFormal
