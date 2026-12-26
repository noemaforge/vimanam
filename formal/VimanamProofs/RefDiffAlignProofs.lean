/-
# What the pairing of members guarantees (#283)

Facts about `pairs` (`align::pairs`) that the comparison relies on. A member that
was compared twice would have its changes reported twice, one lost between two
rules would have them reported nowhere, and two equal members left without a
partner would be reported as one member removed and another added.

And that the overlap test is right about the shapes it reads (`isolated_apart`),
which is what the theorems about `oneOf` in `Alignment.lean` suppose.
-/
import VimanamProofs.RefDiffAlign
import VimanamProofs.Alignment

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

/-! ## Members told apart do not overlap (#283)

`isolated` is the test behind every Non-breaking verdict in a `oneOf`, and
`Apart` is what the theorems of `Alignment.lean` about `oneOf` suppose. -/

open Vimanam.Severity (Instance)

/-- What a shape can tell of a JSON value: its type, its text, and the text of
each of its properties that has one. -/
structure Seen where
  type : Instance
  text : String
  prop : String → Option String

/-- Whether a shape leaves room for a value (what `Shape`'s fields mean). A
property is only spoken of in an object. -/
def Shape.admits (s : Shape) (v : Seen) : Prop :=
  v.type ∈ s.types ∧ (∀ vs, s.values = some vs → v.text ∈ vs) ∧
    (v.type = .object → ∀ name tag, (name, tag) ∈ s.tags → tag.required = true →
      ∃ x, v.prop name = some x ∧ x ∈ tag.values)

theorem mem_of_lookup {β : Type} {k : String} {b : β} :
    {l : List (String × β)} → l.lookup k = some b → (k, b) ∈ l
  | [], h => by simp at h
  | (k', b') :: rest, h => by
    simp only [List.lookup_cons] at h
    split at h
    · rename_i hk; cases h; cases eq_of_beq hk; exact List.mem_cons_self
    · exact List.mem_cons_of_mem _ (mem_of_lookup h)

/-- Two members that `p` holds of are two that it is counted for. -/
theorem two_counted {l : List Shape} {p : Shape → Bool} {i j : Nat} (hi : i < l.length)
    (hj : j < l.length) (hij : i ≠ j) (pi : p l[i] = true) (pj : p l[j] = true) :
    2 ≤ (l.filter p).length := by
  induction l generalizing i j with
  | nil => simp at hi
  | cons a l ih =>
    have some_counted : {n : Nat} → (hn : n < l.length) → p l[n] = true →
        1 ≤ (l.filter p).length := fun hn h =>
      List.length_pos_iff_exists_mem.mpr ⟨_, List.mem_filter.mpr ⟨List.getElem_mem hn, h⟩⟩
    cases i with
    | zero =>
      cases j with
      | zero => exact absurd rfl hij
      | succ j =>
        simp only [List.getElem_cons_zero, List.getElem_cons_succ] at pi pj
        have := some_counted (by simpa using hj) pj
        simp only [List.filter_cons, pi, ite_true, List.length_cons]; omega
    | succ i =>
      cases j with
      | zero =>
        simp only [List.getElem_cons_zero, List.getElem_cons_succ] at pi pj
        have := some_counted (by simpa using hi) pi
        simp only [List.filter_cons, pj, ite_true, List.length_cons]; omega
      | succ j =>
        have := ih (i := i) (j := j) (by simpa using hi) (by simpa using hj)
          (fun h => hij (by rw [h])) (by simpa using pi) (by simpa using pj)
        simp only [List.filter_cons]
        split
        · simp only [List.length_cons]; omega
        · exact this

/-- **`isolated` is right**: a member it answers yes for leaves no room for a value
that another member leaves room for. -/
theorem isolated_sound {l : List Shape} {i j : Nat} (hi : i < l.length) (hj : j < l.length)
    (hij : i ≠ j) (h : (isolated l)[i]? = some true) (v : Seen)
    (vi : l[i].admits v) (vj : l[j].admits v) : False := by
  obtain ⟨ti, wi, pi⟩ := vi
  obtain ⟨tj, wj, pj⟩ := vj
  unfold isolated at h
  dsimp only at h
  split at h
  · simp [hi] at h
  · simp only [List.getElem?_map, List.getElem?_eq_getElem hi, Option.map_some,
      Option.some.injEq, Bool.and_eq_true, List.all_eq_true] at h
    obtain ⟨types, values⟩ := h
    have own := types _ ti
    cases hv : l[i].values with
    | none =>
      rw [hv] at own
      simp only [Bool.or_eq_true, beq_iff_eq, Bool.and_eq_true] at own
      rcases own with one | ⟨object, apart⟩
      · have := two_counted (p := (·.types.contains v.type)) hi hj hij
          (by simpa using ti) (by simpa using tj)
        unfold accepting at one; omega
      · simp only [toldApart, List.any_eq_true, Bool.and_eq_true, List.all_eq_true] at apart
        obtain ⟨⟨name, tag⟩, mem, ⟨required, every⟩, alone⟩ := apart
        obtain ⟨x, hx, hm⟩ := pi object name tag mem required
        have gives : ∀ n (hn : n < l.length), v.type ∈ l[n].types →
            (v.type = .object → ∀ name tag, (name, tag) ∈ l[n].tags → tag.required = true →
              ∃ x, v.prop name = some x ∧ x ∈ tag.values) →
            (l[n].types.contains .object &&
              (l[n].tags.lookup name).any (·.values.contains x)) = true := by
          intro n hn t p
          have ho : l[n].types.contains .object = true := by rw [← object]; simpa using t
          have := every l[n] (List.mem_filter.mpr ⟨List.getElem_mem hn, ho⟩)
          cases hl : l[n].tags.lookup name with
          | none => rw [hl] at this; simp at this
          | some other =>
            rw [hl] at this
            obtain ⟨y, hy, hmem⟩ := p object name other (mem_of_lookup hl) (by simpa using this)
            rw [hx] at hy; cases hy
            rw [ho]; simpa using hmem
        have := two_counted
          (p := fun o => o.types.contains .object &&
            (o.tags.lookup name).any (·.values.contains x)) hi hj hij (gives i hi ti pi) (gives j hj tj pj)
        have only := alone x hm
        rw [List.filter_filter] at only
        simp only [beq_iff_eq] at only
        have swap : (l.filter fun o => (o.tags.lookup name).any (·.values.contains x) &&
            o.types.contains .object) =
            l.filter fun o => o.types.contains .object &&
              (o.tags.lookup name).any (·.values.contains x) := by
          congr 1; funext o; exact Bool.and_comm _ _
        rw [swap] at only
        omega
    | some vs =>
      rw [hv] at own
      simp only [beq_iff_eq] at own
      cases hw : l[j].values with
      | none =>
        have : l[j] ∈ l.filter fun s => s.types.contains v.type && s.values.isNone :=
          List.mem_filter.mpr ⟨List.getElem_mem hj, by simp [hw]; exact tj⟩
        have := List.length_pos_iff_exists_mem.mpr ⟨_, this⟩
        unfold openTo at own; omega
      | some ws =>
        have only := values v.text (by rw [hv]; exact wi vs hv)
        have := two_counted (p := fun o => (o.values.getD []).contains v.text) hi hj hij
          (by simp only [hv, Option.getD_some]; simpa using wi vs hv)
          (by simp only [hw, Option.getD_some]; simpa using wj ws hw)
        simp only [beq_iff_eq] at only
        omega

/-- **What the `oneOf` theorems suppose.** When every shape is an upper bound of
what its member accepts, a member that `isolated` answers yes for is `Apart` from
every other one, which is the hypothesis of `oneOf_add_widens` and
`oneOf_member_widens`. That `Side.shape` is such a bound is not proved here. -/
theorem isolated_apart {l : List Shape} {accepts : Nat → Seen → Bool}
    (bound : ∀ n (hn : n < l.length) v, accepts n v = true → l[n].admits v)
    {i j : Nat} (hi : i < l.length) (hj : j < l.length) (hij : i ≠ j)
    (h : (isolated l)[i]? = some true) : Vimanam.Severity.Apart (accepts i) (accepts j) := by
  intro v ha
  cases hb : accepts j v with
  | false => rfl
  | true => exact (isolated_sound hi hj hij h v (bound i hi v ha) (bound j hj v hb)).elim

end Vimanam.RefDiff
