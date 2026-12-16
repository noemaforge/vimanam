/-
# `enum` and `const` as one value set (#261)

`const: v` admits exactly the instances `enum: [v]` admits (JSON Schema
Validation 2020-12 §6.1.3), so a schema that swaps one spelling for the other
has not changed. `EnumReport.lean` models one `enum` keyword with no `const`
anywhere; this file adds the `const` keyword beside it and models
`value::Respelled` (`src/diff/value.rs`: `Respelled::of`, `admitted_values`,
`diff_members`) for one schema object.

The differ has two modes for the pair of keywords:

* **Keyword mode.** Both sides use one and the same keyword (or neither): each
  keyword is reported on its own row, as before (`EnumReport.report` for
  `enum`, one record at `/const` for `const`).
* **Value-set mode.** The sides use different keywords, or a side writes both
  (which narrow each other): each side's admitted set is its `enum` members
  narrowed to its `const`, and the two sets are compared as an `enum`, one
  record per member at `/enum/<member>`.

The theorems state what the report must satisfy against the *meaning* of the
two keywords (`admits`), which is defined without reference to either mode:

* `sets_silent_iff`: in value-set mode the report is empty exactly when the two
  sides accept the same values. So a respelling is silent, and nothing else is.
* `request_narrowing_breaking`, `response_widening_flagged`: in **both** modes,
  a value the old side admitted and the new one refuses yields a Breaking
  request record, and a value only the new side admits yields a response record
  that is not Non-breaking. The value-set rule cannot hide a real change.
* `sets_request_widening_not_breaking`, `sets_response_narrowing_nonBreaking`:
  in value-set mode a pure widening is never Breaking for a request and a pure
  narrowing is always Non-breaking for a response. This is what 2.7.0 got wrong.

## Boundary

One schema object, as it is in force, only these two keywords changing. At the
root of a component reached through a `$ref` with sibling keywords the object
in force is the overlay merged over the component, and the Rust compares that
root in keyword mode for a use whose overlay writes `enum` or `const`
(`value::RespelledRule::voided_by`). Values are
natural numbers, as in `EnumReport` (one spelling each; `RefDiff`'s `J` states
number respelling). A value that holds a `$ref` is outside the model: the Rust
compares such a pair in keyword mode, as written. Duplicate `enum` members are
outside the model.
-/
import VimanamProofs.EnumReport

namespace Vimanam.EnumConst

open Vimanam.Severity
open Vimanam.EnumReport (memberPtr member_added member_removed)

/-- The `enum` and `const` keywords of one schema object. -/
structure Spec where
  enum : Option (List Nat)
  const : Option Nat
  deriving DecidableEq, Repr

/-- Whether the two keywords together accept `x`: every present keyword must
(JSON Schema keywords are conjoined). This is the meaning the report is judged
against; it does not mention either mode. -/
def admits (s : Spec) (x : Nat) : Bool :=
  (match s.enum with
   | none => true
   | some xs => xs.contains x) &&
  (match s.const with
   | none => true
   | some c => x == c)

/-- `value::admitted_values`: the finite set the keywords accept, or `none` when
neither is written (every value is admitted). -/
def admitted (s : Spec) : Option (List Nat) :=
  match s.enum, s.const with
  | none, none => none
  | some xs, none => some xs
  | none, some c => some [c]
  | some xs, some c => some (xs.filter (· == c))

/-- Which of the two keywords a side writes. -/
def shape (s : Spec) : Bool × Bool := (s.enum.isSome, s.const.isSome)

/-- `value::Respelled::of`'s `value_sets`: `some` in value-set mode. -/
def valueSets (o n : Spec) : Option (List Nat × List Nat) :=
  if shape o = shape n ∧ shape o ≠ (true, true) then none
  else match admitted o, admitted n with
    | some a, some b => some (a, b)
    | _, _ => none

/-- `value::diff_members` under `/enum`: members only in the old set are
removed, then members only in the new set are added. -/
def members (a b : List Nat) : List (Pointer × Kind) :=
  (a.filter (fun x => !b.contains x)).map (fun x => (memberPtr x, .removed .other)) ++
  (b.filter (fun x => !a.contains x)).map (fun x => (memberPtr x, .added .other))

/-- The `const` keyword on its own row (`diff_nodes`' object case). -/
def constReport : Option Nat → Option Nat → List (Pointer × Kind)
  | none, none => []
  | some _, none => [(["const"], .removed .other)]
  | none, some _ => [(["const"], .added .other)]
  | some a, some b => if a = b then [] else [(["const"], .changed .other .other)]

/-- What `diff_values` reports for the two keywords of one schema object. Keys
are walked in sorted order, so `const` precedes `enum` in keyword mode. -/
def report (o n : Spec) : List (Pointer × Kind) :=
  match valueSets o n with
  | some (a, b) => members a b
  | none => constReport o.const n.const ++ EnumReport.report o.enum n.enum

/-! ## The admitted set is the meaning -/

/-- `admitted` lists exactly the values `admits` accepts. -/
theorem admitted_spec (s : Spec) (vs : List Nat) (h : admitted s = some vs) (x : Nat) :
    admits s x = vs.contains x := by
  rcases s with ⟨_ | xs, _ | c⟩ <;> simp [admitted] at h <;> subst h
  · rw [Bool.eq_iff_iff]; simp [admits]
  · simp [admits]
  · rw [Bool.eq_iff_iff]; simp [admits, List.mem_filter]

/-- With neither keyword every value is admitted. -/
theorem admitted_none (s : Spec) (h : admitted s = none) (x : Nat) : admits s x = true := by
  rcases s with ⟨_ | xs, _ | c⟩ <;> simp [admitted] at h
  simp [admits]

/-- Value-set mode compares the two admitted sets. -/
theorem valueSets_some (o n : Spec) (a b : List Nat) (h : valueSets o n = some (a, b)) :
    admitted o = some a ∧ admitted n = some b := by
  unfold valueSets at h
  split at h
  · cases h
  · split at h
    · simp at h; rename_i ho hn; exact ⟨by rw [ho, h.1], by rw [hn, h.2]⟩
    · cases h

/-! ## The member report -/

theorem mem_members_removed (a b : List Nat) (x : Nat) (ha : x ∈ a) (hb : x ∉ b) :
    (memberPtr x, Kind.removed .other) ∈ members a b := by
  simp only [members, List.mem_append, List.mem_map, List.mem_filter]
  exact Or.inl ⟨x, ⟨ha, by simpa using hb⟩, rfl⟩

theorem mem_members_added (a b : List Nat) (x : Nat) (ha : x ∉ a) (hb : x ∈ b) :
    (memberPtr x, Kind.added .other) ∈ members a b := by
  simp only [members, List.mem_append, List.mem_map, List.mem_filter]
  exact Or.inr ⟨x, ⟨hb, by simpa using ha⟩, rfl⟩

/-- Every member record is a removal of an old-only member or an addition of a
new-only one. -/
theorem members_cases (a b : List Nat) (c : Pointer × Kind) (h : c ∈ members a b) :
    (∃ x, x ∈ a ∧ x ∉ b ∧ c = (memberPtr x, .removed .other)) ∨
    (∃ x, x ∉ a ∧ x ∈ b ∧ c = (memberPtr x, .added .other)) := by
  simp only [members, List.mem_append, List.mem_map, List.mem_filter] at h
  rcases h with ⟨x, ⟨ha, hb⟩, rfl⟩ | ⟨x, ⟨hb, ha⟩, rfl⟩
  · exact Or.inl ⟨x, ha, by simpa using hb, rfl⟩
  · exact Or.inr ⟨x, by simpa using ha, hb, rfl⟩

/-- The member report is empty exactly when the two lists have the same
members. -/
theorem members_nil_iff (a b : List Nat) :
    members a b = [] ↔ ∀ x, a.contains x = b.contains x := by
  constructor
  · intro h x
    rw [Bool.eq_iff_iff]
    simp only [List.contains_iff_mem]
    constructor
    · intro ha
      apply Classical.byContradiction
      intro hb
      have := mem_members_removed a b x ha hb
      rw [h] at this; cases this
    · intro hb
      apply Classical.byContradiction
      intro ha
      have := mem_members_added a b x ha hb
      rw [h] at this; cases this
  · intro h
    apply List.eq_nil_iff_forall_not_mem.mpr
    intro c hc
    rcases members_cases a b c hc with ⟨x, ha, hb, _⟩ | ⟨x, ha, hb, _⟩
    · have := h x; simp [ha, hb] at this
    · have := h x; simp [ha, hb] at this

/-! ## Value-set mode -/

/-- **A respelling is silent, and only a respelling is.** In value-set mode
nothing is reported exactly when the two sides accept the same values. -/
theorem sets_silent_iff (o n : Spec) (a b : List Nat) (h : valueSets o n = some (a, b)) :
    report o n = [] ↔ ∀ x, admits o x = admits n x := by
  obtain ⟨ho, hn⟩ := valueSets_some o n a b h
  simp only [report, h, members_nil_iff]
  constructor
  · intro hx x; rw [admitted_spec o a ho, admitted_spec n b hn, hx]
  · intro hx x; rw [← admitted_spec o a ho, ← admitted_spec n b hn, hx]

/-- In value-set mode a request that only widens is never Breaking. -/
theorem sets_request_widening_not_breaking (o n : Spec) (a b : List Nat)
    (h : valueSets o n = some (a, b)) (hw : ∀ x, admits o x = true → admits n x = true) :
    ∀ c ∈ report o n, requestSeverity c.1 c.2 ≠ .breaking := by
  obtain ⟨ho, hn⟩ := valueSets_some o n a b h
  intro c hc
  simp only [report, h] at hc
  rcases members_cases a b c hc with ⟨x, ha, hb, rfl⟩ | ⟨x, _, _, rfl⟩
  · have := hw x (by rw [admitted_spec o a ho]; simpa using ha)
    rw [admitted_spec n b hn] at this
    exact absurd (by simpa using this) hb
  · simp [(member_added x).1]

/-- In value-set mode a response that only narrows is Non-breaking throughout. -/
theorem sets_response_narrowing_nonBreaking (o n : Spec) (a b : List Nat)
    (h : valueSets o n = some (a, b)) (hw : ∀ x, admits n x = true → admits o x = true) :
    ∀ c ∈ report o n, responseSeverity c.1 c.2 = .nonBreaking := by
  obtain ⟨ho, hn⟩ := valueSets_some o n a b h
  intro c hc
  simp only [report, h] at hc
  rcases members_cases a b c hc with ⟨x, _, _, rfl⟩ | ⟨x, ha, hb, rfl⟩
  · exact (member_removed x).2
  · have := hw x (by rw [admitted_spec n b hn]; simpa using hb)
    rw [admitted_spec o a ho] at this
    exact absurd (by simpa using this) ha

/-! ## Both modes: no real change is hidden -/

/-- Request side, either mode: when the old keywords admitted a value the new
ones refuse (a client may have been sending it), a reported change is
Breaking. -/
theorem request_narrowing_breaking (o n : Spec) (x : Nat)
    (hw : admits o x = true ∧ admits n x = false) :
    ∃ c ∈ report o n, requestSeverity c.1 c.2 = .breaking := by
  cases hv : valueSets o n with
  | some ab =>
    obtain ⟨a, b⟩ := ab
    obtain ⟨ho, hn⟩ := valueSets_some o n a b hv
    rw [admitted_spec o a ho, admitted_spec n b hn] at hw
    refine ⟨(memberPtr x, .removed .other), ?_, (member_removed x).1⟩
    simp only [report, hv]
    exact mem_members_removed a b x (by simpa using hw.1) (by simpa using hw.2)
  | none =>
    have unf : ∀ o n : Spec, valueSets o n = none →
        report o n = constReport o.const n.const ++ EnumReport.report o.enum n.enum := by
      intro o n h; simp [report, h]
    rw [unf o n hv]
    match o, n, hv, hw with
    | ⟨none, none⟩, ⟨none, none⟩, _, hw => simp [admits] at hw
    | ⟨none, none⟩, ⟨some _, none⟩, _, _ =>
      exact ⟨(["enum"], .added .other), by simp [constReport, EnumReport.report], by decide⟩
    | ⟨none, none⟩, ⟨none, some _⟩, _, _ =>
      exact ⟨(["const"], .added .other), by simp [constReport, EnumReport.report], by decide⟩
    | ⟨none, none⟩, ⟨some _, some _⟩, _, _ =>
      exact ⟨(["const"], .added .other), by simp [constReport, EnumReport.report], by decide⟩
    | ⟨some _, none⟩, ⟨none, none⟩, _, hw => simp [admits] at hw
    | ⟨some a, none⟩, ⟨some b, none⟩, _, hw =>
      simp [admits] at hw
      refine ⟨(memberPtr x, .removed .other), ?_, (member_removed x).1⟩
      have := mem_members_removed a b x hw.1 hw.2
      simpa [constReport, EnumReport.report, members] using this
    | ⟨some _, none⟩, ⟨none, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨some _, none⟩, ⟨some _, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨none, some _⟩, ⟨none, none⟩, _, hw => simp [admits] at hw
    | ⟨none, some _⟩, ⟨some _, none⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨none, some c⟩, ⟨none, some d⟩, _, hw =>
      simp [admits] at hw
      have hcd : c ≠ d := fun h => hw.2 (by rw [hw.1, h])
      exact ⟨(["const"], .changed .other .other),
        by simp [constReport, EnumReport.report, hcd], by decide⟩
    | ⟨none, some _⟩, ⟨some _, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨some _, some _⟩, ⟨none, none⟩, _, hw => simp [admits] at hw
    | ⟨some _, some _⟩, ⟨some _, none⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨some _, some _⟩, ⟨none, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨some _, some _⟩, ⟨some _, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv

/-- Response side, either mode: when the new keywords accept a value the old
ones refused (the server may now return it), a reported change is not
Non-breaking. -/
theorem response_widening_flagged (o n : Spec) (x : Nat)
    (hw : admits o x = false ∧ admits n x = true) :
    ∃ c ∈ report o n, responseSeverity c.1 c.2 ≠ .nonBreaking := by
  cases hv : valueSets o n with
  | some ab =>
    obtain ⟨a, b⟩ := ab
    obtain ⟨ho, hn⟩ := valueSets_some o n a b hv
    rw [admitted_spec o a ho, admitted_spec n b hn] at hw
    refine ⟨(memberPtr x, .added .other), ?_, by simp [(member_added x).2]⟩
    simp only [report, hv]
    exact mem_members_added a b x (by simpa using hw.1) (by simpa using hw.2)
  | none =>
    have unf : ∀ o n : Spec, valueSets o n = none →
        report o n = constReport o.const n.const ++ EnumReport.report o.enum n.enum := by
      intro o n h; simp [report, h]
    rw [unf o n hv]
    match o, n, hv, hw with
    | ⟨none, none⟩, _, _, hw => simp [admits] at hw
    | ⟨some _, none⟩, ⟨none, none⟩, _, _ =>
      exact ⟨(["enum"], .removed .other), by simp [constReport, EnumReport.report], by decide⟩
    | ⟨some a, none⟩, ⟨some b, none⟩, _, hw =>
      simp [admits] at hw
      refine ⟨(memberPtr x, .added .other), ?_, by simp [(member_added x).2]⟩
      have := mem_members_added a b x hw.1 hw.2
      simpa [constReport, EnumReport.report, members] using this
    | ⟨some _, none⟩, ⟨none, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨some _, none⟩, ⟨some _, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨none, some _⟩, ⟨none, none⟩, _, _ =>
      exact ⟨(["const"], .removed .other), by simp [constReport, EnumReport.report], by decide⟩
    | ⟨none, some _⟩, ⟨some _, none⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨none, some c⟩, ⟨none, some d⟩, _, hw =>
      simp [admits] at hw
      have hcd : c ≠ d := fun h => hw.1 (by rw [hw.2, h])
      exact ⟨(["const"], .changed .other .other),
        by simp [constReport, EnumReport.report, hcd], by decide⟩
    | ⟨none, some _⟩, ⟨some _, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨some _, some _⟩, ⟨none, none⟩, _, _ =>
      exact ⟨(["const"], .removed .other), by simp [constReport, EnumReport.report], by decide⟩
    | ⟨some _, some _⟩, ⟨some _, none⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨some _, some _⟩, ⟨none, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv
    | ⟨some _, some _⟩, ⟨some _, some _⟩, hv, _ => simp [valueSets, shape, admitted] at hv

/-! ## The reported regressions (#261) -/

/-- `enum: [v]` → `const: v` reports nothing. -/
theorem enum_to_const_silent (v : Nat) : report ⟨some [v], none⟩ ⟨none, some v⟩ = [] := by
  simp [report, valueSets, shape, admitted, members]

/-- `const: v` → `enum: [v]` reports nothing. -/
theorem const_to_enum_silent (v : Nat) : report ⟨none, some v⟩ ⟨some [v], none⟩ = [] := by
  simp [report, valueSets, shape, admitted, members]

/-- A `const` written beside an `enum` that already admits only that value
reports nothing. -/
theorem redundant_const_silent (v : Nat) :
    report ⟨some [v], none⟩ ⟨some [v], some v⟩ = [] := by
  simp [report, valueSets, shape, admitted, members]

end Vimanam.EnumConst
