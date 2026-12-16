/-
# The local comparison walk (#181, #186, #187, #188)

The reported change `Ch`, a hop `Hop`, the walk's output `Out`, and the
three-rule walk `go` (hop, one-sided expansion, as written) with its helpers:
the plain comparison `plain`/`rawCmp`, the set comparison `setCmp`, the
expansion cut `expand`, and the `required` suppression `suppress`. Split out
of `RefDiff.lean`; the module doc there states the whole specification.
-/
import VimanamProofs.RefDiffRefs

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Kind Node Loc locate Val classVerdicts)

/-! ## Changes and the local walk -/

/-- A reported change. `retargeted` is the Review fact a reached pair of
differently named components gets. -/
inductive Ch where
  | added (v : J)
  | removed (v : J)
  | changed (a b : J)
  | retargeted (old new : String)
  deriving Inhabited, Repr

instance : BEq Ch where
  beq
    | .added a, .added b => a == b
    | .removed a, .removed b => a == b
    | .changed a b, .changed c d => a == c && b == d
    | .retargeted a b, .retargeted c d => a == c && b == d
    | _, _ => false

/-- The severity table's view of a change at `p`. At a schema position a value
is its assertion class, so `true` and `{}` are one value and `false` and
`{"not": {}}` are one value (#167); at a data position it is the value itself.
A retarget is a change of `$ref`, which no keyword names. -/
def Ch.kindAt (p : Pointer) : Ch → Kind
  | .added v => .added (v.valAt p)
  | .removed v => .removed (v.valAt p)
  | .changed a b => .changed (a.valAt p) (b.valAt p)
  | .retargeted _ _ => .changed .other .other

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
  deriving Inhabited, Repr

/-- What one local walk found. -/
structure Out where
  facts : Array (Pointer × Ch) := #[]
  hops : Array Hop := #[]
  /-- Where a one-sided expansion was cut (the rest repeats periodically). -/
  cuts : Array Pointer := #[]
  /-- One-sided expansions made so far (`expansionBudget`). -/
  expansions : Nat := 0
  /-- Where a change fails closed at and beneath (`Severity.failClosed`): a
  one-sided reference refused past the budget or the chain cap, and a
  one-sided expansion of a `definitions` entry that does not deserialise. -/
  closed : Array Pointer := #[]
  /-- The value-set rule is off at the root (`value::plain_root_keywords`):
  the walk of a component's root as a use sees it through an overlay that
  voids the rule (`voidsSets`). Set once, by `walkPlain`. -/
  plainSets : Bool := false
  /-- The same for the nullability rule (`voidsNull`). -/
  plainNull : Bool := false

abbrev W := StateM Out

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

/-- `diff_nodes` with no references left: objects key-wise, sets as sets,
other arrays by index, scalars by equality. Used beneath a position the
schema grammar does not know (`Node.opaq`, `Node.set`), where nothing is a
schema any more. -/
partial def rawCmp (node : Node) (p : Pointer) (o n : J) : W Unit := do
  match o, n with
  | .obj ok, .obj nk =>
    for (k, ov) in ok do
      match nk.lookup k with
      | some nv => rawCmp (node.child k) (p ++ [k]) ov nv
      | none => emit (p ++ [k]) (.removed ov)
    for (k, nv) in nk do
      if (ok.lookup k).isNone then emit (p ++ [k]) (.added nv)
  | .arr xs, .arr ys =>
    match node with
    | .set _ =>
      for x in xs do
        if !ys.contains x then emit (p ++ [setSegment x]) (.removed x)
      for y in ys do
        if !xs.contains y then emit (p ++ [setSegment y]) (.added y)
    | _ =>
      let common := min xs.length ys.length
      for i in [0:common] do
        rawCmp (node.child (toString i)) (p ++ [toString i]) xs[i]! ys[i]!
      for i in [common:xs.length] do
        emit (p ++ [toString i]) (.removed xs[i]!)
      for i in [common:ys.length] do
        emit (p ++ [toString i]) (.added ys[i]!)
  | _, _ => if o == n then pure () else emit p (.changed o n)

/-- Whether the walk is at a position the schema grammar does not know: a
`Node.opaq` or `Node.set` node. It is entered only from a schema node
(`Node.child`), so `p`'s last token is the keyword that left the grammar. -/
def outsideGrammar : Node → Bool
  | .opaq | .set _ => true
  | _ => false

/-- `canonicalize_schema` at the outside-grammar keyword that inlining put a
value under, as the Rust canonicalises after inlining. The recursion follows
the same key lists as `canon`: the schema-map keys (`dependentSchemas`,
`$defs`, `definitions`) canonicalise each map value, the single-schema keys
(`if`, `then`, `else`, `contains`, `propertyNames`, `contentSchema`,
`unevaluatedProperties`, `unevaluatedItems`) canonicalise the value, and other
keys (a value such as `default`, an ordered list such as `dependentRequired`,
or an unknown keyword) are left untouched. -/
def canonOutside (p : Pointer) (j : J) : J :=
  match p.getLast? with
  | some k =>
    if k == "$defs" || k == "definitions" || k == "dependentSchemas" then
      match j with
      | .obj m => .obj (m.map fun (n, s) => (n, canon s))
      | _ => j
    else if schemaKeys.contains k then canon j
    else j
  | none => j

/-- Whether `j` holds a `$ref` object anywhere (`resolve::contains_ref`). -/
partial def hasRef : J → Bool
  | .obj kvs => (kvs.lookup "$ref").isSome || kvs.any fun (_, v) => hasRef v
  | .arr xs => xs.any hasRef
  | _ => false

/-- A `required`/`enum` set at `p` (`Node.set`). Its members are values (#186):

* a member written the same on both sides is in both; if it holds a
  reference, it is inlined per side and compared inside the member
  (`Node.opaq`, at `p/<member>/...`), where `locate` makes every change
  Review: the referenced component changed, not the set;
* a member only the old side writes is paired with the first unpaired member
  only the new side writes (both taken in the order of their JSON text) when
  either holds a reference and both inline to equal JSON values (nothing
  stripped or sorted: a member is a value, not a schema): the member was rewritten
  (a reference retargeted to an identical component, inlined, or
  extracted), not replaced. That is one change of the member at
  `p/<old member>`, which neither table has a row for (Review);
* every other member is added or removed whole, as `diff_sets` reports it,
  with the set's verdict. -/
def setCmp (os ns : Side) (p : Pointer) (xs ys : List J) : W Unit := do
  -- Paired in the order of their JSON text (keys sorted), so the pairing
  -- does not depend on how either side orders its set.
  let byText (zs : List J) := zs.mergeSort (fun a b => decide (a.render ≤ b.render))
  let oldOnly := byText (xs.filter fun x => !ys.contains x).eraseDups
  let newOnly := byText (ys.filter fun y => !xs.contains y).eraseDups
  -- Members are values: equal as JSON once inlined, with nothing dropped or
  -- sorted (schema canonicalisation would drop `description` and sort nested
  -- sets, which are part of a value).
  let same (x y : J) : Bool := (hasRef x || hasRef y) && os.inline [] x == ns.inline [] y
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
  for x in (xs.filter ys.contains).eraseDups do
    rawCmp .opaq (p ++ [setSegment x]) (os.inline [] x) (ns.inline [] x)

/-! ### Respelled keywords (#261, #266)

Two rules of `diff_nodes` read two keywords of one schema object together,
which no keyword row can do (`value::Respelled`). -/

/-- `value::admitted_values`: the finite set of values the `enum` and `const`
keywords of one schema object accept, the `enum` members narrowed to the `const`
value when both are written. `c` is the `const` as the Rust sees it after
localizing (`localConsts`). `none` when neither is present, when `enum` is not
an array, or when a value still holds a reference. -/
def admittedValues (kvs : List (String × J)) (c : Option J) : Option (List J) :=
  if (c.map hasRef).getD false then none
  else match kvs.lookup "enum", c with
    | none, none => none
    | none, some v => some [v]
    | some (.arr xs), none => if xs.any hasRef then none else some xs
    | some (.arr xs), some v => if xs.any hasRef then none else some (xs.filter (· == v))
    | some _, _ => none

/-- The two `const` values as the Rust's localized objects hold them
(`PairResolver::local`, `Role::Value`): written on both sides and not provably
equal, both are inlined; a one-sided `const`, or one equal on both sides over
unchanged components, stays as written. -/
def localConsts (os ns : Side) (ok nk : List (String × J)) : Option J × Option J :=
  match ok.lookup "const", nk.lookup "const" with
  | some a, some b =>
    if a == b && os.inline [] a == ns.inline [] b then (some a, some b)
    else (some (os.inline [] a), some (ns.inline [] b))
  | a, b => (a, b)

/-- `value::is_null_type`: a branch that is exactly `{"type": "null"}`. -/
def isNullType : J → Bool
  | .obj [("type", .str "null")] => true
  | _ => false

/-- `value::NULL_REJECTING`: keywords that can reject `null` whatever else the
object says. -/
def nullRejecting : List String :=
  ["type", "enum", "const", "allOf", "oneOf", "not", "$ref", "if", "$dynamicRef",
   "$recursiveRef"]

/-- `value::has_null_branch`. -/
def hasNullBranch (kvs : List (String × J)) (k : String) : Bool :=
  match kvs.lookup k with
  | some (.arr bs) => bs.any isNullType
  | _ => false

/-- `value::admits_null` (`NullBranch.positive`): the object writes
`nullable: true`, or an `anyOf` with a branch that is exactly
`{"type": "null"}` and no keyword that could still reject `null`. -/
def admitsNull (kvs : List (String × J)) : Bool :=
  (match kvs.lookup "nullable" with
   | some (.bool true) => true
   | _ => false) ||
  (hasNullBranch kvs "anyOf" && !(nullRejecting.any fun k => (kvs.lookup k).isSome))

/-- `value::may_admit_null` (`NullBranch.weak`): a `oneOf` branch that only
this side writes, with nothing else that could reject `null`. -/
def mayAdmitNull (kvs other : List (String × J)) : Bool :=
  (other.lookup "oneOf").isNone && hasNullBranch kvs "oneOf" &&
  ((kvs.lookup "anyOf").isNone || hasNullBranch kvs "anyOf") &&
  !(nullRejecting.any fun k => k != "oneOf" && (kvs.lookup k).isSome)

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

def respelled (os ns : Side) (ok nk : List (String × J)) : Respelled :=
  let shape (m : List (String × J)) := ((m.lookup "enum").isSome, (m.lookup "const").isSome)
  { valueSets :=
      if shape ok == shape nk && shape ok != (true, true) then none
      else
        let (co, cn) := localConsts os ns ok nk
        match admittedValues ok co, admittedValues nk cn with
        | some a, some b => some (a, b)
        | _, _ => none
    nullability := (admitsNull ok || mayAdmitNull ok nk) && (admitsNull nk || mayAdmitNull nk ok) }

/-- `value::Respelled::skips`. -/
def Respelled.skips (r : Respelled) (k : String) : Bool :=
  ((k == "enum" || k == "const") && r.valueSets.isSome) || (k == "nullable" && r.nullability)

/-- The rules as they apply at `p` in this walk: at the root, a rule the
walk was started without (`Out.plainSets`, `Out.plainNull`) is off. -/
def Respelled.atRoot (r : Respelled) (st : Out) (p : Pointer) : Respelled :=
  { valueSets := if st.plainSets && p.isEmpty then none else r.valueSets
    nullability := if st.plainNull && p.isEmpty then false else r.nullability }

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
has made `expansionBudget` of them (`PairResolver::local`). A refused
reference is compared as written (`plain`), which reports its `$ref` added
or removed. The budget is spent in walk order: objects key by key in key
order, arrays by index, depth first. -/
def spent (chain : List (Pointer × J × J)) : W Bool := do
  let out ← get
  if chain.length ≥ maxResolveDepth || out.expansions ≥ expansionBudget then return true
  set { out with expansions := out.expansions + 1 }
  return false

/-- Changes at and beneath `p` fail closed (`Out.closed`). -/
def closeAt (p : Pointer) : W Unit :=
  modify fun out => { out with closed := out.closed.push p }

/-- Whether a change at `p` fails closed in a walk that closed `closed`. -/
def closedAt (closed : Array Pointer) (p : Pointer) : Bool :=
  closed.any (·.isPrefixOf p)

mutual

/-- Compares `o` and `n` at `p` (a `node` of the schema grammar), resolving
references by the three rules in the header. `chain` holds the value pairs
a one-sided expansion produced on the way here: the walk is a function of
the pair it compares, so meeting one again means the rest repeats
periodically (see `expand`; the Rust's name-keyed cut before #187 instead
compared a literal `$ref` against an expansion). -/
partial def go (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) : W Unit := do
  -- Outside the grammar a reference is not a schema use (#186): each side
  -- is inlined as it was before #181 and compared as plain JSON, at this
  -- owner, where `locate` rates everything Review.
  if outsideGrammar node then
    match node, o, n with
    | .set _, .arr xs, .arr ys => setCmp os ns p xs ys
    | _, _, _ => rawCmp node p (canonOutside p (os.inline [] o)) (canonOutside p (ns.inline [] n))
    return
  let ro := if node == .schema then os.declRef? o else none
  let rn := if node == .schema then ns.declRef? n else none
  match ro, rn with
  | some (x, so), some (y, sn) =>
    let mask := so.map (·.1) ++ (sn.map (·.1)).filter (fun k => !(so.any (·.1 == k)))
    -- In key order, as everywhere: the expansion budget is spent in walk
    -- order, so both implementations must walk alike.
    -- The effective objects the Rust compares (`local_maps` over
    -- `old_effective`/`new_effective`), for the rules that read two keywords.
    -- The reference itself stays a keyword of the object (the Rust keeps a
    -- `$ref` marker on both sides): it can reject `null`.
    let eff (s : Side) (name : String) (sib : List (String × J)) : List (String × J) :=
      ("$ref", .str "") :: sib ++ (sortDedup mask).filterMap fun k =>
        if (sib.lookup k).isSome then none else (s.resolvedKey name k).map (k, ·)
    let st ← get
    let r := (respelled os ns (eff os x so) (eff ns y sn)).atRoot st p
    r.emitSets p
    for k in sortDedup mask do
      if !r.skips k then
        goOpt os ns chain (node.child k) (p ++ [k])
          (so.lookup k <|> os.resolvedKey x k) (sn.lookup k <|> ns.resolvedKey y k)
    modify fun out => { out with hops := out.hops.push ⟨p, x, y, sortDedup mask⟩ }
  | some (x, so), none =>
    if n.isObj then
      if ← spent chain then
        closeAt p
        plain os ns chain node p o n
      else
        if os.unparsed.contains x then closeAt p
        expand os ns chain node p (merge (os.target x) so) n
    else plain os ns chain node p o n
  | none, some (y, sn) =>
    if o.isObj then
      if ← spent chain then
        closeAt p
        plain os ns chain node p o n
      else
        if ns.unparsed.contains y then closeAt p
        expand os ns chain node p o (merge (ns.target y) sn)
    else plain os ns chain node p o n
  | none, none => plain os ns chain node p o n

/-- Continues after a one-sided expansion produced `(o, n)`. A pair met
again at the same pointer is an alias loop (`X = {"$ref": X, ...}`) that
expansion makes no progress on: its value is the fixpoint, the siblings
without the `$ref`. A pair met again deeper repeats periodically from there:
nothing more is reported. -/
partial def expand (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) : W Unit :=
  match chain.find? fun (_, a, b) => a == o && b == n with
  | none => go os ns ((p, o, n) :: chain) node p o n
  | some (q, _, _) =>
    if q == p then
      plain os ns chain node p (if (os.declRef? o).isSome then dropRef o else o)
        (if (ns.declRef? n).isSome then dropRef n else n)
    else modify fun out => { out with cuts := out.cuts.push p }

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
    else emit p (.changed o n)
  | _ => plainCore os ns chain node p o n

/-- `diff_nodes` without references: objects key-wise, sets as sets, other
arrays by index, scalars by equality. -/
partial def plainCore (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) : W Unit := do
  match o, n with
  | .obj ok, .obj nk =>
    let st ← get
    let r := if node == .schema then (respelled os ns ok nk).atRoot st p else {}
    r.emitSets p
    -- In key order (`byKey`), as the Rust walks: see `spent`.
    for (k, ov) in byKey ok do
      if !r.skips k then
        goOpt os ns chain (node.child k) (p ++ [k]) (some ov) (nk.lookup k)
    for (k, nv) in byKey nk do
      if (ok.lookup k).isNone && !r.skips k then
        goOpt os ns chain (node.child k) (p ++ [k]) none (some nv)
  | .arr xs, .arr ys =>
    match node with
    | .set _ =>
      for x in xs do
        if !ys.contains x then emit (p ++ [setSegment x]) (.removed x)
      for y in ys do
        if !xs.contains y then emit (p ++ [setSegment y]) (.added y)
    | _ =>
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
    | .removed _ => if locate p == .property then some p else none
    | _ => none
  fs.filter fun (p, c) =>
    match c with
    | .removed _ =>
      !(locate p == .requiredElement && removedProps.any (· == requiredMemberPointer p))
    | _ => true

/-- One local walk from the root of two schemas. -/
def walk (os ns : Side) (o n : J) : Out :=
  ((go os ns [] .schema [] o n).run {}).2

/-- `walk` with the chosen respelling rules off at the root
(`value::plain_root_keywords`, `components::Seen`). -/
def walkPlain (os ns : Side) (o n : J) (sets null : Bool) : Out :=
  ((go os ns [] .schema [] o n).run { plainSets := sets, plainNull := null }).2

end Vimanam.RefDiff
