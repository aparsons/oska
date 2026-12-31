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
affine discipline (E0448 on a second move). -/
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

end Ownership
end OskaFormal.Core
