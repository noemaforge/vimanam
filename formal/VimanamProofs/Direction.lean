/-
# Direction theorems for the `diff` severity rule table

The guarantees of the table encoded in `Severity.lean`, stated against
`effect`: a specification, written from JSON Schema semantics rather than from
the table, of whether a schema change narrows or widens the set of instances
the schema admits. This file reads no Rust of its own (it has no entry in
`formal/models.toml`); when the Rust table changes, `Severity.lean` is re-read
and these proofs either still build or name the guarantee that broke.

## What `effect` gives a direction

Only these, so every direction theorem below is about these changes alone:
a `required` member added or removed, an `enum` member added or removed, a
whole `enum` keyword added or removed, a whole `const` keyword added or removed,
a boolean `nullable` or `additionalProperties` whose effective value changes
(absent means `false` and `true` respectively), a `type` whose set of types grew
or shrank (#282), a member of `anyOf`/`oneOf`/`allOf` added or removed (#283),
and — through `boolSchemaEffect` — an assertion class that becomes or leaves
`never` (#167). A member's direction is that of the composition it is in; for a
`oneOf` it is only right when no other member overlaps it, and `Alignment.lean`
covers the rest.
`const` **changed** has no direction: it is a removal plus an addition, so the
request table's Breaking verdict there is a convention the theorems leave
alone.

Every other change has no direction here. The tables rate a `type` keyword
written or dropped and property additions/removals by convention (a `patternProperties` entry
counts as a property), and everything else falls through to Review
(`Location::Other`, the tables' `_ => Review`), even where JSON Schema would
call it a narrowing or a widening. For example: `maxLength`, `minLength`,
`minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf`,
`pattern`, `format`, `minItems`, `maxItems`, `uniqueItems`,
`minProperties`, `maxProperties`, `readOnly`, `writeOnly`, `prefixItems`,
`contains`, `propertyNames`, `dependentRequired`, `if`/`then`/`else`,
`unevaluatedProperties`/`unevaluatedItems`, `additionalProperties` between a
boolean and a schema, `items` shape, a whole `allOf`/`oneOf`/`anyOf` keyword,
`const` changed, and `default`. The parser normalises a 3.1 `type` array
before the table sees it: `type: ["string"]` folds to `"string"` and produces
no fact, while adding `"null"` folds to `nullable: true`, which the `nullable`
rows (and `effect`) rate Non-breaking for a request and Breaking for a
response. A theorem's "every change that narrows" means every change `effect`
calls a narrowing.
-/
import VimanamProofs.Severity

namespace Vimanam.Severity
/-! ## The specification: which way a change moves the admitted instances -/

/-- A schema change narrows (admits fewer instances) or widens (admits more). -/
inductive Dir
  | narrows
  | widens
  deriving DecidableEq, Repr

/-- The other direction. -/
def Dir.flip : Dir → Dir
  | .narrows => .widens
  | .widens => .narrows

/-- A boolean keyword's value before the change; an absent keyword has its
default `dflt`. `none` when a side is not a boolean. -/
def flagBefore (dflt : Bool) : Kind → Option Bool
  | .added _ => some dflt
  | .removed v => v.bool?
  | .changed v _ => v.bool?
  | .retyped _ _ | .rebounded _ _ => none

/-- A boolean keyword's value after the change (see `flagBefore`). -/
def flagAfter (dflt : Bool) : Kind → Option Bool
  | .added v => v.bool?
  | .removed _ => some dflt
  | .changed _ v => v.bool?
  | .retyped _ _ | .rebounded _ _ => none

/-- The direction of a change to a boolean keyword whose `true` admits more
(`nullable`, `additionalProperties`): `none` when either side is not a
boolean or the effective value did not change. -/
def flagDir (dflt : Bool) (k : Kind) : Option Dir :=
  match flagBefore dflt k, flagAfter dflt k with
  | some a, some b => if a = b then none else if b then some .widens else some .narrows
  | _, _ => none

/-- The change leaves the keyword's effective value as it was: a no-op. -/
def flagNoop (dflt : Bool) (k : Kind) : Bool :=
  match flagBefore dflt k, flagAfter dflt k with
  | some a, some b => a == b
  | _, _ => false

/-- The JSON Schema meaning of a change at a location, independent of the
table. `required` members restrict, `enum` members allow values, a whole `enum`
keyword restricts (an absent `enum` admits every value), a whole `const`
keyword restricts (an absent `const` admits every value), `nullable` defaults
to `false` (OpenAPI 3.0) and `additionalProperties` to `true` (JSON Schema).
A `type` that names more types admits more, one that names other types neither.
One more member of a union admits more; one more member of an `allOf` admits
less, unless it accepts everything. A `type` keyword written or dropped,
properties and every other location have no direction here. -/
def effect : Loc → Kind → Option Dir
  | .requiredElement, .added _ => some .narrows
  | .requiredElement, .removed _ => some .widens
  | .enumElement, .added _ => some .widens
  | .enumElement, .removed _ => some .narrows
  | .enum, .added _ => some .narrows
  | .enum, .removed _ => some .widens
  | .constValue, .added _ => some .narrows
  | .constValue, .removed _ => some .widens
  | .type, .retyped true false => some .widens
  | .type, .retyped false true => some .narrows
  | .bound, .rebounded true false => some .widens
  | .bound, .rebounded false true => some .narrows
  | .alternative, .added _ => some .widens
  | .alternative, .removed _ => some .narrows
  | .conjunct, .added v => if v.assertion = .any then none else some .narrows
  | .conjunct, .removed v => if v.assertion = .any then none else some .widens
  | .nullable, k => flagDir false k
  | .additionalProperties, k => flagDir true k
  | _, _ => none

/-- The JSON Schema direction of an assertion-class change (#167), at a schema
position: a value that accepts nothing and stops is a widening, one that starts
accepting nothing is a narrowing, and a pair with neither side `never` has no
class direction at all — the keyword rows decide it, because it has keywords to
compare. -/
def boolSchemaEffect (p : Pointer) (was now : Assertion) : Option Dir :=
  if !schemaPosition p then none
  else if now = .never && was ≠ .never then some .narrows
  else if was = .never && now ≠ .never then some .widens
  else none

/-- A change the JSON Schema semantics say does nothing: a boolean keyword
written or dropped at the value it already had by default, a `type` that spells
one set of types another way, or an `allOf` member that accepts everything. -/
def noop : Loc → Kind → Bool
  | .type, .retyped false false => true
  | .conjunct, .added v | .conjunct, .removed v => v.assertion == .any
  | .nullable, k => flagNoop false k
  | .additionalProperties, k => flagNoop true k
  | _, _ => false

/-! ## Finite enumerations for the proofs -/

def allVals : List Val := [.tru, .fls, .null, .anySchema, .neverSchema, .nullOnly, .nullToo, .other]

def allKinds : List Kind :=
  allVals.map .added ++ allVals.map .removed ++
    (allVals.flatMap fun a => allVals.map (.changed a)) ++
    [.retyped true true, .retyped true false, .retyped false true, .retyped false false,
     .rebounded true true, .rebounded true false, .rebounded false true, .rebounded false false]

def allLocs : List Loc :=
  [.type, .requiredElement, .enumElement, .enum, .property,
   .additionalProperties, .nullable, .constValue, .alternative, .conjunct, .bound,
   .other]

theorem mem_allKinds (k : Kind) : k ∈ allKinds := by
  cases k with
  | added v => cases v <;> decide
  | removed v => cases v <;> decide
  | changed a b => cases a <;> cases b <;> decide
  | retyped a b => cases a <;> cases b <;> decide
  | rebounded a b => cases a <;> cases b <;> decide

theorem mem_allLocs (l : Loc) : l ∈ allLocs := by
  cases l <;> decide

/-- A property of every location and change kind follows from checking the
finite table. -/
theorem forall_of_check {P : Loc → Kind → Prop} [∀ l k, Decidable (P l k)]
    (h : allLocs.all (fun l => allKinds.all (fun k => decide (P l k))) = true) :
    ∀ l k, P l k := by
  intro l k
  have hl := List.all_eq_true.mp h l (mem_allLocs l)
  have hk := List.all_eq_true.mp hl k (mem_allKinds k)
  exact of_decide_eq_true hk

/-! ## The assertion-class rows (#167)

The class layer is a function of three finite things — whether the pointer is a
schema position, whether it is `additionalProperties`, and the change — so every
statement about it below is checked cell by cell, as the keyword tables are. -/

def allBools : List Bool := [true, false]

theorem mem_allBools (b : Bool) : b ∈ allBools := by cases b <;> decide

/-- A property of every position guard, `additionalProperties` flag, location
and change kind follows from checking the finite class table. -/
theorem forall_of_check_at {P : Bool → Bool → Loc → Kind → Prop}
    [∀ pos ap l k, Decidable (P pos ap l k)]
    (h : allBools.all (fun pos => allBools.all (fun ap =>
      allLocs.all (fun l => allKinds.all (fun k => decide (P pos ap l k))))) = true) :
    ∀ pos ap l k, P pos ap l k := by
  intro pos ap l k
  have h1 := List.all_eq_true.mp h pos (mem_allBools pos)
  have h2 := List.all_eq_true.mp h1 ap (mem_allBools ap)
  have h3 := List.all_eq_true.mp h2 l (mem_allLocs l)
  exact of_decide_eq_true (List.all_eq_true.mp h3 k (mem_allKinds k))

/-- The class rows never rate a change `effect` calls a narrowing as Non-breaking
or Review in the request column: `became never` is the only request class row,
and it is Breaking. -/
theorem classRequest_narrows :
    ∀ pos ap l k, ap = decide (l = Loc.additionalProperties) → k.Wf →
      effect l k = some .narrows →
      classRequest pos ap k ≠ some .nonBreaking ∧ classRequest pos ap k ≠ some .review :=
  forall_of_check_at (P := fun pos ap l k => ap = decide (l = Loc.additionalProperties) →
    k.Wf → effect l k = some .narrows →
      classRequest pos ap k ≠ some .nonBreaking ∧ classRequest pos ap k ≠ some .review)
    (by decide)

/-- The class rows never rate a widening Breaking in the request column. -/
theorem classRequest_widens :
    ∀ pos ap l k, ap = decide (l = Loc.additionalProperties) → effect l k = some .widens →
      classRequest pos ap k ≠ some .breaking :=
  forall_of_check_at (P := fun pos ap l k => ap = decide (l = Loc.additionalProperties) →
    effect l k = some .widens → classRequest pos ap k ≠ some .breaking) (by decide)

/-- The class rows never rate a widening Non-breaking in the response column. -/
theorem classResponse_widens :
    ∀ pos ap l k, ap = decide (l = Loc.additionalProperties) → effect l k = some .widens →
      classResponse pos ap k ≠ some .nonBreaking :=
  forall_of_check_at (P := fun pos ap l k => ap = decide (l = Loc.additionalProperties) →
    effect l k = some .widens → classResponse pos ap k ≠ some .nonBreaking) (by decide)

/-- The class rows never rate a narrowing Breaking in the response column. -/
theorem classResponse_narrows :
    ∀ pos ap l k, ap = decide (l = Loc.additionalProperties) → effect l k = some .narrows →
      classResponse pos ap k ≠ some .breaking :=
  forall_of_check_at (P := fun pos ap l k => ap = decide (l = Loc.additionalProperties) →
    effect l k = some .narrows → classResponse pos ap k ≠ some .breaking) (by decide)

/-- A request class Review is the `additionalProperties` carve-out: a widening
there (`left never`), or a change with no direction at all. -/
theorem classRequest_review :
    ∀ pos ap l k, ap = decide (l = Loc.additionalProperties) → classRequest pos ap k = some .review →
      effect l k = none ∨ (ap = true ∧ effect l k = some .widens) :=
  forall_of_check_at (P := fun pos ap l k => ap = decide (l = Loc.additionalProperties) →
    classRequest pos ap k = some .review →
      effect l k = none ∨ (ap = true ∧ effect l k = some .widens)) (by decide)

/-- A response class Review is a change with no direction, a widening, or the
`additionalProperties` carve-out. `l` is a schema position's location, so it is
one of the five a schema can have (`locate_of_schemaPosition`). -/
theorem classResponse_review :
    ∀ pos ap l k, ap = decide (l = Loc.additionalProperties) →
      (l = .other ∨ l = .property ∨ l = Loc.additionalProperties ∨
        l = .alternative ∨ l = .conjunct) →
      classResponse pos ap k = some .review →
      effect l k = none ∨ effect l k = some .widens ∨ ap = true :=
  forall_of_check_at (P := fun pos ap l k => ap = decide (l = Loc.additionalProperties) →
    (l = .other ∨ l = .property ∨ l = Loc.additionalProperties ∨
        l = .alternative ∨ l = .conjunct) →
    classResponse pos ap k = some .review →
      effect l k = none ∨ effect l k = some .widens ∨ ap = true) (by decide)

/-- Swapping old and new turns the one request class row that is Breaking
(`became never`) into the one that is Non-breaking (`left never`), away from
`additionalProperties`, where `left never` is the carve-out's Review. -/
theorem classRequest_swap :
    ∀ pos ap l k, ap = decide (l = Loc.additionalProperties) → ap = false →
      classRequest pos ap k = some .breaking → classRequest pos ap k.swap = some .nonBreaking :=
  forall_of_check_at (P := fun pos ap l k => ap = decide (l = Loc.additionalProperties) →
    ap = false → classRequest pos ap k = some .breaking →
      classRequest pos ap k.swap = some .nonBreaking) (by decide)

/-- A record no class row rates stays unrated when old and new are swapped:
the shape that makes it a class pair is symmetric. -/
theorem classAt_none_swap :
    ∀ pos ap (_ : Loc) k, classAt pos ap k = none → classAt pos ap k.swap = none :=
  forall_of_check_at (P := fun pos ap _ k => classAt pos ap k = none →
    classAt pos ap k.swap = none) (by decide)

/-- The class rows never rate a change Breaking in the response column: the
#169 rule at the assertion-class layer. -/
theorem classResponse_ne_breaking :
    ∀ pos ap (_ : Loc) k, classResponse pos ap k ≠ some .breaking :=
  forall_of_check_at (P := fun pos ap _ k => classResponse pos ap k ≠ some .breaking)
    (by decide)

/-- A no-op is rated by no class row: writing or dropping a boolean keyword at
its default changes no assertion class. -/
theorem classAt_noop :
    ∀ pos ap l k, ap = decide (l = Loc.additionalProperties) → noop l k = true →
      classRequest pos ap k ≠ some .breaking ∧ classRequest pos ap k ≠ some .review ∧
        classResponse pos ap k ≠ some .breaking ∧ classResponse pos ap k ≠ some .review :=
  forall_of_check_at (P := fun pos ap l k => ap = decide (l = Loc.additionalProperties) →
    noop l k = true →
      classRequest pos ap k ≠ some .breaking ∧ classRequest pos ap k ≠ some .review ∧
        classResponse pos ap k ≠ some .breaking ∧ classResponse pos ap k ≠ some .review)
    (by decide)

/-! ## The pointer grammar -/

theorem locateGo_append (n : Node) (loc : Loc) (pre : Pointer) (s : String) :
    locateGo n loc (pre ++ [s]) = (walk n pre).locate s := by
  induction pre generalizing n loc with
  | nil => rfl
  | cons t ts ih => exact ih _ _

theorem underNotGo_append (n : Node) (pre rest : Pointer) :
    underNotGo n (pre ++ rest) = (underNotGo n pre || underNotGo (walk n pre) rest) := by
  induction pre generalizing n with
  | nil => simp [underNotGo, walk]
  | cons t ts ih => simp [underNotGo, walk, ih, Bool.or_assoc]

theorem walk_append (n : Node) (pre rest : Pointer) :
    walk n (pre ++ rest) = walk (walk n pre) rest := by
  induction pre generalizing n with
  | nil => rfl
  | cons t ts ih => exact ih _

theorem locate_nil : locate [] = .other := rfl

theorem locateGo_append_general (n : Node) (loc : Loc) (pre q : Pointer) :
    locateGo n loc (pre ++ q) = locateGo (walk n pre) (locateGo n loc pre) q := by
  induction pre generalizing n loc with
  | nil => rfl
  | cons t ts ih => exact ih _ _

/-- Below a schema position, `locate` of a non-empty pointer does not depend
on the prefix that reached it. -/
theorem locate_append_schema (pre p : Pointer) (h : walk .schema pre = .schema) (hp : p ≠ []) :
    locate (pre ++ p) = locate p := by
  cases p with
  | nil => exact absurd rfl hp
  | cons s ss =>
    unfold locate
    rw [locateGo_append_general, h]
    rfl


/-- `locate` and `under_not` walk the schema grammar, so a *property* whose
name is a keyword (`type`, `enum`, `not`, `required`, ...) is classified as a
property, not as that keyword: the misclassification the #45 review found. -/
theorem property_named_like_a_keyword (pre : Pointer) (name : String)
    (h : walk .schema pre = .schema) :
    locate (pre ++ ["properties", name]) = .property ∧
    underNot (pre ++ ["properties", name]) = underNot pre := by
  constructor
  · have := locateGo_append .schema .other (pre ++ ["properties"]) name
    simp only [List.append_assoc, List.cons_append, List.nil_append] at this
    rw [locate, this, walk_append, h]
    rfl
  · rw [underNot, underNotGo_append, h, underNot]
    simp [underNotGo, Node.child]

/-- `under_not` is true for a `not` keyword in schema position and everything
beneath it. -/
theorem underNot_of_not (pre rest : Pointer) (h : walk .schema pre = .schema) :
    underNot (pre ++ "not" :: rest) = true := by
  rw [underNot, underNotGo_append, h]
  simp [underNotGo]

/-! ## Schema positions (#167) -/

/-- A schema position reaches a schema. -/
theorem walk_of_schemaPosGo (n : Node) (p : Pointer) (h : schemaPosGo n p = true) :
    walk n p = .schema := by
  induction p generalizing n with
  | nil =>
    have h1 : (n == .schema) = true := h
    have hn : n = .schema := by simpa using h1
    simp [walk, hn]
  | cons s ss ih =>
    cases n with
    | schemaList e =>
      have h1 : (isIndex s && schemaPosGo .schema ss) = true := h
      simp only [Bool.and_eq_true] at h1
      exact ih .schema h1.2
    | schema => exact ih (Node.child .schema s) h
    | propertyMap => exact ih (Node.child .propertyMap s) h
    | set e => exact ih (Node.child (.set e) s) h
    | opaq => exact ih (Node.child .opaq s) h

/-- The nodes the grammar reaches from a schema: a list of schemas is one of the
three `Node.child` makes. -/
def Node.Real : Node → Prop
  | .schemaList e => e = .other ∨ e = .alternative ∨ e = .conjunct
  | _ => True

theorem real_child (n : Node) (s : String) : (n.child s).Real := by
  cases n with
  | schema =>
    simp only [Node.child]
    split <;> simp [Node.Real]
  | propertyMap | schemaList _ | set _ | opaq => simp [Node.child, Node.Real]

/-- One step: a keyword whose value the walk treats as a schema is located as
`other`, `property`, `additionalProperties`, `alternative` or `conjunct` —
never as a keyword location such as `nullable`, which holds a value. -/
theorem locate_of_child_schema (n : Node) (s : String) (hr : n.Real)
    (h : n.child s = .schema) :
    n.locate s = .other ∨ n.locate s = .property ∨ n.locate s = .additionalProperties ∨
      n.locate s = .alternative ∨ n.locate s = .conjunct := by
  cases n with
  | schema =>
    simp only [Node.child, Node.locate] at h ⊢
    split at h <;> simp_all
  | propertyMap => simp [Node.locate]
  | schemaList e =>
    rcases hr with h | h | h <;> simp only [Node.locate, h] <;> split <;> simp
  | set e => simp [Node.child] at h
  | opaq => simp [Node.child] at h

theorem child_of_schemaPosGo_singleton (n : Node) (s : String)
    (h : schemaPosGo n [s] = true) : n.child s = .schema := by
  cases n with
  | schema =>
    have h1 : (Node.child .schema s == .schema) = true := h
    simpa using h1
  | propertyMap => rfl
  | schemaList e => rfl
  | set e =>
    have h1 : (Node.child (.set e) s == .schema) = true := h
    rw [show Node.child (.set e) s = (Node.opaq : Node) from rfl] at h1
    exact absurd h1 (by simp)
  | opaq =>
    have h1 : (Node.child .opaq s == .schema) = true := h
    rw [show Node.child .opaq s = (Node.opaq : Node) from rfl] at h1
    exact absurd h1 (by simp)

theorem locateGo_of_schemaPosGo (n : Node) (loc : Loc) (p : Pointer) (hp : p ≠ [])
    (hr : n.Real) (h : schemaPosGo n p = true) :
    locateGo n loc p = .other ∨ locateGo n loc p = .property ∨
      locateGo n loc p = .additionalProperties ∨ locateGo n loc p = .alternative ∨
      locateGo n loc p = .conjunct := by
  induction p generalizing n loc with
  | nil => exact absurd rfl hp
  | cons s ss ih =>
    cases ss with
    | nil =>
      have hc : n.child s = .schema := child_of_schemaPosGo_singleton n s h
      simpa [locateGo] using locate_of_child_schema n s hr hc
    | cons t ts =>
      have h' : schemaPosGo (n.child s) (t :: ts) = true := by
        cases n with
        | schemaList e =>
          have h1 : (isIndex s && schemaPosGo .schema (t :: ts)) = true := h
          simp only [Bool.and_eq_true] at h1
          exact h1.2
        | schema => exact h
        | propertyMap => exact h
        | set e => exact h
        | opaq => exact h
      exact ih (n.child s) (n.locate s) (by simp) (real_child n s) h'

/-- The location of a schema position is `other`, `property`,
`additionalProperties`, or a member of a composition: the class rows only need
to tell `additionalProperties` from the rest, and no schema position can be a
value position such as `nullable`. -/
theorem locate_of_schemaPosition (p : Pointer) (h : schemaPosition p = true) :
    locate p = .other ∨ locate p = .property ∨ locate p = .additionalProperties ∨
      locate p = .alternative ∨ locate p = .conjunct := by
  cases p with
  | nil => exact Or.inl rfl
  | cons s ss => exact locateGo_of_schemaPosGo .schema .other (s :: ss) (by simp) trivial h

theorem schemaPosGo_append (n : Node) (pre p : Pointer) (h : schemaPosGo n pre = true) :
    schemaPosGo n (pre ++ p) = schemaPosGo (walk n pre) p := by
  induction pre generalizing n with
  | nil =>
    have h1 : (n == .schema) = true := h
    have hn : n = .schema := by simpa using h1
    subst hn
    rfl
  | cons s ss ih =>
    cases n with
    | schemaList e =>
      have h1 : (isIndex s && schemaPosGo .schema ss) = true := h
      simp only [Bool.and_eq_true] at h1
      obtain ⟨hi, hs⟩ := h1
      have hL : schemaPosGo (.schemaList e) (s :: (ss ++ p)) =
          (isIndex s && schemaPosGo .schema (ss ++ p)) := rfl
      have hR : walk (.schemaList e) (s :: ss) = walk .schema ss := rfl
      rw [List.cons_append, hL, hR, hi, Bool.true_and]
      exact ih .schema hs
    | schema => exact ih (Node.child .schema s) h
    | propertyMap => exact ih (Node.child .propertyMap s) h
    | set e => exact ih (Node.child (.set e) s) h
    | opaq => exact ih (Node.child .opaq s) h

/-- A schema position under a schema position: the index rule is decided by the
suffix alone, so a `$ref`'s target's pointers are schema positions exactly when
they are relative to the target. -/
theorem schemaPosition_append (pre p : Pointer) (h : schemaPosition pre = true) :
    schemaPosition (pre ++ p) = schemaPosition p := by
  unfold schemaPosition at *
  rw [schemaPosGo_append .schema pre p h, walk_of_schemaPosGo .schema pre h]

/-- The class rows are a function of the pointer's position, so a record at a
pointer target's `p` is rated exactly as the same change inlined at
`pre ++ p`. -/
theorem classVerdicts_append (pre p : Pointer) (k : Kind) (hs : schemaPosition pre = true)
    (h : walk .schema pre = .schema) (hp : p ≠ []) :
    classVerdicts (pre ++ p) k = classVerdicts p k := by
  unfold classVerdicts
  rw [schemaPosition_append pre p hs, locate_append_schema pre p h hp]

theorem classRequest_append (pre p : Pointer) (k : Kind) (hs : schemaPosition pre = true)
    (h : walk .schema pre = .schema) (hp : p ≠ []) :
    classRequest (schemaPosition (pre ++ p)) (decide (locate p = .additionalProperties)) k
      = classRequest (schemaPosition p) (decide (locate p = .additionalProperties)) k := by
  have h1 := classVerdicts_append pre p k hs h hp
  simp only [classVerdicts] at h1
  rw [locate_append_schema pre p h hp] at h1
  simp only [classRequest, h1]

theorem classResponse_append (pre p : Pointer) (k : Kind) (hs : schemaPosition pre = true)
    (h : walk .schema pre = .schema) (hp : p ≠ []) :
    classResponse (schemaPosition (pre ++ p)) (decide (locate p = .additionalProperties)) k
      = classResponse (schemaPosition p) (decide (locate p = .additionalProperties)) k := by
  have h1 := classVerdicts_append pre p k hs h hp
  simp only [classVerdicts] at h1
  rw [locate_append_schema pre p h hp] at h1
  simp only [classResponse, h1]

/-! ## Anything under `not` is Review -/

/-- Both `request_schema_severity` and `response_schema_severity` rate every
change at or beneath a `not` keyword as Review: `not` reverses every
direction, so the tables do not guess. -/
theorem not_is_review (pre rest : Pointer) (k : Kind) (h : walk .schema pre = .schema) :
    requestSeverity (pre ++ "not" :: rest) k = .review ∧
    responseSeverity (pre ++ "not" :: rest) k = .review := by
  have hn := underNot_of_not pre rest h
  have hne : pre ++ "not" :: rest ≠ [] := by simp
  refine ⟨by simp [requestSeverity_plain, requestRow, hn], ?_⟩
  have hb : bodyDropped (pre ++ "not" :: rest) k = false := by
    unfold bodyDropped; split <;> simp_all
  simp [responseSeverity_plain, responseRow, hn, hb]

/-! ## Direction: requests are contravariant, responses covariant -/

theorem requestRule_narrows :
    ∀ l k, k.Wf → effect l k = some .narrows → requestRule l k = .breaking :=
  forall_of_check (P := fun l k => k.Wf → effect l k = some .narrows → requestRule l k = .breaking)
    (by decide)

theorem requestRule_widens :
    ∀ l k, k.Wf → effect l k = some .widens → requestRule l k ≠ .breaking :=
  forall_of_check (P := fun l k => k.Wf → effect l k = some .widens → requestRule l k ≠ .breaking)
    (by decide)

theorem responseRule_widens :
    ∀ l k, k.Wf → effect l k = some .widens → responseRule l k ≠ .nonBreaking :=
  forall_of_check
    (P := fun l k => k.Wf → effect l k = some .widens → responseRule l k ≠ .nonBreaking)
    (by decide)

theorem responseRule_narrows :
    ∀ l k, k.Wf → effect l k = some .narrows → responseRule l k ≠ .breaking :=
  forall_of_check
    (P := fun l k => k.Wf → effect l k = some .narrows → responseRule l k ≠ .breaking)
    (by decide)

/-- The root rule of `response_schema_severity` only fires at the root, where
`locate` finds no keyword. -/
theorem effect_of_bodyDropped (p : Pointer) (k : Kind) (h : bodyDropped p k = true) :
    effect (locate p) k = none := by
  unfold bodyDropped at h
  split at h
  · rfl
  · cases h

/-- Requests are contravariant: `request_schema_severity` (and so `severity`
on `RequestSchemaChanged` and `ParameterSchemaChanged`) rates every change
`effect` calls a narrowing of what a client may send as Breaking, unless it is
under `not`. Narrowings `effect` gives no direction (`maxLength`, `minimum`,
`pattern`, ...; see the header) are Review. -/
theorem request_narrowing_breaking (p : Pointer) (k : Kind) (hk : k.Wf)
    (hn : underNot p = false) (he : effect (locate p) k = some .narrows) :
    requestSeverity p k = .breaking := by
  have hc := classRequest_narrows (schemaPosition p)
    (decide (locate p = .additionalProperties)) (locate p) k rfl hk he
  simp only [requestSeverity_plain, requestRow, hn]
  cases hcl : classRequest (schemaPosition p) (decide (locate p = .additionalProperties)) k with
  | none => simp [requestRule_narrows _ _ hk he]
  | some s =>
    rw [hcl] at hc
    obtain ⟨h1, h2⟩ := hc
    cases s <;> simp_all

/-- `request_schema_severity` never rates a change `effect` calls a widening of
what a client may send as Breaking. -/
theorem request_widening_not_breaking (p : Pointer) (k : Kind) (hk : k.Wf)
    (he : effect (locate p) k = some .widens) :
    requestSeverity p k ≠ .breaking := by
  have hc := classRequest_widens (schemaPosition p)
    (decide (locate p = .additionalProperties)) (locate p) k rfl he
  simp only [requestSeverity_plain, requestRow]
  split
  · simp
  · cases hcl : classRequest (schemaPosition p)
        (decide (locate p = .additionalProperties)) k with
    | none => simp [requestRule_widens _ _ hk he]
    | some s => rw [hcl] at hc; simpa using hc

/-- Responses are covariant: `response_schema_severity` never rates a change
`effect` calls a widening of what a server may return as Non-breaking. It is
Breaking or Review, so such a widening is never silently accepted. -/
theorem response_widening_not_nonBreaking (p : Pointer) (k : Kind) (hk : k.Wf)
    (he : effect (locate p) k = some .widens) :
    responseSeverity p k ≠ .nonBreaking := by
  have hc := classResponse_widens (schemaPosition p)
    (decide (locate p = .additionalProperties)) (locate p) k rfl he
  simp only [responseSeverity_plain, responseRow]
  split
  · simp
  · split
    · simp
    · cases hcl : classResponse (schemaPosition p)
          (decide (locate p = .additionalProperties)) k with
      | none => simp [responseRule_widens _ _ hk he]
      | some s => rw [hcl] at hc; simpa using hc

/-- `response_schema_severity` never rates a change `effect` calls a narrowing
of what a server may return as Breaking (the #169 rule). -/
theorem response_narrowing_not_breaking (p : Pointer) (k : Kind) (hk : k.Wf)
    (he : effect (locate p) k = some .narrows) :
    responseSeverity p k ≠ .breaking := by
  have hc := classResponse_narrows (schemaPosition p)
    (decide (locate p = .additionalProperties)) (locate p) k rfl he
  simp only [responseSeverity_plain, responseRow]
  split
  · next hb => rw [effect_of_bodyDropped p k hb] at he; cases he
  · split
    · simp
    · cases hcl : classResponse (schemaPosition p)
          (decide (locate p = .additionalProperties)) k with
      | none => simp [responseRule_narrows _ _ hk he]
      | some s => rw [hcl] at hc; simpa using hc

/-! ## Swapping old and new -/

/-- Swapping old and new flips the direction of every change. -/
theorem effect_swap :
    ∀ l k, effect l k.swap = (effect l k).map Dir.flip :=
  forall_of_check (P := fun l k => effect l k.swap = (effect l k).map Dir.flip) (by decide)

theorem requestRule_swap :
    ∀ l k, k.Wf → (effect l k ≠ none ∨ l = .property) → l ≠ .additionalProperties →
      requestRule l k = .breaking → requestRule l k.swap = .nonBreaking :=
  forall_of_check
    (P := fun l k => k.Wf → (effect l k ≠ none ∨ l = .property) → l ≠ .additionalProperties →
      requestRule l k = .breaking → requestRule l k.swap = .nonBreaking)
    (by decide)

theorem responseRule_swap :
    ∀ l k, k.Wf → (effect l k ≠ none ∨ l = .property) →
      responseRule l k = .breaking → responseRule l k.swap = .nonBreaking :=
  forall_of_check
    (P := fun l k => k.Wf → (effect l k ≠ none ∨ l = .property) →
      responseRule l k = .breaking → responseRule l k.swap = .nonBreaking)
    (by decide)

/-- `request_schema_severity`: a Breaking request change with a direction (or
a property added or removed) becomes Non-breaking when old and new are
swapped. A `type` that names other types (Breaking both ways) has no direction,
and `additionalProperties` (relaxing it is Review, not Non-breaking) is the
exception. -/
theorem request_swap (p : Pointer) (k : Kind) (hk : k.Wf)
    (hd : effect (locate p) k ≠ none ∨ locate p = .property)
    (ha : locate p ≠ .additionalProperties)
    (hb : requestSeverity p k = .breaking) : requestSeverity p k.swap = .nonBreaking := by
  have hap : decide (locate p = Loc.additionalProperties) = false := by simp [ha]
  simp only [requestSeverity_plain, requestRow] at *
  split at hb
  · cases hb
  · next hn =>
    have hnf : underNot p = false := by simpa using hn
    cases hcl : classRequest (schemaPosition p)
        (decide (locate p = Loc.additionalProperties)) k with
    | none =>
      have hb' : requestRule (locate p) k = .breaking := by simpa [hcl] using hb
      have hcl' : classAt (schemaPosition p) (decide (locate p = Loc.additionalProperties)) k
          = none := by simpa [classRequest] using hcl
      have hnone : classAt (schemaPosition p) (decide (locate p = Loc.additionalProperties))
          k.swap = none := classAt_none_swap _ _ (locate p) _ hcl'
      have hn' : classRequest (schemaPosition p) (decide (locate p = Loc.additionalProperties))
          k.swap = none := by simpa [classRequest] using hnone
      simp [hnf, hn', requestRule_swap _ _ hk hd ha hb']
    | some s =>
      simp only [hcl, Option.getD_some] at hb
      subst hb
      have hc := classRequest_swap (schemaPosition p)
        (decide (locate p = Loc.additionalProperties)) (locate p) k rfl hap hcl
      simp [hnf, hc]

/-- `response_schema_severity`: a Breaking response change with a direction
(or a property removal) becomes Non-breaking when old and new are swapped. -/
theorem response_swap (p : Pointer) (k : Kind) (hk : k.Wf)
    (hd : effect (locate p) k ≠ none ∨ locate p = .property)
    (hb : responseSeverity p k = .breaking) (hr : p ≠ []) :
    responseSeverity p k.swap = .nonBreaking := by
  have hd0 : ∀ k', bodyDropped p k' = false := by
    intro k'; unfold bodyDropped; split <;> simp_all
  simp only [responseSeverity_plain, responseRow] at *
  simp only [hd0, Bool.false_eq_true, ↓reduceIte] at *
  split at hb
  · cases hb
  · next hn =>
    have hnf : underNot p = false := by simpa using hn
    cases hcl : classResponse (schemaPosition p)
        (decide (locate p = Loc.additionalProperties)) k with
    | none =>
      have hb' : responseRule (locate p) k = .breaking := by simpa [hcl] using hb
      have hcl' : classAt (schemaPosition p) (decide (locate p = Loc.additionalProperties)) k
          = none := by simpa [classResponse] using hcl
      have hnone : classAt (schemaPosition p) (decide (locate p = Loc.additionalProperties))
          k.swap = none := classAt_none_swap _ _ (locate p) _ hcl'
      have hn' : classResponse (schemaPosition p) (decide (locate p = Loc.additionalProperties))
          k.swap = none := by simpa [classResponse] using hnone
      simp [hnf, hn', responseRule_swap _ _ hk hd hb']
    | some s =>
      simp only [hcl, Option.getD_some] at hb
      subst hb
      exact absurd hcl (classResponse_ne_breaking _ _ (locate p) _)

/-! ## The whole `enum` keyword -/

/-- `request_schema_severity` and `response_schema_severity` on a whole `enum`
keyword appearing where there was none (#175): the schema now restricts its
values, Breaking for what a client sends, Non-breaking for what it receives. -/
theorem enum_keyword_added (p : Pointer) (v : Val) (hl : locate p = .enum)
    (hn : underNot p = false) :
    requestSeverity p (.added v) = .breaking ∧ responseSeverity p (.added v) = .nonBreaking := by
  have hr : bodyDropped p (.added v) = false := by unfold bodyDropped; split <;> simp_all
  simp [requestSeverity_plain, requestRow, responseSeverity_plain, responseRow, hn, hl, hr,
    requestRule, responseRule,
    setRows, requestKeyword, responseKeyword, classRequest, classResponse, classAt, classPair,
    Option.getD]

/-- The whole `enum` keyword disappearing (#175 review): the schema admits any
value. Non-breaking for what a client sends; Review, never Non-breaking, for
what it receives. -/
theorem enum_keyword_removed (p : Pointer) (v : Val) (hl : locate p = .enum)
    (hn : underNot p = false) :
    requestSeverity p (.removed v) = .nonBreaking ∧ responseSeverity p (.removed v) = .review := by
  have hr : bodyDropped p (.removed v) = false := by unfold bodyDropped; split <;> simp_all
  simp [requestSeverity_plain, requestRow, responseSeverity_plain, responseRow, hn, hl, hr,
    requestRule, responseRule,
    setRows, requestKeyword, responseKeyword, classRequest, classResponse, classAt, classPair,
    Option.getD]

/-! ## Every directed change gets a decisive verdict -/

theorem requestRule_review :
    ∀ l k, requestRule l k = .review →
      effect l k = none ∨ (l = .additionalProperties ∧ effect l k = some .widens) :=
  forall_of_check
    (P := fun l k => requestRule l k = .review →
      effect l k = none ∨ (l = .additionalProperties ∧ effect l k = some .widens))
    (by decide)

theorem responseRule_review :
    ∀ l k, responseRule l k = .review →
      effect l k = none ∨ effect l k = some .widens ∨ l = .additionalProperties :=
  forall_of_check
    (P := fun l k => responseRule l k = .review →
      effect l k = none ∨ effect l k = some .widens ∨ l = .additionalProperties)
    (by decide)

/-- `request_schema_severity` falls through to Review only under `not`, on a
change whose direction the semantics do not fix, or when
`additionalProperties` is relaxed: every other (location, change) pair with a
direction has a Breaking or Non-breaking verdict. -/
theorem request_review_only_when_undirected (p : Pointer) (k : Kind)
    (h : requestSeverity p k = .review) :
    underNot p = true ∨ effect (locate p) k = none ∨
      (locate p = .additionalProperties ∧ effect (locate p) k = some .widens) := by
  simp only [requestSeverity_plain, requestRow] at h
  split at h
  · next hn => exact Or.inl hn
  · next _ =>
    cases hcl : classRequest (schemaPosition p)
        (decide (locate p = Loc.additionalProperties)) k with
    | none =>
      have h' : requestRule (locate p) k = .review := by simpa [hcl] using h
      exact Or.inr (requestRule_review _ _ h')
    | some s =>
      simp only [hcl, Option.getD_some] at h
      subst h
      rcases classRequest_review (schemaPosition p)
        (decide (locate p = Loc.additionalProperties)) (locate p) k rfl hcl with
        h' | ⟨hap, hw⟩
      · exact Or.inr (Or.inl h')
      · exact Or.inr (Or.inr ⟨of_decide_eq_true hap, hw⟩)

/-- `response_schema_severity` falls through to Review only under `not`, on a
change with no direction, on a widening (deliberately left to a human), or on
`additionalProperties`, which the response table has no row for. -/
theorem response_review_only_when_undirected (p : Pointer) (k : Kind)
    (h : responseSeverity p k = .review) :
    underNot p = true ∨ effect (locate p) k = none ∨ effect (locate p) k = some .widens ∨
      locate p = .additionalProperties := by
  simp only [responseSeverity_plain, responseRow] at h
  split at h
  · cases h
  · split at h
    · next hn => exact Or.inl hn
    · next _ =>
      cases hcl : classResponse (schemaPosition p)
          (decide (locate p = Loc.additionalProperties)) k with
      | none =>
        have h' : responseRule (locate p) k = .review := by simpa [hcl] using h
        exact Or.inr (responseRule_review _ _ h')
      | some s =>
        simp only [hcl, Option.getD_some] at h
        subst h
        have hpos : schemaPosition p = true := by
          cases hsp : schemaPosition p
          · simp [classResponse, classAt, hsp] at hcl
          · rfl
        have hc := classResponse_review (schemaPosition p)
          (decide (locate p = Loc.additionalProperties)) (locate p) k rfl
          (locate_of_schemaPosition p hpos) hcl
        rcases hc with h' | h' | h'
        · exact Or.inr (Or.inl h')
        · exact Or.inr (Or.inr (Or.inl h'))
        · exact Or.inr (Or.inr (Or.inr (of_decide_eq_true h')))

/-! ## The assertion classes (#167)

The class rows rate the one change no keyword names: a schema-position value
that becomes or leaves `never`. The guarantees are stated against
`boolSchemaEffect`, which reads the class rather than the spelling, so `true`,
`false`, `{}` and `{"not": {}}` are covered by one statement each.

The record shape decides which rule applies, and that is part of what is
proved: a `changed` record is a class pair only when one side accepts nothing,
and a one-sided record only at `additionalProperties`. A pair with both sides
present and neither `never` is the keyword rows at every position, which is what
keeps `{"type": "string"}` → `{}` the `type` row (Breaking in requests) instead
of a class widening. -/

/-- Requests are contravariant at the class layer too: a schema position that
starts accepting nothing is Breaking, whatever the spelling was. -/
theorem request_boolSchema_narrowing_breaking (p : Pointer) (a b : Val)
    (hp : schemaPosition p = true) (hn : underNot p = false)
    (ha : a.assertion ≠ .never) (hb : b.assertion = .never)
    (he : boolSchemaEffect p a.assertion b.assertion = some .narrows) :
    requestSeverity p (.changed a b) = .breaking := by
  cases a <;> cases b <;>
    by_cases hn : underNot p <;> by_cases hap : locate p = Loc.additionalProperties <;>
      simp_all [requestSeverity_plain, requestRow, classRequest, classAt, classPair, boolClass,
        Val.assertion]

/-- No schema position that stops accepting nothing is Breaking for a request,
whatever it becomes. -/
theorem request_boolSchema_widening_not_breaking (p : Pointer) (a b : Val)
    (hp : schemaPosition p = true)
    (ha : a.assertion = .never) (hb : b.assertion ≠ .never)
    (he : boolSchemaEffect p a.assertion b.assertion = some .widens) :
    requestSeverity p (.changed a b) ≠ .breaking := by
  cases a <;> cases b <;>
    by_cases hn : underNot p <;> by_cases hap : locate p = Loc.additionalProperties <;>
      simp_all [requestSeverity_plain, requestRow, classRequest, classAt, classPair, boolClass,
        Val.assertion]

/-- A response schema position that starts accepting nothing is Review, never
Breaking: no narrowing is Breaking in the response column (#169). -/
theorem response_boolSchema_narrowing_not_breaking (p : Pointer) (a b : Val)
    (hp : schemaPosition p = true)
    (ha : a.assertion ≠ .never) (hb : b.assertion = .never)
    (he : boolSchemaEffect p a.assertion b.assertion = some .narrows) :
    responseSeverity p (.changed a b) ≠ .breaking := by
  cases a <;> cases b <;> by_cases hp0 : p = [] <;>
    by_cases hn : underNot p <;> by_cases hap : locate p = Loc.additionalProperties <;>
      simp_all [responseSeverity_plain, responseRow, classResponse, classAt, classPair,
        boolClass, Val.assertion,
        bodyDropped]

/-- A response schema position that stops accepting nothing is Review, never
Non-breaking: no widening is silently accepted in the response column. -/
theorem response_boolSchema_widening_not_nonBreaking (p : Pointer) (a b : Val)
    (hp : schemaPosition p = true)
    (ha : a.assertion = .never) (hb : b.assertion ≠ .never)
    (he : boolSchemaEffect p a.assertion b.assertion = some .widens) :
    responseSeverity p (.changed a b) ≠ .nonBreaking := by
  cases a <;> cases b <;> by_cases hp0 : p = [] <;>
    by_cases hn : underNot p <;> by_cases hap : locate p = Loc.additionalProperties <;>
      simp_all [responseSeverity_plain, responseRow, classResponse, classAt, classPair,
        boolClass, Val.assertion,
        bodyDropped]

/-- The record-shape rule, stated: a `changed` record with both sides present
and neither `never` is not a class pair, so the keyword rows decide it at every
position; a one-sided record is a class pair only at `additionalProperties`,
whose absent value *is* `any`. -/
theorem boolSchema_class_pair_is_the_only_rated_one (p : Pointer) (a b v : Val)
    (ha : a.assertion ≠ .never) (hb : b.assertion ≠ .never) :
    classVerdicts p (.changed a b) = none ∧
    (classVerdicts p (.added v) ≠ none →
      schemaPosition p = true ∧ locate p = .additionalProperties) ∧
    (schemaPosition p = true → locate p = .additionalProperties →
      classVerdicts p (.added v) ≠ none) ∧
    (classVerdicts p (.removed v) ≠ none →
      schemaPosition p = true ∧ locate p = .additionalProperties) ∧
    (schemaPosition p = true → locate p = .additionalProperties →
      classVerdicts p (.removed v) ≠ none) := by
  cases a <;> cases b <;> cases v <;>
    by_cases hp : schemaPosition p <;> by_cases hap : locate p = Loc.additionalProperties <;>
      simp_all [classVerdicts, classAt, classPair, boolClass, Val.assertion]

/-- The `additionalProperties` rows, which have been class-shaped since #184:
*became never* is Breaking in requests and Review in responses, *left never* is
Review in both columns (the carve-out), a one-sided record at *any* is
Non-breaking in both, and a one-sided record at a constraint is Review. -/
theorem additionalProperties_class_rows (p : Pointer) (v : Val)
    (hp : schemaPosition p = true) (hap : locate p = .additionalProperties)
    (hn : underNot p = false) (hv : v.assertion ≠ .never) :
    requestSeverity p (.changed v .neverSchema) = .breaking ∧
    responseSeverity p (.changed v .neverSchema) = .review ∧
    requestSeverity p (.changed .neverSchema v) = .review ∧
    responseSeverity p (.changed .neverSchema v) = .review ∧
    requestSeverity p (.added .tru) = .nonBreaking ∧
    responseSeverity p (.added .tru) = .nonBreaking ∧
    requestSeverity p (.removed .tru) = .nonBreaking ∧
    responseSeverity p (.removed .tru) = .nonBreaking ∧
    requestSeverity p (.added .other) = .review ∧
    responseSeverity p (.added .other) = .review ∧
    classVerdicts p (.changed .other .other) = none := by
  cases v <;> by_cases hp0 : p = [] <;>
    simp_all [requestSeverity_plain, requestRow, responseSeverity_plain, responseRow,
      classRequest, classResponse, classAt, classPair,
      boolClass, classVerdicts, Val.assertion, bodyDropped, locate, locateGo]

/-! ## Webhooks (#167)

A webhook's `requestBody` and `parameters` are written by the API provider and
must be accepted by the consumer, so they are rated by the **response** table;
its `responses` are sent by the consumer, so they are rated by the **request**
table. `severityOn .webhook` is the whole of that, and the rows below say what
it does: the three schema tables, the two parameter requiredness rows, and the
structural rows that do not move. -/

/-- A webhook body and a webhook parameter schema are response-directional. -/
theorem webhook_body_is_response (p : Pointer) (k : Kind) :
    severityOn .webhook (.requestSchemaChanged p k) = responseSeverity p k ∧
    severityOn .webhook (.parameterSchemaChanged p k) = responseSeverity p k :=
  ⟨rfl, rfl⟩

/-- A webhook response is request-directional: the consumer sends it. -/
theorem webhook_response_is_request (p : Pointer) (k : Kind) :
    severityOn .webhook (.responseSchemaChanged p k) = requestSeverity p k := rfl

/-- A webhook parameter's requiredness rows are the response table's, which is
what makes them invert: the provider always sending a field is a narrowing of
provider output (Non-breaking), and the provider possibly stopping is a
widening the consumer relied on (Breaking). -/
theorem webhook_parameter_requiredness (now : Bool) (v : Val) :
    severityOn .webhook (.parameterRequiredChanged now) =
      responseRule .requiredElement (if now then .added v else .removed v) ∧
    severityOn .webhook (.parameterAdded true) = .nonBreaking ∧
    severityOn .webhook (.parameterAdded false) = .nonBreaking ∧
    severityOn .webhook (.parameterRequiredChanged true) = .nonBreaking ∧
    severityOn .webhook (.parameterRequiredChanged false) = .breaking ∧
    severityOn .webhook .parameterRemoved = .breaking ∧
    severityOn .webhook .parameterLocationChanged = .breaking := by
  cases now <;> simp [severityOn, responseRule, setRows, responseKeyword]

/-- Every structural row that is not one of the two requiredness rows is the
same on both surfaces: removing a webhook is Breaking and adding one is
Non-breaking, exactly as for a path operation, and the media-type rows are
identical in both columns. -/
theorem webhook_structural_rows_unchanged (d o n : Bool) :
    severityOn .webhook .endpointAdded = severity .endpointAdded ∧
    severityOn .webhook (.endpointRemoved d) = severity (.endpointRemoved d) ∧
    severityOn .webhook .endpointMoved = severity .endpointMoved ∧
    severityOn .webhook .parameterRemoved = severity .parameterRemoved ∧
    severityOn .webhook .parameterLocationChanged = severity .parameterLocationChanged ∧
    severityOn .webhook .responseAdded = severity .responseAdded ∧
    severityOn .webhook .responseRemoved = severity .responseRemoved ∧
    severityOn .webhook (.operationIdChanged o n) = severity (.operationIdChanged o n) ∧
    severityOn .webhook (.deprecatedChanged d) = severity (.deprecatedChanged d) ∧
    severityOn .webhook .requestMediaTypeAdded = severity .requestMediaTypeAdded ∧
    severityOn .webhook .requestMediaTypeRemoved = severity .requestMediaTypeRemoved ∧
    severityOn .webhook .responseMediaTypeAdded = severity .responseMediaTypeAdded ∧
    severityOn .webhook .responseMediaTypeRemoved = severity .responseMediaTypeRemoved := by
  cases o <;> cases n <;> simp [severity, severityOn]

/-! ## The structural rows -/

/-- Table pin, not a variance result: `severity` dispatches a parameter schema
change to the request table (parameters are part of what the client sends). -/
theorem parameter_schema_is_request (p : Pointer) (k : Kind) :
    severity (.parameterSchemaChanged p k) = severity (.requestSchemaChanged p k) := rfl

/-- `severity` treats a parameter's `required` flag the way the request table
treats a `required` schema member: newly required (or added required) is
Breaking, made optional is Non-breaking. -/
theorem parameter_required_like_schema_required (now : Bool) (v : Val) :
    severity (.parameterRequiredChanged now) =
      requestRule .requiredElement (if now then .added v else .removed v) ∧
    severity (.parameterAdded true) = requestRule .requiredElement (.added v) := by
  cases now <;> simp [severity, severityOn, requestRule, setRows, requestKeyword]

/-- Table pin, not a variance result: `severity` rates removing anything a
client calls, sends or handles (an endpoint, a parameter, a response code) or
moving it as Breaking, and adding an endpoint, a response code or an optional
parameter as Non-breaking. -/
theorem removal_breaking_addition_not (d : Bool) :
    severity (.endpointRemoved d) = .breaking ∧ severity .endpointMoved = .breaking ∧
    severity .parameterRemoved = .breaking ∧ severity .parameterLocationChanged = .breaking ∧
    severity .responseRemoved = .breaking ∧
    severity .endpointAdded = .nonBreaking ∧ severity (.parameterAdded false) = .nonBreaking ∧
    severity .responseAdded = .nonBreaking := by
  simp [severity, severityOn]

/-- Table pin, not a variance result: `severity` on `OperationIdChanged`: only
gaining an operationId where there was none is Non-breaking; generated
clients name methods after it, so any rename or removal is Breaking. -/
theorem operation_id (o n : Bool) :
    severity (.operationIdChanged o n) = .nonBreaking ↔ (o = false ∧ n = true) := by
  cases o <;> cases n <;> simp [severity, severityOn]

/-! ## Media types (#154)

A request body or response with several media types (`content` keys) is
compared per media type, matched by key (RefDiff's `mediaKey`). A media type present on one
side only is a structural row of its own. Request media types are what the
server accepts: like an `enum` member of a request schema, dropping one
breaks the clients that send it and adding one breaks nobody. Response media
types are what a client can negotiate with `Accept`: the client picks one,
so dropping it breaks the clients that ask for it (it behaves like a
response property the client reads, not like a response `enum` member the
server merely stops returning), and adding one leaves every negotiated
exchange as it was. -/

/-- A media type added (`true`) or removed (`false`) in a direction. -/
def mediaChange : Direction → Bool → Change
  | .request, true => .requestMediaTypeAdded
  | .request, false => .requestMediaTypeRemoved
  | .response, true => .responseMediaTypeAdded
  | .response, false => .responseMediaTypeRemoved

/-- Removing a media type is Breaking and adding one is Non-breaking, in
both directions: never Review, so `--fail-on-breaking` always decides a
media-type change. -/
theorem media_type_removal_breaking_addition_not (d : Direction) :
    severity (mediaChange d false) = .breaking ∧ severity (mediaChange d true) = .nonBreaking := by
  cases d <;> simp [mediaChange, severity, severityOn]

/-- A request media type is rated like a member of a request `enum`: the
server accepts a set, and narrowing it is Breaking. -/
theorem request_media_type_like_enum_member (v : Val) :
    severity .requestMediaTypeRemoved = requestRule .enumElement (.removed v) ∧
    severity .requestMediaTypeAdded = requestRule .enumElement (.added v) := by
  simp [severity, severityOn, requestRule, setRows, requestKeyword]

/-- A response media type is rated like a response property: the client
chooses it and relies on it being there, so removing it is Breaking. -/
theorem response_media_type_like_property (v : Val) :
    severity .responseMediaTypeRemoved = responseRule .property (.removed v) ∧
    severity .responseMediaTypeAdded = responseRule .property (.added v) := by
  simp [severity, severityOn, responseRule, setRows, responseKeyword]

/-- The deliberate asymmetry: a response media type is not a response `enum`
member, whose removal narrows what the server returns and is Non-breaking
(#169). -/
theorem response_media_type_not_like_enum_member (v : Val) :
    severity .responseMediaTypeRemoved ≠ responseRule .enumElement (.removed v) := by
  simp [severity, severityOn, responseRule, setRows, responseKeyword]

/-- Swapping the two specs turns each media-type verdict into its opposite
(Breaking ↔ Non-breaking), in both directions. -/
theorem media_type_swap (d : Direction) (added : Bool) :
    severity (mediaChange d added) = .breaking ↔ severity (mediaChange d !added) = .nonBreaking := by
  cases d <;> cases added <;> simp [mediaChange, severity, severityOn]

/-! ## Shared components (#181)

A change inside a shared `$ref` component is reported once per (component
pair, pointer, usage direction), with a pointer relative to the component.
The theorems below say its verdict is the one each inlined occurrence would
get: the component's table follows its direction, and a reach through `not`
is Review like any change under `not`. -/

/-- The inlined form of a component change: a request or response schema
change at the occurrence's pointer. -/
def inline (d : Direction) (p : Pointer) (k : Kind) (e : Evidence := {}) : Change :=
  match d with
  | .request => .requestSchemaChanged p k e
  | .response => .responseSchemaChanged p k e

theorem underNot_append_schema (pre p : Pointer) (h : walk .schema pre = .schema) :
    underNot (pre ++ p) = (underNot pre || underNot p) := by
  rw [underNot, underNotGo_append, h, underNot, underNot]

theorem bodyDropped_of_ne (p : Pointer) (k : Kind) (hp : p ≠ []) : bodyDropped p k = false := by
  unfold bodyDropped; split <;> simp_all

/-- A schema position under a schema position: the request table agrees. -/
theorem requestRow_append_schema (pre p : Pointer) (k : Kind) (e : Evidence)
    (hs : schemaPosition pre = true) (h : walk .schema pre = .schema)
    (hn : underNot pre = false) (hp : p ≠ []) :
    requestRow (pre ++ p) k e = requestRow p k e := by
  have hclass := classRequest_append pre p k hs h hp
  have hloc := locate_append_schema pre p h hp
  have hnot := underNot_append_schema pre p h
  cases hnp : underNot p <;> simp [requestRow, hn, hnot, hnp, hclass, hloc]

/-- The same for the response table: the root rule only fires at the root, and
`p ≠ []` is not one. -/
theorem responseRow_append_schema (pre p : Pointer) (k : Kind) (e : Evidence)
    (hs : schemaPosition pre = true) (h : walk .schema pre = .schema)
    (hn : underNot pre = false) (hp : p ≠ []) :
    responseRow (pre ++ p) k e = responseRow p k e := by
  have hpp : pre ++ p ≠ [] := by simp [hp]
  have hclass := classResponse_append pre p k hs h hp
  have hloc := locate_append_schema pre p h hp
  have hnot := underNot_append_schema pre p h
  have hd : bodyDropped p k = false := bodyDropped_of_ne p k hp
  have hd2 : bodyDropped (pre ++ p) k = false := bodyDropped_of_ne _ k hpp
  cases hnp : underNot p <;> simp [responseRow, hn, hnot, hnp, hclass, hloc, hd, hd2]

/-- So a change reported at a pointer target's `p` is rated as the same change
inlined at `pre ++ p`, whatever the evidence beside it. -/
theorem requestSeverity_append_schema (pre p : Pointer) (k : Kind)
    (hs : schemaPosition pre = true) (h : walk .schema pre = .schema)
    (hn : underNot pre = false) (hp : p ≠ []) (e : Evidence := {}) :
    requestSeverity p k e = requestSeverity (pre ++ p) k e := by
  simp [requestSeverity, requestRow_append_schema pre p k e hs h hn hp,
    responseRow_append_schema pre p k e hs h hn hp]

/-- The response side of the same. -/
theorem responseSeverity_append_schema (pre p : Pointer) (k : Kind)
    (hs : schemaPosition pre = true) (h : walk .schema pre = .schema)
    (hn : underNot pre = false) (hp : p ≠ []) (e : Evidence := {}) :
    responseSeverity p k e = responseSeverity (pre ++ p) k e := by
  simp [responseSeverity, requestRow_append_schema pre p k e hs h hn hp,
    responseRow_append_schema pre p k e hs h hn hp]

/-- `severity` on `ComponentSchemaChanged` with a plain reach uses the table
of its direction: the request table for parameters and request bodies, the
response table for responses. So every direction theorem above holds for
component changes too. -/
theorem component_follows_direction (d : Direction) (p : Pointer) (k : Kind)
    (e : Evidence := {}) :
    severity (.componentSchemaChanged d false p k e) = severity (inline d p k e) := by
  cases d <;> rfl

/-- `severity` on `ComponentSchemaChanged` reached through `not` is Review,
whatever the change. -/
theorem component_negated_review (d : Direction) (p : Pointer) (k : Kind)
    (e : Evidence := {}) :
    severity (.componentSchemaChanged d true p k e) = .review := by
  cases d <;> rfl

/-- Reporting a component change once gives each occurrence's verdict: for a
`$ref` sitting in schema position at `pre` in an operation's schema (not
under `not`), the component change at `p` gets the verdict the inlined change
at `pre ++ p` gets.

Three hypotheses carry it, and each is a fact about the model:

* `schemaPosition pre` — the assertion-class rows (#167) are gated by the
  position predicate, so a `$ref` at a non-schema position (`allOf/not`) has
  its pair-relative pointers rated by rows the inlined position does not have.
* `underNot pre = false` — `under_not` is pointer-local, so it composes across
  the hop: `underNot (pre ++ p) = underNot pre || underNot p`.
* `p ≠ []` — the component's root is the exception, for two reasons. The
  response root rule applies there (`bodyDropped` fires when the component's
  schema becomes `null`) but not at the inlined `pre`; and `locate []` is
  `other` while `locate pre` can be a keyword location, so a change at the
  component's root is rated by the fall-through (Review) while the same value
  inlined at a keyword position takes that keyword's row.

The last is a real case now that a boolean is a schema at a component root too
(#167). The difference it leaves is narrow: `docs/openapi-31.md`, "Boolean
component roots", gives the table, in which `true → false`,
`true → {"type": "string"}` and `true → {"format": "date"}` agree at both
positions, `false → true` (*left never*) is Review at `additionalProperties`
rather than Non-breaking, and a keyword written or dropped has no
component-root analogue, because a root always exists. The reason is #184's
carve-out for the *one-sided* record (`additionalProperties` written or
dropped, whose absent value is *any*): a record with **two** sides takes the
keyword rows at every position, which is what the record-shape rule says and
what `boolSchema_class_pair_is_the_only_rated_one` proves. -/
theorem component_matches_inline (d : Direction) (pre p : Pointer) (k : Kind)
    (hs : schemaPosition pre = true) (h : walk .schema pre = .schema)
    (hn : underNot pre = false) (hp : p ≠ []) (e : Evidence := {}) :
    severity (.componentSchemaChanged d false p k e) =
      severity (inline d (pre ++ p) k e) := by
  rw [component_follows_direction d p k e]
  cases d
  · exact requestSeverity_append_schema pre p k hs h hn hp e
  · exact responseSeverity_append_schema pre p k hs h hn hp e

/-- A reach through `not` agrees with inlining too: when the `$ref` sits under
a `not` keyword in the operation's schema, the inlined change is Review, as
the `negated` component change is. -/
theorem component_negated_matches_inline (d : Direction) (pre p : Pointer) (k : Kind)
    (hn : underNot pre = true) (e : Evidence := {}) :
    severity (.componentSchemaChanged d true p k e) =
      severity (inline d (pre ++ p) k e) := by
  have hpre : pre ≠ [] := by intro h; subst h; simp [underNot, underNotGo] at hn
  have hpp : pre ++ p ≠ [] := by simp [hpre]
  have hu : underNot (pre ++ p) = true := by
    rw [underNot, underNotGo_append, ← underNot, hn]; rfl
  rw [component_negated_review d p k e]
  cases d <;>
    simp [inline, severity, severityOn, requestSeverity, unlessOverlap, requestRow,
      responseSeverity, responseRow, hu, bodyDropped_of_ne _ _ hpp]

/-! ## No-ops (#184)

`noop` knows only the boolean keywords with a default (`nullable`,
`additionalProperties`): writing or dropping one at its default value. Both
tables rate every such no-op Non-breaking, wherever the pointer's grammar
puts the keyword, except under `not` (Review, as everything there). Before
#184 was fixed, `became` ignored the default and three of them were Breaking
(`History.lean`, `pre184_*`). Other no-ops are out of scope: a 3.1 `type`
array is normalised before comparison, so `type: "string"` to
`type: ["string"]` folds to the same schema and produces no fact at all, and
adding `"null"` folds to `nullable: true` (rated by the `nullable` rows:
Non-breaking for a request, Breaking for a response), not by the `type` row.
-/

theorem requestRule_noop :
    ∀ l k, k.Wf → noop l k = true → requestRule l k = .nonBreaking :=
  forall_of_check
    (P := fun l k => k.Wf → noop l k = true → requestRule l k = .nonBreaking) (by decide)

theorem responseRule_noop :
    ∀ l k, k.Wf → noop l k = true → responseRule l k = .nonBreaking :=
  forall_of_check
    (P := fun l k => k.Wf → noop l k = true → responseRule l k = .nonBreaking) (by decide)

/-- `request_schema_severity` rates writing or dropping `nullable` or
`additionalProperties` at its default Non-breaking, unless under `not`. -/
theorem request_noop_nonBreaking (p : Pointer) (k : Kind) (hk : k.Wf)
    (hn : underNot p = false) (hnoop : noop (locate p) k = true) :
    requestSeverity p k = .nonBreaking := by
  have hc := classAt_noop (schemaPosition p) (decide (locate p = Loc.additionalProperties))
    (locate p) k rfl hnoop
  obtain ⟨h1, h2, _, _⟩ := hc
  simp only [requestSeverity_plain, requestRow, hn]
  cases hcl : classRequest (schemaPosition p) (decide (locate p = Loc.additionalProperties)) k with
  | none => simp [requestRule_noop _ _ hk hnoop]
  | some s => rw [hcl] at h1 h2; cases s <;> simp_all

/-- `response_schema_severity` rates the same no-ops Non-breaking, unless
under `not` (the root rule never fires on them). -/
theorem response_noop_nonBreaking (p : Pointer) (k : Kind) (hk : k.Wf) (hr : p ≠ [])
    (hn : underNot p = false) (hnoop : noop (locate p) k = true) :
    responseSeverity p k = .nonBreaking := by
  have hc := classAt_noop (schemaPosition p) (decide (locate p = Loc.additionalProperties))
    (locate p) k rfl hnoop
  obtain ⟨_, _, h3, h4⟩ := hc
  have hd : bodyDropped p k = false := by unfold bodyDropped; split <;> simp_all
  simp only [responseSeverity_plain, responseRow, hd, Bool.false_eq_true, ↓reduceIte, hn]
  cases hcl : classResponse (schemaPosition p) (decide (locate p = Loc.additionalProperties)) k with
  | none => simp [responseRule_noop _ _ hk hnoop]
  | some s => rw [hcl] at h3 h4; cases s <;> simp_all

/-- No no-op is ever Breaking, under `not` or not, in either table. -/
theorem noop_never_breaking (p : Pointer) (k : Kind) (hk : k.Wf) (hr : p ≠ [])
    (hnoop : noop (locate p) k = true) :
    requestSeverity p k ≠ .breaking ∧ responseSeverity p k ≠ .breaking := by
  cases hn : underNot p
  · rw [request_noop_nonBreaking p k hk hn hnoop, response_noop_nonBreaking p k hk hr hn hnoop]
    simp
  · have hd : bodyDropped p k = false := by unfold bodyDropped; split <;> simp_all
    simp [requestSeverity_plain, requestRow, responseSeverity_plain, responseRow, hn, hd]

/-- The three no-ops of #184, as the issue reports them: request
`nullable: false` added, request `additionalProperties: true` removed, and
response `nullable: false` removed are Non-breaking (were Breaking). -/
theorem issue184_repros :
    requestSeverity ["nullable"] (.added .fls) = .nonBreaking ∧ noop .nullable (.added .fls) ∧
    requestSeverity ["additionalProperties"] (.removed .tru) = .nonBreaking ∧
      noop .additionalProperties (.removed .tru) ∧
    responseSeverity ["nullable"] (.removed .fls) = .nonBreaking ∧
      noop .nullable (.removed .fls) := by
  decide

/-- The same three reached through a shared component (#181): the component
record follows its direction's table, so it is Non-breaking too. -/
theorem issue184_component_repros :
    severity (.componentSchemaChanged .request false ["nullable"] (.added .fls)) = .nonBreaking ∧
    severity (.componentSchemaChanged .request false ["additionalProperties"] (.removed .tru))
      = .nonBreaking ∧
    severity (.componentSchemaChanged .response false ["nullable"] (.removed .fls))
      = .nonBreaking := by
  decide

/-- Unused types remain conservative; response-only additions agree. -/
theorem named_type_issue204 :
    namedTypeSeverity [] = .review ∧
    namedTypeSeverity [severity (.componentSchemaChanged .response false
      ["properties", "generated_at"] (.added .other))] = .nonBreaking ∧
    namedTypeSeverity [.nonBreaking, .review, .breaking] = .breaking := by
  decide


theorem removal_policy_disabled (supported : Bool) (old new : SubjectState) (base : Severity) :
    removalSeverity none supported old new base = base := by
  simp [removalSeverity]

theorem removal_without_old_evidence (policy : Option RemovalNotice) (supported : Bool)
    (old new : SubjectState) (base : Severity) (h : old ≠ .present true) :
    removalSeverity policy supported old new base = base := by
  cases old with
  | absent => simp [removalSeverity, eligibleRemoval]
  | present d => cases d <;> simp_all [removalSeverity, eligibleRemoval]

theorem removal_same_change_deprecation (policy : Option RemovalNotice) (supported : Bool) :
    removalSeverity policy supported (.present false) .absent .breaking = .breaking := by
  simp [removalSeverity, eligibleRemoval]

theorem removal_old_date_unknown (days : Nat) (evaluation : Option Nat)
    (supported : Bool) (old new : SubjectState) (base : Severity) :
    removalSeverity (some ⟨days, none, evaluation⟩) supported old new base = base := by
  simp [removalSeverity, RemovalNotice.mature]

theorem removal_evaluation_date_unknown (days : Nat) (snapshot : Option Nat)
    (supported : Bool) (old new : SubjectState) (base : Severity) :
    removalSeverity (some ⟨days, snapshot, none⟩) supported old new base = base := by
  cases snapshot <;> simp [removalSeverity, RemovalNotice.mature]

theorem removal_before_notice (days old endDate : Nat) (h : endDate < old + days) :
    removalSeverity (some ⟨days, some old, some endDate⟩) true
      (.present true) .absent .breaking = .breaking := by
  simp [removalSeverity, eligibleRemoval, RemovalNotice.mature, Nat.not_le_of_lt h]

theorem removal_on_notice (days old : Nat) (h : 0 < days) :
    removalSeverity (some ⟨days, some old, some (old + days)⟩) true
      (.present true) .absent .breaking = .review := by
  simp [removalSeverity, eligibleRemoval, RemovalNotice.mature, h]

theorem removal_swap (policy : Option RemovalNotice) (supported d : Bool) (addition : Severity) :
    removalSeverity policy supported .absent (.present d) addition = addition ∧
    (eligibleRemoval (.present d) .absent = d) := by
  cases d <;> simp [removalSeverity, eligibleRemoval]

theorem openapi_schema_policy_unchanged (policy : Option RemovalNotice) (direct : Bool)
    (old new : SubjectState) (p : Pointer) (k : Kind) :
    openApiRemovalSeverity policy direct old new (.requestSchemaChanged p k) =
      requestSeverity p k ∧
    openApiRemovalSeverity policy direct old new (.responseSchemaChanged p k) =
      responseSeverity p k := by
  simp [openApiRemovalSeverity, removalSeverity, openApiRemoval, severity, severityOn]

theorem openapi_move_policy_unchanged (policy : Option RemovalNotice) (direct : Bool)
    (old new : SubjectState) :
    openApiRemovalSeverity policy direct old new .endpointMoved = .breaking := by
  simp [openApiRemovalSeverity, removalSeverity, openApiRemoval, severity, severityOn]

end Vimanam.Severity
