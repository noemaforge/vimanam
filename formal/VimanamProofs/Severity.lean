/-
# The `diff` severity rule table

Models `vimanam::diff::severity` (`src/diff/severity.rs`) and the two schema
tables it dispatches to, `request_schema_severity` (parameter and request-body
schemas: what the client sends) and `response_schema_severity` (what the
client receives), together with the schema-pointer grammar they classify
pointers with (`Node`, `locate`, `under_not`, `is_schema_position` in
`src/diff/value.rs`), the boolean-keyword helpers `became` and `at_default`,
the assertion-class rows (#167: `Assertion`, `classPair`, `boolClass`) and the
surface dispatch `severityOn` (#167: a webhook's direction is inverted).

The definitions are the Rust, rule for rule, in the Rust's match order, and
nothing else: the specification and the direction theorems live in
`Direction.lean`, so re-reading the table after a Rust change touches this
file only.

## Abstractions

* A JSON pointer is the list of its decoded reference tokens; the Rust's
  `split('/').skip(1)` and `decode_json_pointer_token` are not modelled (the
  oracle only generates tokens without `~` or `/`, and checks that).
* A JSON value is abstracted to what the table can observe, and what it can
  observe depends on the position (#167). At a *data* position (`default`, a
  `const`, an `enum` member, a `required` name) that is `true`, `false`,
  `null`, or anything else (`Val.other`). At a *schema* position it is also
  the value's **assertion class** (`Assertion`): an object can accept
  everything (`{}`, `{"default": 5}`) or nothing (`{"not": {}}`) without being
  a boolean, and the class is what decides whether a change has a keyword to
  name it. `Val.anySchema`/`Val.neverSchema` are that dimension;
  `Val.tru`/`Val.fls` keep their class too (`Val.assertion`), because a
  boolean's class does not depend on how it is spelled. The table never looks
  deeper than that.
* A member of `anyOf`/`oneOf` that came or went is also told apart by what it
  writes about `null` (`Val.nullOnly`, `Val.nullToo`), which #281's rows read.
* A change kind is `Added v`, `Removed v` or `Changed old new`. The differ
  (`diff_values`) never reports `Changed a a`; theorems that need this take
  `Kind.Wf`. A `type` that changed from one known set of types to another is
  `Kind.retyped`, which keeps the two things its row reads: whether a type came
  and whether one went (#282, `retype`).
* What the comparison found out beside the pointer and the values
  (`diff::Evidence`, #281) is `Evidence`, an argument that defaults to nothing
  found out: a statement about `requestSeverity p k` is about a change that its
  pointer and values describe in full. `Alignment.lean` states the rest.
* A `ComponentSchemaChanged` (#181) keeps its direction, `negated` flag and
  change; which component and which uses it reports are dropped. Its
  `unparsed` flag (#188) is `failClosed` applied to that verdict.
* `ParameterAdded`, `EndpointRemoved`, the media-type rows (#154) and the
  other structural changes keep only the fields `severity` reads (names, locations and statuses are
  dropped; an `operationId` is reduced to present or absent).

## Boundary

Not modelled, so not guaranteed here: how `diff_values` produces changes
(except the enum-keyword reporting in `EnumReport.lean`), `$ref` resolution
and canonicalisation, the suppression of the companion `required` removal in
`value_changes`, how `diff::components` finds shared components, their uses,
directions and `negated` reaches (`resolve::PairResolver::localize`),
endpoint matching and moves, the protobuf and GraphQL rule
tables (`src/contract/`), and the v2 JSON verdicts. How the members of a
composition are paired, and when a member may overlap another, is
`RefDiffAlign.lean`. The parser normalises a 3.1 `type` array before comparison:
`type: ["string"]` folds to `"string"` and reports nothing, and adding `"null"`
folds to `nullable: true`, which the nullable rows rate Non-breaking for a
request and Breaking for a response.

The legacy-row → v2-fact index map returned by `compare_aligned` and the CLI
accept-file overlay (`--accept`, `--strict-accept`) are outside this model.
Acceptance is post-processing that sets context fields on facts; it changes
neither the severity/removal rule tables nor their verdicts.
-/

namespace Vimanam.Severity

/-! ## The Rust's types -/

/-- `diff::Severity`. -/
inductive Severity
  | breaking
  | nonBreaking
  | review
  deriving DecidableEq, Repr

/-- Strictest exact use verdict; no matching use remains Review. -/
def namedTypeSeverity : List Severity → Severity
  | [] => .review
  | s :: ss => ss.foldl (fun a b => match a, b with
      | .breaking, _ | _, .breaking => .breaking
      | .review, _ | _, .review => .review
      | _, _ => .nonBreaking) s

/-- The assertion class of a schema-position value (JSON Schema 2020-12 §4.3.2):
*any* accepts every instance, *never* accepts none, and everything else is a
constraint. It decides one thing: whether a change is a change of assertion
class at all, which is the one thing no keyword names (#167). -/
inductive Assertion
  | any
  | never
  | constraint
  deriving DecidableEq, Repr

/-- A `serde_json::Value`, as far as the table can tell values apart, at either
kind of position. At a *data* position the constructors are the value itself
(`tru`, `fls`, `null`, `other`); at a *schema* position they are also its
assertion class (`anySchema`, `neverSchema`, `other`), because an object can
accept everything or nothing without being a boolean (#167). One type carries
both so a `Kind` can hold either, and the oracle spells a value the way its
pointer's domain writes it (`valNames`). -/
inductive Val
  | tru
  | fls
  | null
  | anySchema
  | neverSchema
  /-- A schema that accepts `null` and nothing else: `{"type": "null"}`
  (`value::is_null_type`). -/
  | nullOnly
  /-- A schema that writes `nullable: true` (`value::writes_null`), and neither
  accepts everything nor nothing. -/
  | nullToo
  | other
  deriving DecidableEq, Repr

/-- The assertion class of a value. A boolean's class does not depend on how it
is spelled — `true` is `{}` and `false` is `{"not": {}}` (JSON Schema 2020-12
§4.3.2) — so `tru` is *any* and `fls` is *never*, exactly as their object forms
are. `null` is an absent schema (a media type without one) and `other` is a
value the class map does not recognise; both are constraints, so a change to or
from one is left to the keyword rows. -/
def Val.assertion : Val → Assertion
  | .tru | .anySchema => .any
  | .fls | .neverSchema => .never
  | .null | .nullOnly | .nullToo | .other => .constraint

/-- `value::writes_null`: whether a member says itself that it accepts `null`. -/
def Val.writesNull : Val → Bool
  | .nullOnly | .nullToo => true
  | _ => false

/-- The table's view of an assertion class (#167). -/
def Val.ofAssertion : Assertion → Val
  | .any => .anySchema
  | .never => .neverSchema
  | .constraint => .other

/-- The boolean a value is, if it is one (`Value::Bool`). -/
def Val.bool? : Val → Option Bool
  | .tru => some true
  | .fls => some false
  | _ => none

/-- `diff::ValueChangeKind`. -/
inductive Kind
  | added (v : Val)
  | removed (v : Val)
  | changed (old new : Val)
  /-- A `type` keyword changed from one known set of types to another (#282):
  whether the new one has a type the old one had not, and the reverse. Both
  false is another spelling of one set (`number` and `integer | number`). -/
  | retyped (came went : Bool)
  /-- A bound (`Loc.bound`) that accepts values it refused before (`came`), or
  refuses values it accepted (`went`), as far as its record says (#284,
  `Bounds.lean`). Neither: another `pattern`, a value that is no bound, or one that
  refuses nothing the old version accepted. -/
  | rebounded (came went : Bool)
  deriving DecidableEq, Repr

/-! ## Sets of types (#282) -/

/-- The seven names a `type` keyword knows (JSON Schema 2020-12 §6.1.1). -/
inductive TypeName
  | integer
  | number
  | string
  | boolean
  | object
  | array
  | null
  deriving DecidableEq, Repr

/-- The kinds of instance they tell apart. A number is one of two: every
integer is a number. -/
inductive Instance
  | integer
  | fraction
  | string
  | boolean
  | object
  | array
  | null
  deriving DecidableEq, Repr

def allInstances : List Instance :=
  [.integer, .fraction, .string, .boolean, .object, .array, .null]

/-- Whether a type accepts an instance (`align::type_named`). -/
def TypeName.accepts : TypeName → Instance → Bool
  | .integer, .integer => true
  | .number, .integer | .number, .fraction => true
  | .string, .string => true
  | .boolean, .boolean => true
  | .object, .object => true
  | .array, .array => true
  | .null, .null => true
  | _, _ => false

/-- Whether a `type` keyword that names `ts` accepts an instance. -/
def accepts (ts : List TypeName) (i : Instance) : Bool := ts.any (·.accepts i)

/-- A `type` keyword that named `old` and names `new`. -/
def retype (old new : List TypeName) : Kind :=
  .retyped (allInstances.any fun i => accepts new i && !accepts old i)
    (allInstances.any fun i => accepts old i && !accepts new i)

/-- The kinds `diff_values` can emit: it skips equal values. -/
def Kind.Wf : Kind → Prop
  | .changed a b => a ≠ b
  | _ => True

/-- `diff::Evidence` (#281): what the comparison found out about a change beside
its pointer and its values. Everything here is in the change's record, and so
in its ID. -/
structure Evidence where
  /-- In or at a member of a `oneOf` that may match a value another member
  matches. -/
  mayOverlap : Bool := false
  /-- A member that accepts `null` came or went, and the other side accepts
  `null` as well. -/
  nullOnBothSides : Bool := false
  /-- The member of an `allOf` that came or went declares properties, or may. -/
  declaresProperties : Bool := false
  /-- The member of a union that came accepts `null`, or may, which its own
  keywords do not write (`Val.writesNull`): through a reference, a value, a union
  of its own, or because it says nothing about types. -/
  acceptsNull : Bool := false
  /-- The member of an `allOf` that came or went evaluates properties or items,
  or may, and a document writes the `unevaluated*` keyword that reads that. -/
  feedsUnevaluated : Bool := false
  /-- The member of an `allOf` that came or went refers to a schema that accepts
  everything. -/
  assertsNothing : Bool := false
  /-- A bound where it is not certain what is in force beside a `$ref` around it
  (#284, `RefDiffOverlay.lean`). -/
  siblingsUnclear : Bool := false
  deriving DecidableEq, Repr

instance (k : Kind) : Decidable k.Wf := by
  cases k <;> unfold Kind.Wf <;> infer_instance

/-- The same change seen from the other side: old and new swapped. -/
def Kind.swap : Kind → Kind
  | .added v => .removed v
  | .removed v => .added v
  | .changed a b => .changed b a
  | .retyped came went => .retyped went came
  | .rebounded came went => .rebounded went came

/-- `diff::value::Location`. -/
inductive Loc
  | type
  | requiredElement
  | enumElement
  | enum
  | property
  | additionalProperties
  | nullable
  | constValue
  /-- A member of `anyOf` or `oneOf`: one more of what is accepted (#283). -/
  | alternative
  /-- A member of `allOf`: one more thing that must hold (#283). -/
  | conjunct
  /-- A keyword that limits numbers, lengths or counts, `multipleOf`, `uniqueItems`
  or `pattern` (#284). -/
  | bound
  | other
  deriving DecidableEq, Repr

/-- `diff::value::Node` (`Opaque` is `opaq`: `opaque` is a Lean keyword). -/
inductive Node
  | schema
  | propertyMap
  | schemaList (element : Loc)
  | set (element : Loc)
  | opaq
  deriving DecidableEq, Repr

/-- A JSON pointer as its decoded reference tokens; `[]` is the root. -/
abbrev Pointer := List String

/-! ## The schema grammar (`src/diff/value.rs`) -/

/-- `Node::child`. -/
def Node.child : Node → String → Node
  | .schema, s =>
    match s with
    | "properties" | "patternProperties" => .propertyMap
    | "allOf" => .schemaList .conjunct
    | "oneOf" | "anyOf" => .schemaList .alternative
    | "prefixItems" => .schemaList .other
    | "items" | "additionalProperties" | "not" => .schema
    | "required" => .set .requiredElement
    | "enum" => .set .enumElement
    | _ => .opaq
  | .propertyMap, _ => .schema
  | .schemaList _, _ => .schema
  | .set _, _ => .opaq
  | .opaq, _ => .opaq

/-- A JSON Pointer array index: a non-empty run of decimal digits. This is the
only token that names an element of a composition list (`allOf`/`oneOf`/
`anyOf`/`prefixItems`), so `allOf/0` is an element and `allOf/not` is not. The
test is ASCII digits, as `serde_json` writes array indices. -/
def isIndex (s : String) : Bool :=
  !s.isEmpty && s.toList.all (fun c => c.isDigit)

/-- `Node::locate`. Only an index names a member of a composition. -/
def Node.locate : Node → String → Loc
  | .schema, s =>
    match s with
    | "type" => .type
    | "nullable" => .nullable
    | "enum" => .enum
    | "additionalProperties" => .additionalProperties
    | "const" => .constValue
    | "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" | "minLength"
    | "maxLength" | "minItems" | "maxItems" | "minProperties" | "maxProperties"
    | "uniqueItems" | "multipleOf" | "pattern" => .bound
    | _ => .other
  | .propertyMap, _ => .property
  | .set element, _ => element
  | .schemaList element, s => if isIndex s then element else .other
  | .opaq, _ => .other

/-- The node a pointer reaches from `n`. -/
def walk (n : Node) : Pointer → Node
  | [] => n
  | s :: ss => walk (n.child s) ss

/-- The loop of `locate`: `loc` is the location of the last segment so far. -/
def locateGo (n : Node) (loc : Loc) : Pointer → Loc
  | [] => loc
  | s :: ss => locateGo (n.child s) (n.locate s) ss

/-- `diff::value::locate`. -/
def locate (p : Pointer) : Loc := locateGo .schema .other p

/-- The loop of `under_not`. -/
def underNotGo (n : Node) : Pointer → Bool
  | [] => false
  | s :: ss => (n == .schema && s == "not") || underNotGo (n.child s) ss

/-- `diff::value::under_not`. -/
def underNot (p : Pointer) : Bool := underNotGo .schema p

/-! ## Schema positions (#167)

The class rows of the two tables apply at a *schema position* only, and the
predicate is one rule for both halves of the model: `diff::value::is_schema_position`
in the Rust, `schemaPosition` here. A pointer is a schema position when the node
it reaches through `Node.child` is a schema **and** every segment under a
composition list is an array index. -/

/-- The loop of `schemaPosition`: `true` while every segment under a
`schemaList` is an array index, then whether the node reached is a schema. -/
def schemaPosGo : Node → Pointer → Bool
  | n, [] => n == .schema
  | .schemaList _, s :: ss => isIndex s && schemaPosGo .schema ss
  | n, s :: ss => schemaPosGo (n.child s) ss

/-- `diff::value::is_schema_position`. A pointer is a schema position when the
node it reaches is a schema **and** every segment under a composition list is
an array index: `allOf/not` and `allOf/items` are not schema positions (`allOf`
holds a list, and `not` is not one of its elements), while `allOf/0` and
`anyOf/0/not` are. A pointer is already decoded tokens here, so the Rust's
leading-`/` rule is vacuous.

The grammar stops where the comparison walk stops. `$defs`, `dependentSchemas`,
`contains`, `propertyNames`, `if`/`then`/`else`, `unevaluatedProperties`,
`unevaluatedItems` and `contentSchema` hold schemas in JSON Schema, but
`Node.child` maps them to `opaq`, so a change inside one is compared as written
and is not a class change. Widening it is a change to the comparison model, not
to this predicate (`docs/openapi-31.md`, "Which pointers are schema
positions"). -/
def schemaPosition (p : Pointer) : Bool := schemaPosGo .schema p

/-! ## The tables (`src/diff/severity.rs`) -/

/-- `became`: the change moves a boolean keyword whose absent value is `dflt`
to `flag` (#184). Added counts only when `flag` is not the default (writing
the default changes nothing); changed counts when the new value is `flag`;
removed counts only when the old value was not `flag` and the default is
(dropping the keyword leaves its default). -/
def became (k : Kind) (flag dflt : Bool) : Bool :=
  match k with
  | .added v => v.bool? == some flag && flag != dflt
  | .changed _ v => v.bool? == some flag
  | .removed v =>
    match v.bool? with
    | some was => was != flag && dflt == flag
    | none => false
  | .retyped _ _ | .rebounded _ _ => false

/-- `at_default`: a boolean keyword written or dropped at its default value
`dflt`, which changes nothing (#184). -/
def atDefault (k : Kind) (dflt : Bool) : Bool :=
  match k with
  | .added v | .removed v => v.bool? == some dflt
  | .changed _ _ | .retyped _ _ | .rebounded _ _ => false

/-! ## The assertion-class rows (#167)

A schema-position value asserts something, and its class says whether that
something is *everything*, *nothing*, or a constraint (`Assertion`). Two of the
three changes the class can make are changes no keyword names, because the
keywords involved are the ones that were *not* written: a value that *becomes*
`never` and one that *leaves* `never`. Those are one record at the pointer.

**The record shape decides whether a class row may apply; the class decides
which row.** A `changed` record is a class pair only when one of its two sides
accepts nothing. A pair with both sides present and neither `never` has
keywords to compare at every position, `additionalProperties` included, so the
comparison reports those keys and the keyword rows rate them — which is what
keeps `{"type": "string"} → {}` the `type` row (Breaking in requests) rather
than a class "widening", and `{}` → `{"default": 5}` Review at `/default`. A
one-sided record is a class pair only at `additionalProperties`, whose absent
value *is* `any` (#184's carve-out); everywhere else it is the keyword's own
row, so `items` gaining `true` is the `items` row. -/

/-- The class pair a record stands for, or `none` when the keyword rows decide.
`ap` says whether the pointer is `additionalProperties`, the only keyword whose
absent value is *any*. -/
def classPair (ap : Bool) : Kind → Option (Assertion × Assertion)
  | .changed a b =>
    if a.assertion = .never || b.assertion = .never then some (a.assertion, b.assertion)
    else none
  | .added v => if ap then some (.any, v.assertion) else none
  | .removed v => if ap then some (v.assertion, .any) else none
  | .retyped _ _ | .rebounded _ _ => none

/-- The class rows, as `(request, response)`: one function for both columns, so
a record cannot be a class pair to one table and a keyword to the other.

* became `never`: Breaking for a request, Review for a response.
* left `never`: Review at `additionalProperties` (its #184 carve-out) and
  Non-breaking elsewhere; Review for a response.
* a one-sided record at `additionalProperties`: *any* → *any* is Non-breaking in
  both columns (the row writing or dropping `true` has had since #184), and any
  other pair is Review (the carve-out).

The last two arms are reachable only for a one-sided record, because
`classPair` never returns a two-sided pair with neither side `never`. -/
def boolClass (ap : Bool) (was now : Assertion) : Option (Severity × Severity) :=
  if now = .never && was ≠ .never then some (.breaking, .review)
  else if was = .never && now ≠ .never then
    some (if ap then (.review, .review) else (.nonBreaking, .review))
  else if ap then
    if was = .any && now = .any then some (.nonBreaking, .nonBreaking)
    else if was ≠ now then some (.review, .review)
    else none
  else none

/-- The class rows for one record: `pos` is whether the pointer is a schema
position (`schemaPosition`) and `ap` whether it is `additionalProperties`. Both
readers call this — the comparison walk, to decide whether to report one record
at the pointer, and the two severity tables, to rate the record they were
handed — so they cannot disagree about the shape, the position or the verdict.
The position guard is here rather than at a call site, so a class verdict
cannot be applied where the walk would not have applied it: `/default`,
`/const` and `/enum/<member>` are data to both readers. -/
def classAt (pos ap : Bool) : Kind → Option (Severity × Severity)
  | k =>
    if pos then
      match classPair ap k with
      | some (was, now) => boolClass ap was now
      | none => none
    else none

/-- The request column of `classAt`. -/
def classRequest (pos ap : Bool) (k : Kind) : Option Severity := (classAt pos ap k).map (·.1)

/-- The response column of `classAt`. -/
def classResponse (pos ap : Bool) (k : Kind) : Option Severity := (classAt pos ap k).map (·.2)

/-- The class rows for a record at `p`, or `none` when the keyword rows decide. -/
def classVerdicts (p : Pointer) (k : Kind) : Option (Severity × Severity) :=
  classAt (schemaPosition p) (decide (locate p = .additionalProperties)) k

/-! ## Sets of accepted values (#281, #282, #283) -/

/-- `set_rows`: the `(request, response)` rows of the changes that move a set of
accepted values as a whole, `none` for any other change.

* A changed `type`: Non-breaking in the direction in which nothing was lost
  (requests) or nothing came (responses), Breaking in the other. Names the table
  does not know, and the keyword written or dropped, are Breaking in both.
* A member of a union that has no partner is rated like an `enum` member, but for
  `null`: a response that starts to return it breaks its readers. Where the other
  side accepts `null` as well, that is left to a human.
* A member of an `allOf` that has no partner is a constraint that came or went,
  and none at all when it accepts everything. One that declares properties is also
  a property that came or went, whose rows say the opposite, so the direction the
  constraint alone would not call Breaking is Review.
* An `unevaluatedProperties` or `unevaluatedItems` that sees what such a member
  evaluates accepts more with it than without, so one that went may refuse a
  request, and one that came may let a response return more: Review.
* A bound that refuses more is Breaking for a request and Non-breaking for a
  response; one that refuses less is Non-breaking and Review; one that does both is
  Breaking and Review (#284). -/
def setRows (e : Evidence) : Loc → Kind → Option (Severity × Severity)
  | .type, .retyped came went =>
    some (if went then .breaking else .nonBreaking, if came then .breaking else .nonBreaking)
  | .type, _ => some (.breaking, .breaking)
  | .alternative, .added v =>
    some (.nonBreaking,
      if (v.writesNull || e.acceptsNull) && !e.nullOnBothSides then .breaking else .review)
  | .alternative, .removed v =>
    some (if v == .nullOnly && e.nullOnBothSides then .review else .breaking, .nonBreaking)
  | .conjunct, .added v =>
    if v.assertion = .any || e.assertsNothing then some (.nonBreaking, .nonBreaking)
    else some (if e.declaresProperties then .review else .breaking,
      if e.feedsUnevaluated then .review else .nonBreaking)
  | .conjunct, .removed v =>
    if v.assertion = .any || e.assertsNothing then some (.nonBreaking, .nonBreaking)
    else some (if e.declaresProperties || e.feedsUnevaluated then .review else .nonBreaking,
      .breaking)
  | .bound, .rebounded came went =>
    some (if went then .breaking else if came then .nonBreaking else .review,
      if came then .review else if went then .nonBreaking else .review)
  | _, _ => none

/-- The match of `request_row`, after the class rows and the set rows. -/
def requestKeyword : Loc → Kind → Severity
  | .requiredElement, .added _ => .breaking
  | .requiredElement, .removed _ => .nonBreaking
  | .constValue, .added _ => .breaking
  | .constValue, .removed _ => .nonBreaking
  | .constValue, .changed _ _ => .breaking
  | .property, .removed _ => .breaking
  | .property, .added _ => .nonBreaking
  | .enumElement, .removed _ => .breaking
  | .enumElement, .added _ => .nonBreaking
  | .enum, .added _ => .breaking
  | .enum, .removed _ => .nonBreaking
  | .additionalProperties, k =>
    if atDefault k true then .nonBreaking
    else if became k false true then .breaking
    else .review
  | .nullable, k =>
    if atDefault k false then .nonBreaking
    else if became k true false then .nonBreaking
    else if became k false false then .breaking
    else .review
  | _, _ => .review

/-- The set rows, then the keyword rows, of a request. -/
def requestRule (l : Loc) (k : Kind) (e : Evidence := {}) : Severity :=
  ((setRows e l k).map (·.1)).getD (requestKeyword l k)

/-- `request_row`. `under_not` comes first (a class change beneath a `not` is
Review too), then the class rows, then the set rows, then the keyword rows. -/
def requestRow (p : Pointer) (k : Kind) (e : Evidence := {}) : Severity :=
  if underNot p then .review
  else (classRequest (schemaPosition p) (decide (locate p = .additionalProperties)) k).getD
    (requestRule (locate p) k e)

/-- The match of `response_row`, after the class rows and the set rows. -/
def responseKeyword : Loc → Kind → Severity
  | .property, .removed _ => .breaking
  | .property, .added _ => .nonBreaking
  | .constValue, .added _ => .nonBreaking
  | .constValue, .removed _ => .review
  | .constValue, .changed _ _ => .review
  | .enumElement, .removed _ => .nonBreaking
  | .enumElement, .added _ => .review
  | .enum, .removed _ => .review
  | .enum, .added _ => .nonBreaking
  | .requiredElement, .removed _ => .breaking
  | .requiredElement, .added _ => .nonBreaking
  | .additionalProperties, k => if atDefault k true then .nonBreaking else .review
  | .nullable, k =>
    if atDefault k false then .nonBreaking
    else if became k true false then .breaking
    else if became k false false then .nonBreaking
    else .review
  | _, _ => .review

/-- The root check of `response_schema_severity`: the response used to
document a body and no longer does. -/
def bodyDropped (p : Pointer) (k : Kind) : Bool :=
  match p, k with
  | [], .changed _ .null => true
  | _, _ => false

/-- The set rows, then the keyword rows, of a response. -/
def responseRule (l : Loc) (k : Kind) (e : Evidence := {}) : Severity :=
  ((setRows e l k).map (·.2)).getD (responseKeyword l k)

/-- `response_row`. The root rule, `under_not`, then the class rows, then the set
rows, then the keyword rows. -/
def responseRow (p : Pointer) (k : Kind) (e : Evidence := {}) : Severity :=
  if bodyDropped p k then .breaking
  else if underNot p then .review
  else (classResponse (schemaPosition p) (decide (locate p = .additionalProperties)) k).getD
    (responseRule (locate p) k e)

/-- `schema_severities`, for the row of one column beside the row of the other. A
row that is Non-breaking in one direction only says that a set of accepted
values grew or shrank. In a member of a `oneOf` that may overlap another member
that says nothing of the `oneOf`, which refuses a value two members match, so the
row is Review there. The same goes for a bound where it is not certain what is in
force beside a `$ref`. -/
def unlessOverlap (e : Evidence) (row other : Severity) : Severity :=
  if (e.mayOverlap || e.siblingsUnclear) && row == .nonBreaking && other != .nonBreaking then .review else row

/-- `request_schema_severity`. -/
def requestSeverity (p : Pointer) (k : Kind) (e : Evidence := {}) : Severity :=
  unlessOverlap e (requestRow p k e) (responseRow p k e)

/-- `response_schema_severity`. -/
def responseSeverity (p : Pointer) (k : Kind) (e : Evidence := {}) : Severity :=
  unlessOverlap e (responseRow p k e) (requestRow p k e)

/-- Without an overlap the row is the severity. -/
theorem requestSeverity_plain (p : Pointer) (k : Kind) :
    requestSeverity p k = requestRow p k := by simp [requestSeverity, unlessOverlap]

theorem responseSeverity_plain (p : Pointer) (k : Kind) :
    responseSeverity p k = responseRow p k := by simp [responseSeverity, unlessOverlap]

/-- `overlap_matters`: whether a severity of the change depends on
`mayOverlap`, or on `siblingsUnclear` for a bound. The comparison records either only
then. -/
def overlapMatters (p : Pointer) (k : Kind) (e : Evidence := {}) : Bool :=
  (requestRow p k e == .nonBreaking) != (responseRow p k e == .nonBreaking)

/-- `diff::Direction`: whether a shared component's uses send it (request)
or receive it (response). -/
inductive Direction
  | request
  | response
  deriving DecidableEq, Repr

/-- `diff::Acceptance` (#280): how the callers that met one side's security
requirement fare with the other side's. `Security.lean` says how the
comparison finds it. -/
inductive Acceptance
  | refused
  | unclear
  | accepted
  deriving DecidableEq, Repr

/-- `diff::ChangeKind`, keeping only what `severity` reads. For
`ComponentSchemaChanged` that is the direction, the `negated` flag and the
field-level change, whose pointer is relative to the component (`component`
and `uses` are dropped). -/
inductive Change
  | endpointAdded
  | endpointRemoved (wasDeprecated : Bool)
  | endpointMoved
  | parameterAdded (required : Bool)
  | parameterRemoved
  | parameterRequiredChanged (nowRequired : Bool)
  | parameterLocationChanged
  | parameterSchemaChanged (p : Pointer) (k : Kind) (e : Evidence := {})
  | responseAdded
  | responseRemoved
  | operationIdChanged (oldPresent newPresent : Bool)
  | deprecatedChanged (now : Bool)
  | requestSchemaChanged (p : Pointer) (k : Kind) (e : Evidence := {})
  | responseSchemaChanged (p : Pointer) (k : Kind) (e : Evidence := {})
  | componentSchemaChanged (direction : Direction) (negated : Bool) (p : Pointer) (k : Kind)
      (e : Evidence := {})
  | requestMediaTypeAdded
  | requestMediaTypeRemoved
  | responseMediaTypeAdded
  | responseMediaTypeRemoved
  | securityChanged (oldCallers newCallers : Acceptance) (inherited : Bool)
  deriving DecidableEq, Repr

/-- The operation surface a change belongs to (#167): a path operation, or a
webhook (OAS 3.1.1 §4.8.1: a request the API provider initiates and the
consumer must accept). -/
inductive Surface
  | path
  | webhook
  deriving DecidableEq, Repr

/-- `security_severity`: the security rows for the callers that existed before
(#280). -/
def securitySeverity : Acceptance → Severity
  | .refused => .breaking
  | .unclear => .review
  | .accepted => .nonBreaking

/-- `diff::severity_on`: the rule table for one surface. `severityOn .path` is
[`severity`] arm for arm, so no existing change's verdict moves.

A webhook swaps the two schema tables — its `requestBody` and its `parameters`
are written by the API provider and must be accepted by the consumer, so they
behave as a **response**, and its `responses` are sent by the consumer, so they
behave as a **request** — and the two parameter requiredness rows invert with
them. Every other arm is surface-independent: the structural rows, the
media-type rows (identical in both columns, so they need no surface) and a
component change, whose `direction` the component walk has already flipped.

The security rows (#280) read the callers of the other side for a webhook,
whose caller is the provider, and are capped at Review where a webhook inherits
the document's requirement (`inherited`). -/
def severityOn (s : Surface) : Change → Severity
  | .parameterSchemaChanged p k e =>
    match s with
    | .path => requestSeverity p k e
    | .webhook => responseSeverity p k e
  | .requestSchemaChanged p k e =>
    match s with
    | .path => requestSeverity p k e
    | .webhook => responseSeverity p k e
  | .responseSchemaChanged p k e =>
    match s with
    | .path => responseSeverity p k e
    | .webhook => requestSeverity p k e
  | .parameterAdded required =>
    match s with
    | .path => if required then .breaking else .nonBreaking
    | .webhook => .nonBreaking
  | .parameterRequiredChanged now =>
    match s with
    | .path => if now then .breaking else .nonBreaking
    | .webhook => if now then .nonBreaking else .breaking
  | .endpointAdded => .nonBreaking
  | .endpointRemoved _ | .endpointMoved => .breaking
  | .parameterRemoved => .breaking
  | .parameterLocationChanged => .breaking
  | .responseAdded => .nonBreaking
  | .responseRemoved => .breaking
  | .operationIdChanged false true => .nonBreaking
  | .operationIdChanged _ _ => .breaking
  | .deprecatedChanged _ => .nonBreaking
  | .componentSchemaChanged _ true _ _ _ => .review
  | .componentSchemaChanged .request false p k e => requestSeverity p k e
  | .componentSchemaChanged .response false p k e => responseSeverity p k e
  | .requestMediaTypeAdded => .nonBreaking
  | .requestMediaTypeRemoved => .breaking
  | .responseMediaTypeAdded => .nonBreaking
  | .responseMediaTypeRemoved => .breaking
  | .securityChanged oldCallers newCallers inherited =>
    match s with
    | .path => securitySeverity oldCallers
    | .webhook =>
      if inherited && securitySeverity newCallers == .breaking then .review
      else securitySeverity newCallers

/-- `diff::severity`: the table for a path operation. -/
def severity : Change → Severity := severityOn .path

/-- A change the comparison could not see properly fails closed: a change
the table cannot classify (Review) is Breaking; Breaking and Non-breaking
verdicts stand. `closed` is set (`diff::FailClosed`) for a change
* inside a `definitions` entry that does not deserialise as a schema,
  compared as written (#188): owned by a component pair with such a side, or
  at or beneath a one-sided expansion of one;
* at or beneath a one-sided reference the walk refused to expand, past the
  expansion budget or the chain cap (#187): compared as written, its
  `$ref` added or removed is never a silent pass.
The retarget record of a pair is never inside either and is not passed
through this. A security requirement past the comparison limit fails closed
another way: it is `refused` in both directions (`securitySeverity`). -/
def failClosed (closed : Bool) (s : Severity) : Severity :=
  if closed && s == .review then .breaking else s

/-- `diff::severity` on a `ComponentSchemaChanged` whose `unparsed` flag is
set: never Review. -/
theorem failClosed_never_review (s : Severity) : failClosed true s ≠ .review := by
  cases s <;> decide

/-- Without the flag nothing changes. -/
theorem failClosed_plain (s : Severity) : failClosed false s = s := by
  cases s <;> rfl

/-- It only ever raises Review: a classified verdict stands. -/
theorem failClosed_keeps_classified (u : Bool) (s : Severity) (h : s ≠ .review) :
    failClosed u s = s := by
  cases u <;> cases s <;> simp_all [failClosed]


/-- Days on a common Gregorian calendar scale. The CLI supplies the old
snapshot's date and the evaluation date explicitly. -/
structure RemovalNotice where
  days : Nat
  oldDate : Option Nat
  evaluationDate : Option Nat
  deriving Repr

def RemovalNotice.mature (n : RemovalNotice) : Bool :=
  match n.oldDate, n.evaluationDate with
  | some old, some evaluation => decide (0 < n.days ∧ old + n.days ≤ evaluation)
  | _, _ => false

/-- State of the same subject on one side. Only an exact, local old-side
annotation can establish deprecation. -/
inductive SubjectState
  | absent
  | present (deprecated : Bool)
  deriving DecidableEq, Repr

def eligibleRemoval : SubjectState → SubjectState → Bool
  | .present true, .absent => true
  | _, _ => false

/-- Overlay on an existing verdict. The adapter supplies whether the removal
is a supported kind with an unambiguous subject. -/
def removalSeverity (policy : Option RemovalNotice) (supported : Bool)
    (old new : SubjectState) (base : Severity) : Severity :=
  if supported && eligibleRemoval old new && (policy.any RemovalNotice.mature) &&
      base == .breaking
  then .review
  else base

def openApiRemoval : Change → Bool
  | .endpointRemoved _ | .parameterRemoved => true
  | _ => false

/-- Only a direct operation/parameter fact can use exact local evidence.
References, schema alterations and moves go through their original tables. -/
def openApiRemovalSeverity (policy : Option RemovalNotice) (directIdentity : Bool)
    (old new : SubjectState) (change : Change) : Severity :=
  removalSeverity policy (openApiRemoval change && directIdentity) old new (severity change)

/-- GraphQL removal classes with a native deprecation flag. -/
inductive GraphqlRemoval
  | operation | argument | inputField | outputField | enumValue | other
  deriving DecidableEq, Repr

def graphqlRemovalSeverity (policy : Option RemovalNotice) (kind : GraphqlRemoval)
    (old new : SubjectState) (base : Severity) : Severity :=
  removalSeverity policy (kind != .other) old new base

end Vimanam.Severity
