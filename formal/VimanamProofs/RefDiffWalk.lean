/-
# The local comparison walk (#181, #186, #187, #188)

The reported change `Ch`, a hop `Hop`, the walk's output `Out`, and the
three-rule walk `go` (hop, one-sided expansion, as written) with its helpers:
the plain comparison `plain`/`rawCmp`, the set comparison `setCmp`, the
expansion cut `expand`, and the `required` suppression `suppress`. Split out
of `RefDiff.lean`; the module doc there states the whole specification.
-/
import VimanamProofs.RefDiffOverlay

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Kind Node Loc locate Val classVerdicts Evidence retype
  overlapMatters)
open Vimanam.Bounds (Move Finding allEnds)

/-! ## Changes and the local walk -/

/-- A reported change, and what the walk found out beside it (`Evidence`).
`bounded` is a change of a bound with the move it stands for, and how the record says
so where its values do not (#284, `Bounds.lean`). `retargeted` is the Review fact a reached pair of differently named components
gets. -/
inductive Ch where
  | added (v : J) (e : Evidence := {})
  | removed (v : J) (e : Evidence := {})
  | changed (a b : J) (e : Evidence := {})
  | bounded (old new : Option J) (m : Move) (f : Finding) (e : Evidence := {})
  | retargeted (old new : String)
  deriving Inhabited, Repr

instance : BEq Ch where
  beq
    | .added a e, .added b f => a == b && e == f
    | .removed a e, .removed b f => a == b && e == f
    | .changed a b e, .changed c d f => a == c && b == d && e == f
    | .bounded a b m f e, .bounded a' b' m' f' e' =>
      a == a' && b == b' && m == m' && f == f' && e == e'
    | .retargeted a b, .retargeted c d => a == c && b == d
    | _, _ => false

/-- The severity table's view of a change at `p`. At a schema position a value
is its assertion class, so `true` and `{}` are one value and `false` and
`{"not": {}}` are one value (#167); at a data position it is the value itself.
Two `type` keywords that name known types are their sets (#282). A retarget is a change of `$ref`, which no keyword names. -/
def Ch.kindAt (p : Pointer) : Ch → Kind
  | .added v _ => .added (v.valAt p)
  | .removed v _ => .removed (v.valAt p)
  | .changed a b _ =>
    match locate p, typeNames? a, typeNames? b with
    | .type, some old, some new => retype old new
    | _, _, _ => .changed (a.valAt p) (b.valAt p)
  | .bounded _ _ m _ _ => m.kind
  | .retargeted _ _ => .changed .other .other

/-- What the walk found out beside a change. -/
def Ch.evidence : Ch → Evidence
  | .added _ e | .removed _ e | .changed _ _ e | .bounded _ _ _ _ e => e
  | .retargeted _ _ => {}

/-- The change in, or reached through, a member of a `oneOf` that may overlap
another one. Recorded only where a verdict depends on it. -/
def Ch.overlapping (p : Pointer) (c : Ch) : Ch :=
  let mark (e : Evidence) : Evidence :=
    { e with mayOverlap := overlapMatters p (c.kindAt p) e }
  match c with
  | .added v e => .added v (mark e)
  | .removed v e => .removed v (mark e)
  | .changed a b e => .changed a b (mark e)
  | .bounded a b m f e => .bounded a b m f (mark e)
  | .retargeted _ _ => c

/-- The change of a bound where it is not certain what is in force beside a `$ref`.
Recorded only where a verdict depends on it (`severity::siblings_matter`). -/
def Ch.overlaid (p : Pointer) (c : Ch) : Ch :=
  if locate p != .bound then c else
  let mark (e : Evidence) : Evidence :=
    { e with siblingsUnclear := overlapMatters p (c.kindAt p) e }
  match c with
  | .added v e => .added v (mark e)
  | .removed v e => .removed v (mark e)
  | .changed a b e => .changed a b (mark e)
  | .bounded a b m f e => .bounded a b m f (mark e)
  | .retargeted _ _ => c

/-- Whether a pair reports this change at a relative pointer. Everything but a
retarget is: a retarget is reported at the pair's root only, because it is the
target itself that changed name. -/
def Ch.atPtr : Ch → Bool
  | .retargeted _ _ => false
  | _ => true

/-- A boolean side as the object it is assertion-equivalent to, for the key walk
only (`true` is `{}`, `false` is `{"not": {}}`); anything else unchanged. This
is not the canonical form: it exists so that a `Bool` ↔ object pair still
reaches the keyword rows, which is what makes `true` → `{"type": "string"}` the
`type` row at `additionalProperties` as `{}` → `{"type": "string"}` is. -/
def objectForm : J → J
  | .bool true => .obj []
  | .bool false => .obj [("not", .obj [])]
  | j => j

/-- Whether a value can be walked as a schema object: an object, or a boolean
(which is assertion-equivalent to one). -/
def schemaShaped : J → Bool
  | .obj _ => true
  | .bool _ => true
  | _ => false

/-- A hop found by a local walk: where (in the walk's owner), the component
pair, and the keys siblings set there. -/
structure Hop where
  at_ : Pointer
  old : String
  new : String
  mask : List String
  /-- A bound constrains the target without hiding its own keyword. -/
  visibleBound : Bool
  /-- In a member of a `oneOf` that may overlap another (`RefEdge::may_overlap`). -/
  mayOverlap : Bool := false
  /-- In a member of a composition, whatever `at_` says: the member a schema is
  compared with whole is at the schema's own pointer. -/
  inMember : Bool := false
  /-- Beside or beneath siblings that leave open what is in force
  (`RefEdge::siblings_unclear`). -/
  siblingsUnclear : Bool := false
  deriving Inhabited, Repr

/-- What one local walk found. -/
structure Out where
  facts : Array (Pointer × Ch) := #[]
  hops : Array Hop := #[]
  /-- Where a one-sided expansion was cut (the rest repeats periodically). -/
  cuts : Array Pointer := #[]
  /-- What the walk has used of `walkBudget`: `inlinedPerExpansion` for every
  one-sided expansion, and what inlining added (`LocalWalk::used`). -/
  used : Nat := 0
  /-- Whether the walk is beneath something canonicalisation did not reach. -/
  asWritten : Bool := false
  /-- Whether the walk is beneath a pair of references one side of which was given
  a keyword of its target (`go`): what it meets there may be written nowhere at
  this position, so nothing in the documents bounds it. -/
  filled : Bool := false
  /-- Where a change fails closed at and beneath (`Severity.failClosed`): a
  one-sided reference refused past the budget or the chain cap, a
  one-sided expansion of a `definitions` entry that does not deserialise, and a
  value outside the grammar too large to inline (`cutAt`). -/
  closed : Array Pointer := #[]
  /-- The value-set rule is off at the root (`value::plain_root_keywords`):
  the walk of a component's root as a use sees it through an overlay that
  voids the rule (`voidsSets`). Set once, by `walkPlain`. -/
  plainSets : Bool := false
  /-- The same for the nullability rule (`voidsNull`). -/
  plainNull : Bool := false
  /-- The bounds are compared keyword by keyword there (`voidsBounds`). -/
  plainBounds : Bool := false
  /-- The walked schema itself is not compared with one member of a union
  (`RootUnion::Refused`). -/
  refuseRoot : Bool := false
  /-- It was (`RootUnion::Collapsed`). -/
  collapsedRoot : Bool := false
  /-- The walk is in a member of a `oneOf` that may overlap another. -/
  mayOverlap : Bool := false
  /-- The walk is in a member of a composition. -/
  inMember : Bool := false
  /-- The walk is beneath siblings that leave open what is in force. -/
  siblingsUnclear : Bool := false
  /-- Where that is so, at and beneath (`Regions::unclear`). -/
  unclear : Array Pointer := #[]
  /-- The bounds at the root that changed only as they are written (`Plain::unreported`). -/
  unreported : Array (Pointer × Ch) := #[]

abbrev W := StateM Out

/-- What one walk may use: `expansionBudget` expansions, or as much inlining,
or a mix of both. -/
def walkBudget : Nat := expansionBudget * inlinedPerExpansion

/-- What the walk has left. -/
def Out.room (out : Out) : Nat := walkBudget - out.used

def emit (p : Pointer) (c : Ch) : W Unit :=
  modify fun o => { o with facts := o.facts.push (p, c) }

/-- `value::empty_counterpart`. -/
def emptyCounterpart (child : Node) (present : J) : Option J :=
  match child, present with
  | .set .requiredElement, .arr _ => some (.arr [])
  | .propertyMap, .obj _ => some (.obj [])
  | _, _ => none

/-- The pointer token of a `required`/`enum` member. -/
def setSegment : J → String
  | .str s => s
  | j => j.render

mutual

/-- `diff_nodes` with no references left: objects key-wise, sets as sets,
other arrays by index, scalars by equality. Used beneath a position the
schema grammar does not know (`Node.opaq`, `Node.set`), where nothing is a
schema any more. -/
def rawCmp (node : Node) (p : Pointer) (o n : J) : W Unit :=
  match o, n with
  | .obj ok, .obj nk => do
    rawFields node p ok nk ok
    for (k, nv) in nk do
      if (ok.lookup k).isNone then emit (p ++ [k]) (.added nv)
  | .arr xs, .arr ys =>
    match node with
    | .set _ => do
      for x in xs do
        if !ys.contains x then emit (p ++ [setSegment x]) (.removed x)
      for y in ys do
        if !xs.contains y then emit (p ++ [setSegment y]) (.added y)
    | _ => rawItems node p 0 xs ys
  | _, _ => if o == n then pure () else emit p (.changed o n)
termination_by (sizeOf o, 0)

/-- `rawCmp` at every key of `rest`, entries of the old object `ok`. -/
def rawFields (node : Node) (p : Pointer) (ok nk : List (String × J)) :
    List (String × J) → W Unit
  | [] => pure ()
  | (k, _) :: rest => do
    match h : ok.lookup k, nk.lookup k with
    | some ov, some nv =>
      have := sizeOf_lookup h
      rawCmp (node.child k) (p ++ [k]) ov nv
    | some ov, none => emit (p ++ [k]) (.removed ov)
    | none, _ => pure ()
    rawFields node p ok nk rest
termination_by rest => (sizeOf ok, rest.length + 1)

/-- `rawCmp` index by index, from `i`. -/
def rawItems (node : Node) (p : Pointer) (i : Nat) : List J → List J → W Unit
  | [], [] => pure ()
  | x :: xs, [] => do
    emit (p ++ [toString i]) (.removed x)
    rawItems node p (i + 1) xs []
  | [], y :: ys => do
    emit (p ++ [toString i]) (.added y)
    rawItems node p (i + 1) [] ys
  | x :: xs, y :: ys => do
    rawCmp (node.child (toString i)) (p ++ [toString i]) x y
    rawItems node p (i + 1) xs ys
termination_by xs ys => (sizeOf xs, ys.length + 1)

end

/-- Whether the walk is at a position the schema grammar does not know: a
`Node.opaq` or `Node.set` node. It is entered only from a schema node
(`Node.child`), so `p`'s last token is the keyword that left the grammar. -/
def outsideGrammar : Node → Bool
  | .opaq | .set _ => true
  | _ => false

/-- Reports `o` and `n` at `p` in place of a comparison that was not made, as
one change that fails closed (`LocalWalk::cut`): the two sides may differ in a
way that only inlining would show. -/
def cutAt (p : Pointer) (o n : J) : W Unit := do
  modify fun out => { out with closed := out.closed.push p }
  emit p (.changed o n)

/-- Counts what a decision used. -/
def spend (used : Nat) : W Unit := modify fun out => { out with used := out.used + used }

/-- Two values outside the schema grammar at `p`, the value of the keyword `k`
(`""`: plain data), as they are to be compared there
(`PairResolver::outside_grammar`): `settle`'s decision, carried out. One that is
cut is reported and, like one that is the same, leaves nothing to compare: both
are the old value. `opaquePair_faithful` is what that guarantees. -/
def opaquePair (os ns : Side) (p : Pointer) (k : String) (o n : J) : W (J × J) := do
  let (settled, used) := settle os ns (← get).room k o n
  spend used
  match settled with
  | .same => return (o, o)
  | .compare a b => return (a, b)
  | .cut => do cutAt p o n; return (o, o)

/-- A `required`/`enum` set at `p` (`Node.set`). Its members are values (#186):

* a member written the same on both sides is in both; if it holds a
  reference, it is inlined per side and compared inside the member
  (`Node.opaq`, at `p/<member>/...`), where `locate` makes every change
  Review: the referenced component changed, not the set;
* a member only the old side writes is paired with the first unpaired member
  only the new side writes (both taken in the order of their JSON text) when
  either holds a reference and both inline to equal JSON values (nothing
  stripped or sorted: a member is a value, not a schema) that stand for the same
  (`samePlaces`): the member was rewritten
  (a reference retargeted to an identical component, inlined, or
  extracted), not replaced. That is one change of the member at
  `p/<old member>`, which neither table has a row for (Review);
* every other member is added or removed whole, as `diff_sets` reports it,
  with the set's verdict.

A member too large to inline is reported closed when both sides write it
(`cutAt`), and is paired with nothing otherwise. -/
def setCmp (os ns : Side) (p : Pointer) (xs ys : List J) : W Unit := do
  -- Inlined and paired in the order of their JSON text (keys sorted), so
  -- neither where the budget runs out nor the pairing depends on how either
  -- side orders its set.
  let byText (zs : List J) := ((zs.map fun z => (z.sortKeys.render, z)).mergeSort
    fun a b => decide (a.1 ≤ b.1)).map (·.2)
  for x in byText (xs.filter fun x => ys.contains x && hasRef x).eraseDups do
    let q := p ++ [setSegment x]
    let (a, b) ← opaquePair os ns q "" x x
    rawCmp .opaq q a b
  let oldOnly := byText (xs.filter fun x => !ys.contains x).eraseDups
  let newOnly := byText (ys.filter fun y => !xs.contains y).eraseDups
  -- Members are values: equal as JSON once inlined, with nothing dropped or
  -- sorted (schema canonicalisation would drop `description` and sort nested
  -- sets, which are part of a value).
  let inlined (s : Side) (j : J) : W (Option J) := do
    let (settled, used) := settleOne s (← get).room j
    spend used
    return settled
  let anyRef := (xs.any hasRef || ys.any hasRef) && !oldOnly.isEmpty && !newOnly.isEmpty
  let newInlined ← if anyRef then newOnly.mapM (inlined ns) else pure []
  let oldInlined ← if anyRef then oldOnly.mapM (inlined os) else pure []
  let ofNew := newOnly.zip newInlined
  let ofOld := oldOnly.zip oldInlined
  let same (x y : J) : Bool := (hasRef x || hasRef y) &&
    match (ofOld.lookup x).join, (ofNew.lookup y).join with
    | some a, some b => a == b && samePlaces os ns "" x y
    | _, _ => false
  let pairs := (oldOnly.foldl (fun (acc : List (J × J) × List J) x =>
    match newOnly.find? fun y => !acc.2.contains y && same x y with
    | some y => (acc.1 ++ [(x, y)], acc.2 ++ [y])
    | none => acc) ([], [])).1
  for x in xs do
    if !ys.contains x && !(pairs.any (·.1 == x)) then emit (p ++ [setSegment x]) (.removed x)
  for y in ys do
    if !xs.contains y && !(pairs.any (·.2 == y)) then emit (p ++ [setSegment y]) (.added y)
  for (x, y) in pairs do
    emit (p ++ [setSegment x]) (.changed x y)

/-! ### Respelled keywords (#261, #266)

Two rules of `diff_nodes` read two keywords of one schema object together,
which no keyword row can do (`value::Respelled`). -/

/-- The `const` of an object at `p` on each side, as the Rust's localized
objects hold them (`PairResolver::local_maps`): written on both sides, they are
settled as any value outside the grammar is (`opaquePair`), before every other
keyword, since the value-set rule reads them together with `enum`; a one-sided
`const` stays as written. -/
def localConsts (os ns : Side) (p : Pointer) (ok nk : List (String × J)) :
    W (Option J × Option J) := do
  match ok.lookup "const", nk.lookup "const" with
  | some a, some b =>
    let (a, b) ← opaquePair os ns (p ++ ["const"]) "const" a b
    return (some a, some b)
  | a, b => return (a, b)

/-- `value::NULL_REJECTING`: keywords that can reject `null` whatever else the
object says. -/
def nullRejecting : List String :=
  ["type", "enum", "const", "allOf", "oneOf", "not", "$ref", "if", "$dynamicRef",
   "$recursiveRef"]

/-- One side of a schema object pair: its keywords, and its members of the lists
that were aligned (`Sides`). -/
structure Half where
  kvs : List (String × J)
  lists : List (String × List (Member × J)) := []

def Sides.half (s : Sides) (old : Bool) : Half :=
  { kvs := if old then s.old else s.new
    lists := s.lists.map fun (k, ms) => (k, ms.filterMap fun a =>
      (if old then a.old else a.new).map (a.member, ·)) }

def Half.writes (h : Half) (k : String) : Bool :=
  (h.kvs.lookup k).isSome || (h.lists.lookup k).isSome

/-- `value::has_null_branch`: whether the union `k` has a member that is exactly
`{"type": "null"}`, and whose place in an aligned list `fits`. -/
def hasNullBranch (h : Half) (k : String) (fits : Option Member → Bool) : Bool :=
  (match h.kvs.lookup k with
   | some (.arr bs) => fits none && bs.any isNullType
   | _ => false) ||
  ((h.lists.lookup k).getD []).any fun (m, j) => fits (some m) && isNullType j

/-- `value::admits_null` (`NullBranch.positive`): the object writes
`nullable: true`, or an `anyOf` with a branch that is exactly
`{"type": "null"}`, or a `oneOf` with one that no other branch overlaps, and no
keyword that could still reject `null`. -/
def admitsNull (h : Half) : Bool :=
  let rejects (but : String) := nullRejecting.any fun k => k != but && h.writes k
  let alone (m : Option Member) := m.any fun m => !m.mayOverlap
  h.kvs.lookup "nullable" == some (.bool true) ||
  (hasNullBranch h "anyOf" (fun _ => true) && !rejects "") ||
  (hasNullBranch h "oneOf" alone &&
    (!h.writes "anyOf" || hasNullBranch h "anyOf" fun _ => true) && !rejects "oneOf")

/-- `value::may_admit_null` (`NullBranch.weak`): a `oneOf` branch that only
this side writes, with nothing else that could reject `null`. -/
def mayAdmitNull (h other : Half) : Bool :=
  let oneSided (m : Option Member) := m.any fun m => match m.place with
    | .old _ | .new _ => true
    | _ => false
  ((!other.writes "oneOf" && hasNullBranch h "oneOf" fun _ => true) ||
    hasNullBranch h "oneOf" oneSided) &&
  (!h.writes "anyOf" || hasNullBranch h "anyOf" fun _ => true) &&
  !(nullRejecting.any fun k => k != "oneOf" && h.writes k)

/-- `RespelledRule::ValueSets.voided_by`: a sibling `enum` or `const` beside
the `$ref` replaces the one the component's own was read with. -/
def voidsSets (mask : List String) : Bool :=
  mask.any fun k => k == "enum" || k == "const"

/-- `RespelledRule::Nullability.voided_by`: a sibling that can reject `null`,
or that decides it. -/
def voidsNull (mask : List String) : Bool :=
  mask.any fun k => k == "nullable" || k == "anyOf" || nullRejecting.contains k

/-- `value::Respelled::of`. `valueSets` is set when the two sides spell their
value set with different keywords (`enum: [v]` ↔ `const: v`), or when a side
writes a `const` beside an `enum` (the two narrow each other): `const: v` is
`enum: [v]`, so the sets are compared as an `enum` and the two keywords are
not walked. One and the same keyword on both sides keeps its own row. `nullability` is set when both
sides positively accept `null`, so a `nullable` that moved into a
`{"type": "null"}` branch of `anyOf` (the OpenAPI 3.0 → 3.1 migration of a
nullable wrapper) is no change, and when a side's witness is a one-sided
`oneOf` branch, where the `/oneOf` record is the Review verdict for it;
`NullBranch.lean` proves both. -/
structure Respelled where
  valueSets : Option (List J × List J) := none
  nullability : Bool := false
  /-- Both sides accept `null` for certain, so a `{"type": "null"}` member of one
  side changes nothing. -/
  nullCertain : Bool := false
  /-- The old side admits `null`, as far as can be told. -/
  oldAdmitsNull : Bool := false
  /-- Whether what was found of the other side when the members were paired
  counts (`Member.nullElsewhere`): not where the rule is off. -/
  readsMembers : Bool := true

/-- `RespelledRule::Collapsed.voided_by`: a sibling that constrains anything is in
force beside the whole union on one side, and replaces a keyword of the plain
schema on the other. -/
def voidsCollapsed (mask : List String) : Bool := mask.any (!isAssertionFree ·)

/-- `value::Respelled::of`, given the two `const`s (`localConsts`). -/
def respelled (consts : Option J × Option J) (s : Sides) : Respelled :=
  let (ok, nk) := (s.old, s.new)
  let (o, n) := (s.half true, s.half false)
  let (oldCertain, newCertain) := (admitsNull o, admitsNull n)
  let oldAdmits := oldCertain || mayAdmitNull o n
  let shape (m : List (String × J)) := ((m.lookup "enum").isSome, (m.lookup "const").isSome)
  { valueSets :=
      if shape ok == shape nk && shape ok != (true, true) then none
      else
        match admittedValues ok consts.1, admittedValues nk consts.2 with
        | some a, some b => some (a, b)
        | _, _ => none
    nullability := oldAdmits && (newCertain || mayAdmitNull n o)
    nullCertain := oldCertain && newCertain
    oldAdmitsNull := oldAdmits }

/-- `value::Respelled::skips`. -/
def Respelled.skips (r : Respelled) (k : String) : Bool :=
  ((k == "enum" || k == "const") && r.valueSets.isSome) || (k == "nullable" && r.nullability)

/-- A schema without what says nothing in it. -/
def Side.readRef (s : Side) : J → J
  | .obj kvs => .obj (s.asRead kvs)
  | j => j

/-- The rules as they apply at `p` in this walk: at the root, a rule the
walk was started without (`Out.plainSets`, `Out.plainNull`) is off. -/
def Respelled.atRoot (r : Respelled) (st : Out) (p : Pointer) : Respelled :=
  { valueSets := if st.plainSets && p.isEmpty then none else r.valueSets
    nullability := if st.plainNull && p.isEmpty then false else r.nullability
    nullCertain := if st.plainNull && p.isEmpty then false else r.nullCertain
    oldAdmitsNull := if st.plainNull && p.isEmpty then false else r.oldAdmitsNull
    readsMembers := !(st.plainNull && p.isEmpty) }

/-- `Evidence` of a member of the list `k` that came or went, `null` being whether
it is exactly `{"type": "null"}` (`value::diff_aligned`). -/
def Respelled.evidence (r : Respelled) (k : String) (a : Aligned) (null : Bool) : Evidence :=
  let elsewhere := a.member.nullElsewhere && r.readsMembers
  { declaresProperties := a.member.declaresProperties
    acceptsNull := a.member.acceptsNull
    feedsUnevaluated := a.member.feedsUnevaluated
    assertsNothing := a.member.assertsNothing
    nullOnBothSides := unionKeys.contains k && match a.member.place with
      | .old _ => null && (r.nullability || elsewhere)
      | _ => (r.oldAdmitsNull || elsewhere) &&
          (a.member.acceptsNull || a.new.any writesNull) }

/-- The keywords of a schema object pair in key order (`byKey`), those with an
aligned list among them. -/
def Sides.keys (s : Sides) : List String :=
  (s.old.map (·.1) ++ s.new.map (·.1) ++ s.lists.map (·.1)).eraseDups.mergeSort
    fun a b => decide (a ≤ b)

/-- Keeps one of each change from `start` on (`value::drop_repeats`): the union a
schema is reduced to one member of and that member are both reported at the
schema's own pointer. -/
def dropRepeats (start : Nat) : W Unit :=
  modify fun out =>
    let facts := out.facts.toList
    { out with facts := (facts.take start ++ (facts.drop start).eraseDups).toArray }

/-- Whether the walk is at the walked schema itself and may not compare it with one
member of a union. -/
def Out.refuses (out : Out) (p : Pointer) : Bool := out.refuseRoot && p.isEmpty

/-- The value sets compared as an `enum` at `p` (`value::diff_members`). -/
def Respelled.emitSets (r : Respelled) (p : Pointer) : W Unit := do
  match r.valueSets with
  | some (a, b) =>
    for x in a do
      if !b.contains x then emit (p ++ ["enum", setSegment x]) (.removed x)
    for y in b do
      if !a.contains y then emit (p ++ ["enum", setSegment y]) (.added y)
  | none => pure ()

/-- An object's entries in key order. -/
def byKey (kvs : List (String × J)) : List (String × J) :=
  kvs.mergeSort fun a b => decide (a.1 ≤ b.1)

/-- Whether a one-sided expansion is refused here, and otherwise counts it:
refused once `maxResolveDepth` expansions are on the chain, or once the walk
has used its `walkBudget` (`PairResolver::local`). A refused
reference is compared as written (`plain`), which reports its `$ref` added
or removed. The budget is spent in walk order: objects key by key in key
order, arrays by index, depth first. -/
def spent (chain : List (Pointer × J × J)) : W Bool := do
  let out ← get
  if chain.length ≥ maxResolveDepth || out.room == 0 then return true
  set { out with used := out.used + inlinedPerExpansion }
  return false

/-- The two `const`s of an object, already settled (`localConsts`), compared as
JSON. -/
def constCmp (p : Pointer) (consts : Option J × Option J) : W Unit := do
  match consts with
  | (some a, some b) => rawCmp .opaq p a b
  | (some a, none) => emit p (.removed a)
  | (none, some b) => emit p (.added b)
  | (none, none) => pure ()

/-- Changes at and beneath `p` fail closed (`Out.closed`). -/
def closeAt (p : Pointer) : W Unit :=
  modify fun out => { out with closed := out.closed.push p }

/-- What is in force at and beneath `p` is not certain (`LocalWalk::leave_open`). -/
def leaveOpen (p : Pointer) : W Unit :=
  modify fun out => { out with unclear := out.unclear.push p, siblingsUnclear := true }

/-- The same for the bounds of the ends `es` of the schema at `p`. -/
def leaveEndsOpen (p : Pointer) (es : List Bounds.End) : W Unit :=
  modify fun out => { out with
    unclear := out.unclear ++ (es.flatMap (·.keywords)).toArray.map fun k => p ++ [k] }

/-- `pair::keep_written`: the bounds of `written` whose end `records` does not report. -/
def keepWritten (p : Pointer) (written : Written) (records : List (String × Move × Finding)) :
    W Unit := do
  if (← get).asWritten then return
  for (k, o, n, m, f) in unreported written (records.map (·.1)) do
    emit (p ++ [k]) (.bounded o n m f)

/-- Whether a change at `p` fails closed in a walk that closed `closed`. -/
def closedAt (closed : Array Pointer) (p : Pointer) : Bool :=
  closed.any (·.isPrefixOf p)

mutual

/-- Compares `o` and `n` at `p` (a `node` of the schema grammar), resolving
references by the three rules in the header. `chain` holds the value pairs
a one-sided expansion produced on the way here: the walk is a function of
the pair it compares, so meeting one again means the rest repeats
periodically (see `expand`; the Rust's name-keyed cut before #187 instead
compared a literal `$ref` against an expansion). `written`: the bounds of the pair as
each side writes them, siblings first, where a reference with siblings that leave open
what is in force was expanded. -/
partial def go (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) (written : Option Written := none) : W Unit := do
  -- Outside the grammar a reference is not a schema use (#186): each side
  -- is inlined as it was before #181 and compared as plain JSON, at this
  -- owner, where `locate` rates everything Review.
  if outsideGrammar node then
    match node, o, n with
    | .set _, .arr xs, .arr ys => setCmp os ns p xs ys
    | _, _, _ =>
      -- What canonicalisation did not reach is plain data.
      let k := if (← get).asWritten then "" else p.getLast?.getD ""
      let (a, b) ← opaquePair os ns p k o n
      rawCmp node p a b
    return
  -- A schema and a union it became one member of, or was one of (#281). It comes
  -- before references are followed, since the member may be the reference.
  if node == .schema then
    if let (.obj ok, .obj nk) := (o, n) then
      if !(← get).refuses p then
        if let some sides := collapse os ns ok nk then
          if p.isEmpty then modify fun out => { out with collapsedRoot := true }
          schemaFields os ns chain p sides
          return
  let ro := if node == .schema then os.declRef? o else none
  let rn := if node == .schema then ns.declRef? n else none
  match ro, rn with
  | some (x, so), some (y, sn) =>
    -- Of a bound the stricter one is in force, so the keywords of one end go together.
    let ends := Vimanam.Bounds.allEnds.filter fun e =>
      !(endFields e so).isEmpty || !(endFields e sn).isEmpty
    let overlay := (so.map (·.1) ++ sn.map (·.1) ++ ends.flatMap (·.keywords)).eraseDups
    let bounds := ends.map (boundPair os ns x y so sn)
    -- Beneath a pair that took a keyword from a target, two overlays can
    -- hand each other's targets back for ever. So there a pair counts as an
    -- expansion does: met again it repeats and reports nothing more, and once
    -- refused its siblings are compared as written, closed, and hide nothing
    -- of the targets (no mask).
    let hides := (sortDedup overlay).filter fun k =>
      !bounds.any fun b => !b.hidesTarget && b.end_.keywords.contains k
    let visibleBound := bounds.any (!·.hidesTarget)
    let isOpen := !overlay.isEmpty && areUnclear os ns x y so sn
    let outerUnclear := (← get).siblingsUnclear
    let nested := (← get).filled && !overlay.isEmpty
    if nested && (chain.any fun (_, a, b) => a == o && b == n) then
      modify fun out => { out with
        hops := out.hops.push
          ⟨p, x, y, hides, visibleBound, out.mayOverlap, out.inMember, out.siblingsUnclear || isOpen⟩
        cuts := out.cuts.push p }
      return
    let refused ← if nested then spent chain else pure false
    if refused then closeAt p
    else
      if isOpen then leaveOpen p
      leaveEndsOpen p ((bounds.filter (·.isOpen)).map (·.end_))
    let chain := if nested then (p, o, n) :: chain else chain
    let isBound (k : String) := (Vimanam.Bounds.endOf? k).isSome
    let mask := if refused then [] else overlay.filter (!isBound ·)
    let keys := sortDedup (overlay.filter (!isBound ·))
    let taken (s : Side) (name : String) (sib : List (String × J)) (k : String) : Option J :=
      sib.lookup k <|> if refused then none else s.resolvedKey name k
    -- In key order, as everywhere: the expansion budget is spent in walk
    -- order, so both implementations must walk alike.
    -- The effective objects the Rust compares (`local_maps` over
    -- `old_effective`/`new_effective`), for the rules that read two keywords.
    -- The reference itself stays a keyword of the object (the Rust keeps a
    -- `$ref` marker on both sides): it can reject `null`.
    let eff (s : Side) (name : String) (sib : List (String × J)) (bound : BoundPair → List (String × J)) :
        List (String × J) :=
      let filled := (sortDedup mask).filterMap fun k =>
        if (sib.lookup k).isSome then none else (taken s name sib k).map (k, ·)
      ("$ref", .str "") :: if refused then sib
        else sib.filter (!isBound ·.1) ++ filled ++ bounds.flatMap bound
    -- A sibling `type` without `null` beside a nullable target (`take_null_away`).
    let exclusive := (excludesNull so, excludesNull sn)
    let accepts (s : Side) (name : String) := s.resolvedKey name "nullable" == some (.bool true)
    let both := accepts os x && accepts ns y
    let setNull (excluded : Bool) (kvs : List (String × J)) :=
      if refused || exclusive == (false, false) then kvs
      else if excluded then kvs.filter (·.1 != "nullable")
      else if both then kvs.filter (·.1 != "nullable") ++ [("nullable", .bool true)]
      else kvs
    let (eo, en) := (setNull exclusive.1 (eff os x so (·.old)), setNull exclusive.2 (eff ns y sn (·.new)))
    -- What the bounds are read beside, which is compared elsewhere (`bounds::note`).
    let context (s : Side) (name : String) (kvs : List (String × J)) :=
      besideKeys.filterMap fun k => match kvs.lookup k, s.resolvedKey name k with
        | some v, _ => some (k, v)
        | none, some v => if weight v ≤ besideLimit then some (k, v) else none
        | none, none => none
    let beside := if refused then none else some (context os x eo, context ns y en)
    if isOpen && !refused then
      let plain := p.isEmpty && (← get).plainBounds
      let records := boundRecords plain eo en (eo.lookup "const", en.lookup "const") beside
      keepWritten p (os.writtenBounds x so ends, ns.writtenBounds y sn ends) records
    let outer := (← get).filled
    let fills := !refused && keys.any fun k =>
      ((so.lookup k).isNone && (taken os x so k).isSome) ||
      ((sn.lookup k).isNone && (taken ns y sn k).isSome)
    if fills then modify fun out => { out with filled := true }
    -- `$ref` is the same on both sides, so it is in the objects for the rules only.
    schemaFields os ns chain p (alignLists os ns { old := eo, new := en }) beside
    modify fun out => { out with
      filled := outer
      siblingsUnclear := outerUnclear
      hops := out.hops.push
        ⟨p, x, y, if refused then [] else hides, !refused && visibleBound, out.mayOverlap, out.inMember, out.siblingsUnclear⟩ }
  | some (x, so), none =>
    if n.isObj then
      if ← spent chain then
        closeAt p
        plain os ns chain node p o n
      else
        if os.unparsed.contains x then closeAt p
        let (merged, opened, silent) := os.laidUnder (os.target x) so n true
        let other := match n with | .obj kvs => kvs | _ => []
        let isOpen := os.isUnclear x so
        let outer := (← get).siblingsUnclear
        leaveEndsOpen p opened
        if isOpen then leaveOpen p
        let ends := if isOpen then allEnds else silent
        expand os ns chain node p merged n <| firstWritten written <|
          if ends.isEmpty then none else some (os.writtenBounds x so ends, ends.flatMap (endFields · other))
        modify fun out => { out with siblingsUnclear := outer }
    -- `true` is `{}`, but it is not compared with the target.
    else plain os ns chain node p (if n == .bool true then os.readRef o else o) n
  | none, some (y, sn) =>
    if o.isObj then
      if ← spent chain then
        closeAt p
        plain os ns chain node p o n
      else
        if ns.unparsed.contains y then closeAt p
        let (merged, opened, silent) := ns.laidUnder (ns.target y) sn o false
        let other := match o with | .obj kvs => kvs | _ => []
        let isOpen := ns.isUnclear y sn
        let outer := (← get).siblingsUnclear
        leaveEndsOpen p opened
        if isOpen then leaveOpen p
        let ends := if isOpen then allEnds else silent
        expand os ns chain node p o merged <| firstWritten written <|
          if ends.isEmpty then none else some (ends.flatMap (endFields · other), ns.writtenBounds y sn ends)
        modify fun out => { out with siblingsUnclear := outer }
    else plain os ns chain node p o (if o == .bool true then ns.readRef n else n)
  | none, none =>
    if let (some written, .obj ok, .obj nk) := (written, o, n) then
      let plain := p.isEmpty && (← get).plainBounds
      keepWritten p written (boundRecords plain ok nk (ok.lookup "const", nk.lookup "const"))
    plain os ns chain node p o n

/-- Continues after a one-sided expansion produced `(o, n)`. A pair met
again at the same pointer is an alias loop (`X = {"$ref": X, ...}`) that
expansion makes no progress on: its value is the fixpoint, the siblings
without the `$ref`. A pair met again deeper repeats periodically from there:
nothing more is reported. -/
partial def expand (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) (written : Option Written := none) : W Unit :=
  match chain.find? fun (_, a, b) => a == o && b == n with
  | none => go os ns ((p, o, n) :: chain) node p o n written
  | some (q, _, _) =>
    if q == p then
      plain os ns chain node p (os.dropRef o) (ns.dropRef n)
    else modify fun out => { out with cuts := out.cuts.push p }

/-- The keywords of a schema object pair, some of them aligned, in key order. -/
partial def schemaFields (os ns : Side) (chain : List (Pointer × J × J)) (p : Pointer)
    (s : Sides) (beside : Option (List (String × J) × List (String × J)) := none) : W Unit := do
  let st ← get
  let consts ← localConsts os ns p s.old s.new
  let r := (respelled consts s).atRoot st p
  let bounds := boundRecords (p.isEmpty && st.plainBounds) s.old s.new consts beside
  if p.isEmpty && !st.collapsedRoot && !st.refuseRoot then
    let kept := st.facts.toList.filterMap fun (q, _) => q.head?
    let found := (unreported (s.old, s.new) (bounds.map (·.1) ++ kept)).map fun (k, o, n, m, f) =>
      ([k], Ch.bounded o n m f)
    modify fun out => { out with unreported := found.toArray }
  r.emitSets p
  let start := (← get).facts.size
  -- In key order (`byKey`), as the Rust walks: see `spent`.
  for k in s.keys do
    if r.skips k || (k == "$ref" && s.old.lookup k == some (.str "")) then pure ()
    else if k == "const" then constCmp (p ++ [k]) consts
    else if (Vimanam.Bounds.endOf? k).isSome then
      -- A bound that is not in the list says nothing, or nothing more.
      match bounds.lookup k with
      | none => pure ()
      | some (.unknown, .none) =>
        goOpt os ns chain (Node.schema.child k) (p ++ [k]) (s.old.lookup k) (s.new.lookup k)
      | some (m, f) => emit (p ++ [k]) (.bounded (s.old.lookup k) (s.new.lookup k) m f)
    else match s.lists.lookup k with
      | some members => goMembers os ns chain p k r members
      | none => goOpt os ns chain (Node.schema.child k) (p ++ [k]) (s.old.lookup k) (s.new.lookup k)
  if s.lists.any fun (_, ms) => ms.any (·.member.place == .whole) then dropRepeats start

/-- An aligned list (`value::diff_aligned`): each pair is compared, at the index
the member has in the new list or, for a schema that is all that is left of a
union, at `p` itself; a member of one side is one change. -/
partial def goMembers (os ns : Side) (chain : List (Pointer × J × J)) (p : Pointer) (k : String)
    (r : Respelled) (members : List Aligned) : W Unit := do
  for a in members do
    let q := match a.member.index? with
      | some i => p ++ [k, toString i]
      | none => p
    let st ← get
    let start := st.facts.size
    modify fun out => { out with
      mayOverlap := st.mayOverlap || a.member.mayOverlap, inMember := true }
    match a.old, a.new with
    | some x, some y => go os ns chain .schema q x y
    | some x, none =>
      let null := isNullType x && unionKeys.contains k
      if !(null && r.nullCertain) then emit q (.removed x (r.evidence k a null))
    | none, some y =>
      let null := isNullType y && unionKeys.contains k
      if !(null && r.nullCertain) then emit q (.added y (r.evidence k a null))
    | none, none => pure ()
    modify fun out => { out with
      mayOverlap := st.mayOverlap
      inMember := st.inMember
      facts := if a.member.mayOverlap then
          (out.facts.toList.take start ++
            -- What the flag told apart may be one change now (`drop_repeats`).
            ((out.facts.toList.drop start).map fun f =>
              (f.1, Ch.overlapping f.1 f.2)).eraseDups).toArray
        else out.facts }

/-- One key present on either side (`diff_nodes`' object case). -/
partial def goOpt (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : Option J) : W Unit :=
  match o, n with
  | some a, some b => go os ns chain node p a b
  | some a, none =>
    match emptyCounterpart node a with
    | some e => go os ns chain node p a e
    | none => emit p (.removed a)
  | none, some b =>
    match emptyCounterpart node b with
    | some e => go os ns chain node p e b
    | none => emit p (.added b)
  | none, none => pure ()

/-- `diff_nodes` at a schema position, with the assertion-class rows (#167).

Three steps, in this order, and the first two are the whole of the class layer:

1. **No fact when nothing changed.** Two values whose canonical forms are equal
   (`true` ↔ `{}`, `false` ↔ `{"not": {}}`) are one assertion, and two values
   that both accept nothing allow the same instances. A respelling is the
   ordinary equality case, not a suppression rule.
2. **One record when no keyword can name the change.** `classVerdicts` is the
   same function the severity tables read, so the walk and the tables cannot
   disagree about the shape, the position or the verdict: a pair one side of
   which accepts nothing is one record at the pointer, and a one-sided
   `additionalProperties` record is one record at the keyword.
3. **The keyword rows otherwise.** A pair with both sides present and neither
   `never` is compared key by key, `additionalProperties` included. A boolean
   side is replaced by its object form here and *only* here, so the pair
   reaches the key walk; every record still carries the value as written,
   because the recursion is on the original children and the fall-through
   payloads are `o`/`n`. -/
partial def plain (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) : W Unit := do
  match node with
  | .schema =>
    if (o.isBool || n.isBool) && canonAssertion o == canonAssertion n then return
    if assertion o == .never && assertion n == .never then return
    if (classVerdicts p (.changed (o.valAt p) (n.valAt p))).isSome then
      emit p (.changed o n)
    else if schemaShaped o && schemaShaped n then
      plainCore os ns chain node p (objectForm o) (objectForm n)
    else match o, n with
      -- No schema, but compared by index all the same (a tuple `items`, or an
      -- entry that is no schema): each element is a value.
      | .arr _, .arr _ => plainCore os ns chain node p o n
      | _, _ => if o == n then pure () else emit p (.changed o n)
  | _ => plainCore os ns chain node p o n

/-- `diff_nodes` without references, noting where canonicalisation did not
reach (`canonReaches`). -/
partial def plainCore (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) : W Unit := do
  let outer := (← get).asWritten
  let isList := match node with | .schemaList _ => true | _ => false
  if (node == .propertyMap || isList) && !canonReaches (p.getLast?.getD "") o then
    modify fun out => { out with asWritten := true }
  plainNode os ns chain node p o n
  modify fun out => { out with asWritten := outer }

/-- Objects key-wise, sets as sets, unions of which one side is empty whole, other
arrays by index, scalars by equality. -/
partial def plainNode (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) : W Unit := do
  match o, n with
  | .obj ok, .obj nk =>
    if node == .schema then
      schemaFields os ns chain p (alignLists os ns { old := ok, new := nk })
    else
      for (k, ov) in byKey ok do
        goOpt os ns chain (node.child k) (p ++ [k]) (some ov) (nk.lookup k)
      for (k, nv) in byKey nk do
        if (ok.lookup k).isNone then goOpt os ns chain (node.child k) (p ++ [k]) none (some nv)
  | .arr xs, .arr ys =>
    match node with
    | .set _ =>
      for x in xs do
        if !ys.contains x then emit (p ++ [setSegment x]) (.removed x)
      for y in ys do
        if !xs.contains y then emit (p ++ [setSegment y]) (.added y)
    | _ =>
      -- `anyOf: []`, which is no valid schema.
      if node == .schemaList .alternative && xs.isEmpty != ys.isEmpty then
        emit p (.changed o n)
        return
      let common := min xs.length ys.length
      for i in [0:common] do
        go os ns chain (node.child (toString i)) (p ++ [toString i]) xs[i]! ys[i]!
      for i in [common:xs.length] do
        emit (p ++ [toString i]) (.removed xs[i]!)
      for i in [common:ys.length] do
        emit (p ++ [toString i]) (.added ys[i]!)
  | _, _ => if o == n then pure () else emit p (.changed o n)

end

/-- `/…/required/name` → `/…/properties/name`. -/
def requiredMemberPointer (p : Pointer) : Pointer :=
  match p.reverse with
  | name :: _ :: rest => (name :: "properties" :: rest).reverse
  | _ => p

/-- `diff::value_changes`' rule: a `required` member removed together with
its property is not reported separately. Applied per comparison scope. -/
def suppress (fs : List (Pointer × Ch)) : List (Pointer × Ch) :=
  let removedProps := fs.filterMap fun (p, c) =>
    match c with
    | .removed _ _ => if locate p == .property then some p else none
    | _ => none
  fs.filter fun (p, c) =>
    match c with
    | .removed _ _ =>
      !(locate p == .requiredElement && removedProps.any (· == requiredMemberPointer p))
    | _ => true

/-- Each change with what is not certain about it (`components::Found::mark`). -/
def Out.marked (out : Out) : Out :=
  { out with facts := out.facts.map fun (p, c) =>
      (p, if closedAt out.unclear p then c.overlaid p else c) }

/-- One local walk from the root of two schemas. -/
def walk (os ns : Side) (o n : J) : Out :=
  ((go os ns [] .schema [] o n).run {}).2.marked

/-- `walk` with the chosen respelling rules off at the root
(`value::plain_root_keywords`, `components::Seen`). -/
def walkPlain (os ns : Side) (o n : J) (sets null : Bool) (refuse : Bool := false)
    (bounds : Bool := false) : Out :=
  ((go os ns [] .schema [] o n).run
    { plainSets := sets, plainNull := null, refuseRoot := refuse, plainBounds := bounds }).2.marked

end Vimanam.RefDiff
