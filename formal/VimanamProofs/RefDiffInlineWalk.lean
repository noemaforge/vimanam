/-
# What the walk does with a settled position

`settle` decides (`RefDiffInlineProofs.lean`); these theorems are about the walk
that carries the decision out: a cut is always reported, and the comparison is
silent about values that are equal.
-/
import VimanamProofs.RefDiffInlineProofs
import VimanamProofs.RefDiffWalk

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Node)

/-- **A position is compared exactly, or skipped because it is the same, or
reported**: no fourth outcome, in any state of the walk. The report is at the
position itself and is closed (`closedAt`): Breaking wherever the tables would
ask for a review. A row that reads only the new value (`nullable` becoming
`true` in a request, `false` in a response) needs no comparison for its verdict
and keeps it. -/
theorem opaquePair_faithful (os ns : Side) (p : Pointer) (k : String) (o n : J) (st : Out) :
    let ((a, b), st') := (opaquePair os ns p k o n).run st
    (SameInlined os ns k o n ∧ a = b ∧ st'.facts = st.facts) ∨
    (Faithful os ns k o n (.compare a b) ∧ st'.facts = st.facts) ∨
    (st'.facts = st.facts.push (p, .changed o n) ∧ p ∈ st'.closed) := by
  have h := settle_sound os ns st.room k o n
  simp only [opaquePair, bind, StateT.bind, get, getThe, MonadStateOf.get, StateT.get, spend,
    modify, modifyGet, MonadStateOf.modifyGet, StateT.modifyGet, StateT.run, pure]
  generalize settle os ns st.room k o n = d at h
  obtain ⟨d, used⟩ := d
  cases d with
  | same => exact .inl ⟨h, rfl, rfl⟩
  | compare a b => exact .inr (.inl ⟨h, rfl⟩)
  | cut => exact .inr (.inr ⟨rfl, Array.mem_push_self⟩)

mutual

theorem beq_symm (a b : J) (h : J.beq a b = true) : J.beq b a = true := by
  cases a <;> cases b <;> try (simp [J.beq] at h; done)
  case obj.obj a b =>
    have hk := (beq_obj _ _).mp h
    rw [beq_obj]
    intro k
    have := hk k
    cases hv : a.lookup k with
    | none =>
      cases hw : b.lookup k with
      | none => rfl
      | some w => rw [hv, hw] at this; simp [beqOpt] at this
    | some v =>
      cases hw : b.lookup k with
      | none => rw [hv, hw] at this; simp [beqOpt] at this
      | some w =>
        rw [hv, hw] at this
        have hlt := sizeOf_lookup hv
        exact beq_symm v w this
  case arr.arr xs ys => rw [beq_arr] at h ⊢; exact beqList_symm xs ys h
  case null.null => exact h
  all_goals simp only [J.beq, J.numEq, beq_iff_eq] at h ⊢; exact h.symm
termination_by sizeOf a
decreasing_by
  all_goals subst_vars
  all_goals simp only [J.obj.sizeOf_spec, J.arr.sizeOf_spec]; omega

theorem beqList_symm (xs ys : List J) (h : J.beqList xs ys = true) : J.beqList ys xs = true := by
  match xs, ys with
  | [], [] => exact h
  | [], _ :: _ => simp [J.beqList] at h
  | _ :: _, [] => simp [J.beqList] at h
  | x :: xs, y :: ys =>
    simp only [J.beqList, Bool.and_eq_true] at h ⊢
    exact ⟨beq_symm x y h.1, beqList_symm xs ys h.2⟩
termination_by sizeOf xs

end

theorem contains_of_beqList : (xs ys : List J) → J.beqList xs ys = true →
    ∀ x ∈ xs, ys.contains x = true
  | [], _, _ => by simp
  | _ :: _, [], h => by simp [J.beqList] at h
  | x :: xs, y :: ys, h => by
    simp only [J.beqList, Bool.and_eq_true] at h
    intro z hz
    simp only [List.contains_cons, Bool.or_eq_true]
    rcases List.mem_cons.mp hz with rfl | hz
    · exact .inl h.1
    · exact .inr (contains_of_beqList xs ys h.2 z hz)

theorem forIn_silent {α : Type} (f : α → W (ForInStep PUnit)) (xs : List α)
    (h : ∀ x ∈ xs, f x = pure (ForInStep.yield PUnit.unit)) :
    (forIn xs PUnit.unit fun x _ => f x) = (pure PUnit.unit : W PUnit) := by
  induction xs with
  | nil => rfl
  | cons x rest ih =>
    rw [List.forIn_cons, h x (by simp)]
    simp only [pure_bind]
    exact ih fun y hy => h y (by simp [hy])

theorem rawCmp_scalar {node : Node} {p : Pointer} {o n : J} (h : J.beq o n = true)
    (ho : notObj o) (ha : ∀ xs, o ≠ .arr xs) : rawCmp node p o n = pure () := by
  have h' : (o == n) = true := h
  unfold rawCmp
  split
  · exact absurd ho id
  · exact absurd rfl (ha _)
  · simp [h']

mutual

/-- **The comparison is silent about equal values.** So a position that is
skipped because its two sides are equal is one the comparison had nothing to
say about. -/
theorem rawCmp_silent (node : Node) (p : Pointer) (o n : J) (h : J.beq o n = true) :
    rawCmp node p o n = pure () := by
  cases o with
  | obj ok =>
    cases n <;> try (simp [J.beq] at h; done)
    rename_i nk
    have hk := (beq_obj _ _).mp h
    unfold rawCmp
    simp only [rawFields_silent node p ok nk ok hk, pure_bind]
    rw [forIn_silent _ nk ?_]
    · rfl
    intro kv hm
    have hs := lookup_isSome hm
    have := hk kv.1
    cases ha : ok.lookup kv.1 with
    | some _ => simp
    | none =>
      cases hb : nk.lookup kv.1 with
      | none => simp [hb] at hs
      | some w => rw [ha, hb] at this; simp [beqOpt] at this
  | arr xs =>
    cases n <;> try (simp [J.beq] at h; done)
    rename_i ys
    rw [beq_arr] at h
    unfold rawCmp
    split
    · have h1 := contains_of_beqList xs ys h
      have h2 := contains_of_beqList ys xs (beqList_symm xs ys h)
      rw [forIn_silent _ xs fun x hx => by simp [h1 x hx]]
      simp only [pure_bind]
      rw [forIn_silent _ ys fun y hy => by simp [h2 y hy]]
      rfl
    · exact rawItems_silent node p 0 xs ys h
  | _ => exact rawCmp_scalar h trivial (by simp)
termination_by (sizeOf o, 0)
decreasing_by
  all_goals subst_vars
  all_goals exact Prod.Lex.left _ _ (by simp)

theorem rawFields_silent (node : Node) (p : Pointer) (ok nk rest : List (String × J))
    (h : ∀ k, beqOpt (ok.lookup k) (nk.lookup k) = true) :
    rawFields node p ok nk rest = pure () := by
  match rest with
  | [] => rw [rawFields]
  | (k, _) :: rest =>
    rw [rawFields, rawFields_silent node p ok nk rest h]
    have := h k
    split
    · rename_i ov nv hv hw
      rw [hv, hw] at this
      have hlt := sizeOf_lookup hv
      rw [rawCmp_silent _ _ ov nv this]; rfl
    · rename_i ov hv hw; rw [hv, hw] at this; simp [beqOpt] at this
    · rfl
termination_by (sizeOf ok, rest.length + 1)
decreasing_by
  · exact Prod.Lex.right _ (by simp)
  · exact Prod.Lex.left _ _ (by assumption)

theorem rawItems_silent (node : Node) (p : Pointer) (i : Nat) (xs ys : List J)
    (h : J.beqList xs ys = true) : rawItems node p i xs ys = pure () := by
  match xs, ys with
  | [], [] => rw [rawItems]
  | [], _ :: _ => simp [J.beqList] at h
  | _ :: _, [] => simp [J.beqList] at h
  | x :: xs, y :: ys =>
    simp only [J.beqList, Bool.and_eq_true] at h
    rw [rawItems, rawCmp_silent _ _ x y h.1, rawItems_silent node p (i + 1) xs ys h.2]
    rfl
termination_by (sizeOf xs, ys.length + 1)

end

end Vimanam.RefDiff
