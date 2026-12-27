/-
# Members of a composition, and sets of types (#281, #282, #283)

`Direction.lean` proves the two tables sound for the direction `effect` gives a
change. This file says where that direction comes from for the rows added by
these issues, and what the evidence beside a change (`Evidence`) does to it:

* a `type` keyword is the set of instances it accepts, so the row follows from
  comparing the two sets (`retype_lossless`, `retype_gainless`);
* `anyOf` accepts what one of its members accepts, `allOf` what all of them do,
  `oneOf` what exactly one does. From that: the order of members means nothing, a
  union of one is its member, and one member more or less moves the set the way the
  table says (`anyOf_add_widens`, `allOf_add_narrows`, ...);
* for `oneOf` that is only so when the member overlaps none of the others
  (`oneOf_add_widens`), and false otherwise (`oneOf_add_may_narrow`). So no change
  that may overlap is ever Non-breaking in one direction alone
  (`overlap_not_nonBreaking`).

Values and schemas are not modelled: a member is any predicate over any type of
values.
-/
import VimanamProofs.Direction

namespace Vimanam.Severity

/-! ## `type` as a set (#282) -/

theorem mem_allInstances (i : Instance) : i ∈ allInstances := by cases i <;> decide

/-- `went` is false exactly when every instance the old names accept is accepted
by the new ones. -/
theorem retype_lossless (old new : List TypeName) :
    (∃ came, retype old new = .retyped came false) ↔
      ∀ i, accepts old i = true → accepts new i = true := by
  simp only [retype, Kind.retyped.injEq, exists_eq_left', List.any_eq_false, Bool.and_eq_true,
    Bool.not_eq_true', not_and, Bool.not_eq_false]
  exact ⟨fun h i => h i (mem_allInstances i), fun h i _ => h i⟩

/-- `came` is false exactly when every instance the new names accept was accepted
by the old ones. -/
theorem retype_gainless (old new : List TypeName) :
    (∃ went, retype old new = .retyped false went) ↔
      ∀ i, accepts new i = true → accepts old i = true := by
  simp only [retype, Kind.retyped.injEq, exists_and_left, exists_eq', and_true,
    List.any_eq_false, Bool.and_eq_true, Bool.not_eq_true', not_and, Bool.not_eq_false]
  exact ⟨fun h i => h i (mem_allInstances i), fun h i _ => h i⟩

/-- Comparing the names the other way round is the swapped change. -/
theorem retype_swap (old new : List TypeName) : (retype old new).swap = retype new old := rfl

/-- **A changed `type` is Non-breaking for a request exactly when nothing it
accepted is refused now, and Breaking otherwise.** -/
theorem request_retype (old new : List TypeName) (e : Evidence) :
    (requestRule .type (retype old new) e = .nonBreaking ↔
      ∀ i, accepts old i = true → accepts new i = true) ∧
    (requestRule .type (retype old new) e = .breaking ∨
      requestRule .type (retype old new) e = .nonBreaking) := by
  have h := retype_lossless old new
  simp only [retype, Kind.retyped.injEq, exists_eq_left'] at h
  simp only [requestRule, retype, setRows, Option.map_some, Option.getD_some, ← h]
  split <;> simp_all

/-- **A changed `type` is Non-breaking for a response exactly when everything it
accepts now was accepted before, and Breaking otherwise.** -/
theorem response_retype (old new : List TypeName) (e : Evidence) :
    (responseRule .type (retype old new) e = .nonBreaking ↔
      ∀ i, accepts new i = true → accepts old i = true) ∧
    (responseRule .type (retype old new) e = .breaking ∨
      responseRule .type (retype old new) e = .nonBreaking) := by
  have h := retype_gainless old new
  simp only [retype, Kind.retyped.injEq, exists_and_left, exists_eq', and_true] at h
  simp only [responseRule, retype, setRows, Option.map_some, Option.getD_some, ← h]
  split <;> simp_all

/-- The issue's example: `integer` to `number` is safe to send and not to read. -/
theorem integer_to_number :
    requestRule .type (retype [.integer] [.number]) = .nonBreaking ∧
    responseRule .type (retype [.integer] [.number]) = .breaking ∧
    requestRule .type (retype [.number] [.integer]) = .breaking ∧
    responseRule .type (retype [.number] [.integer]) = .nonBreaking := by decide

/-- `number` beside `integer` says nothing more, so another spelling of one set is
Non-breaking in both directions. -/
theorem number_absorbs_integer :
    retype [.number] [.integer, .number] = .retyped false false ∧
    requestRule .type (.retyped false false) = .nonBreaking ∧
    responseRule .type (.retyped false false) = .nonBreaking := by decide

/-- Types that have nothing to do with one another stay Breaking in both. -/
theorem string_to_integer :
    requestRule .type (retype [.string] [.integer]) = .breaking ∧
    responseRule .type (retype [.string] [.integer]) = .breaking := by decide

/-! ## Members as predicates -/

section Members

variable {V : Type}

/-- What `anyOf` accepts. -/
def anyOf (ms : List (V → Bool)) (v : V) : Bool := ms.any (· v)

/-- What `allOf` accepts. -/
def allOf (ms : List (V → Bool)) (v : V) : Bool := ms.all (· v)

/-- What `oneOf` accepts: a value exactly one member matches. -/
def oneOf (ms : List (V → Bool)) (v : V) : Bool := ms.countP (· v) == 1

/-- Members `a` and `b` accept no value both. -/
def Apart (a b : V → Bool) : Prop := ∀ v, a v = true → b v = false

/-- **The order of members means nothing** (#283), for each of the three. -/
theorem members_reordered {ms ns : List (V → Bool)} (h : ms.Perm ns) (v : V) :
    anyOf ms v = anyOf ns v ∧ allOf ms v = allOf ns v ∧ oneOf ms v = oneOf ns v := by
  refine ⟨?_, ?_, ?_⟩
  · rw [Bool.eq_iff_iff]; simp [anyOf, h.mem_iff]
  · rw [Bool.eq_iff_iff]; simp [allOf, h.mem_iff]
  · simp [oneOf, h.countP_eq]

/-- **A composition of one member is that member** (#281). -/
theorem single_member (m : V → Bool) (v : V) :
    anyOf [m] v = m v ∧ allOf [m] v = m v ∧ oneOf [m] v = m v := by
  cases h : m v <;> simp [anyOf, allOf, oneOf, h]

/-- One more member of an `anyOf` accepts no less. -/
theorem anyOf_add_widens (m : V → Bool) (ms : List (V → Bool)) (v : V)
    (h : anyOf ms v = true) : anyOf (m :: ms) v = true := by
  simp only [anyOf, List.any_cons, Bool.or_eq_true] at *
  exact Or.inr h

/-- What it accepts more, the new member accepts, so when that is only `null` and
`null` was accepted, nothing came. -/
theorem anyOf_add_only_member (m : V → Bool) (ms : List (V → Bool)) (v : V)
    (hn : anyOf (m :: ms) v = true) (ho : anyOf ms v = false) : m v = true := by
  simp only [anyOf, List.any_cons, Bool.or_eq_true] at *
  rcases hn with h | h
  · exact h
  · rw [h] at ho; cases ho

/-- One more member of an `allOf` accepts no more. -/
theorem allOf_add_narrows (m : V → Bool) (ms : List (V → Bool)) (v : V)
    (h : allOf (m :: ms) v = true) : allOf ms v = true := by
  simp only [allOf, List.all_cons, Bool.and_eq_true] at *
  exact h.2

/-- A member that accepts everything adds nothing to an `allOf`. -/
theorem allOf_add_any (ms : List (V → Bool)) (v : V) :
    allOf ((fun _ => true) :: ms) v = allOf ms v := by simp [allOf]

/-- A member that is already in an `anyOf` or `allOf` adds nothing, which is why a
repeated one is not reported. -/
theorem repeated_member (m : V → Bool) (ms : List (V → Bool)) (hm : m ∈ ms) (v : V) :
    anyOf (m :: ms) v = anyOf ms v ∧ allOf (m :: ms) v = allOf ms v := by
  constructor
  · rw [Bool.eq_iff_iff]
    simp only [anyOf, List.any_cons, Bool.or_eq_true, List.any_eq_true]
    exact ⟨fun h => h.elim (fun h => ⟨m, hm, h⟩) id, Or.inr⟩
  · rw [Bool.eq_iff_iff]
    simp only [allOf, List.all_cons, Bool.and_eq_true, List.all_eq_true]
    exact ⟨fun h => h.2, fun h => ⟨h m hm, h⟩⟩

/-- **One more member of a `oneOf` accepts no less when it overlaps no other.** -/
theorem oneOf_add_widens (m : V → Bool) (ms : List (V → Bool))
    (ha : ∀ x ∈ ms, Apart m x) (v : V) (h : oneOf ms v = true) :
    oneOf (m :: ms) v = true := by
  have hm : m v = false := by
    cases hm : m v with
    | false => rfl
    | true =>
      have hc : ms.countP (· v) = 0 := by
        rw [List.countP_eq_zero]
        intro x hx
        simp [ha x hx v hm]
      simp [oneOf, hc] at h
  simpa [oneOf, List.countP_cons, hm] using h

/-- **Otherwise it may refuse what was accepted**: `oneOf: [string]` accepts `"a"`,
`oneOf: [string, string]` does not. So Non-breaking would be wrong for a request,
and for a response one member less may return what never was returned. -/
theorem oneOf_add_may_narrow :
    ∃ (m : Bool → Bool) (ms : List (Bool → Bool)) (v : Bool),
      oneOf ms v = true ∧ oneOf (m :: ms) v = false :=
  ⟨fun _ => true, [fun _ => true], true, by decide⟩

/-- A repeated member of a `oneOf` refuses everything it accepts, which is why one
is reported there. -/
theorem oneOf_repeated_refuses (m : V → Bool) (ms : List (V → Bool)) (hm : m ∈ ms) (v : V)
    (h : m v = true) : oneOf (m :: ms) v = false := by
  have : 0 < ms.countP (· v) := List.countP_pos_iff.mpr ⟨m, hm, h⟩
  simp only [oneOf, List.countP_cons, h, ite_true, beq_eq_false_iff_ne]
  omega

/-- **A pair that no other member overlaps carries its direction out of the
`oneOf`.** When the old and new forms of a member are both apart from the rest and
the new one accepts no less, neither does the `oneOf`. Read from right to left it
is the narrowing. -/
theorem oneOf_member_widens (a b : V → Bool) (ms : List (V → Bool))
    (hb : ∀ x ∈ ms, Apart b x) (hw : ∀ v, a v = true → b v = true) (v : V)
    (h : oneOf (a :: ms) v = true) : oneOf (b :: ms) v = true := by
  cases hbv : b v with
  | true =>
    have hc : ms.countP (· v) = 0 := by
      rw [List.countP_eq_zero]
      intro x hx
      simp [hb x hx v hbv]
    simp [oneOf, hbv, hc]
  | false =>
    have hav : a v = false := by
      cases hav : a v with
      | false => rfl
      | true => rw [hw v hav] at hbv; cases hbv
    simpa [oneOf, List.countP_cons, hav, hbv] using h

/-- And without that it does not: widening `oneOf: [a, string]` to `[string,
string]` refuses the string. -/
theorem oneOf_member_may_narrow :
    ∃ (a b : Bool → Bool) (ms : List (Bool → Bool)) (v : Bool),
      (∀ w, a w = true → b w = true) ∧
      oneOf (a :: ms) v = true ∧ oneOf (b :: ms) v = false :=
  ⟨fun _ => false, fun _ => true, [fun _ => true], true, by decide⟩

/-- An object, by the names of its fields, under `unevaluatedProperties: false`
beside members of an `allOf` that declare `declared`. -/
def closedTo (declared : List (List Nat)) (fields : List Nat) : Bool :=
  fields.all fun field => declared.any (·.contains field)

/-- **There one member less can refuse what was accepted**, and one more let
something new through, though each member is a constraint. -/
theorem unevaluated_removed_may_narrow :
    ∃ (m : List Nat) (ms : List (List Nat)) (fields : List Nat),
      closedTo (m :: ms) fields = true ∧ closedTo ms fields = false :=
  ⟨[1], [[0]], [0, 1], by decide⟩

end Members

/-! ## The rows, whatever the evidence

`Direction.lean` checks them without evidence. These hold for all of it. -/

def allEvidence : List Evidence :=
  allBools.flatMap fun a => allBools.flatMap fun b => allBools.flatMap fun c =>
    allBools.flatMap fun d => allBools.flatMap fun f => allBools.flatMap fun g =>
      allBools.map fun h => ⟨a, b, c, d, f, g, h⟩

theorem mem_allEvidence (e : Evidence) : e ∈ allEvidence := by
  rcases e with ⟨a, b, c, d, f, g, h⟩
  cases a <;> cases b <;> cases c <;> cases d <;> cases f <;> cases g <;> cases h <;> decide

theorem forall_of_check_evidence {P : Evidence → Loc → Kind → Prop}
    [∀ e l k, Decidable (P e l k)]
    (h : allEvidence.all (fun e => allLocs.all (fun l => allKinds.all fun k =>
      decide (P e l k))) = true) : ∀ e l k, P e l k := by
  intro e l k
  have h1 := List.all_eq_true.mp h e (mem_allEvidence e)
  have h2 := List.all_eq_true.mp h1 l (mem_allLocs l)
  exact of_decide_eq_true (List.all_eq_true.mp h2 k (mem_allKinds k))

/-- **No evidence turns a narrowing Non-breaking for a request**, but that a
member asserts nothing after all (`asserting_nothing`). -/
theorem requestRule_narrows_evidence :
    ∀ e l k, k.Wf → e.assertsNothing = false → effect l k = some .narrows →
      requestRule l k e ≠ .nonBreaking :=
  forall_of_check_evidence
    (P := fun e l k => k.Wf → e.assertsNothing = false → effect l k = some .narrows →
      requestRule l k e ≠ .nonBreaking)
    (by decide)

/-- **No evidence turns a widening Non-breaking for a response**, with the same
exception. -/
theorem responseRule_widens_evidence :
    ∀ e l k, k.Wf → e.assertsNothing = false → effect l k = some .widens →
      responseRule l k e ≠ .nonBreaking :=
  forall_of_check_evidence
    (P := fun e l k => k.Wf → e.assertsNothing = false → effect l k = some .widens →
      responseRule l k e ≠ .nonBreaking)
    (by decide)

/-- `null` that a response starts to return is Breaking, not Review, unless the old
schema accepted it too (#281). -/
theorem null_member_added (v : Val) (hv : v.writesNull = true) :
    responseRule .alternative (.added v) = .breaking ∧
    responseRule .alternative (.added v) { nullOnBothSides := true } = .review := by
  simp [responseRule, setRows, hv]

/-- **It is Breaking however the member comes to accept `null`**, and whatever else
was found out, unless the old schema accepted it too. -/
theorem null_accepting_member_added (e : Evidence) (v : Val) (ha : e.acceptsNull = true)
    (hn : e.nullOnBothSides = false) : responseRule .alternative (.added v) e = .breaking := by
  simp [responseRule, setRows, ha, hn]

/-- **What an `unevaluated*` keyword may read is never silent**: a request may be
refused without it, and a response may return more with it
(`unevaluated_removed_may_narrow`). -/
theorem unevaluated_member (e : Evidence) (v : Val) (hf : e.feedsUnevaluated = true)
    (ha : e.assertsNothing = false) (hv : v.assertion ≠ .any) :
    requestRule .conjunct (.removed v) e ≠ .nonBreaking ∧
    responseRule .conjunct (.added v) e ≠ .nonBreaking := by
  constructor
  · simp [requestRule, setRows, hf, ha, hv]
  · simp [responseRule, setRows, hf, ha, hv]

/-- A member that accepts everything is rated as one that says so itself
(`allOf_add_any`). -/
theorem asserting_nothing (e : Evidence) (v : Val) (ha : e.assertsNothing = true) :
    requestRule .conjunct (.added v) e = .nonBreaking ∧
    responseRule .conjunct (.added v) e = .nonBreaking ∧
    requestRule .conjunct (.removed v) e = .nonBreaking ∧
    responseRule .conjunct (.removed v) e = .nonBreaking := by
  simp [requestRule, responseRule, setRows, ha]

/-- `null` that a request may no longer send is Breaking unless it still may. -/
theorem null_member_removed :
    requestRule .alternative (.removed .nullOnly) = .breaking ∧
    requestRule .alternative (.removed .nullOnly) { nullOnBothSides := true } = .review := by
  decide

/-- A member that accepts more than `null` is Breaking to remove whatever the rest
says of `null`. -/
theorem member_removed (e : Evidence) (v : Val) (hv : v ≠ .nullOnly) :
    requestRule .alternative (.removed v) e = .breaking := by
  cases v <;> simp_all [requestRule, setRows]

/-- **Where members may overlap, nothing is Non-breaking in one direction alone.**
A row that says so read it off a set that grew or shrank, and that says nothing of
the `oneOf`. -/
theorem overlap_not_nonBreaking (p : Pointer) (k : Kind) (e : Evidence)
    (ho : e.mayOverlap = true) (hm : overlapMatters p k e = true) :
    requestSeverity p k e ≠ .nonBreaking ∧ responseSeverity p k e ≠ .nonBreaking := by
  simp only [requestSeverity, responseSeverity, unlessOverlap, overlapMatters, ho] at *
  cases hq : requestRow p k e <;> cases hr : responseRow p k e <;> simp_all

/-- And it never makes a verdict milder. -/
theorem overlap_never_milder (p : Pointer) (k : Kind) (e : Evidence) :
    (requestRow p k e = .breaking → requestSeverity p k e = .breaking) ∧
    (responseRow p k e = .breaking → responseSeverity p k e = .breaking) := by
  constructor <;> intro h <;> simp [requestSeverity, responseSeverity, unlessOverlap, h]

/-- Where the flag does not matter it changes nothing, so leaving it out of the
record there loses nothing and one ID keeps one verdict. -/
theorem overlap_recorded_when_it_matters (p : Pointer) (k : Kind) (e : Evidence)
    (hm : overlapMatters p k { e with mayOverlap := false } = false) :
    requestSeverity p k { e with mayOverlap := true } =
      requestSeverity p k { e with mayOverlap := false } ∧
    responseSeverity p k { e with mayOverlap := true } =
      responseSeverity p k { e with mayOverlap := false } := by
  have hq : requestRow p k { e with mayOverlap := true } =
      requestRow p k { e with mayOverlap := false } := rfl
  have hr : responseRow p k { e with mayOverlap := true } =
      responseRow p k { e with mayOverlap := false } := rfl
  simp only [requestSeverity, responseSeverity, unlessOverlap, overlapMatters, hq, hr] at *
  cases h1 : requestRow p k { e with mayOverlap := false } <;>
    cases h2 : responseRow p k { e with mayOverlap := false } <;> simp_all

/-! ### Beside a `$ref` (#284) -/

/-- **Where it is not certain what is in force beside a `$ref`, no bound is
Non-breaking in one direction alone.** `overlap_never_milder` holds for this too. -/
theorem unclear_not_nonBreaking (p : Pointer) (k : Kind) (e : Evidence)
    (ho : e.siblingsUnclear = true) (hm : overlapMatters p k e = true) :
    requestSeverity p k e ≠ .nonBreaking ∧ responseSeverity p k e ≠ .nonBreaking := by
  simp only [requestSeverity, responseSeverity, unlessOverlap, overlapMatters, ho] at *
  cases hq : requestRow p k e <;> cases hr : responseRow p k e <;> simp_all

/-- Where it does not matter it changes nothing, so one ID keeps one verdict. -/
theorem unclear_recorded_when_it_matters (p : Pointer) (k : Kind) (e : Evidence)
    (hm : overlapMatters p k { e with siblingsUnclear := false } = false) :
    requestSeverity p k { e with siblingsUnclear := true } =
      requestSeverity p k { e with siblingsUnclear := false } ∧
    responseSeverity p k { e with siblingsUnclear := true } =
      responseSeverity p k { e with siblingsUnclear := false } := by
  have hq : requestRow p k { e with siblingsUnclear := true } =
      requestRow p k { e with siblingsUnclear := false } := rfl
  have hr : responseRow p k { e with siblingsUnclear := true } =
      responseRow p k { e with siblingsUnclear := false } := rfl
  simp only [requestSeverity, responseSeverity, unlessOverlap, overlapMatters, hq, hr] at *
  cases h1 : requestRow p k { e with siblingsUnclear := false } <;>
    cases h2 : responseRow p k { e with siblingsUnclear := false } <;> simp_all

end Vimanam.Severity
