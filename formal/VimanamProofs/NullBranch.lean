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
`allOf`, `oneOf`, `not`, `$ref`, `if`, `$dynamicRef`, `$recursiveRef`). When
both sides do, the `nullable` keyword is skipped and nothing is lost
(`skip_sound`).

A `oneOf` branch is a weaker witness: `oneOf: [X, {"type": "null"}]` rejects
`null` when `X` admits it too. When the members were paired
(`RefDiffAlign.lean`) it is known whether another one may overlap the branch, and
if none may, the witness is as good as an `anyOf` one (`Branch.alone`). Otherwise
whether `null` is admitted is not known, so the keyword can be rated neither
Breaking nor unchanged. When only one side writes the `oneOf`, or only one side
the branch, the keyword is skipped too, and the record the walk always reports for
what only one side writes is the verdict: never Non-breaking
(`weak_skip_is_reported`).

## What is assumed

That `rejecting` lists every keyword that can reject `null` (every other JSON
Schema keyword constrains one instance type or is an annotation), and that
`nullable: true` admits `null` whatever its siblings say (the reading above).
`admits` builds both in; they are not proved.

`firstRule_unsound` records why the sibling keywords matter: the rule as first
written looked only for the branch, and a sibling `type` made it drop a real
narrowing.

## Boundary

One schema object, as it is in force: at the root of a component reached
through a `$ref` with sibling keywords, the object in force is the overlay
merged over the component, and the Rust turns the rule off there
(`value::RespelledRule::voided_by`, `plain_root_keywords`). What the listed
keywords decide about `null` when they are written is not modelled: it is the
parameter `u`, quantified over. `not` contexts are `locate`/`underNot`'s
business and unchanged.
-/
import VimanamProofs.Direction

namespace Vimanam.NullBranch

open Vimanam.Severity

/-- A `{"type": "null"}` branch of a `oneOf`. -/
inductive Branch
  /-- There is none. -/
  | missing
  /-- Another branch may accept `null` too; whether the other side writes the branch
  as well. -/
  | open (paired : Bool)
  /-- No other branch admits `null`. -/
  | alone
  deriving DecidableEq, Repr

/-- What one schema object says that bears on `null`. -/
structure Spec where
  /-- The `nullable` keyword. -/
  nullable : Option Bool
  /-- `anyOf`: absent, or whether a branch is exactly `{"type": "null"}`. -/
  anyOf : Option Bool
  /-- `oneOf`: absent, or what is known of a branch that is exactly
  `{"type": "null"}`. -/
  oneOf : Option Branch
  /-- A `type` keyword is written. -/
  hasType : Bool
  /-- Another keyword that could reject `null` is written (`enum`, `const`,
  `allOf`, `not`, `$ref`, `if`, `$dynamicRef`, `$recursiveRef`). -/
  otherRejecting : Bool
  deriving DecidableEq, Repr

/-- A keyword that could reject `null` is written (`value::NULL_REJECTING`). -/
def Spec.rejecting (s : Spec) : Bool := s.hasType || s.otherRejecting || s.oneOf.isSome

/-- The keywords other than `nullable` are known to accept `null`: none that
could reject it is written, and an `anyOf` has the `null` branch. -/
def Spec.known (s : Spec) : Bool :=
  !(s.hasType || s.otherRejecting) && s.anyOf != some false &&
    (s.oneOf.isNone || s.oneOf == some .alone)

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
  ((!s.otherRejecting && (s.oneOf.isNone || s.oneOf == some .alone) &&
    s.anyOf != some false) || u)

/-- `value::admits_null`: the object positively admits `null`. -/
def positive (s : Spec) : Bool :=
  s.nullable == some true || (s.anyOf == some true && !s.rejecting) ||
    (s.oneOf == some .alone && s.anyOf != some false && !(s.hasType || s.otherRejecting))

/-- `value::may_admit_null`: `s` may accept `null` through a `oneOf` branch
that only it writes. `oneOf: [X, {"type": "null"}]` admits `null` unless `X`
does too, which could not be ruled out. Nothing else in `s` may reject `null`. -/
def weak (s t : Spec) : Bool :=
  ((t.oneOf.isNone && s.oneOf != none && s.oneOf != some .missing) ||
    s.oneOf == some (.open false)) && s.anyOf != some false &&
  !(s.hasType || s.otherRejecting)

/-- `value::Respelled::of`'s `nullability`: skip the `nullable` keyword. -/
def skips (o n : Spec) : Bool := (positive o || weak o n) && (positive n || weak n o)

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

/-- What `diff_values` reports of the `oneOf` keyword that bears on `null`: one that
only one side writes is reported whole, and a `null` branch only one side writes is
a member that came or went (`Respelled::evidence`), unless both sides positively
accept `null`. `sure` is what the pairing of the members knows of each side
(`Side.acceptsNull`): that it accepts `null` for certain, which it can tell of more
schemas than `positive` does. -/
def oneOfReport (o n : Spec) (sure : Bool × Bool := (false, false)) :
    List (Pointer × Kind × Evidence) :=
  let gone (overlaps : Bool) := if positive o && positive n then [] else
    [((["oneOf", "0"] : Pointer), Kind.removed .nullOnly,
      ({ mayOverlap := overlaps, nullOnBothSides := skips o n || sure.2 } : Evidence))]
  let came (overlaps : Bool) := if positive o && positive n then [] else
    [((["oneOf", "0"] : Pointer), Kind.added .nullOnly,
      ({ mayOverlap := overlaps, nullOnBothSides := positive o || weak o n || sure.1 } : Evidence))]
  match o.oneOf, n.oneOf with
  | some _, none => [(["oneOf"], .removed .other, {})]
  | none, some _ => [(["oneOf"], .added .other, {})]
  | some (.open false), some _ => gone true
  | some .alone, some .missing => gone false
  | some _, some (.open false) => came true
  | some .missing, some .alone => came false
  | _, _ => []

/-! ## Soundness -/

/-- A side that positively admits `null` admits it whatever the other keywords
decide. -/
theorem positive_admits (s : Spec) (h : positive s = true) (u : Bool) : admits s u = true := by
  rcases s with ⟨nu, ao, oo, ht, rj⟩
  simp only [positive, Spec.rejecting, Bool.or_eq_true, Bool.and_eq_true] at h
  simp only [admits, Spec.known, Bool.or_eq_true]
  rcases h with (h | ⟨ha, hr⟩) | ⟨⟨hb, ha⟩, hr⟩
  · exact Or.inl (Or.inl h)
  · refine Or.inl (Or.inr ?_)
    simp at ha hr
    subst ha
    simp [hr]
  · refine Or.inl (Or.inr ?_)
    simp at hb hr
    subst hb
    simp [hr, ha]

/-- **The rule hides nothing.** When both sides positively accept `null`, both
accept it whatever the unmodelled keywords decide on either side: the record
that is dropped could only have said that `null` came or went. -/
theorem skip_sound (o n : Spec) (ho : positive o = true) (hn : positive n = true)
    (uo un : Bool) : admits o uo = true ∧ admits n un = true :=
  ⟨positive_admits o ho uo, positive_admits n hn un⟩

/-- **Otherwise the skip is reported.** When the keyword is skipped and a side
does not positively accept `null` (its witness is a `oneOf` branch only it writes,
or in a `oneOf` only it writes), that is a record of its own, and never
Non-breaking in either direction: such a pair is never silent on the `nullable`
keyword's word alone. -/
theorem weak_skip_is_reported (o n : Spec) (sure : Bool × Bool) (hs : skips o n = true)
    (hw : (positive o && positive n) = false) :
    ∃ c ∈ oneOfReport o n sure,
      requestSeverity c.1 c.2.1 c.2.2 = .review ∧ responseSeverity c.1 c.2.1 c.2.2 = .review := by
  have removed : requestSeverity ["oneOf"] (.removed .other) = .review ∧
      responseSeverity ["oneOf"] (.removed .other) = .review := by decide
  have added : requestSeverity ["oneOf"] (.added .other) = .review ∧
      responseSeverity ["oneOf"] (.added .other) = .review := by decide
  have gone : requestSeverity ["oneOf", "0"] (.removed .nullOnly)
        { mayOverlap := true, nullOnBothSides := true } = .review ∧
      responseSeverity ["oneOf", "0"] (.removed .nullOnly)
        { mayOverlap := true, nullOnBothSides := true } = .review := by
    decide
  have came : requestSeverity ["oneOf", "0"] (.added .nullOnly)
        { mayOverlap := true, nullOnBothSides := true } = .review ∧
      responseSeverity ["oneOf", "0"] (.added .nullOnly)
        { mayOverlap := true, nullOnBothSides := true } = .review := by
    decide
  have accepts : (positive o || weak o n) = true := by
    simp only [skips, Bool.and_eq_true] at hs; exact hs.1
  have hweak : weak o n = true ∨ weak n o = true := by
    simp only [skips, Bool.and_eq_true, Bool.or_eq_true] at hs
    simp only [Bool.and_eq_false_iff] at hw
    rcases hw with h | h
    · rcases hs.1 with h' | h'
      · rw [h] at h'; cases h'
      · exact Or.inl h'
    · rcases hs.2 with h' | h'
      · rw [h] at h'; cases h'
      · exact Or.inr h'
  rcases hweak with h | h <;> simp only [weak, Bool.and_eq_true, Bool.or_eq_true] at h <;>
    obtain ⟨⟨h, _⟩, _⟩ := h <;>
    simp only [oneOfReport, hw, hs, accepts, Bool.true_or] <;>
    rcases ho : o.oneOf with _ | (_ | (_ | _) | _) <;>
    rcases hn : n.oneOf with _ | (_ | (_ | _) | _) <;>
    simp_all

/-- The gate's reading of the two together: if `null` could be admitted on one
side and refused on the other, either the `nullable` keyword keeps its own row,
or the pair carries a `oneOf` record that is Review in both directions. -/
theorem null_change_reported (o n : Spec) (sure : Bool × Bool) (uo un : Bool)
    (h : admits o uo ≠ admits n un) :
    report o n = nullableReport o.nullable n.nullable ∨
    ∃ c ∈ oneOfReport o n sure,
      requestSeverity c.1 c.2.1 c.2.2 = .review ∧ responseSeverity c.1 c.2.1 c.2.2 = .review := by
  cases hs : skips o n with
  | false => exact Or.inl (by simp [report, hs])
  | true =>
    cases hp : (positive o && positive n) with
    | false => exact Or.inr (weak_skip_is_reported o n sure hs hp)
    | true =>
      simp only [Bool.and_eq_true] at hp
      obtain ⟨ho, hn⟩ := skip_sound o n hp.1 hp.2 uo un
      exact absurd (ho.trans hn.symm) h

/-- When nothing is skipped the report is the keyword's own row, unchanged. -/
theorem report_unskipped (o n : Spec) (h : skips o n = false) :
    report o n = nullableReport o.nullable n.nullable := by
  simp [report, h]

/-! ## The migration (#266) -/

/-- OpenAPI 3.0 `{"nullable": true, "allOf": [X]}`. -/
def wrapper30 : Spec := ⟨some true, none, none, false, true⟩

/-- OpenAPI 3.1 `{"anyOf": [X, {"type": "null"}]}`. -/
def wrapper31 : Spec := ⟨none, some true, none, false, false⟩

/-- OpenAPI 3.1 `{"oneOf": [X, {"type": "null"}]}`. -/
def wrapper31OneOf : Spec := ⟨none, none, some (.open false), false, false⟩

/-- The same where `X` is known to refuse `null`. -/
def wrapper31Alone : Spec := ⟨none, none, some .alone, false, false⟩

/-- The 3.0 → 3.1 migration reports no `nullable` change. -/
theorem migration_silent : report wrapper30 wrapper31 = [] := by decide

/-- Nor does the way back. -/
theorem migration_back_silent : report wrapper31 wrapper30 = [] := by decide

/-- The `oneOf` spelling of the migration reports no `nullable` change either,
and the `oneOf` keyword is reported whole for review. -/
theorem oneOf_migration_review :
    report wrapper30 wrapper31OneOf = [] ∧
    oneOfReport wrapper30 wrapper31OneOf = [(["oneOf"], .added .other, {})] ∧
    requestSeverity ["oneOf"] (.added .other) = .review := by decide

/-- Where no other branch admits `null` it is as certain as `anyOf`. -/
theorem alone_is_positive : positive wrapper31Alone = true ∧ positive wrapper31OneOf = false := by
  decide

/-- 2.7.0 reported the migration as `nullable: true` removed, which the request
table rates Breaking. -/
theorem migration_was_breaking :
    nullableReport wrapper30.nullable wrapper31.nullable = [(["nullable"], .removed .tru)] ∧
    requestSeverity ["nullable"] (.removed .tru) = .breaking := by decide

/-- Dropping `nullable: true` with no `null` branch on the new side is still
reported, and still Breaking for a request. -/
theorem dropped_nullable_still_breaking (n : Spec) (hn : n.nullable = none)
    (ha : n.anyOf ≠ some true) (hn1 : n.oneOf = none ∨ n.oneOf = some .missing) (o : Spec)
    (ho : o.nullable = some true) :
    report o n = [(["nullable"], .removed .tru)] := by
  rcases n with ⟨nu, ao, oo, ht, rj⟩
  simp only at hn ha hn1
  subst hn
  have hp : positive ⟨none, ao, oo, ht, rj⟩ = false := by
    rcases hn1 with h | h <;> subst h <;> cases ao with
    | none => simp [positive]
    | some b => cases b <;> simp_all [positive]
  have hw : weak ⟨none, ao, oo, ht, rj⟩ o = false := by
    rcases hn1 with h | h <;> subst h <;> simp [weak]
  simp [report, skips, hp, hw, nullableReport, ho]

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
  ⟨⟨some true, none, none, true, false⟩, ⟨none, some true, none, true, false⟩, false, by decide⟩

/-- The rule as it stands does not fire on that pair, so the removal is
reported. -/
theorem firstRule_counterexample_reported :
    report ⟨some true, none, none, true, false⟩ ⟨none, some true, none, true, false⟩ =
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
    o.anyOf ≠ n.anyOf ∨ o.oneOf ≠ n.oneOf ∨ o.hasType ≠ n.hasType ∨
      o.otherRejecting ≠ n.otherRejecting := by
  rcases o with ⟨onu, oao, ooo, oht, orj⟩
  rcases n with ⟨nnu, nao, noo, nht, nrj⟩
  apply Classical.byContradiction
  intro hc
  simp only [not_or, Decidable.not_not] at hc
  obtain ⟨h1, h2, h3, h4⟩ := hc
  subst h1 h2 h3 h4
  apply hd
  simp only [skips, positive, weak, Spec.rejecting, Bool.and_eq_true, Bool.or_eq_true] at hs
  simp only [admitsStrict]
  cases oht <;> cases orj <;> cases ooo <;> cases oao with
  | none => simp_all
  | some b => cases b <;> simp_all

end Vimanam.NullBranch
