/-
# `nullable` and a `null` branch (#266)

OpenAPI 3.0 writes a nullable wrapper as `{"nullable": true, "allOf": [X]}`;
3.1 has no `nullable` and writes `{"anyOf": [X, {"type": "null"}]}`. The differ
must not report the migration as a nullability change, and must not hide a real
one. This file models `value::Respelled`'s `nullability` rule
(`src/diff/value.rs`: `admits_null`, `is_null_type`, `NULL_REJECTING`) and
proves when dropping the `nullable` record is sound.

## Which reading of `nullable`

OpenAPI 3.0.3 says `nullable: true` adds `"null"` to the type named by `type`
in the same Schema Object, and that other constraints keep their behaviour and
may still disallow `null`. Read strictly, `{"nullable": true, "allOf": [X]}`
admits `null` only if `X` does. Vimanam's `nullable` rows have always rated the
keyword on its own (`Severity.requestRule`, `.nullable`: `true` removed is
Breaking for a request whatever else the object says), which is the reading
tools and published specs use: `nullable: true` makes the schema nullable.

`admits` is that reading and the theorems are stated against it.
`admitsStrict` is the 3.0.3 reading; `strict_difference_is_visible` shows that
where the two disagree about a pair the rule fires on, another keyword of the
object differs between the sides, so the change is still reported by that
keyword's own row.

## The rule

A side *positively admits* `null` when it writes `nullable: true`, or when it
writes an `anyOf` with a branch that is exactly `{"type": "null"}` and no other
keyword that could reject `null` (`rejecting`: `type`, `enum`, `const`,
`allOf`, `oneOf`, `not`, `$ref`, `if`, `$dynamicRef`, `$recursiveRef`). The
`nullable` keyword is skipped only when both sides do.

`oneOf` is deliberately not a witness: `oneOf: [X, {"type": "null"}]` rejects
`null` when `X` admits it too, and `X` is opaque here.

`firstRule_unsound` records why the sibling keywords matter: the rule as first
written looked only for the branch, and a sibling `type` made it drop a real
narrowing.

## Boundary

One schema object. What the other keywords decide about `null` is not modelled:
it is the parameter `u`, quantified over, so every statement holds whatever
they decide. `not` contexts are `locate`/`underNot`'s business and unchanged.
-/
import VimanamProofs.Direction

namespace Vimanam.NullBranch

open Vimanam.Severity

/-- What one schema object says that bears on `null`. -/
structure Spec where
  /-- The `nullable` keyword. -/
  nullable : Option Bool
  /-- `anyOf`: absent, or whether a branch is exactly `{"type": "null"}`. -/
  anyOf : Option Bool
  /-- A `type` keyword is written. -/
  hasType : Bool
  /-- Another keyword that could reject `null` is written (`enum`, `const`,
  `allOf`, `oneOf`, `not`, `$ref`, `if`, `$dynamicRef`, `$recursiveRef`). -/
  otherRejecting : Bool
  deriving DecidableEq, Repr

/-- A keyword that could reject `null` is written (`value::NULL_REJECTING`). -/
def Spec.rejecting (s : Spec) : Bool := s.hasType || s.otherRejecting

/-- The keywords other than `nullable` are known to admit `null`: none that
could reject it is written, and an `anyOf` has the `null` branch. -/
def Spec.known (s : Spec) : Bool := !s.rejecting && s.anyOf != some false

/-- Whether the object admits `null`, reading `nullable: true` as making the
schema nullable. `u` is what the unmodelled keywords decide, when they have a
say. -/
def admits (s : Spec) (u : Bool) : Bool :=
  s.nullable == some true || s.known || u

/-- The OpenAPI 3.0.3 reading: `nullable: true` only lifts the `type` keyword
of the same object; every other keyword keeps its say. `u` is what the
keywords other than `type` and `nullable` decide. -/
def admitsStrict (s : Spec) (u : Bool) : Bool :=
  (!s.hasType || s.nullable == some true) &&
  ((!s.otherRejecting && s.anyOf != some false) || u)

/-- `value::admits_null`: the object positively admits `null`. -/
def positive (s : Spec) : Bool :=
  s.nullable == some true || (s.anyOf == some true && !s.rejecting)

/-- `value::Respelled::of`'s `nullability`: skip the `nullable` keyword. -/
def skips (o n : Spec) : Bool := positive o && positive n

/-- The `nullable` keyword on its own row (`diff_nodes`' object case). The
payload is the boolean written, which the row reads. -/
def nullableReport : Option Bool → Option Bool → List (Pointer × Kind)
  | none, none => []
  | some a, none => [(["nullable"], .removed (if a then .tru else .fls))]
  | none, some b => [(["nullable"], .added (if b then .tru else .fls))]
  | some a, some b =>
    if a = b then []
    else [(["nullable"], .changed (if a then .tru else .fls) (if b then .tru else .fls))]

/-- What `diff_values` reports for the `nullable` keyword of one object. -/
def report (o n : Spec) : List (Pointer × Kind) :=
  if skips o n then [] else nullableReport o.nullable n.nullable

/-! ## Soundness -/

/-- A side that positively admits `null` admits it whatever the other keywords
decide. -/
theorem positive_admits (s : Spec) (h : positive s = true) (u : Bool) : admits s u = true := by
  rcases s with ⟨nu, ao, ht, rj⟩
  simp only [positive, Spec.rejecting, Bool.or_eq_true, Bool.and_eq_true] at h
  simp only [admits, Spec.known, Spec.rejecting, Bool.or_eq_true]
  rcases h with h | ⟨ha, hr⟩
  · exact Or.inl (Or.inl h)
  · refine Or.inl (Or.inr ?_)
    simp at ha hr
    simp [ha, hr]

/-- **The rule hides nothing.** When the `nullable` keyword is skipped, both
sides admit `null`, whatever the unmodelled keywords decide on either side: the
record that is dropped could only have said that `null` came or went. -/
theorem skip_sound (o n : Spec) (h : skips o n = true) (uo un : Bool) :
    admits o uo = true ∧ admits n un = true := by
  simp only [skips, Bool.and_eq_true] at h
  exact ⟨positive_admits o h.1 uo, positive_admits n h.2 un⟩

/-- The contrapositive, as the gate reads it: if `null` could be admitted on
one side and refused on the other, the `nullable` keyword keeps its own row. -/
theorem null_change_keeps_the_row (o n : Spec) (uo un : Bool)
    (h : admits o uo ≠ admits n un) : report o n = nullableReport o.nullable n.nullable := by
  have : skips o n = false := by
    cases hs : skips o n with
    | false => rfl
    | true =>
      obtain ⟨ho, hn⟩ := skip_sound o n hs uo un
      exact absurd (ho.trans hn.symm) h
  simp [report, this]

/-- When nothing is skipped the report is the keyword's own row, unchanged. -/
theorem report_unskipped (o n : Spec) (h : skips o n = false) :
    report o n = nullableReport o.nullable n.nullable := by
  simp [report, h]

/-! ## The migration (#266) -/

/-- OpenAPI 3.0 `{"nullable": true, "allOf": [X]}`. -/
def wrapper30 : Spec := ⟨some true, none, false, true⟩

/-- OpenAPI 3.1 `{"anyOf": [X, {"type": "null"}]}`. -/
def wrapper31 : Spec := ⟨none, some true, false, false⟩

/-- The 3.0 → 3.1 migration reports no `nullable` change. -/
theorem migration_silent : report wrapper30 wrapper31 = [] := by decide

/-- Nor does the way back. -/
theorem migration_back_silent : report wrapper31 wrapper30 = [] := by decide

/-- 2.7.0 reported the migration as `nullable: true` removed, which the request
table rates Breaking. -/
theorem migration_was_breaking :
    nullableReport wrapper30.nullable wrapper31.nullable = [(["nullable"], .removed .tru)] ∧
    requestSeverity ["nullable"] (.removed .tru) = .breaking := by decide

/-- Dropping `nullable: true` with no `null` branch on the new side is still
reported, and still Breaking for a request. -/
theorem dropped_nullable_still_breaking (n : Spec) (hn : n.nullable = none)
    (ha : n.anyOf ≠ some true) (o : Spec) (ho : o.nullable = some true) :
    report o n = [(["nullable"], .removed .tru)] := by
  have : positive n = false := by
    rcases n with ⟨nu, ao, ht, rj⟩
    simp only at hn ha
    subst hn
    cases ao with
    | none => simp [positive]
    | some b => cases b <;> simp_all [positive]
  simp [report, skips, this, nullableReport, ho, hn]

/-! ## Why the sibling keywords matter -/

/-- The rule as first written: a `nullable: true`, or a `null` branch of
`anyOf`, with no look at the other keywords. -/
def firstRule (o n : Spec) : Bool :=
  (o.nullable == some true || o.anyOf == some true) &&
  (n.nullable == some true || n.anyOf == some true)

/-- That rule was unsound. `{"type": "string", "nullable": true}` admits
`null`; `{"type": "string", "anyOf": [.., {"type": "null"}]}` does not (`type`
rejects it). The first rule fired and dropped the one record that said so. -/
theorem firstRule_unsound :
    ∃ o n : Spec, ∃ u : Bool, firstRule o n = true ∧ admits o u = true ∧ admits n u = false :=
  ⟨⟨some true, none, true, false⟩, ⟨none, some true, true, false⟩, false, by decide⟩

/-- The rule as it stands does not fire on that pair, so the removal is
reported. -/
theorem firstRule_counterexample_reported :
    report ⟨some true, none, true, false⟩ ⟨none, some true, true, false⟩ =
      [(["nullable"], .removed .tru)] := by decide

/-! ## The strict reading -/

/-- Under the 3.0.3 reading a skipped pair can differ about `null` (the 3.0
wrapper admits it only if `X` does). When it does, the two sides differ in
which other keywords they write, so those keywords' own rows report the change:
the skip never leaves such a pair with nothing reported. `u` is one value for
both sides: a difference *inside* an unmodelled keyword is that keyword's own
record already. -/
theorem strict_difference_is_visible (o n : Spec) (u : Bool)
    (hs : skips o n = true) (hd : admitsStrict o u ≠ admitsStrict n u) :
    o.anyOf ≠ n.anyOf ∨ o.hasType ≠ n.hasType ∨ o.otherRejecting ≠ n.otherRejecting := by
  rcases o with ⟨onu, oao, oht, orj⟩
  rcases n with ⟨nnu, nao, nht, nrj⟩
  apply Classical.byContradiction
  intro hc
  simp only [not_or, Decidable.not_not] at hc
  obtain ⟨h1, h2, h3⟩ := hc
  subst h1 h2 h3
  apply hd
  simp only [skips, positive, Spec.rejecting, Bool.and_eq_true, Bool.or_eq_true] at hs
  simp only [admitsStrict]
  cases oht <;> cases orj <;> cases oao with
  | none => simp_all
  | some b => cases b <;> simp_all

end Vimanam.NullBranch
