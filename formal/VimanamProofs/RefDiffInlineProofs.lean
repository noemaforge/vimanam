/-
# The inlining limit is sound and bounded

What is relied on, about `settle` (`RefDiffInline.lean`), for any documents, any
values, any keyword and whatever the walk has left:

* `settle_sound`: a position said to be the same is the same once inlined, one
  that is compared is compared on exactly what unbounded inlining gives, and
  anything else is cut, which the walk reports (`opaquePair_faithful`). So the
  limits cannot lose a change that unbounded inlining (`Side.inline`) shows. Where
  that itself shows none, because it `stops`, `samePlaces` decides; that it finds
  every such pair is tested, not proved.
* `settle_fits`: with room left and both sides within the limit, only two equal
  values are ever cut, so no change that is found is lost below it.
* `inlineWithin_bounded`, `settle_built`, `settleAll_bounded`: what inlining
  builds is bounded by the limits and not by the documents, for one value, one
  position and one walk.

The hard part is `certified_sound`: two sides whose targets are equal as far as
each is read are equal inlined. Its certificate is only checked here (`Stable`),
never trusted for having been found.
-/
import VimanamProofs.RefDiffInline

namespace Vimanam.RefDiff

/-! ## Below the limit nothing changes; above it nothing is built -/

mutual

/-- The bounded inliner is the unbounded one exactly when the targets weigh no
more than the limit, and otherwise gives up: a limit never changes a result. -/
theorem inlineWithin_eq (s : Side) (stack : List Opened) (r : Reading) (left : Nat) (j : J) :
    s.inlineWithin stack r left j =
      if s.inlineCost stack r j ≤ left then
        some (s.inline stack r j, left - s.inlineCost stack r j) else none := by
  unfold Side.inlineWithin Side.inlineCost Side.inline
  split
  · rename_i x sibs h
    have := (opens_some h).2 (x, hides (s.rawTarget x) sibs)
    dsimp only
    split
    · rename_i hw
      rw [inlineWithin_eq s (_ :: stack)]
      split
      · rw [ite_eq_left (by omega)]; congr 2; omega
      · rw [ite_eq_right (by omega)]
    · rw [ite_eq_right (by omega)]
  · cases j with
    | obj kvs =>
      have := sizeOf_readAs s r kvs
      simp only [inlineFieldsWithin_eq s stack r left (s.readAs r kvs)]; split <;> simp
    | arr xs => simp only [inlineListWithin_eq s stack r left xs]; split <;> simp
    | _ => simp
termination_by (maxResolveDepth - stack.length, sizeOf j)

theorem inlineFieldsWithin_eq (s : Side) (stack : List Opened) (r : Reading) (left : Nat)
    (kvs : List (String × J)) :
    s.inlineFieldsWithin stack r left kvs =
      if s.inlineCostFields stack r kvs ≤ left then
        some (s.inlineFields stack r kvs, left - s.inlineCostFields stack r kvs) else none := by
  match kvs with
  | [] => simp [Side.inlineFieldsWithin, Side.inlineCostFields, Side.inlineFields]
  | (k, v) :: rest =>
    rw [Side.inlineFieldsWithin, Side.inlineCostFields, Side.inlineFields,
      inlineWithin_eq s stack (r.entry k) left v]
    by_cases h : s.inlineCost stack (r.entry k) v ≤ left
    · simp only [ite_eq_left h, inlineFieldsWithin_eq s stack r _ rest]
      split
      · rw [ite_eq_left (by omega)]; simp; omega
      · rw [ite_eq_right (by omega)]; rfl
    · simp only [ite_eq_right h]; rw [ite_eq_right (by omega)]
termination_by (maxResolveDepth - stack.length, sizeOf kvs)

theorem inlineListWithin_eq (s : Side) (stack : List Opened) (r : Reading) (left : Nat)
    (xs : List J) :
    s.inlineListWithin stack r left xs =
      if s.inlineCostList stack r xs ≤ left then
        some (s.inlineList stack r xs, left - s.inlineCostList stack r xs) else none := by
  match xs with
  | [] => simp [Side.inlineListWithin, Side.inlineCostList, Side.inlineList]
  | x :: rest =>
    rw [Side.inlineListWithin, Side.inlineCostList, Side.inlineList,
      inlineWithin_eq s stack r.item left x]
    by_cases h : s.inlineCost stack r.item x ≤ left
    · simp only [ite_eq_left h, inlineListWithin_eq s stack r _ rest]
      split
      · rw [ite_eq_left (by omega)]; simp; omega
      · rw [ite_eq_right (by omega)]; rfl
    · simp only [ite_eq_right h]; rw [ite_eq_right (by omega)]
termination_by (maxResolveDepth - stack.length, sizeOf xs)

end

/-! ## The size of a result -/

theorem weight_pos (j : J) : 1 ≤ weight j := by cases j <;> simp [weight] <;> omega

theorem weightFields_filter (p : String × J → Bool) : (kvs : List (String × J)) →
    weightFields (kvs.filter p) ≤ weightFields kvs
  | [] => by simp [weightFields]
  | (k, v) :: rest => by
    have := weightFields_filter p rest
    simp only [List.filter_cons]; split <;> simp only [weightFields] <;> omega

theorem weightFields_append (a b : List (String × J)) :
    weightFields (a ++ b) = weightFields a + weightFields b := by
  induction a with
  | nil => simp [weightFields]
  | cons kv rest ih => simp only [List.cons_append, weightFields, ih]; omega

/-- Laying siblings over a target adds at most the siblings. -/
theorem weight_merge (t : J) (sibs : List (String × J)) :
    weight (merge t sibs) ≤ weight t + weightFields sibs := by
  unfold merge
  split
  · omega
  · split
    · simp [weight]
    · rename_i tk
      have := weightFields_filter (fun (k, _) => !(sibs.any (·.1 == k))) tk
      simp only [weight, weightFields_append] at this ⊢; omega
    · have := weight_pos t; simp only [weight]; omega

theorem declRef_obj {s : Side} {j : J} {x : String} {sibs : List (String × J)}
    (h : s.declRef? j = some (x, sibs)) :
    ∃ kvs t k, j = .obj kvs ∧ kvs.lookup "$ref" = some (.str t) ∧ refKey? t = some k ∧
      s.declares k = true ∧ x = k.text := by
  unfold Side.declRef? at h
  split at h
  · rename_i kvs
    split at h
    · rename_i t ht
      split at h
      · rename_i k hk
        split at h
        · rename_i hd
          simp only [Option.some.injEq, Prod.mk.injEq] at h
          exact ⟨kvs, t, k, rfl, ht, hk, hd, h.1.symm⟩
        · simp at h
      · simp at h
    · simp at h
  · simp at h

theorem refAs_obj {s : Side} {r : Reading} {j : J} {x : String} {sibs : List (String × J)}
    (h : s.refAs? r j = some (x, sibs)) :
    ∃ kvs t, j = .obj kvs ∧ kvs.lookup "$ref" = some (.str t) ∧
      sibs = kvs.filter (s.beside r kvs ·.1) := by
  cases j with
  | obj kvs =>
    simp only [Side.refAs?, Option.map_eq_some_iff, Prod.mk.injEq] at h
    obtain ⟨⟨y, zs⟩, hd, _, rfl⟩ := h
    obtain ⟨_, t, _, he, ht, _⟩ := declRef_obj hd
    cases he
    exact ⟨kvs, t, rfl, ht, rfl⟩
  | _ => simp [Side.refAs?] at h

mutual

/-- Inlining adds no more than what it counts. -/
theorem weight_inline (s : Side) (stack : List Opened) (r : Reading) (j : J) :
    weight (s.inline stack r j) ≤ weight j + s.inlineCost stack r j := by
  unfold Side.inline Side.inlineCost
  split
  · rename_i x sibs h
    have := (opens_some h).2 (x, hides (s.rawTarget x) sibs)
    have ih := weight_inline s ((x, hides (s.rawTarget x) sibs) :: stack) r.target
      (merge (s.rawTarget x) sibs)
    have hm := weight_merge (s.rawTarget x) sibs
    obtain ⟨kvs, _, rfl, _, rfl⟩ := refAs_obj (opens_some h).1
    have hf := weightFields_filter (s.beside r kvs ·.1) kvs
    simp only [weight] at *; omega
  · cases j with
    | obj kvs =>
      have := sizeOf_readAs s r kvs
      have := weight_inlineFields s stack r (s.readAs r kvs)
      have : weightFields (s.readAs r kvs) ≤ weightFields kvs := weightFields_filter _ kvs
      simp only [weight]; omega
    | arr xs => have := weight_inlineList s stack r xs; simp only [weight]; omega
    | _ => simp
termination_by (maxResolveDepth - stack.length, sizeOf j)

theorem weight_inlineFields (s : Side) (stack : List Opened) (r : Reading)
    (kvs : List (String × J)) :
    weightFields (s.inlineFields stack r kvs) ≤
      weightFields kvs + s.inlineCostFields stack r kvs := by
  match kvs with
  | [] => simp [Side.inlineFields, Side.inlineCostFields]
  | (k, v) :: rest =>
    have := weight_inline s stack (r.entry k) v
    have := weight_inlineFields s stack r rest
    rw [Side.inlineFields, Side.inlineCostFields]; simp only [weightFields]; omega
termination_by (maxResolveDepth - stack.length, sizeOf kvs)

theorem weight_inlineList (s : Side) (stack : List Opened) (r : Reading) (xs : List J) :
    weightList (s.inlineList stack r xs) ≤ weightList xs + s.inlineCostList stack r xs := by
  match xs with
  | [] => simp [Side.inlineList, Side.inlineCostList]
  | x :: rest =>
    have := weight_inline s stack r.item x
    have := weight_inlineList s stack r rest
    rw [Side.inlineList, Side.inlineCostList]; simp only [weightList]; omega
termination_by (maxResolveDepth - stack.length, sizeOf xs)

end

/-- Whatever the documents hold, a value that is built is no larger than what
was written plus the limit. -/
theorem inlineWithin_bounded {s : Side} {stack : List Opened} {r : Reading} {left left' : Nat}
    {j v : J} (h : s.inlineWithin stack r left j = some (v, left')) :
    v = s.inline stack r j ∧ weight v + left' ≤ weight j + left := by
  rw [inlineWithin_eq] at h
  split at h
  · simp only [Option.some.injEq, Prod.mk.injEq] at h
    obtain ⟨rfl, rfl⟩ := h
    have := weight_inline s stack r j
    exact ⟨rfl, by omega⟩
  · simp at h

/-! ## Values without references -/

/-- An object that is no reference is read as it is written. -/
theorem readAs_noRef {s : Side} {r : Reading} {kvs : List (String × J)}
    (h : s.declRef? (.obj kvs) = none) : s.readAs r kvs = kvs := by
  unfold Side.readAs
  exact List.filter_eq_self.mpr fun kv _ => by simp [Side.idle, h]

mutual

theorem inline_refFree (s : Side) (stack : List Opened) (r : Reading) (j : J)
    (h : hasRef j = false) : s.inline stack r j = j := by
  unfold Side.inline
  split
  · rename_i hd
    obtain ⟨kvs, _, rfl, ht, _⟩ := refAs_obj (opens_some hd).1
    simp [hasRef, ht] at h
  · cases j with
    | obj kvs =>
      simp only [hasRef, Bool.or_eq_false_iff] at h
      have : s.declRef? (.obj kvs) = none := by
        cases hd : s.declRef? (.obj kvs) with
        | none => rfl
        | some d =>
          obtain ⟨_, t, _, he, ht, _⟩ := declRef_obj hd
          cases he; simp [ht] at h
      simp only [readAs_noRef this, inlineFields_refFree s stack r kvs h.2]
    | arr xs => simp only [hasRef] at h; simp only [inlineList_refFree s stack r xs h]
    | _ => rfl
termination_by sizeOf j

theorem inlineFields_refFree (s : Side) (stack : List Opened) (r : Reading)
    (kvs : List (String × J)) (h : hasRefFields kvs = false) :
    s.inlineFields stack r kvs = kvs := by
  match kvs with
  | [] => simp [Side.inlineFields]
  | (k, v) :: rest =>
    simp only [hasRefFields, Bool.or_eq_false_iff] at h
    rw [Side.inlineFields, inline_refFree s stack (r.entry k) v h.1,
      inlineFields_refFree s stack r rest h.2]
termination_by sizeOf kvs

theorem inlineList_refFree (s : Side) (stack : List Opened) (r : Reading) (xs : List J)
    (h : hasRefList xs = false) : s.inlineList stack r xs = xs := by
  match xs with
  | [] => simp [Side.inlineList]
  | x :: rest =>
    simp only [hasRefList, Bool.or_eq_false_iff] at h
    rw [Side.inlineList, inline_refFree s stack r.item x h.1, inlineList_refFree s stack r rest h.2]
termination_by sizeOf xs

end

/-! ## Equality of values, by key -/

/-- Equality of two optional values, as two objects' entries at one key. -/
def beqOpt : Option J → Option J → Bool
  | some v, some w => J.beq v w
  | none, none => true
  | _, _ => false

theorem lookup_isSome {k : String} {v : J} : {kvs : List (String × J)} →
    (k, v) ∈ kvs → (kvs.lookup k).isSome = true
  | [], h => by simp at h
  | (k', v') :: rest, h => by
    simp only [List.lookup_cons]
    split
    · rfl
    · rename_i hne
      rcases List.mem_cons.mp h with h | h
      · simp only [Prod.mk.injEq] at h; simp [h.1] at hne
      · exact lookup_isSome h

theorem lookup_mem {k : String} {v : J} : {kvs : List (String × J)} →
    kvs.lookup k = some v → (k, v) ∈ kvs
  | [], h => by simp at h
  | (k', v') :: rest, h => by
    simp only [List.lookup_cons] at h
    split at h
    · rename_i hk; cases h; simp [eq_of_beq hk]
    · exact List.mem_cons_of_mem _ (lookup_mem h)

/-- Two objects are equal when they hold equal values at every key: key order
and hidden duplicates do not count. -/
theorem beq_obj (a b : List (String × J)) :
    J.beq (.obj a) (.obj b) = true ↔ ∀ k, beqOpt (a.lookup k) (b.lookup k) = true := by
  rw [J.beq]
  simp only [Bool.and_eq_true, List.all_eq_true, List.mem_attach, forall_const, Subtype.forall,
    Prod.forall]
  constructor
  · intro ⟨h, h'⟩ k
    cases ha : a.lookup k with
    | some v =>
      have := h k v (lookup_mem ha)
      split at this
      · rename_i v' w hv hw
        rw [ha] at hv; cases hv; rw [hw]; exact this
      · simp at this
    | none =>
      cases hb : b.lookup k with
      | none => rfl
      | some w => have := h' k w (lookup_mem hb); simp [ha] at this
  · intro h
    constructor
    · intro k v hm
      have hs := lookup_isSome hm
      have hk := h k
      split
      · rename_i v' w hv hw; rw [hv, hw] at hk; exact hk
      · rename_i hn
        cases ha : a.lookup k with
        | none => simp [ha] at hs
        | some v' =>
          cases hb : b.lookup k with
          | none => simp [ha, hb, beqOpt] at hk
          | some w => exact absurd hb (hn v' w ha)
    · intro k w hm
      have hs := lookup_isSome hm
      have hk := h k
      cases ha : a.lookup k with
      | some _ => rfl
      | none =>
        cases hb : b.lookup k with
        | none => simp [hb] at hs
        | some _ => simp [ha, hb, beqOpt] at hk

theorem beq_arr (xs ys : List J) : J.beq (.arr xs) (.arr ys) = J.beqList xs ys := by
  rw [J.beq]

theorem beq_str {r : String} {j : J} (h : J.beq (.str r) j = true) : j = .str r := by
  cases j <;> simp_all [J.beq]

/-! ## What the functions do at one key -/

theorem lookup_inlineFields (s : Side) (stack : List Opened) (r : Reading) (k : String) :
    (kvs : List (String × J)) →
    (s.inlineFields stack r kvs).lookup k = (kvs.lookup k).map (s.inline stack (r.entry k))
  | [] => by simp [Side.inlineFields]
  | (k', v) :: rest => by
    rw [Side.inlineFields]
    simp only [List.lookup_cons]
    split
    · rename_i hk; rw [eq_of_beq hk]; rfl
    · exact lookup_inlineFields s stack r k rest

theorem lookup_canonFields (k : String) : (kvs : List (String × J)) →
    (canonFields kvs).lookup k =
      if isAnnotation k then none else (kvs.lookup k).map (canonKeyword k)
  | [] => by simp [canonFields]
  | (k', v) :: rest => by
    have ih := lookup_canonFields k rest
    rw [canonFields]
    by_cases hk : k = k'
    · subst hk
      by_cases ha : isAnnotation k = true
      · simp only [ha, ite_true] at ih ⊢; exact ih
      · simp [ha]
    · have hk' : (k == k') = false := by simpa using hk
      split <;> simp only [List.lookup_cons, hk'] <;> exact ih

theorem lookup_canonMap (k : String) : (m : List (String × J)) →
    (canonMap m).lookup k = (m.lookup k).map canon
  | [] => by simp [canonMap]
  | (k', v) :: rest => by
    rw [canonMap]
    simp only [List.lookup_cons]
    split
    · rfl
    · exact lookup_canonMap k rest

theorem lookup_filter (p : String → Bool) (k : String) : (kvs : List (String × J)) →
    (kvs.filter (p ·.1)).lookup k = if p k then kvs.lookup k else none
  | [] => by simp
  | (k', v) :: rest => by
    have ih := lookup_filter p k rest
    simp only [List.filter_cons]
    by_cases hk : k = k'
    · subst hk
      by_cases hp : p k = true
      · simp [hp]
      · simp only [hp] at ih ⊢; exact ih
    · have hk' : (k == k') = false := by simpa using hk
      split <;> simp only [List.lookup_cons, hk'] <;> exact ih

theorem lookup_appended (k : String) (b : List (String × J)) : (a : List (String × J)) →
    (a ++ b).lookup k = (a.lookup k).or (b.lookup k)
  | [] => by simp
  | (k', v) :: rest => by
    simp only [List.cons_append, List.lookup_cons]
    split
    · rfl
    · exact lookup_appended k b rest

theorem any_key (k : String) : (kvs : List (String × J)) →
    kvs.any (·.1 == k) = (kvs.lookup k).isSome
  | [] => rfl
  | (k', v) :: rest => by
    have ih := any_key k rest
    simp only [List.any_cons, List.lookup_cons, ih]
    by_cases h : k = k'
    · subst h; simp
    · have h1 : (k == k') = false := by simpa using h
      have h2 : (k' == k) = false := by simpa using fun e => h e.symm
      simp [h1, h2]

/-- The entries of a target object with siblings laid over it. -/
def mergedFields (tk sibs : List (String × J)) : List (String × J) :=
  if sibs.isEmpty then tk else (tk.filter fun (k, _) => !(sibs.any (·.1 == k))) ++ sibs

theorem merge_obj (tk sibs : List (String × J)) :
    merge (.obj tk) sibs = .obj (mergedFields tk sibs) := by
  unfold merge mergedFields; split <;> rfl

/-- A sibling wins; every other key is the target's. -/
theorem lookup_merged (k : String) (tk sibs : List (String × J)) :
    (mergedFields tk sibs).lookup k = (sibs.lookup k).or (tk.lookup k) := by
  unfold mergedFields
  split
  · rename_i h; simp [List.isEmpty_iff.mp h]
  · rw [lookup_appended, lookup_filter (fun k => !(sibs.any (·.1 == k))), any_key]
    cases sibs.lookup k <;> simp

/-! ## The uses beneath a value -/

/-- `P` holds every use in `uses`. -/
abbrev Covers (P uses : List TargetUse) : Prop := ∀ u ∈ uses, u ∈ P

theorem dataUses_lookup {k : String} {v : J} : {kvs : List (String × J)} →
    kvs.lookup k = some v → ∀ u ∈ dataUses v, u ∈ dataUsesFields kvs
  | [], h => by simp at h
  | (k', v') :: rest, h => by
    simp only [List.lookup_cons] at h
    intro u hu
    simp only [dataUsesFields, List.mem_append]
    split at h
    · cases h; exact .inl hu
    · exact .inr (dataUses_lookup h u hu)

theorem schemaUses_lookup {k : String} {v : J} (ha : isAnnotation k = false) :
    {kvs : List (String × J)} →
    kvs.lookup k = some v → ∀ u ∈ keywordUses k v, u ∈ schemaUsesFields kvs
  | [], h => by simp at h
  | (k', v') :: rest, h => by
    simp only [List.lookup_cons] at h
    intro u hu
    rw [schemaUsesFields]
    split at h
    · rename_i hk; cases h; cases eq_of_beq hk; simp [ha, hu]
    · have := schemaUses_lookup ha h u hu
      split <;> simp [this]

theorem mapUses_lookup {k : String} {v : J} : {kvs : List (String × J)} →
    kvs.lookup k = some v → ∀ u ∈ schemaUses v, u ∈ schemaUsesMap kvs
  | [], h => by simp at h
  | (k', v') :: rest, h => by
    simp only [List.lookup_cons] at h
    intro u hu
    rw [schemaUsesMap]
    simp only [List.mem_append]
    split at h
    · cases h; exact .inl hu
    · exact .inr (mapUses_lookup h u hu)

theorem covers_append {P a b : List TargetUse} : Covers P (a ++ b) ↔ Covers P a ∧ Covers P b := by
  simp only [Covers, List.mem_append]
  exact ⟨fun h => ⟨fun u hu => h u (.inl hu), fun u hu => h u (.inr hu)⟩,
    fun h u hu => hu.elim (h.1 u) (h.2 u)⟩

/-- The uses an object has are those of its reference and of its entries, so a
condition on them can be checked key by key. -/
theorem covers_dataFields {P : List TargetUse} : (kvs : List (String × J)) →
    (Covers P (dataUsesFields kvs) ↔ ∀ kv ∈ kvs, Covers P (dataUses kv.2))
  | [] => by simp [dataUsesFields, Covers]
  | (k, v) :: rest => by
    simp only [dataUsesFields, covers_append, covers_dataFields rest, List.mem_cons,
      forall_eq_or_imp]

theorem covers_schemaFields {P : List TargetUse} : (kvs : List (String × J)) →
    (Covers P (schemaUsesFields kvs) ↔
      ∀ kv ∈ kvs, isAnnotation kv.1 = false → Covers P (keywordUses kv.1 kv.2))
  | [] => by simp [schemaUsesFields, Covers]
  | (k, v) :: rest => by
    rw [schemaUsesFields]
    have ih := covers_schemaFields (P := P) rest
    cases h : isAnnotation k <;>
      simp [covers_append, ih, h]

theorem mem_merged {kv : String × J} {tk sibs : List (String × J)}
    (h : kv ∈ mergedFields tk sibs) : kv ∈ tk ∨ kv ∈ sibs := by
  unfold mergedFields at h
  split at h
  · exact .inl h
  · rcases List.mem_append.mp h with h | h
    · exact .inl (List.mem_filter.mp h).1
    · exact .inr h

theorem ownUse_eq {m : Bool} {a b : List (String × J)}
    (h : a.lookup "$ref" = b.lookup "$ref") : ownUse m a = ownUse m b := by
  simp [ownUse, h]

theorem lookup_filter_some {p : String → Bool} {k : String} {v : J} {kvs : List (String × J)}
    (h : (kvs.filter (p ·.1)).lookup k = some v) : kvs.lookup k = some v := by
  rw [lookup_filter] at h; split at h
  · exact h
  · cases h

/-- Two objects with the same `nullable` write the same `nullable: false`. -/
theorem idleNullable_same {a b : List (String × J)}
    (h : beqOpt (a.lookup "nullable") (b.lookup "nullable") = true) :
    idleNullable a = idleNullable b := by
  unfold idleNullable
  cases ha : a.lookup "nullable" with
  | none => cases hb : b.lookup "nullable" <;> simp_all [beqOpt]
  | some v =>
    cases hb : b.lookup "nullable" with
    | none => rw [ha, hb] at h; simp [beqOpt] at h
    | some w =>
      rw [ha, hb] at h
      simp only [beqOpt] at h
      show J.beq v (.bool false) = J.beq w (.bool false)
      cases v <;> cases w <;> simp_all [J.beq]

theorem beside_ref (s : Side) (r : Reading) (kvs : List (String × J)) :
    s.beside r kvs "$ref" = false := by simp [Side.beside]

theorem lookup_dropRef {p : String → Bool} (hp : p "$ref" = false) (kvs : List (String × J)) :
    (kvs.filter (p ·.1)).lookup "$ref" = none := by
  rw [lookup_filter]; simp [hp]

/-- What is merged for a reference uses only what its target and itself do. -/
theorem covers_merged_data {P : List TargetUse} {p : String → Bool} (hp : p "$ref" = false)
    {tk kvs : List (String × J)} (ht : Covers P (dataUses (.obj tk))) (hk : Covers P (dataUses (.obj kvs))) :
    Covers P (dataUses (.obj (mergedFields tk (kvs.filter (p ·.1))))) := by
  simp only [dataUses, covers_append, covers_dataFields] at *
  refine ⟨?_, fun kv h => ?_⟩
  · rw [ownUse_eq (b := tk) (by rw [lookup_merged, lookup_dropRef hp]; rfl)]; exact ht.1
  · rcases mem_merged h with h | h
    · exact ht.2 kv h
    · exact hk.2 kv (List.mem_filter.mp h).1

theorem covers_merged_schema {P : List TargetUse} {p : String → Bool} (hp : p "$ref" = false)
    {tk kvs : List (String × J)} (ht : Covers P (schemaUses (.obj tk))) (hk : Covers P (schemaUses (.obj kvs))) :
    Covers P (schemaUses (.obj (mergedFields tk (kvs.filter (p ·.1))))) := by
  rw [schemaUses] at *
  simp only [covers_append, covers_schemaFields] at *
  refine ⟨?_, fun kv h => ?_⟩
  · rw [ownUse_eq (b := tk) (by rw [lookup_merged, lookup_dropRef hp]; rfl)]; exact ht.1
  · rcases mem_merged h with h | h
    · exact ht.2 kv h
    · exact hk.2 kv (List.mem_filter.mp h).1

/-! ## One step of inlining -/

theorem inline_ref {s : Side} {stack : List Opened} {r : Reading} {j : J} {x : String}
    {sibs : List (String × J)} (h : s.opens stack r j = some (x, sibs)) :
    s.inline stack r j =
      s.inline ((x, hides (s.rawTarget x) sibs) :: stack) r.target
        (merge (s.rawTarget x) sibs) := by
  conv => lhs; unfold Side.inline
  split
  · rename_i h'; rw [h] at h'; cases h'; rfl
  · rename_i h'; rw [h] at h'; cases h'

theorem inline_obj {s : Side} {stack : List Opened} {r : Reading} {kvs : List (String × J)}
    (h : s.opens stack r (.obj kvs) = none) :
    s.inline stack r (.obj kvs) = .obj (s.inlineFields stack r (s.readAs r kvs)) := by
  conv => lhs; unfold Side.inline
  split
  · rename_i h'; rw [h] at h'; cases h'
  · rfl

theorem inline_arr (s : Side) (stack : List Opened) (r : Reading) (xs : List J) :
    s.inline stack r (.arr xs) = .arr (s.inlineList stack r xs) := by
  conv => lhs; unfold Side.inline
  rfl

/-! ## What a certificate gives -/

theorem stable_barred {os ns : Side} {P : List TargetUse} (h : Stable os ns P = true) : TargetUse.barred ∉ P := by
  intro hb
  have := List.all_eq_true.mp h _ hb
  simp at this

theorem refFree_of_covers {os ns : Side} {P : List TargetUse} {j : J} (h : Stable os ns P = true)
    (hc : Covers P (barredIfRef j)) : hasRef j = false := by
  cases hj : hasRef j with
  | false => rfl
  | true => exact absurd (hc .barred (by simp [barredIfRef, hj])) (stable_barred h)

theorem covers_all {P uses : List TargetUse} : uses.all P.contains = true ↔ Covers P uses := by
  simp [Covers]

/-- A certified use is declared by both sides or by neither. -/
theorem stable_declares {os ns : Side} {P : List TargetUse} {k : RefKey} {m : Bool}
    (h : Stable os ns P = true) (hp : TargetUse.target k m ∈ P) : os.declares k = ns.declares k := by
  have := List.all_eq_true.mp h _ hp
  simp only at this
  split at this <;> simp_all

theorem stable_data {os ns : Side} {P : List TargetUse} {k : RefKey}
    (h : Stable os ns P = true) (hp : TargetUse.target k false ∈ P) (hd : os.declares k = true) :
    J.beq (os.rawTarget k.text) (ns.rawTarget k.text) = true ∧
      Covers P (dataUses (os.rawTarget k.text)) ∧ Covers P (dataUses (ns.rawTarget k.text)) := by
  have hn := stable_declares h hp ▸ hd
  have := List.all_eq_true.mp h _ hp
  simp only [hd, hn, Bool.false_eq_true, ite_false, Bool.and_eq_true, covers_all,
    covers_append] at this
  exact ⟨this.1, this.2.1, this.2.2⟩

theorem stable_schema {os ns : Side} {P : List TargetUse} {k : RefKey}
    (h : Stable os ns P = true) (hp : TargetUse.target k true ∈ P) (hd : os.declares k = true) :
    ∃ a b, os.rawTarget k.text = .obj a ∧ ns.rawTarget k.text = .obj b ∧
      J.beq (canon (.obj a)) (canon (.obj b)) = true ∧
      Covers P (schemaUses (.obj a)) ∧ Covers P (schemaUses (.obj b)) := by
  have hn := stable_declares h hp ▸ hd
  have := List.all_eq_true.mp h _ hp
  simp only [hd, hn, ite_true, Bool.and_eq_true, covers_all, covers_append] at this
  obtain ⟨⟨⟨ha, hb⟩, he⟩, hu, hv⟩ := this
  cases hra : os.rawTarget k.text <;> simp [hra, J.isObj] at ha
  cases hrb : ns.rawTarget k.text <;> simp [hrb, J.isObj] at hb
  rw [hra] at he hu; rw [hrb] at he hv
  exact ⟨_, _, rfl, rfl, he, hu, hv⟩

/-- Two certified objects are references to the same target, or neither is a
declared reference. -/
theorem same_reference {os ns : Side} {P : List TargetUse} {m : Bool} {a b : List (String × J)}
    (h : Stable os ns P = true) (hu : Covers P (ownUse m a))
    (hr : beqOpt (a.lookup "$ref") (b.lookup "$ref") = true) :
    (os.declRef? (.obj a) = none ∧ ns.declRef? (.obj b) = none) ∨
    ∃ k, TargetUse.target k m ∈ P ∧ os.declares k = true ∧
      os.declRef? (.obj a) = some (k.text, siblings a) ∧
      ns.declRef? (.obj b) = some (k.text, siblings b) := by
  unfold Side.declRef?
  cases ha : a.lookup "$ref" with
  | none =>
    cases hb : b.lookup "$ref" with
    | none => left; simp only [ha, hb]; exact ⟨trivial, trivial⟩
    | some w => rw [ha, hb] at hr; simp [beqOpt] at hr
  | some v =>
    cases hb : b.lookup "$ref" with
    | none => rw [ha, hb] at hr; simp [beqOpt] at hr
    | some w =>
      rw [ha, hb] at hr
      simp only [beqOpt] at hr
      cases v with
      | str r =>
        cases beq_str hr
        cases hk : refKey? r with
        | none => simp [ha, hb, hk]
        | some k =>
          have hp : TargetUse.target k m ∈ P := hu _ (by simp [ownUse, ha, hk])
          have hd := stable_declares h hp
          cases ho : os.declares k with
          | false => left; simp [ha, hb, hk, ho, ← hd]
          | true => right; exact ⟨k, hp, ho, by simp [ha, hk, ho], by simp [hb, hk, ← hd, ho]⟩
      | _ =>
        left
        cases w <;> first | (simp [J.beq] at hr; done) | simp [ha, hb]

/-! ## The two sides stop at the same references -/

/-- Written with the same keywords, annotations aside. -/
def SameKeys (a b : List (String × J)) : Prop :=
  ∀ k, isAnnotation k = false → (a.lookup k).isSome = (b.lookup k).isSome

/-- The same targets are open, with the same of their keywords overridden. -/
def SameStack : List Opened → List Opened → Prop
  | [], [] => True
  | e :: rest, f :: rest' =>
    (e.1 = f.1 ∧ (∀ k, k ∈ e.2 ↔ k ∈ f.2) ∧ ∀ k ∈ e.2, isAnnotation k = false) ∧
      SameStack rest rest'
  | _, _ => False

theorem sameStack_length : {st st' : List Opened} → SameStack st st' → st.length = st'.length
  | [], [], _ => rfl
  | [], _ :: _, h => h.elim
  | _ :: _, [], h => h.elim
  | _ :: _, _ :: _, h => by simp [sameStack_length h.2]

theorem stops_same {st st' : List Opened} {x : String} {a b : List (String × J)}
    (h : SameStack st st') (hk : SameKeys a b) : stops st x a = stops st' x b := by
  have any_same : (st st' : List Opened) → SameStack st st' →
      (st.any fun e => e.1 == x && e.2.all fun k => (a.lookup k).isSome) =
        st'.any fun e => e.1 == x && e.2.all fun k => (b.lookup k).isSome := by
    intro st
    induction st with
    | nil => intro st' h; cases st' <;> first | rfl | exact h.elim
    | cons e rest ih =>
      intro st' h
      cases st' with
      | nil => exact h.elim
      | cons f rest' =>
        obtain ⟨⟨h1, h2, h3⟩, hr⟩ := h
        have all_same : (e.2.all fun k => (a.lookup k).isSome) =
            f.2.all fun k => (b.lookup k).isSome := by
          rw [Bool.eq_iff_iff, List.all_eq_true, List.all_eq_true]
          constructor
          · intro ha k hf
            have he := (h2 k).mpr hf
            rw [← hk k (h3 k he)]; exact ha k he
          · intro hb k he
            rw [hk k (h3 k he)]; exact hb k ((h2 k).mp he)
        rw [List.any_cons, List.any_cons, h1, all_same, ih rest' hr]
  unfold stops
  rw [sameStack_length h, any_same st st' h]

theorem mem_hides {tk sibs : List (String × J)} {k : String} :
    k ∈ hides (.obj tk) sibs ↔
      isAnnotation k = false ∧ ((tk.lookup "$ref").isSome || (tk.lookup k).isSome) = true ∧
        (sibs.lookup k).isSome = true := by
  have key : (kvs : List (String × J)) → (k ∈ kvs.map (·.1) ↔ (kvs.lookup k).isSome = true) := by
    intro kvs
    induction kvs with
    | nil => simp
    | cons kv rest ih =>
      obtain ⟨n, v⟩ := kv
      simp only [List.map_cons, List.mem_cons, List.lookup_cons, ih]
      by_cases hn : k = n
      · simp [hn]
      · simp [hn, beq_eq_false_iff_ne.mpr hn]
  simp only [hides, List.mem_filter, key, Bool.and_eq_true, Bool.not_eq_true']
  constructor
  · rintro ⟨h1, h2, h3⟩; exact ⟨h2, h3, h1⟩
  · rintro ⟨h1, h2, h3⟩; exact ⟨h3, h1, h2⟩

theorem sameStack_push {st st' : List Opened} {x : String} {t t' : J} {a b : List (String × J)}
    (h : SameStack st st') (hk : SameKeys a b)
    (ht : (∃ tk tk', t = .obj tk ∧ t' = .obj tk' ∧ SameKeys tk tk') ∨
      (hides t a = [] ∧ hides t' b = [])) :
    SameStack ((x, hides t a) :: st) ((x, hides t' b) :: st') := by
  refine ⟨⟨rfl, ?_⟩, h⟩
  rcases ht with ⟨tk, tk', rfl, rfl, hs⟩ | ⟨h1, h2⟩
  · refine ⟨fun k => ?_, fun k hm => (mem_hides.mp hm).1⟩
    have href := hs "$ref" (by decide +kernel)
    simp only [mem_hides]
    constructor
    · rintro ⟨h1, h2, h3⟩; exact ⟨h1, by rw [← href, ← hs k h1]; exact h2, hk k h1 ▸ h3⟩
    · rintro ⟨h1, h2, h3⟩; exact ⟨h1, by rw [href, hs k h1]; exact h2, (hk k h1).symm ▸ h3⟩
  · simp [h1, h2]

theorem sameKeys_of_beqOpt {a b : List (String × J)}
    (h : ∀ k, beqOpt (a.lookup k) (b.lookup k) = true) : SameKeys a b := by
  intro k _
  have := h k
  cases ha : a.lookup k <;> cases hb : b.lookup k <;> simp_all [beqOpt]

theorem sameKeys_filter {p : String → Bool} {a b : List (String × J)} (h : SameKeys a b) :
    SameKeys (a.filter (p ·.1)) (b.filter (p ·.1)) := by
  intro k hk
  rw [lookup_filter, lookup_filter]
  split
  · exact h k hk
  · rfl

/-- Equal targets have the same of their keywords overridden. -/
theorem sameTargets_of_beq {t t' : J} {a b : List (String × J)} (h : J.beq t t' = true) :
    (∃ tk tk', t = .obj tk ∧ t' = .obj tk' ∧ SameKeys tk tk') ∨
      (hides t a = [] ∧ hides t' b = []) := by
  cases t <;> cases t' <;> try (simp [J.beq] at h; done)
  case obj.obj tk tk' =>
    exact .inl ⟨tk, tk', rfl, rfl, sameKeys_of_beqOpt ((beq_obj _ _).mp h)⟩
  all_goals exact .inr ⟨rfl, rfl⟩

/-- The same is laid over the target of both references. -/
theorem same_beside {os ns : Side} {a b : List (String × J)} (h : os.idle a = ns.idle b)
    (r : Reading) : os.beside r a = ns.beside r b := by
  funext k; simp only [Side.beside, h]

/-- Two certified objects say nothing at the same keys, and are replaced by the same
target, or neither is replaced. -/
theorem same_opens {os ns : Side} {P : List TargetUse} {m : Bool} {a b : List (String × J)}
    {st st' : List Opened} (r : Reading) (h : Stable os ns P = true) (hst : SameStack st st')
    (hu : Covers P (ownUse m a)) (hr : beqOpt (a.lookup "$ref") (b.lookup "$ref") = true)
    (hk : SameKeys a b) (hs : idleNullable a = idleNullable b) :
    os.idle a = ns.idle b ∧
    ((os.opens st r (.obj a) = none ∧ ns.opens st' r (.obj b) = none) ∨
    ∃ k, TargetUse.target k m ∈ P ∧ os.declares k = true ∧
      os.opens st r (.obj a) = some (k.text, a.filter (os.beside r a ·.1)) ∧
      ns.opens st' r (.obj b) = some (k.text, b.filter (ns.beside r b ·.1))) := by
  rcases same_reference h hu hr with ⟨ho, hn⟩ | ⟨k, hp, hd, ho, hn⟩
  · refine ⟨by funext k; simp only [Side.idle, hs, ho, hn], .inl ?_⟩
    simp only [Side.opens, Side.refAs?, ho, hn, Option.map_none, and_self]
  · have hi : os.idle a = ns.idle b := by
      funext k; simp only [Side.idle, hs, ho, hn, Option.isSome_some]
    refine ⟨hi, ?_⟩
    simp only [Side.opens, Side.refAs?, ho, hn, Option.map_some, same_beside hi r,
      stops_same hst (sameKeys_filter (p := ns.beside r b) hk)]
    split
    · exact .inl ⟨rfl, rfl⟩
    · exact .inr ⟨k, hp, hd, rfl, rfl⟩

/-- In data nothing is left out: an object is read as it is written, and everything
beside a reference is laid over its target. -/
theorem readAs_data (s : Side) {r : Reading} (hr : r ≠ .schema) (kvs : List (String × J)) :
    s.readAs r kvs = kvs ∧ s.beside r kvs = fun k => k != "$ref" := by
  have h : (r == .schema) = false := by cases r <;> first | rfl | exact absurd rfl hr
  exact ⟨by simp [Side.readAs, h], by funext k; simp [Side.beside, h]⟩

/-- In a schema, what says nothing beside a reference may as well not be written. -/
theorem inline_asRead (s : Side) (stack : List Opened) (kvs : List (String × J)) :
    s.inline stack .schema (.obj kvs) = s.inline stack .schema (.obj (s.asRead kvs)) := by
  by_cases hi : idleNullable kvs = true ∧ (s.declRef? (.obj kvs)).isSome = true
  · have key (k : String) : s.idle kvs k = (k == "nullable") := by
      simp only [Side.idle, hi.1, hi.2, Bool.and_true]
    have hread : s.asRead kvs = kvs.filter fun kv => !(kv.1 == "nullable") := by
      simp only [Side.asRead, key]
    have hnone : (s.asRead kvs).lookup "nullable" = none := by
      rw [hread, lookup_filter (fun k => !(k == "nullable"))]; rfl
    have hidle (k : String) : s.idle (s.asRead kvs) k = false := by
      simp [Side.idle, idleNullable, hnone]
    have href : (s.asRead kvs).lookup "$ref" = kvs.lookup "$ref" := by
      rw [hread, lookup_filter (fun k => !(k == "nullable"))]; rfl
    have hopen : s.opens stack .schema (.obj kvs) =
        s.opens stack .schema (.obj (s.asRead kvs)) := by
      have : s.refAs? .schema (.obj kvs) = s.refAs? .schema (.obj (s.asRead kvs)) := by
        have hf : kvs.filter (s.beside .schema kvs ·.1) =
            (s.asRead kvs).filter (s.beside .schema (s.asRead kvs) ·.1) := by
          simp only [Side.beside, hidle, key]
          rw [hread, List.filter_filter]
          congr 1; funext kv; simp
        simp only [Side.refAs?, hf]
        have hd (z : List (String × J)) :
            (s.declRef? (.obj kvs)).map (fun p => (p.1, z)) =
              (s.declRef? (.obj (s.asRead kvs))).map (fun p => (p.1, z)) := by
          simp only [Side.declRef?, href]
          split
          · split
            · split <;> rfl
            · rfl
          · rfl
        exact hd _
      simp only [Side.opens, this]
    have hsame : s.readAs .schema (s.asRead kvs) = s.readAs .schema kvs := by
      simp only [Side.readAs, hidle, key]
      rw [hread, List.filter_filter]
      congr 1
    cases ho : s.opens stack .schema (.obj kvs) with
    | some p => exact (inline_ref ho).trans (inline_ref (hopen ▸ ho)).symm
    | none => rw [inline_obj ho, inline_obj (hopen ▸ ho), hsame]
  · have : s.asRead kvs = kvs := by
      refine List.filter_eq_self.mpr fun kv _ => ?_
      cases h1 : idleNullable kvs <;> cases h2 : (s.declRef? (.obj kvs)).isSome <;>
        simp [Side.idle, h1, h2] at hi ⊢
    rw [this]

/-! ## Certified positions are the same once inlined -/

theorem beqOpt_or {a b a' b' : Option J} (h : beqOpt a b = true) (h' : beqOpt a' b' = true) :
    beqOpt (a.or a') (b.or b') = true := by
  cases a <;> cases b <;> simp_all [beqOpt]

theorem beqOpt_filter {p : String → Bool} {a b : List (String × J)}
    (h : ∀ k, beqOpt (a.lookup k) (b.lookup k) = true) (k : String) :
    beqOpt ((a.filter (p ·.1)).lookup k) ((b.filter (p ·.1)).lookup k) = true := by
  rw [lookup_filter, lookup_filter]
  split
  · exact h k
  · rfl

/-- Equal objects that say nothing at the same keys are read as equal ones. -/
theorem beqOpt_readAs {os ns : Side} {a b : List (String × J)} (hi : os.idle a = ns.idle b)
    (r : Reading) (h : ∀ k, beqOpt (a.lookup k) (b.lookup k) = true) (k : String) :
    beqOpt ((os.readAs r a).lookup k) ((ns.readAs r b).lookup k) = true := by
  simp only [Side.readAs, hi]
  exact beqOpt_filter (p := fun k => !(r == .schema && ns.idle b k)) h k

theorem readAs_lookup {s : Side} {r : Reading} {kvs : List (String × J)} {k : String} {v : J}
    (h : (s.readAs r kvs).lookup k = some v) : kvs.lookup k = some v :=
  lookup_filter_some (p := fun k => !(r == .schema && s.idle kvs k)) h

theorem isEmpty_iff_lookup (a : List (String × J)) :
    a.isEmpty = true ↔ ∀ k, a.lookup k = none := by
  cases a with
  | nil => simp
  | cons kv rest =>
    obtain ⟨k, v⟩ := kv
    simp only [List.isEmpty_cons, Bool.false_eq_true, false_iff]
    intro h; have := h k; simp at this

theorem isEmpty_eq {a b : List (String × J)} (h : ∀ k, beqOpt (a.lookup k) (b.lookup k) = true) :
    a.isEmpty = b.isEmpty := by
  have : (∀ k, a.lookup k = none) ↔ (∀ k, b.lookup k = none) := by
    constructor <;> intro hn k <;> have := h k <;> rw [hn k] at this
    · cases hb : b.lookup k <;> simp_all [beqOpt]
    · cases ha : a.lookup k <;> simp_all [beqOpt]
  rw [Bool.eq_iff_iff, isEmpty_iff_lookup, isEmpty_iff_lookup, this]

/-- Equal siblings over equal targets, whatever the targets are. -/
theorem beq_merge {t t' : J} {a b : List (String × J)} (ht : J.beq t t' = true)
    (h : ∀ k, beqOpt (a.lookup k) (b.lookup k) = true) :
    J.beq (merge t a) (merge t' b) = true := by
  have he := isEmpty_eq h
  cases t <;> cases t' <;> try (simp [J.beq] at ht; done)
  case obj.obj tk tk' =>
    rw [merge_obj, merge_obj, beq_obj]
    intro k
    rw [lookup_merged, lookup_merged]
    exact beqOpt_or (h k) ((beq_obj _ _).mp ht k)
  case bool.bool x y =>
    simp only [J.beq, beq_iff_eq] at ht; subst ht
    unfold merge; rw [he]
    split
    · simp [J.beq]
    · cases x
      · simp [J.beq]
      · exact (beq_obj _ _).mpr h
  all_goals
    unfold merge; rw [he]
    split
    · exact ht
    · exact (beq_obj _ _).mpr h

theorem covers_merge_data {P : List TargetUse} {p : String → Bool} (hp : p "$ref" = false)
    {t : J} {kvs : List (String × J)} (ht : Covers P (dataUses t)) (hk : Covers P (dataUses (.obj kvs))) :
    Covers P (dataUses (merge t (kvs.filter (p ·.1)))) := by
  have over : Covers P (dataUses (.obj (kvs.filter (p ·.1)))) := by
    have := covers_merged_data (P := P) hp (tk := []) (kvs := kvs)
      (by simp [dataUses, dataUsesFields, ownUse, Covers]) hk
    unfold mergedFields at this
    split at this
    · rename_i he; rw [List.isEmpty_iff.mp he]; exact this
    · simpa using this
  cases t with
  | obj tk => rw [merge_obj]; exact covers_merged_data hp ht hk
  | bool b =>
    unfold merge; split
    · exact ht
    · cases b
      · exact ht
      · exact over
  | _ =>
    unfold merge; split
    · exact ht
    · exact over

mutual

/-- Read as data: equal as written over a certificate is equal inlined. -/
theorem certified_data {os ns : Side} {P : List TargetUse} (hP : Stable os ns P = true)
    {stack stack' : List Opened} (hst : SameStack stack stack')
    (r : Reading) (a b : J) (h : J.beq a b = true)
    (ha : Covers P (dataUses a)) (hb : Covers P (dataUses b)) :
    J.beq (os.inline stack r a) (ns.inline stack' r b) = true := by
  cases a <;> cases b <;> try (simp [J.beq] at h; done)
  case obj.obj a b =>
    have hk := (beq_obj _ _).mp h
    have ha' := ha; have hb' := hb
    simp only [dataUses, covers_append] at ha' hb'
    obtain ⟨hi, ⟨ho, hn⟩ | ⟨k, hp, hd, ho, hn⟩⟩ := same_opens r hP hst ha'.1 (hk "$ref")
      (sameKeys_of_beqOpt hk) (idleNullable_same (hk "nullable"))
    · rw [inline_obj ho, inline_obj hn, beq_obj]
      intro k
      have := beqOpt_readAs hi r hk k
      rw [lookup_inlineFields, lookup_inlineFields]
      cases hv : (os.readAs r a).lookup k with
      | none =>
        cases hw : (ns.readAs r b).lookup k with
        | none => rfl
        | some w => rw [hv, hw] at this; simp [beqOpt] at this
      | some v =>
        cases hw : (ns.readAs r b).lookup k with
        | none => rw [hv, hw] at this; simp [beqOpt] at this
        | some w =>
          rw [hv, hw] at this
          have hlt := sizeOf_lookup (readAs_lookup hv)
          exact certified_data hP hst (r.entry k) v w this
            (fun u hu => ha'.2 u (dataUses_lookup (readAs_lookup hv) u hu))
            (fun u hu => hb'.2 u (dataUses_lookup (readAs_lookup hw) u hu))
    · rw [inline_ref ho, inline_ref hn, same_beside hi r]
      have hks := sameKeys_filter (p := ns.beside r b) (sameKeys_of_beqOpt hk)
      have := (opens_some ho).2 (k.text, hides (os.rawTarget k.text)
        (a.filter (ns.beside r b ·.1)))
      obtain ⟨he, hu, hv⟩ := stable_data hP hp hd
      exact certified_data hP (sameStack_push hst hks (sameTargets_of_beq he)) r.target _ _
        (beq_merge he (beqOpt_filter hk)) (covers_merge_data (beside_ref ns r b) hu ha)
        (covers_merge_data (beside_ref ns r b) hv hb)
  case arr.arr xs ys =>
    rw [inline_arr, inline_arr, beq_arr]
    rw [beq_arr] at h
    simp only [dataUses] at ha hb
    exact certified_dataList hP hst r xs ys h ha hb
  all_goals (unfold Side.inline; exact h)
termination_by (maxResolveDepth - stack.length, sizeOf a)
decreasing_by
  all_goals subst_vars
  all_goals first
    | exact Prod.Lex.left _ _ (by assumption)
    | exact Prod.Lex.right _ (by simp only [J.obj.sizeOf_spec, J.arr.sizeOf_spec]; omega)

theorem certified_dataList {os ns : Side} {P : List TargetUse} (hP : Stable os ns P = true)
    {stack stack' : List Opened} (hst : SameStack stack stack')
    (r : Reading) (xs ys : List J) (h : J.beqList xs ys = true)
    (ha : Covers P (dataUsesList xs)) (hb : Covers P (dataUsesList ys)) :
    J.beqList (os.inlineList stack r xs) (ns.inlineList stack' r ys) = true := by
  match xs, ys with
  | [], [] => simp [Side.inlineList, J.beqList]
  | [], _ :: _ => simp [J.beqList] at h
  | _ :: _, [] => simp [J.beqList] at h
  | x :: xs, y :: ys =>
    simp only [J.beqList, Bool.and_eq_true] at h
    simp only [dataUsesList, covers_append] at ha hb
    rw [Side.inlineList, Side.inlineList]
    simp only [J.beqList, Bool.and_eq_true]
    exact ⟨certified_data hP hst r.item x y h.1 ha.1 hb.1,
      certified_dataList hP hst r xs ys h.2 ha.2 hb.2⟩
termination_by (maxResolveDepth - stack.length, sizeOf xs)

end

theorem canon_obj (a : List (String × J)) : canon (.obj a) = .obj (canonFields a) := by rw [canon]

theorem beq_canonFields {a b : List (String × J)} :
    J.beq (canon (.obj a)) (canon (.obj b)) = true ↔
      ∀ k, isAnnotation k = false →
        beqOpt ((a.lookup k).map (canonKeyword k)) ((b.lookup k).map (canonKeyword k)) = true := by
  rw [canon_obj, canon_obj, beq_obj]
  constructor
  · intro h k hk; have := h k
    rwa [lookup_canonFields, lookup_canonFields, hk] at this
  · intro h k
    rw [lookup_canonFields, lookup_canonFields]
    cases hk : isAnnotation k with
    | true => simp [beqOpt]
    | false => simpa using h k hk

/-- Equal schemas have the same keywords. -/
theorem sameKeys_of_canon {a b : List (String × J)}
    (h : J.beq (canon (.obj a)) (canon (.obj b)) = true) : SameKeys a b := by
  intro k hk
  have := beq_canonFields.mp h k hk
  cases ha : a.lookup k <;> cases hb : b.lookup k <;> simp_all [beqOpt]

theorem ref_not_annotation : isAnnotation "$ref" = false := by decide +kernel

def notObj : J → Prop
  | .obj _ => False
  | _ => True

theorem canon_notObj {j : J} (h : notObj j) : canon j = j := by
  cases j <;> first | exact absurd h id | (unfold canon; rfl)

theorem schemaUses_notObj {j : J} (h : notObj j) : schemaUses j = barredIfRef j := by
  cases j <;> first | exact absurd h id | (unfold schemaUses; rfl)

theorem not_beq_obj {a : List (String × J)} {b : J} (hb : notObj b) :
    J.beq (.obj a) b = false ∧ J.beq b (.obj a) = false := by
  cases b <;> first | exact absurd hb id | simp [J.beq]

theorem beqOpt_map {f g : J → J} {a b : Option J} :
    beqOpt (a.map f) (b.map g) = true ↔
      (a = none ∧ b = none) ∨ ∃ v w, a = some v ∧ b = some w ∧ J.beq (f v) (g w) = true := by
  cases a <;> cases b <;> simp [beqOpt]

theorem covers_schema_obj {P : List TargetUse} {a : List (String × J)} :
    Covers P (schemaUses (.obj a)) ↔
      Covers P (ownUse true a) ∧ Covers P (schemaUsesFields a) := by
  rw [schemaUses, covers_append]

theorem canonKeyword_ref (v : J) : canonKeyword "$ref" v = v := by
  unfold canonKeyword
  simp [schemaMapKeys, schemaKeys, schemaListKeys]

theorem canonKeyword_nullable (v : J) : canonKeyword "nullable" v = v := by
  unfold canonKeyword
  simp [schemaMapKeys, schemaKeys, schemaListKeys]

/-- Objects equal as schemas write the same `nullable: false`. -/
theorem idleNullable_canon {a b : List (String × J)}
    (h : J.beq (canon (.obj a)) (canon (.obj b)) = true) : idleNullable a = idleNullable b := by
  apply idleNullable_same
  rcases beqOpt_map.mp (beq_canonFields.mp h "nullable" (by decide +kernel))
    with ⟨h1, h2⟩ | ⟨v, w, h1, h2, he⟩
  · rw [h1, h2]; rfl
  · rw [h1, h2]; rwa [canonKeyword_nullable, canonKeyword_nullable] at he

/-- Objects equal as schemas, laid over targets equal as schemas. -/
theorem beq_canon_merge {p : String → Bool} {tk tk' a b : List (String × J)}
    (ht : J.beq (canon (.obj tk)) (canon (.obj tk')) = true)
    (h : J.beq (canon (.obj a)) (canon (.obj b)) = true) :
    J.beq (canon (merge (.obj tk) (a.filter (p ·.1))))
      (canon (merge (.obj tk') (b.filter (p ·.1)))) = true := by
  rw [merge_obj, merge_obj]
  rw [beq_canonFields] at ht h ⊢
  intro k hk
  have h1 := h k hk
  have h2 := ht k hk
  rw [lookup_merged, lookup_merged, lookup_filter, lookup_filter]
  split
  · rw [beqOpt_map] at h1
    rcases h1 with ⟨ha, hb⟩ | ⟨v, w, ha, hb, he⟩
    · rw [ha, hb]; exact h2
    · rw [ha, hb]; exact he
  · exact h2

mutual

/-- Read as a schema: equal but for annotations and the order of sets, over a
certificate, is equal in the same way inlined. -/
theorem certified_schema {os ns : Side} {P : List TargetUse} (hP : Stable os ns P = true)
    {stack stack' : List Opened} (hst : SameStack stack stack')
    (a b : J) (h : J.beq (canon a) (canon b) = true)
    (ha : Covers P (schemaUses a)) (hb : Covers P (schemaUses b)) :
    J.beq (canon (os.inline stack .schema a)) (canon (ns.inline stack' .schema b)) = true := by
  by_cases oa : notObj a
  · by_cases ob : notObj b
    · rw [schemaUses_notObj oa] at ha
      rw [schemaUses_notObj ob] at hb
      rw [inline_refFree os stack _ a (refFree_of_covers hP ha),
        inline_refFree ns stack' _ b (refFree_of_covers hP hb)]
      exact h
    · cases b <;> first | exact absurd trivial ob | skip
      rw [canon_notObj oa, canon_obj, (not_beq_obj oa).2] at h; cases h
  · cases a <;> first | exact absurd trivial oa | skip
    rename_i a
    by_cases ob : notObj b
    · rw [canon_notObj ob, canon_obj, (not_beq_obj ob).1] at h; cases h
    · cases b <;> first | exact absurd trivial ob | skip
      rename_i b
      have hk := beq_canonFields.mp h
      have ha' := covers_schema_obj.mp ha
      have hb' := covers_schema_obj.mp hb
      have hr : beqOpt (a.lookup "$ref") (b.lookup "$ref") = true := by
        have := hk "$ref" ref_not_annotation
        rcases beqOpt_map.mp this with ⟨h1, h2⟩ | ⟨v, w, h1, h2, he⟩
        · rw [h1, h2]; rfl
        · rw [h1, h2]; rwa [canonKeyword_ref, canonKeyword_ref] at he
      obtain ⟨hi, ⟨ho, hn⟩ | ⟨k, hp, hd, ho, hn⟩⟩ := same_opens .schema hP hst ha'.1 hr
        (sameKeys_of_canon h) (idleNullable_canon h)
      · rw [inline_obj ho, inline_obj hn, beq_canonFields]
        intro k hka
        have same : beqOpt (((os.readAs .schema a).lookup k).map (canonKeyword k))
            (((ns.readAs .schema b).lookup k).map (canonKeyword k)) = true := by
          simp only [Side.readAs, hi]
          rw [lookup_filter (fun k => !(Reading.schema == .schema && ns.idle b k)),
            lookup_filter (fun k => !(Reading.schema == .schema && ns.idle b k))]
          split
          · exact hk k hka
          · rfl
        rw [lookup_inlineFields, lookup_inlineFields]
        rcases beqOpt_map.mp same with ⟨h1, h2⟩ | ⟨v, w, h1, h2, he⟩
        · rw [h1, h2]; rfl
        · rw [h1, h2]
          have h1 := readAs_lookup h1
          have h2 := readAs_lookup h2
          have hlt := sizeOf_lookup h1
          exact certified_keyword hP hst k v w he
            (fun u hu => ha'.2 u (schemaUses_lookup hka h1 u hu))
            (fun u hu => hb'.2 u (schemaUses_lookup hka h2 u hu))
      · rw [inline_ref ho, inline_ref hn, same_beside hi .schema]
        have hks := sameKeys_filter (p := ns.beside .schema b) (sameKeys_of_canon h)
        have := (opens_some ho).2 (k.text, hides (os.rawTarget k.text)
          (a.filter (ns.beside .schema b ·.1)))
        obtain ⟨tk, tk', e, e', he, hu, hv⟩ := stable_schema hP hp hd
        rw [e] at this
        rw [e, e']
        exact certified_schema hP (sameStack_push hst hks
          (.inl ⟨tk, tk', rfl, rfl, sameKeys_of_canon he⟩)) _ _ (beq_canon_merge he h)
          (by rw [merge_obj]; exact covers_merged_schema (beside_ref ns _ b) hu ha)
          (by rw [merge_obj]; exact covers_merged_schema (beside_ref ns _ b) hv hb)
termination_by (maxResolveDepth - stack.length, sizeOf a, 1)
decreasing_by
  all_goals subst_vars
  all_goals first
    | exact Prod.Lex.left _ _ (by assumption)
    | exact Prod.Lex.right _ (Prod.Lex.left _ _ (by simp only [J.obj.sizeOf_spec]; omega))

/-- The same for the value of the keyword `k`, read as `k` is. -/
theorem certified_keyword {os ns : Side} {P : List TargetUse} (hP : Stable os ns P = true)
    {stack stack' : List Opened} (hst : SameStack stack stack')
    (k : String) (v w : J)
    (h : J.beq (canonKeyword k v) (canonKeyword k w) = true)
    (hv : Covers P (keywordUses k v)) (hw : Covers P (keywordUses k w)) :
    J.beq (canonKeyword k (os.inline stack (.of k) v))
      (canonKeyword k (ns.inline stack' (.of k) w)) = true := by
  have free : Covers P (barredIfRef v) → Covers P (barredIfRef w) →
      J.beq (canonKeyword k (os.inline stack (.of k) v))
      (canonKeyword k (ns.inline stack' (.of k) w)) = true := by
    intro h1 h2
    rw [inline_refFree os stack _ v (refFree_of_covers hP h1),
      inline_refFree ns stack' _ w (refFree_of_covers hP h2)]
    exact h
  by_cases hm : schemaMapKeys.contains k = true
  · have hf : Reading.of k = .named := by simp only [Reading.of, hm, ite_true]
    unfold keywordUses at hv hw
    simp only [hm, ite_true] at hv hw
    cases v <;> cases w <;> try exact free hv hw
    case obj.obj a b =>
      simp only [covers_append] at hv hw
      have plain {s : Side} {m : List (String × J)}
          (hc : Covers P (if (m.lookup "$ref").isSome then [TargetUse.barred] else [])) :
          s.declRef? (.obj m) = none := by
        cases hl : m.lookup "$ref" with
        | none => unfold Side.declRef?; simp only [hl]
        | some r => rw [hl] at hc; exact absurd (hc .barred (by simp)) (stable_barred hP)
      have shut {s : Side} {st : List Opened} {m : List (String × J)}
          (hd : s.declRef? (.obj m) = none) : s.opens st .named (.obj m) = none := by
        simp only [Side.opens, Side.refAs?, hd, Option.map_none]
      rw [hf, inline_obj (shut (plain hv.1)), inline_obj (shut (plain hw.1)),
        readAs_noRef (plain hv.1), readAs_noRef (plain hw.1)]
      unfold canonKeyword at h ⊢
      simp only [hm, ite_true, beq_obj, lookup_canonMap, lookup_inlineFields] at h ⊢
      intro n
      rcases beqOpt_map.mp (h n) with ⟨h1, h2⟩ | ⟨x, y, h1, h2, he⟩
      · rw [h1, h2]; rfl
      · rw [h1, h2]
        have hlt := sizeOf_lookup h1
        exact certified_schema hP hst x y he
          (fun u hu => hv.2 u (mapUses_lookup h1 u hu))
          (fun u hu => hw.2 u (mapUses_lookup h2 u hu))
    all_goals
      unfold canonKeyword at h
      simp only [hm, ite_true] at h
      simp [J.beq] at h
  · by_cases hs : schemaKeys.contains k = true
    · have hf : Reading.of k = .schema := by
        simp only [Reading.of, hm, hs, Bool.false_eq_true, ite_false, ite_true]
      rw [hf]
      unfold keywordUses at hv hw
      unfold canonKeyword at h ⊢
      simp only [hm, hs, ite_true, Bool.false_eq_true, ite_false] at h hv hw ⊢
      exact certified_schema hP hst v w h hv hw
    · by_cases hl : schemaListKeys.contains k = true
      · have hf : Reading.of k = .listed := by
          simp only [Reading.of, hm, hs, hl, Bool.false_eq_true, ite_false, ite_true]
        unfold keywordUses at hv hw
        simp only [hm, hs, hl, ite_true, Bool.false_eq_true, ite_false] at hv hw
        cases v <;> cases w <;> try exact free hv hw
        case arr.arr xs ys =>
          rw [hf, inline_arr, inline_arr]
          unfold canonKeyword at h ⊢
          simp only [hm, hs, hl, ite_true, Bool.false_eq_true, ite_false, beq_arr] at h ⊢
          exact certified_schemaList hP hst xs ys h hv hw
        all_goals
          unfold canonKeyword at h
          simp only [hm, hs, hl, ite_true, Bool.false_eq_true, ite_false] at h
          simp [J.beq] at h
      · by_cases ht : (k == "type" || k == "required" || k == "enum") = true
        · unfold keywordUses at hv hw
          simp only [hm, hs, hl, ht, ite_true, Bool.false_eq_true, ite_false] at hv hw
          exact free hv hw
        · unfold keywordUses at hv hw
          simp only [hm, hs, hl, ht, Bool.false_eq_true, ite_false] at hv hw
          simp only [Bool.or_eq_true, not_or, Bool.not_eq_true] at ht
          have hc (j : J) : canonKeyword k j = j := by
            unfold canonKeyword
            simp only [hm, hs, hl, ht.1.1, ht.1.2, ht.2, Bool.or_self, Bool.false_eq_true,
              ite_false]
          rw [hc, hc] at h ⊢
          exact certified_data hP hst _ v w h hv hw
termination_by (maxResolveDepth - stack.length, sizeOf v, 2)
decreasing_by
  all_goals subst_vars
  all_goals first
    | exact Prod.Lex.right _ (Prod.Lex.right _ (by omega))
    | exact Prod.Lex.right _ (Prod.Lex.left _ _ (by
        simp only [J.obj.sizeOf_spec, J.arr.sizeOf_spec]; omega))

theorem certified_schemaList {os ns : Side} {P : List TargetUse} (hP : Stable os ns P = true)
    {stack stack' : List Opened} (hst : SameStack stack stack')
    (xs ys : List J)
    (h : J.beqList (canonList xs) (canonList ys) = true)
    (hx : Covers P (schemaUsesList xs)) (hy : Covers P (schemaUsesList ys)) :
    J.beqList (canonList (os.inlineList stack .listed xs))
      (canonList (ns.inlineList stack' .listed ys)) = true := by
  match xs, ys with
  | [], [] => simp [Side.inlineList, canonList, J.beqList]
  | [], _ :: _ => simp [canonList, J.beqList] at h
  | _ :: _, [] => simp [canonList, J.beqList] at h
  | x :: xs, y :: ys =>
    rw [canonList, canonList] at h
    simp only [J.beqList, Bool.and_eq_true] at h
    rw [schemaUsesList, covers_append] at hx hy
    rw [Side.inlineList, Side.inlineList, canonList, canonList]
    simp only [J.beqList, Bool.and_eq_true]
    exact ⟨certified_schema hP hst x y h.1 hx.1 hy.1,
      certified_schemaList hP hst xs ys h.2 hx.2 hy.2⟩
termination_by (maxResolveDepth - stack.length, sizeOf xs, 0)

end

/-! ## Settling a position -/

theorem reachesSame_covers {os ns : Side} {u v : List TargetUse}
    (h : reachesSame os ns (u ++ v) = true) :
    ∃ P, Stable os ns P = true ∧ Covers P u ∧ Covers P v := by
  simp only [reachesSame, Bool.and_eq_true, covers_all, covers_append] at h
  exact ⟨_, h.1, h.2.1, h.2.2⟩

/-- Two values that are the same once inlined, as JSON or as the keyword `k`
reads them: nothing there is a change. -/
def SameInlined (os ns : Side) (k : String) (o n : J) : Prop :=
  J.beq (os.inline [] (.of k) o) (ns.inline [] (.of k) n) = true ∨
  J.beq (canonKeyword k (os.inline [] (.of k) o)) (canonKeyword k (ns.inline [] (.of k) n)) = true

/-- A certificate is never wrong. -/
theorem certified_sound {os ns : Side} {k : String} {o n : J}
    (h : certified os ns k o n = true) : SameInlined os ns k o n := by
  simp only [certified, Bool.or_eq_true, Bool.and_eq_true] at h
  rcases h with ⟨he, hr⟩ | ⟨he, hr⟩
  · obtain ⟨P, hP, hu, hv⟩ := reachesSame_covers hr
    exact .inl (certified_data hP (stack := []) (stack' := []) trivial _ o n he hu hv)
  · obtain ⟨P, hP, hu, hv⟩ := reachesSame_covers hr
    exact .inr (certified_keyword hP (stack := []) (stack' := []) trivial k o n he hu hv)

/-- What a decision about a position has to satisfy: a skipped position is the
same on both sides; a compared one is compared on exactly what inlining without
a limit gives; and only a position that holds a reference is cut, which the
caller reports. -/
def Faithful (os ns : Side) (k : String) (o n : J) : Settled → Prop
  | .same => SameInlined os ns k o n
  | .compare a b =>
    (a = os.inline [] (.of k) o ∧ b = ns.inline [] (.of k) n) ∨
    (a = canonKeyword k (os.inline [] (.of k) o) ∧ b = canonKeyword k (ns.inline [] (.of k) n))
  | .cut => hasRef o = true ∨ hasRef n = true

/-- **The limits hide nothing and alter nothing** that inlining without a limit
shows, whatever the documents hold and however little room is left. -/
theorem settle_sound (os ns : Side) (room : Nat) (k : String) (o n : J) :
    Faithful os ns k o n (settle os ns room k o n).1 := by
  unfold settle
  split
  · rename_i h
    simp only [Bool.and_eq_true, Bool.not_eq_true'] at h
    exact .inl ⟨(inline_refFree os [] _ o h.1).symm, (inline_refFree ns [] _ n h.2).symm⟩
  · rename_i h
    have hr : hasRef o = true ∨ hasRef n = true := by
      cases ho : hasRef o <;> cases hn : hasRef n <;> simp_all
    split
    · rename_i hc; exact certified_sound hc
    · split
      · exact hr
      · split
        · rename_i ha hb
          simp only
          split
          · exact hr
          · exact .inr ⟨by rw [(inlineWithin_bounded ha).1], by rw [(inlineWithin_bounded hb).1]⟩
        · exact hr

/-- The limit cuts only what is over it: with room left, a position whose sides
both fit is cut only when comparing them would find nothing although a reference
left in place stands for different places. So a change that is found is always
reported as it was. -/
theorem settle_fits {os ns : Side} {room : Nat} {k : String} {o n : J} (hr : room ≠ 0)
    (ho : os.inlineCost [] (.of k) o ≤ inlineLimit)
    (hn : ns.inlineCost [] (.of k) n ≤ inlineLimit) :
    (settle os ns room k o n).1 = .cut →
      J.beq (canonKeyword k (os.inline [] (.of k) o))
          (canonKeyword k (ns.inline [] (.of k) n)) = true ∧
        samePlaces os ns k o n = false := by
  unfold settle
  split
  · simp
  · split
    · simp
    · rw [inlineWithin_eq, inlineWithin_eq, ite_eq_left ho, ite_eq_left hn]
      simp only [beq_iff_eq, hr, ite_false]
      split
      · rename_i h
        intro _
        simp only [Bool.and_eq_true, Bool.not_eq_true'] at h
        exact h
      · simp

/-- What a position used is never more than two limits, and nothing when the
walk has no room left. -/
theorem settle_used (os ns : Side) (room : Nat) (k : String) (o n : J) :
    (settle os ns room k o n).2 ≤ 2 * inlineLimit ∧
    (room = 0 → (settle os ns room k o n).2 = 0) := by
  unfold settle
  split
  · simp
  · split
    · simp
    · split
      · simp
      · rename_i hr
        have hr' : room ≠ 0 := by simpa using hr
        refine ⟨?_, fun h => absurd h hr'⟩
        split
        · simp only; split <;> simp only <;> omega
        · simp only; omega

/-- The values built for a position weigh no more, before they are
canonicalised, than what was written there plus what it was charged. -/
theorem settle_built {os ns : Side} {r : Reading} {o n a b : J} {l l' : Nat}
    (ha : os.inlineWithin [] r inlineLimit o = some (a, l))
    (hb : ns.inlineWithin [] r inlineLimit n = some (b, l')) :
    weight a + weight b ≤
      weight o + weight n + ((inlineLimit - l) + (inlineLimit - l')) := by
  have h1 := (inlineWithin_bounded ha).2
  have h2 := (inlineWithin_bounded hb).2
  omega

/-- What a decision about one set member has to satisfy. -/
def FaithfulOne (s : Side) (j : J) : Option J → Prop
  | some v => v = s.inline [] .data j
  | none => hasRef j = true

/-- A set member inlined on its own (`settleOne`) is what inlining without a
limit gives, or is given up on only if it holds a reference; and it uses at most
one limit, and nothing when the walk has no room left. -/
theorem settleOne_sound (s : Side) (room : Nat) (j : J) :
    FaithfulOne s j (settleOne s room j).1 ∧
    (settleOne s room j).2 ≤ inlineLimit ∧ (room = 0 → (settleOne s room j).2 = 0) := by
  unfold settleOne
  split
  · rename_i h
    exact ⟨(inline_refFree s [] _ j (by simpa using h)).symm, by simp, by simp⟩
  · rename_i h
    split
    · exact ⟨by simpa [FaithfulOne] using h, by simp, by simp⟩
    · rename_i hr
      have hr' : room ≠ 0 := by simpa using hr
      split
      · rename_i hv
        exact ⟨(inlineWithin_bounded hv).1, by simp only; omega, fun e => absurd e hr'⟩
      · exact ⟨by simpa [FaithfulOne] using h, by simp, fun e => absurd e hr'⟩

/-- What a walk settles: a position, or one set member on its own. -/
inductive Task where
  | position (k : String) (o n : J)
  | member (ofNew : Bool) (j : J)

def Task.used (os ns : Side) (room : Nat) : Task → Nat
  | .position k o n => (settle os ns room k o n).2
  | .member ofNew j => (settleOne (if ofNew then ns else os) room j).2

theorem task_used (os ns : Side) (room : Nat) (t : Task) :
    t.used os ns room ≤ 2 * inlineLimit ∧ (room = 0 → t.used os ns room = 0) := by
  cases t with
  | position k o n => exact settle_used os ns room k o n
  | member ofNew j =>
    have h := (settleOne_sound (if ofNew then ns else os) room j).2
    exact ⟨by simp only [Task.used]; omega, h.2⟩

/-- Settles tasks one after another, each with the room the ones before it
left, and adds up what they used. -/
def settleAll (os ns : Side) : Nat → List Task → Nat
  | _, [] => 0
  | room, t :: rest => t.used os ns room + settleAll os ns (room - t.used os ns room) rest

/-- **What any sequence of tasks inlines is bounded**, however many there are and
whatever they reach: by the room it started with and two limits. The walk itself
(`go`) is a `partial def`, so that it settles its tasks in this way is read off
its definition (`opaquePair`, `setCmp`) and not proved; its one-sided expansions
use the same room, which only leaves less. -/
theorem settleAll_bounded (os ns : Side) (ts : List Task) (room : Nat) :
    settleAll os ns room ts ≤ room + 2 * inlineLimit := by
  have empty : (qs : List Task) → settleAll os ns 0 qs = 0 := by
    intro qs
    induction qs with
    | nil => rfl
    | cons q rest ih => simp only [settleAll, (task_used os ns 0 q).2 rfl, Nat.sub_zero, ih]
  induction ts generalizing room with
  | nil => simp [settleAll]
  | cons q rest ih =>
    simp only [settleAll]
    have hu := (task_used os ns room q).1
    by_cases h : q.used os ns room ≤ room
    · have := ih (room - q.used os ns room); omega
    · rw [show room - q.used os ns room = 0 by omega, empty]; omega

end Vimanam.RefDiff
