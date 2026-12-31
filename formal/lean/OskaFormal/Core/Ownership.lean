import OskaFormal.Core.Syntax

/-!
# Oska Core: the use-once rule (ADR 0082, ticket #1386)

A static discipline over `Expr`, kept apart from `Typing.lean`. A slot that
holds a use-once value (a struct or enum the program marks `affine` or
`linear`) is *moved* each time it is read as a value; a `ref` parameter
borrows instead, so passing the slot to one does not move it.

The semantics of Oska Core copy values, so this file states the discipline
on the program text; it does not change a run.

`uses R s e` is an upper bound on how many times one run of `e` moves slot
`s`: a sequence adds, a branch takes the larger side, a closure counts as
one move of each slot it captures (it takes them by value). `R f i` says
that parameter `i` of function `f` is a `ref` parameter.
-/

namespace OskaFormal.Core
namespace Ownership

/-- Which parameters of which functions are `ref`: `R f i` is true when the
`i`th argument of a call of `f` is borrowed, not moved. -/
abbrev RefParams := String → Nat → Bool

mutual
  /-- An upper bound on the moves of slot `s` in one run of `e`. -/
  def Expr.uses (R : RefParams) (s : Nat) : Expr → Nat
    | .local_ n => if n = s then 1 else 0
    | .call f args => Expr.usesCall R s f 0 args
    | .if_ c t e => Expr.uses R s c + max (Expr.uses R s t) (Expr.usesOpt R s e)
    | .block ss v => Expr.usesStmts R s ss + Expr.usesOpt R s v
    | .match_ sc arms =>
      Expr.uses R s sc + Expr.usesGuards R s arms + Expr.usesBodies R s arms
    | .closure _ _ caps _ _ _ => if caps.contains s then 1 else 0
    | .result _ v => Expr.uses R s v
    | .try_ v _ => Expr.uses R s v
    | .neg v => Expr.uses R s v
    | .not v => Expr.uses R s v
    | .frame v => Expr.uses R s v
    | .field v _ => Expr.uses R s v
    | .binary _ a b => Expr.uses R s a + Expr.uses R s b
    | .construct _ _ fs => Expr.usesList R s fs
    | .builtin _ args => Expr.usesList R s args
    | .callValue c args => Expr.uses R s c + Expr.usesList R s args
    | .mutCall _ _ args => Expr.usesList R s args
    | .cell v b => Expr.uses R s v + Expr.uses R s b
    | .method _ v b => Expr.uses R s v + Expr.uses R s b
    | .scope b => Expr.uses R s b
    | .scopeRun ts b => Expr.usesList R s ts + Expr.uses R s b
    | .unit | .str _ | .path _ | .cap _ _ | .ioError | .int _ | .bool _
    | .var_ _ | .scopeHandle | .taskHandle _ => 0

  /-- The arguments of a call of `f` from index `i`: a `ref` argument that
  is a slot read borrows, so it is no move. -/
  def Expr.usesCall (R : RefParams) (s : Nat) (f : String) : Nat → List Expr → Nat
    | _, [] => 0
    | i, a :: rest =>
      (if R f i then Expr.usesBorrowed R s a else Expr.uses R s a)
        + Expr.usesCall R s f (i + 1) rest

  /-- An argument in a `ref` position: a plain slot read does not move. -/
  def Expr.usesBorrowed (R : RefParams) (s : Nat) : Expr → Nat
    | .local_ _ => 0
    | e => Expr.uses R s e

  def Expr.usesList (R : RefParams) (s : Nat) : List Expr → Nat
    | [] => 0
    | e :: es => Expr.uses R s e + Expr.usesList R s es

  def Expr.usesOpt (R : RefParams) (s : Nat) : Option Expr → Nat
    | none => 0
    | some e => Expr.uses R s e

  def Expr.usesStmts (R : RefParams) (s : Nat) : List Stmt → Nat
    | [] => 0
    | .let_ _ _ e :: ss => Expr.uses R s e + Expr.usesStmts R s ss
    | .expr e :: ss => Expr.uses R s e + Expr.usesStmts R s ss
    | .var_ _ e :: ss => Expr.uses R s e + Expr.usesStmts R s ss
    | .assign _ e :: ss => Expr.uses R s e + Expr.usesStmts R s ss

  /-- Every guard may run before a later arm is chosen, so guards add. -/
  def Expr.usesGuards (R : RefParams) (s : Nat) : List Arm → Nat
    | [] => 0
    | .mk _ g _ :: arms => Expr.usesOpt R s g + Expr.usesGuards R s arms

  /-- Only one arm's body runs, so bodies take the larger side. -/
  def Expr.usesBodies (R : RefParams) (s : Nat) : List Arm → Nat
    | [] => 0
    | .mk _ _ b :: arms => max (Expr.uses R s b) (Expr.usesBodies R s arms)
end

/-- A slot of a use-once type is used at most once on every path: the
affine discipline (E0448 on a second move; a closure that captures a use-once value is E0449 and never reaches this count). -/
def AffineOk (R : RefParams) (s : Nat) (body : Expr) : Prop :=
  Expr.uses R s body ≤ 1

theorem uses_local_self (R : RefParams) (s : Nat) :
    Expr.uses R s (.local_ s) = 1 := by
  simp [Expr.uses]

theorem uses_local_other (R : RefParams) {s n : Nat} (h : n ≠ s) :
    Expr.uses R s (.local_ n) = 0 := by
  simp [Expr.uses, h]

theorem uses_ref_arg (R : RefParams) (s : Nat) (f : String)
    (h : R f 0 = true) :
    Expr.uses R s (.call f [.local_ s]) = 0 := by
  simp [Expr.uses, Expr.usesCall, Expr.usesBorrowed, h]

theorem uses_move_arg (R : RefParams) (s : Nat) (f : String)
    (h : R f 0 = false) :
    Expr.uses R s (.call f [.local_ s]) = 1 := by
  simp [Expr.uses, Expr.usesCall, h]

/-- Two moves in one sequence break the affine rule. -/
theorem not_affine_twice (R : RefParams) (s : Nat) :
    ¬ AffineOk R s (.binary .add (.local_ s) (.local_ s)) := by
  simp [AffineOk, Expr.uses]

/-- Moving on both sides of a branch is fine: only one side runs. -/
theorem affine_branches (R : RefParams) (s : Nat) :
    AffineOk R s (.if_ (.bool true) (.local_ s) (some (.local_ s))) := by
  simp [AffineOk, Expr.uses, Expr.usesOpt]

mutual
  /-- A lower bound on the moves of slot `s` on every path through `e`:
  a branch takes the smaller side, a guard may not run, a closure moves
  what it captures. A linear slot must have `lowUses = 1`: consumed on
  every path (E0451 when a path leaves it). -/
  def Expr.lowUses (R : RefParams) (s : Nat) : Expr → Nat
    | .local_ n => if n = s then 1 else 0
    | .call f args => Expr.lowUsesCall R s f 0 args
    | .if_ c t e => Expr.lowUses R s c + min (Expr.lowUses R s t) (Expr.lowUsesOpt R s e)
    | .block ss v => Expr.lowUsesStmts R s ss + Expr.lowUsesOpt R s v
    | .match_ sc arms => Expr.lowUses R s sc + (Expr.lowUsesBodies R s arms).getD 0
    | .closure _ _ caps _ _ _ => if caps.contains s then 1 else 0
    | .result _ v => Expr.lowUses R s v
    | .try_ v _ => Expr.lowUses R s v
    | .neg v => Expr.lowUses R s v
    | .not v => Expr.lowUses R s v
    | .frame v => Expr.lowUses R s v
    | .field v _ => Expr.lowUses R s v
    | .binary _ a b => Expr.lowUses R s a + Expr.lowUses R s b
    | .construct _ _ fs => Expr.lowUsesList R s fs
    | .builtin _ args => Expr.lowUsesList R s args
    | .callValue c args => Expr.lowUses R s c + Expr.lowUsesList R s args
    | .mutCall _ _ args => Expr.lowUsesList R s args
    | .cell v b => Expr.lowUses R s v + Expr.lowUses R s b
    | .method _ v b => Expr.lowUses R s v + Expr.lowUses R s b
    | .scope b => Expr.lowUses R s b
    | .scopeRun ts b => Expr.lowUsesList R s ts + Expr.lowUses R s b
    | .unit | .str _ | .path _ | .cap _ _ | .ioError | .int _ | .bool _
    | .var_ _ | .scopeHandle | .taskHandle _ => 0

  def Expr.lowUsesCall (R : RefParams) (s : Nat) (f : String) : Nat → List Expr → Nat
    | _, [] => 0
    | i, a :: rest =>
      (if R f i then Expr.lowUsesBorrowed R s a else Expr.lowUses R s a)
        + Expr.lowUsesCall R s f (i + 1) rest

  def Expr.lowUsesBorrowed (R : RefParams) (s : Nat) : Expr → Nat
    | .local_ _ => 0
    | e => Expr.lowUses R s e

  def Expr.lowUsesList (R : RefParams) (s : Nat) : List Expr → Nat
    | [] => 0
    | e :: es => Expr.lowUses R s e + Expr.lowUsesList R s es

  def Expr.lowUsesOpt (R : RefParams) (s : Nat) : Option Expr → Nat
    | none => 0
    | some e => Expr.lowUses R s e

  def Expr.lowUsesStmts (R : RefParams) (s : Nat) : List Stmt → Nat
    | [] => 0
    | .let_ _ _ e :: ss => Expr.lowUses R s e + Expr.lowUsesStmts R s ss
    | .expr e :: ss => Expr.lowUses R s e + Expr.lowUsesStmts R s ss
    | .var_ _ e :: ss => Expr.lowUses R s e + Expr.lowUsesStmts R s ss
    | .assign _ e :: ss => Expr.lowUses R s e + Expr.lowUsesStmts R s ss

  /-- The smallest count over the arm bodies; `none` for no arm. -/
  def Expr.lowUsesBodies (R : RefParams) (s : Nat) : List Arm → Option Nat
    | [] => none
    | .mk _ _ b :: arms =>
      match Expr.lowUsesBodies R s arms with
      | none => some (Expr.lowUses R s b)
      | some n => some (min (Expr.lowUses R s b) n)
end

/-- A linear slot is moved exactly once on every path: the affine bound
and the lower bound meet. -/
def LinearOk (R : RefParams) (s : Nat) (body : Expr) : Prop :=
  Expr.uses R s body ≤ 1 ∧ 1 ≤ Expr.lowUses R s body

/-- A linear slot that one branch drops is refused. -/
theorem not_linear_dropped_branch (R : RefParams) (s : Nat) :
    ¬ LinearOk R s (.if_ (.bool true) (.local_ s) (some .unit)) := by
  simp [LinearOk, Expr.lowUses, Expr.lowUsesOpt]

/-- A linear slot moved on both branches is accepted. -/
theorem linear_both_branches (R : RefParams) (s : Nat) :
    LinearOk R s (.if_ (.bool true) (.local_ s) (some (.local_ s))) := by
  simp [LinearOk, Expr.uses, Expr.usesOpt, Expr.lowUses, Expr.lowUsesOpt]

/-- A linear slot only borrowed is never consumed: refused. -/
theorem not_linear_only_borrowed (R : RefParams) (s : Nat) (f : String)
    (h : R f 0 = true) :
    ¬ LinearOk R s (.call f [.local_ s]) := by
  simp [LinearOk, Expr.lowUses, Expr.lowUsesCall, Expr.lowUsesBorrowed, h]

mutual
  /-- The lower bound never exceeds the upper bound. -/
  theorem Expr.lowUses_le_uses (R : RefParams) (s : Nat) :
      ∀ e : Expr, Expr.lowUses R s e ≤ Expr.uses R s e
    | .local_ n => by simp [Expr.lowUses, Expr.uses]
    | .call f args => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUsesCall_le R s f 0 args
    | .if_ c t e => by
      have h1 := Expr.lowUses_le_uses R s c
      have h2 := Expr.lowUses_le_uses R s t
      have h3 := Expr.lowUsesOpt_le R s e
      simp only [Expr.lowUses, Expr.uses]
      omega
    | .block ss v => by
      have h1 := Expr.lowUsesStmts_le R s ss
      have h2 := Expr.lowUsesOpt_le R s v
      simp only [Expr.lowUses, Expr.uses]
      omega
    | .match_ sc arms => by
      have h1 := Expr.lowUses_le_uses R s sc
      have h2 := Expr.lowUsesBodies_le R s arms
      simp only [Expr.lowUses, Expr.uses]
      omega
    | .closure _ _ caps _ _ _ => by simp [Expr.lowUses, Expr.uses]
    | .result _ v => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUses_le_uses R s v
    | .try_ v _ => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUses_le_uses R s v
    | .neg v => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUses_le_uses R s v
    | .not v => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUses_le_uses R s v
    | .frame v => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUses_le_uses R s v
    | .field v _ => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUses_le_uses R s v
    | .binary _ a b => by
      have h1 := Expr.lowUses_le_uses R s a
      have h2 := Expr.lowUses_le_uses R s b
      simp only [Expr.lowUses, Expr.uses]
      omega
    | .construct _ _ fs => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUsesList_le R s fs
    | .builtin _ args => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUsesList_le R s args
    | .callValue c args => by
      have h1 := Expr.lowUses_le_uses R s c
      have h2 := Expr.lowUsesList_le R s args
      simp only [Expr.lowUses, Expr.uses]
      omega
    | .mutCall _ _ args => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUsesList_le R s args
    | .cell v b => by
      have h1 := Expr.lowUses_le_uses R s v
      have h2 := Expr.lowUses_le_uses R s b
      simp only [Expr.lowUses, Expr.uses]
      omega
    | .method _ v b => by
      have h1 := Expr.lowUses_le_uses R s v
      have h2 := Expr.lowUses_le_uses R s b
      simp only [Expr.lowUses, Expr.uses]
      omega
    | .scope b => by
      simp only [Expr.lowUses, Expr.uses]
      exact Expr.lowUses_le_uses R s b
    | .scopeRun ts b => by
      have h1 := Expr.lowUsesList_le R s ts
      have h2 := Expr.lowUses_le_uses R s b
      simp only [Expr.lowUses, Expr.uses]
      omega
    | .unit | .str _ | .path _ | .cap _ _ | .ioError | .int _ | .bool _
    | .var_ _ | .scopeHandle | .taskHandle _ => by simp [Expr.lowUses, Expr.uses]

  theorem Expr.lowUsesCall_le (R : RefParams) (s : Nat) (f : String) :
      ∀ (i : Nat) (args : List Expr),
        Expr.lowUsesCall R s f i args ≤ Expr.usesCall R s f i args
    | _, [] => by simp [Expr.lowUsesCall, Expr.usesCall]
    | i, a :: rest => by
      have h1 := Expr.lowUsesCall_le R s f (i + 1) rest
      have h2 := Expr.lowUses_le_uses R s a
      have h3 : Expr.lowUsesBorrowed R s a ≤ Expr.usesBorrowed R s a := by
        cases a <;> simp [Expr.lowUsesBorrowed, Expr.usesBorrowed] <;>
          first | exact h2 | skip
      simp only [Expr.lowUsesCall, Expr.usesCall]
      split <;> omega

  theorem Expr.lowUsesList_le (R : RefParams) (s : Nat) :
      ∀ es : List Expr, Expr.lowUsesList R s es ≤ Expr.usesList R s es
    | [] => by simp [Expr.lowUsesList, Expr.usesList]
    | e :: es => by
      have h1 := Expr.lowUses_le_uses R s e
      have h2 := Expr.lowUsesList_le R s es
      simp only [Expr.lowUsesList, Expr.usesList]
      omega

  theorem Expr.lowUsesOpt_le (R : RefParams) (s : Nat) :
      ∀ e : Option Expr, Expr.lowUsesOpt R s e ≤ Expr.usesOpt R s e
    | none => by simp [Expr.lowUsesOpt, Expr.usesOpt]
    | some e => by
      simp only [Expr.lowUsesOpt, Expr.usesOpt]
      exact Expr.lowUses_le_uses R s e

  theorem Expr.lowUsesStmts_le (R : RefParams) (s : Nat) :
      ∀ ss : List Stmt, Expr.lowUsesStmts R s ss ≤ Expr.usesStmts R s ss
    | [] => by simp [Expr.lowUsesStmts, Expr.usesStmts]
    | .let_ _ _ e :: ss => by
      have h1 := Expr.lowUses_le_uses R s e
      have h2 := Expr.lowUsesStmts_le R s ss
      simp only [Expr.lowUsesStmts, Expr.usesStmts]
      omega
    | .expr e :: ss => by
      have h1 := Expr.lowUses_le_uses R s e
      have h2 := Expr.lowUsesStmts_le R s ss
      simp only [Expr.lowUsesStmts, Expr.usesStmts]
      omega
    | .var_ _ e :: ss => by
      have h1 := Expr.lowUses_le_uses R s e
      have h2 := Expr.lowUsesStmts_le R s ss
      simp only [Expr.lowUsesStmts, Expr.usesStmts]
      omega
    | .assign _ e :: ss => by
      have h1 := Expr.lowUses_le_uses R s e
      have h2 := Expr.lowUsesStmts_le R s ss
      simp only [Expr.lowUsesStmts, Expr.usesStmts]
      omega

  /-- The smallest body count is at most the largest body count. -/
  theorem Expr.lowUsesBodies_le (R : RefParams) (s : Nat) :
      ∀ arms : List Arm,
        (Expr.lowUsesBodies R s arms).getD 0 ≤ Expr.usesBodies R s arms + Expr.usesGuards R s arms
    | [] => by simp [Expr.lowUsesBodies, Expr.usesBodies, Expr.usesGuards]
    | .mk _ g b :: arms => by
      have h1 := Expr.lowUses_le_uses R s b
      have h2 := Expr.lowUsesBodies_le R s arms
      simp only [Expr.lowUsesBodies, Expr.usesBodies, Expr.usesGuards]
      cases hh : Expr.lowUsesBodies R s arms <;> simp [hh] at h2 ⊢ <;> omega
end

end Ownership
end OskaFormal.Core
