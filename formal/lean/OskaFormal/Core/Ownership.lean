import OskaFormal.Core.Syntax
import OskaFormal.Core.Semantics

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
    | .closure _ h caps _ _ _ => if caps.contains s && decide (s < h) then 1 else 0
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

theorem findFunction_mem' : ∀ (fs : List Function) (name : String) (f : Function),
    findFunction fs name = some f → f ∈ fs
  | [], _, _, h => by simp [findFunction] at h
  | g :: fs, name, f, h => by
    unfold findFunction at h
    by_cases hg : g.name = name
    · simp [hg] at h
      subst h
      exact List.mem_cons_self
    · simp [hg] at h
      exact List.mem_cons_of_mem _ (findFunction_mem' fs name f h)

/-- The `ref` parameters of a program, as `uses` reads them: argument `i` of
a call of `f` (a mutating method's receiver first) is borrowed when that
parameter is `ref`. -/
def refParams (P : Program) : RefParams := fun f i =>
  match P.find? f with
  | some fn => ((fn.allParams)[i]?.map (·.isRef)).getD false
  | none => false

/-- A program with no `ref` parameter borrows nothing. -/
theorem refParams_none (P : Program) (h : ∀ fn ∈ P.functions, ∀ p ∈ fn.allParams, p.isRef = false)
    (f : String) (i : Nat) : refParams P f i = false := by
  unfold refParams
  cases hf : P.find? f with
  | none => rfl
  | some fn =>
    have hmem : fn ∈ P.functions := by
      unfold Program.find? at hf
      exact findFunction_mem' _ _ _ hf
    simp only
    cases hp : (fn.allParams)[i]? with
    | none => rfl
    | some p => simp [h fn hmem p (List.mem_of_getElem? hp)]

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
    | .closure _ h caps _ _ _ => if caps.contains s && decide (s < h) then 1 else 0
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

/-- A closed value reads no slot: no count of it is above 0. -/
def Closed (R : RefParams) (v : Expr) : Prop :=
  ∀ i, Expr.uses R i v = 0 ∧ Expr.lowUses R i v = 0

theorem usesBorrowed_closed (R : RefParams) {v : Expr} (h : Closed R v) (s : Nat) :
    Expr.usesBorrowed R s v = 0 := by
  cases v <;> first | rfl | (simp only [Expr.usesBorrowed]; try exact (h s).1)

theorem lowUsesBorrowed_closed (R : RefParams) {v : Expr} (h : Closed R v) (s : Nat) :
    Expr.lowUsesBorrowed R s v = 0 := by
  cases v <;> first | rfl | (simp only [Expr.lowUsesBorrowed]; try exact (h s).2)

theorem shiftCaptures_contains (cs : List Nat) (i : Nat) :
    (shiftCaptures cs).contains i = cs.contains (i + 1) := by
  apply Bool.eq_iff_iff.2
  simp only [List.contains_iff_exists_mem_beq, shiftCaptures, List.mem_filterMap]
  constructor
  · rintro ⟨a, ⟨c, hc, hca⟩, hb⟩
    by_cases h0 : c = 0
    · simp [h0] at hca
    · simp [h0] at hca
      subst hca
      simp at hb
      exact ⟨c, hc, by simp; omega⟩
  · rintro ⟨a, ha, hb⟩
    simp at hb
    subst hb
    exact ⟨i, ⟨i + 1, ha, by simp⟩, by simp⟩

theorem usesBorrowed_nonlocal (R : RefParams) (s : Nat) {a : Expr}
    (h : ∀ n, a ≠ .local_ n) : Expr.usesBorrowed R s a = Expr.uses R s a := by
  cases a with
  | local_ n => exact absurd rfl (h n)
  | _ => simp [Expr.usesBorrowed]

theorem subst_nonlocal (v : Expr) {a : Expr} (h : ∀ n, a ≠ .local_ n) :
    ∀ n, Expr.subst v a ≠ .local_ n := by
  intro n
  cases a with
  | local_ m => exact absurd rfl (h m)
  | closure ps hh cs cf ret body => cases hh <;> simp [Expr.subst]
  | _ => simp [Expr.subst]

mutual
  /-- Putting a closed value for slot 0 keeps the move count of every other
  slot, which the substitution renumbers: a call or a `let` step does not
  change what the rest of the body moves. -/
  theorem Expr.uses_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ e : Expr, Expr.uses R i (Expr.subst v e) = Expr.uses R (i + 1) e
    | .unit | .int _ | .bool _ | .str _ | .path _ | .cap _ _ | .ioError
    | .var_ _ | .scopeHandle | .taskHandle _ => by simp [Expr.subst, Expr.uses]
    | .local_ 0 => by simp [Expr.subst, Expr.uses, (hv i).1]
    | .local_ (n + 1) => by simp [Expr.subst, Expr.uses]
    | .result _ e => by simp only [Expr.subst, Expr.uses]; exact Expr.uses_subst R hv i e
    | .try_ e _ => by simp only [Expr.subst, Expr.uses]; exact Expr.uses_subst R hv i e
    | .frame e => by simp only [Expr.subst, Expr.uses]; exact Expr.uses_subst R hv i e
    | .neg e => by simp only [Expr.subst, Expr.uses]; exact Expr.uses_subst R hv i e
    | .not e => by simp only [Expr.subst, Expr.uses]; exact Expr.uses_subst R hv i e
    | .field e _ => by simp only [Expr.subst, Expr.uses]; exact Expr.uses_subst R hv i e
    | .scope e => by simp only [Expr.subst, Expr.uses]; exact Expr.uses_subst R hv i e
    | .binary _ l r => by
      simp only [Expr.subst, Expr.uses, Expr.uses_subst R hv i l, Expr.uses_subst R hv i r]
    | .cell w b => by
      simp only [Expr.subst, Expr.uses, Expr.uses_subst R hv i w, Expr.uses_subst R hv i b]
    | .method _ w b => by
      simp only [Expr.subst, Expr.uses, Expr.uses_subst R hv i w, Expr.uses_subst R hv i b]
    | .call f args => by
      simp only [Expr.subst, Expr.uses]
      exact Expr.usesCall_subst R hv i f 0 args
    | .construct _ _ fs => by
      simp only [Expr.subst, Expr.uses]; exact Expr.usesList_subst R hv i fs
    | .builtin _ args => by
      simp only [Expr.subst, Expr.uses]; exact Expr.usesList_subst R hv i args
    | .mutCall _ _ args => by
      simp only [Expr.subst, Expr.uses]; exact Expr.usesList_subst R hv i args
    | .callValue c args => by
      simp only [Expr.subst, Expr.uses, Expr.uses_subst R hv i c, Expr.usesList_subst R hv i args]
    | .scopeRun ts b => by
      simp only [Expr.subst, Expr.uses, Expr.usesList_subst R hv i ts, Expr.uses_subst R hv i b]
    | .if_ c t e => by
      simp only [Expr.subst, Expr.uses, Expr.uses_subst R hv i c, Expr.uses_subst R hv i t,
        Expr.usesOpt_subst R hv i e]
    | .block ss val => by
      simp only [Expr.subst, Expr.uses, Expr.usesStmts_subst R hv i ss,
        Expr.usesOpt_subst R hv i val]
    | .match_ sc arms => by
      simp only [Expr.subst, Expr.uses, Expr.uses_subst R hv i sc,
        Expr.usesGuards_subst R hv i arms, Expr.usesBodies_subst R hv i arms]
    | .closure ps 0 cs cf ret body => by
      simp [Expr.subst, Expr.uses]
    | .closure ps (h + 1) cs cf ret body => by
      simp only [Expr.subst, Expr.uses, shiftCaptures_contains]
      by_cases hc : cs.contains (i + 1) = true
      · by_cases hl : i < h
        · have : i + 1 < h + 1 := by omega
          simp [hl, this]
        · have : ¬ i + 1 < h + 1 := by omega
          simp [hl, this]
      · simp

  theorem Expr.usesCall_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat)
      (f : String) :
      ∀ (k : Nat) (args : List Expr),
        Expr.usesCall R i f k (Expr.substList v args) = Expr.usesCall R (i + 1) f k args
    | _, [] => by simp [Expr.substList, Expr.usesCall]
    | k, a :: rest => by
      simp only [Expr.substList, Expr.usesCall, Expr.usesCall_subst R hv i f (k + 1) rest]
      have hb : Expr.usesBorrowed R i (Expr.subst v a) = Expr.usesBorrowed R (i + 1) a := by
        by_cases hl : ∃ n, a = .local_ n
        · obtain ⟨n, rfl⟩ := hl
          cases n <;> simp [Expr.subst, Expr.usesBorrowed, usesBorrowed_closed R hv]
        · have hn : ∀ n, a ≠ .local_ n := fun n h => hl ⟨n, h⟩
          rw [usesBorrowed_nonlocal R _ (subst_nonlocal v hn), usesBorrowed_nonlocal R _ hn]
          exact Expr.uses_subst R hv i a
      rw [hb, Expr.uses_subst R hv i a]

  theorem Expr.usesList_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ es : List Expr, Expr.usesList R i (Expr.substList v es) = Expr.usesList R (i + 1) es
    | [] => by simp [Expr.substList, Expr.usesList]
    | e :: es => by
      simp only [Expr.substList, Expr.usesList, Expr.uses_subst R hv i e,
        Expr.usesList_subst R hv i es]

  theorem Expr.usesOpt_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ e : Option Expr, Expr.usesOpt R i (Expr.substOpt v e) = Expr.usesOpt R (i + 1) e
    | none => by simp [Expr.substOpt, Expr.usesOpt]
    | some e => by simp only [Expr.substOpt, Expr.usesOpt]; exact Expr.uses_subst R hv i e

  theorem Expr.usesStmts_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ ss : List Stmt, Expr.usesStmts R i (Expr.substStmts v ss) = Expr.usesStmts R (i + 1) ss
    | [] => by simp [Expr.substStmts, Expr.usesStmts]
    | .let_ _ _ e :: ss => by
      simp only [Expr.substStmts, Expr.usesStmts, Expr.uses_subst R hv i e,
        Expr.usesStmts_subst R hv i ss]
    | .expr e :: ss => by
      simp only [Expr.substStmts, Expr.usesStmts, Expr.uses_subst R hv i e,
        Expr.usesStmts_subst R hv i ss]
    | .var_ _ e :: ss => by
      simp only [Expr.substStmts, Expr.usesStmts, Expr.uses_subst R hv i e,
        Expr.usesStmts_subst R hv i ss]
    | .assign _ e :: ss => by
      simp only [Expr.substStmts, Expr.usesStmts, Expr.uses_subst R hv i e,
        Expr.usesStmts_subst R hv i ss]

  theorem Expr.usesGuards_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ arms : List Arm, Expr.usesGuards R i (Expr.substArms v arms) = Expr.usesGuards R (i + 1) arms
    | [] => by simp [Expr.substArms, Expr.usesGuards]
    | .mk _ g _ :: arms => by
      simp only [Expr.substArms, Expr.usesGuards, Expr.usesOpt_subst R hv i g,
        Expr.usesGuards_subst R hv i arms]

  theorem Expr.usesBodies_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ arms : List Arm, Expr.usesBodies R i (Expr.substArms v arms) = Expr.usesBodies R (i + 1) arms
    | [] => by simp [Expr.substArms, Expr.usesBodies]
    | .mk _ _ b :: arms => by
      simp only [Expr.substArms, Expr.usesBodies, Expr.uses_subst R hv i b,
        Expr.usesBodies_subst R hv i arms]
end

theorem lowUsesBorrowed_nonlocal (R : RefParams) (s : Nat) {a : Expr}
    (h : ∀ n, a ≠ .local_ n) : Expr.lowUsesBorrowed R s a = Expr.lowUses R s a := by
  cases a with
  | local_ n => exact absurd rfl (h n)
  | _ => simp [Expr.lowUsesBorrowed]

mutual
  /-- The same for the lower bound. -/
  theorem Expr.lowUses_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ e : Expr, Expr.lowUses R i (Expr.subst v e) = Expr.lowUses R (i + 1) e
    | .unit | .int _ | .bool _ | .str _ | .path _ | .cap _ _ | .ioError
    | .var_ _ | .scopeHandle | .taskHandle _ => by simp [Expr.subst, Expr.lowUses]
    | .local_ 0 => by simp [Expr.subst, Expr.lowUses, (hv i).2]
    | .local_ (n + 1) => by simp [Expr.subst, Expr.lowUses]
    | .result _ e => by simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUses_subst R hv i e
    | .try_ e _ => by simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUses_subst R hv i e
    | .frame e => by simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUses_subst R hv i e
    | .neg e => by simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUses_subst R hv i e
    | .not e => by simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUses_subst R hv i e
    | .field e _ => by simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUses_subst R hv i e
    | .scope e => by simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUses_subst R hv i e
    | .binary _ l r => by
      simp only [Expr.subst, Expr.lowUses, Expr.lowUses_subst R hv i l, Expr.lowUses_subst R hv i r]
    | .cell w b => by
      simp only [Expr.subst, Expr.lowUses, Expr.lowUses_subst R hv i w, Expr.lowUses_subst R hv i b]
    | .method _ w b => by
      simp only [Expr.subst, Expr.lowUses, Expr.lowUses_subst R hv i w, Expr.lowUses_subst R hv i b]
    | .call f args => by
      simp only [Expr.subst, Expr.lowUses]
      exact Expr.lowUsesCall_subst R hv i f 0 args
    | .construct _ _ fs => by
      simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUsesList_subst R hv i fs
    | .builtin _ args => by
      simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUsesList_subst R hv i args
    | .mutCall _ _ args => by
      simp only [Expr.subst, Expr.lowUses]; exact Expr.lowUsesList_subst R hv i args
    | .callValue c args => by
      simp only [Expr.subst, Expr.lowUses, Expr.lowUses_subst R hv i c, Expr.lowUsesList_subst R hv i args]
    | .scopeRun ts b => by
      simp only [Expr.subst, Expr.lowUses, Expr.lowUsesList_subst R hv i ts, Expr.lowUses_subst R hv i b]
    | .if_ c t e => by
      simp only [Expr.subst, Expr.lowUses, Expr.lowUses_subst R hv i c, Expr.lowUses_subst R hv i t,
        Expr.lowUsesOpt_subst R hv i e]
    | .block ss val => by
      simp only [Expr.subst, Expr.lowUses, Expr.lowUsesStmts_subst R hv i ss,
        Expr.lowUsesOpt_subst R hv i val]
    | .match_ sc arms => by
      simp only [Expr.subst, Expr.lowUses, Expr.lowUses_subst R hv i sc,
        Expr.lowUsesBodies_subst R hv i arms]
    | .closure ps 0 cs cf ret body => by
      simp [Expr.subst, Expr.lowUses]
    | .closure ps (h + 1) cs cf ret body => by
      simp only [Expr.subst, Expr.lowUses, shiftCaptures_contains]
      by_cases hc : cs.contains (i + 1) = true
      · by_cases hl : i < h
        · have : i + 1 < h + 1 := by omega
          simp [hl, this]
        · have : ¬ i + 1 < h + 1 := by omega
          simp [hl, this]
      · simp

  theorem Expr.lowUsesCall_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat)
      (f : String) :
      ∀ (k : Nat) (args : List Expr),
        Expr.lowUsesCall R i f k (Expr.substList v args) = Expr.lowUsesCall R (i + 1) f k args
    | _, [] => by simp [Expr.substList, Expr.lowUsesCall]
    | k, a :: rest => by
      simp only [Expr.substList, Expr.lowUsesCall, Expr.lowUsesCall_subst R hv i f (k + 1) rest]
      have hb : Expr.lowUsesBorrowed R i (Expr.subst v a) = Expr.lowUsesBorrowed R (i + 1) a := by
        by_cases hl : ∃ n, a = .local_ n
        · obtain ⟨n, rfl⟩ := hl
          cases n <;> simp [Expr.subst, Expr.lowUsesBorrowed, lowUsesBorrowed_closed R hv]
        · have hn : ∀ n, a ≠ .local_ n := fun n h => hl ⟨n, h⟩
          rw [lowUsesBorrowed_nonlocal R _ (subst_nonlocal v hn), lowUsesBorrowed_nonlocal R _ hn]
          exact Expr.lowUses_subst R hv i a
      rw [hb, Expr.lowUses_subst R hv i a]

  theorem Expr.lowUsesList_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ es : List Expr, Expr.lowUsesList R i (Expr.substList v es) = Expr.lowUsesList R (i + 1) es
    | [] => by simp [Expr.substList, Expr.lowUsesList]
    | e :: es => by
      simp only [Expr.substList, Expr.lowUsesList, Expr.lowUses_subst R hv i e,
        Expr.lowUsesList_subst R hv i es]

  theorem Expr.lowUsesOpt_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ e : Option Expr, Expr.lowUsesOpt R i (Expr.substOpt v e) = Expr.lowUsesOpt R (i + 1) e
    | none => by simp [Expr.substOpt, Expr.lowUsesOpt]
    | some e => by simp only [Expr.substOpt, Expr.lowUsesOpt]; exact Expr.lowUses_subst R hv i e

  theorem Expr.lowUsesStmts_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ ss : List Stmt, Expr.lowUsesStmts R i (Expr.substStmts v ss) = Expr.lowUsesStmts R (i + 1) ss
    | [] => by simp [Expr.substStmts, Expr.lowUsesStmts]
    | .let_ _ _ e :: ss => by
      simp only [Expr.substStmts, Expr.lowUsesStmts, Expr.lowUses_subst R hv i e,
        Expr.lowUsesStmts_subst R hv i ss]
    | .expr e :: ss => by
      simp only [Expr.substStmts, Expr.lowUsesStmts, Expr.lowUses_subst R hv i e,
        Expr.lowUsesStmts_subst R hv i ss]
    | .var_ _ e :: ss => by
      simp only [Expr.substStmts, Expr.lowUsesStmts, Expr.lowUses_subst R hv i e,
        Expr.lowUsesStmts_subst R hv i ss]
    | .assign _ e :: ss => by
      simp only [Expr.substStmts, Expr.lowUsesStmts, Expr.lowUses_subst R hv i e,
        Expr.lowUsesStmts_subst R hv i ss]

  theorem Expr.lowUsesBodies_subst (R : RefParams) {v : Expr} (hv : Closed R v) (i : Nat) :
      ∀ arms : List Arm,
        Expr.lowUsesBodies R i (Expr.substArms v arms) = Expr.lowUsesBodies R (i + 1) arms
    | [] => by simp [Expr.substArms, Expr.lowUsesBodies]
    | .mk _ _ b :: arms => by
      simp only [Expr.substArms, Expr.lowUsesBodies, Expr.lowUses_subst R hv i b,
        Expr.lowUsesBodies_subst R hv i arms]
end

/-- A closed value put for slot 0 keeps every other slot's affine rule. -/
theorem AffineOk.subst {R : RefParams} {v : Expr} (hv : Closed R v) {i : Nat} {e : Expr}
    (h : AffineOk R (i + 1) e) : AffineOk R i (Expr.subst v e) := by
  unfold AffineOk at *
  rw [Expr.uses_subst R hv i e]
  exact h

/-- A closed value put for slot 0 keeps every other slot's linear rule. -/
theorem LinearOk.subst {R : RefParams} {v : Expr} (hv : Closed R v) {i : Nat} {e : Expr}
    (h : LinearOk R (i + 1) e) : LinearOk R i (Expr.subst v e) := by
  unfold LinearOk at *
  rw [Expr.uses_subst R hv i e, Expr.lowUses_subst R hv i e]
  exact h


end Ownership
end OskaFormal.Core
