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
* A change kind is `Added v`, `Removed v` or `Changed old new`. The differ
  (`diff_values`) never reports `Changed a a`; theorems that need this take
  `Kind.Wf`.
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
tables (`src/contract/`), and the v2 JSON verdicts. `type` changes are taken
as having no known direction (the table rates them Breaking on both sides).
The parser normalises a 3.1 `type` array before comparison: `type: ["string"]`
folds to `"string"` and reports nothing, and adding `"null"` folds to
`nullable: true`, which the nullable rows rate Non-breaking for a request and
Breaking for a response.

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
  | .null | .other => .constraint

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
  deriving DecidableEq, Repr

/-- The kinds `diff_values` can emit: it skips equal values. -/
def Kind.Wf : Kind → Prop
  | .changed a b => a ≠ b
  | _ => True

instance (k : Kind) : Decidable k.Wf := by
  cases k <;> unfold Kind.Wf <;> infer_instance

/-- The same change seen from the other side: old and new swapped. -/
def Kind.swap : Kind → Kind
  | .added v => .removed v
  | .removed v => .added v
  | .changed a b => .changed b a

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
  | other
  deriving DecidableEq, Repr

/-- `diff::value::Node` (`Opaque` is `opaq`: `opaque` is a Lean keyword). -/
inductive Node
  | schema
  | propertyMap
  | schemaList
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
    | "allOf" | "oneOf" | "anyOf" | "prefixItems" => .schemaList
    | "items" | "additionalProperties" | "not" => .schema
    | "required" => .set .requiredElement
    | "enum" => .set .enumElement
    | _ => .opaq
  | .propertyMap, _ => .schema
  | .schemaList, _ => .schema
  | .set _, _ => .opaq
  | .opaq, _ => .opaq

/-- `Node::locate`. -/
def Node.locate : Node → String → Loc
  | .schema, s =>
    match s with
    | "type" => .type
    | "nullable" => .nullable
    | "enum" => .enum
    | "additionalProperties" => .additionalProperties
    | "const" => .constValue
    | _ => .other
  | .propertyMap, _ => .property
  | .set element, _ => element
  | .schemaList, _ => .other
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

/-- A JSON Pointer array index: a non-empty run of decimal digits. This is the
only token that names an element of a composition list (`allOf`/`oneOf`/
`anyOf`/`prefixItems`), so `allOf/0` is an element and `allOf/not` is not. The
test is ASCII digits, as `serde_json` writes array indices. -/
def isIndex (s : String) : Bool :=
  !s.isEmpty && s.toList.all (fun c => c.isDigit)

/-- The loop of `schemaPosition`: `true` while every segment under a
`schemaList` is an array index, then whether the node reached is a schema. -/
def schemaPosGo : Node → Pointer → Bool
  | n, [] => n == .schema
  | .schemaList, s :: ss => isIndex s && schemaPosGo .schema ss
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

/-! ## The tables (`src/diff/mod.rs`) -/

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

/-- `at_default`: a boolean keyword written or dropped at its default value
`dflt`, which changes nothing (#184). -/
def atDefault (k : Kind) (dflt : Bool) : Bool :=
  match k with
  | .added v | .removed v => v.bool? == some dflt
  | .changed _ _ => false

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

/-- The match of `request_schema_severity`, after its `under_not` check. -/
def requestRule : Loc → Kind → Severity
  | .requiredElement, .added _ => .breaking
  | .requiredElement, .removed _ => .nonBreaking
  | .type, _ => .breaking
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

/-- `request_schema_severity`. `under_not` comes first (a class change beneath
a `not` is Review too), then the class rows, then the keyword rows. -/
def requestSeverity (p : Pointer) (k : Kind) : Severity :=
  if underNot p then .review
  else (classRequest (schemaPosition p) (decide (locate p = .additionalProperties)) k).getD
    (requestRule (locate p) k)

/-- The match of `response_schema_severity`, after its root and `under_not`
checks. -/
def responseRule : Loc → Kind → Severity
  | .property, .removed _ => .breaking
  | .property, .added _ => .nonBreaking
  | .type, _ => .breaking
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

/-- `response_schema_severity`. The root rule, `under_not`, then the class rows,
then the keyword rows. -/
def responseSeverity (p : Pointer) (k : Kind) : Severity :=
  if bodyDropped p k then .breaking
  else if underNot p then .review
  else (classResponse (schemaPosition p) (decide (locate p = .additionalProperties)) k).getD
    (responseRule (locate p) k)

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
  | parameterSchemaChanged (p : Pointer) (k : Kind)
  | responseAdded
  | responseRemoved
  | operationIdChanged (oldPresent newPresent : Bool)
  | deprecatedChanged (now : Bool)
  | requestSchemaChanged (p : Pointer) (k : Kind)
  | responseSchemaChanged (p : Pointer) (k : Kind)
  | componentSchemaChanged (direction : Direction) (negated : Bool) (p : Pointer) (k : Kind)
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
  | .parameterSchemaChanged p k =>
    match s with
    | .path => requestSeverity p k
    | .webhook => responseSeverity p k
  | .requestSchemaChanged p k =>
    match s with
    | .path => requestSeverity p k
    | .webhook => responseSeverity p k
  | .responseSchemaChanged p k =>
    match s with
    | .path => responseSeverity p k
    | .webhook => requestSeverity p k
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
  | .componentSchemaChanged _ true _ _ => .review
  | .componentSchemaChanged .request false p k => requestSeverity p k
  | .componentSchemaChanged .response false p k => responseSeverity p k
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
