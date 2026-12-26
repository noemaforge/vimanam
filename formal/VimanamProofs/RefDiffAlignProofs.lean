/-
# What the pairing of members guarantees (#283)

Facts about `pairs` (`align::pairs`) that the comparison relies on. A member that
was compared twice would have its changes reported twice, one lost between two
rules would have them reported nowhere, and two equal members left without a
partner would be reported as one member removed and another added.
-/
import VimanamProofs.RefDiffAlign

namespace Vimanam.RefDiff

/-- No two pairs share a member. -/
def Matching (found : List (Nat × Nat)) : Prop :=
  found.Pairwise fun a b => a.1 ≠ b.1 ∧ a.2 ≠ b.2

theorem link_matching (found : List (Nat × Nat)) (c : Nat × Nat) (h : Matching found) :
    Matching (link found c) := by
  unfold link
  split
  · exact h
  · rename_i free
    simp only [List.any_eq_true, not_exists, not_and, Bool.or_eq_true, beq_iff_eq,
      not_or] at free
    refine List.pairwise_append.mpr ⟨h, by simp, ?_⟩
    intro a ha b hb
    simp only [List.mem_singleton] at hb
    subst hb
    exact free a ha

theorem links_matching (cs found : List (Nat × Nat)) (h : Matching found) :
    Matching (cs.foldl link found) := by
  induction cs generalizing found with
  | nil => exact h
  | cons c cs ih => exact ih _ (link_matching found c h)

/-- **No member is compared twice.** -/
theorem pairs_matching (old new : List Marks) : Matching (pairs old new) :=
  links_matching _ _ List.Pairwise.nil

theorem link_keeps (found : List (Nat × Nat)) (c f : Nat × Nat) (h : f ∈ found) :
    f ∈ link found c := by
  unfold link; split <;> simp [h]

theorem links_keep (cs found : List (Nat × Nat)) (f : Nat × Nat) (h : f ∈ found) :
    f ∈ cs.foldl link found := by
  induction cs generalizing found with
  | nil => exact h
  | cons c cs ih => exact ih _ (link_keeps found c f h)

/-- A pair that may be made is made, unless one of its members has a partner. -/
theorem links_meet (cs found : List (Nat × Nat)) (c : Nat × Nat) (h : c ∈ cs) :
    ∃ f ∈ cs.foldl link found, f.1 = c.1 ∨ f.2 = c.2 := by
  induction cs generalizing found with
  | nil => simp at h
  | cons d cs ih =>
    rcases List.mem_cons.mp h with rfl | h
    · suffices ∃ f ∈ link found c, f.1 = c.1 ∨ f.2 = c.2 by
        obtain ⟨f, hf, hc⟩ := this
        exact ⟨f, links_keep cs _ f hf, hc⟩
      unfold link
      split
      · rename_i taken
        simp only [List.any_eq_true, Bool.or_eq_true, beq_iff_eq] at taken
        exact taken
      · exact ⟨c, by simp, Or.inl rfl⟩
    · exact ih _ h

theorem mem_candidates (old new : List Marks) (fits : Marks → Marks → Bool) (i j : Nat)
    (hi : i < old.length) (hj : j < new.length) (h : fits old[i] new[j] = true) :
    (i, j) ∈ candidates old new fits := by
  simp only [candidates, List.mem_flatMap, List.mem_filterMap]
  refine ⟨(old[i], i), ?_, (new[j], j), ?_, by simp [h]⟩
  · simp [List.mk_mem_zipIdx_iff_getElem?, hi]
  · simp [List.mk_mem_zipIdx_iff_getElem?, hj]

/-- A member that nothing was paired with. -/
def Alone (side : Nat × Nat → Nat) (found : List (Nat × Nat)) (i : Nat) : Prop :=
  ∀ f ∈ found, side f ≠ i

/-- **Two members left over are not the same schema**, nor the same reference, and
one of them is `{"type": "null"}`: a member is reported as removed beside another
reported as added only when there was no reason to compare the two. -/
theorem left_over (old new : List Marks) (i j : Nat) (hi : i < old.length)
    (hj : j < new.length) (ho : Alone (·.1) (pairs old new) i)
    (hn : Alone (·.2) (pairs old new) j) :
    old[i].text ≠ new[j].text ∧
    (old[i].reference.isSome → old[i].reference ≠ new[j].reference) ∧
    (old[i].isNull = true ∨ new[j].isNull = true) := by
  have never (fits : Marks → Marks → Bool) (hr : candidates old new fits ∈ rules old new) :
      fits old[i] new[j] = false := by
    cases h : fits old[i] new[j] with
    | false => rfl
    | true =>
      have hm : (i, j) ∈ (rules old new).flatten :=
        List.mem_flatten.mpr ⟨_, hr, mem_candidates old new fits i j hi hj h⟩
      obtain ⟨f, hf, hc⟩ := links_meet _ [] _ hm
      rcases hc with hc | hc
      · exact absurd hc (ho f hf)
      · exact absurd hc (hn f hf)
  have text := never (fun a b => a.text == b.text) (by simp [rules])
  have reference := never (fun a b => a.reference.isSome && a.reference == b.reference)
    (by simp [rules])
  have position := never (fun a b => !a.isNull && !b.isNull) (by simp [rules])
  refine ⟨by simpa using text, ?_, ?_⟩
  · intro hs h
    rw [h] at hs
    simp [h, hs] at reference
  · cases ha : old[i].isNull <;> cases hb : new[j].isNull <;> simp_all

/-- **Equal members meet.** Every pair the first rule makes is of two equal schemas,
and it comes before the others: an old member is paired with a different schema only
when every new one like it is taken by another old one like it. -/
theorem equal_first (old new : List Marks) :
    ∃ rest : List (Nat × Nat), pairs old new =
      rest.foldl link ((candidates old new fun a b => a.text == b.text).foldl link []) := by
  refine ⟨((rules old new).drop 1).flatten, ?_⟩
  simp [pairs, rules, List.foldl_append]

end Vimanam.RefDiff
