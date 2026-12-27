/-
# Oracle vectors for `Severity.lean` and `EnumReport.lean`

* `locate`, `underNot` and `schemaPosition` against `diff::value::locate`,
  `diff::value::under_not` and `diff::value::schema_position`, on fixed
  pointers (keyword lookalikes under `properties`, `not` at several depths, the
  index rule under `allOf`/`anyOf`) and random pointers over a small vocabulary
  of keywords and names.
* `requestSeverity`, `responseSeverity`, and `requestSeverity` again for
  parameters, against `diff::severity` on `RequestSchemaChanged`,
  `ResponseSchemaChanged` and `ParameterSchemaChanged`: every fixed pointer with
  every change kind its position can hold, then random pointers with random
  kinds (parameters: the random pairs only).
* `severityOn` on both surfaces against `diff::severity_on`: the three schema
  variants over every fixed pointer with every kind its position can hold, and
  every structural change kind, on `.path` and on `.webhook`.
* `severity` on every structural `ChangeKind` (all flag combinations).
* `severity` on `ComponentSchemaChanged`, both directions, negated and plain:
  the retarget record (`/$ref`, `changed other other`), the root pointer with
  every change kind, then the first 100 random (pointer, kind) pairs.
* `requestSeverity`, `responseSeverity` and `overlapMatters` with the
  combinations of `Evidence` that the rows read together, on pointers that name a member of a composition, are inside one, or
  have nothing to do with one (#281, #283), against `diff::severity` on the schema
  variants (a component's included) and `diff::overlap_matters`.
* `retype` against `diff::severity` on a `type` keyword: every pair of sets of at
  most two types, spelled as the parser writes them, and a name that is no type.
* `EnumReport.report` against `diff_values` on `{"enum": old}` vs
  `{"enum": new}` (an absent side is `{}`): the pointers and kinds in order,
  and each change's request and response verdict.

## Values

A value is spelled the way its **pointer's position** writes it (#167), and one
`Val` has several spellings: `any_schema` is `true`, `{}` or `{"default": 5}`,
`never_schema` is `false`, `{"not": {}}` or `{"not": true}`. The three tables
are emitted once per spelling, so a Rust `assertion` that read the spelling
instead of the class disagrees with the model. A data position holds `true`,
`false`, `null` or the string `"x"`; a schema position holds the assertion
classes, which is what `domain` says.

Pointer tokens never contain `~` or `/`, so a pointer is
`"/" ++ tokens joined by "/"` (the Rust test checks this).
-/
import VimanamProofs.EnumReport
import VimanamProofs.EnumConst
import VimanamProofs.NullBranch
import VimanamProofs.RefDiffAlign
import OracleExport.Gen
import OracleExport.Bounds

namespace Vimanam.Oracle.Severity

open Lean Vimanam.Severity Vimanam.Oracle

def sevName : Severity → String
  | .breaking => "breaking"
  | .nonBreaking => "non_breaking"
  | .review => "review"

def locName : Loc → String
  | .type => "type"
  | .requiredElement => "required_element"
  | .enumElement => "enum_element"
  | .enum => "enum"
  | .property => "property"
  | .additionalProperties => "additional_properties"
  | .nullable => "nullable"
  | .constValue => "const"
  | .alternative => "alternative"
  | .conjunct => "conjunct"
  | .bound => "bound"
  | .other => "other"

def surfaceName : Surface → String
  | .path => "path"
  | .webhook => "webhook"

/-- The spellings of a value at a pointer's position. A value outside the
position's domain (`tru` at a schema position) keeps its own single spelling,
which is a legal value there too; `domain` is what a vector draws from. -/
def valNames (p : Pointer) (v : Val) : List String :=
  match v with
  | .tru => ["true"]
  | .fls => ["false"]
  | .null => ["null"]
  | .other => ["other"]
  | .anySchema =>
    if schemaPosition p then ["true", "empty_object", "annotation_only_object"] else ["true"]
  | .neverSchema =>
    if schemaPosition p then ["false", "not_empty", "not_true"] else ["false"]
  | .nullOnly => ["null_only"]
  | .nullToo => ["null_too"]

/-- The values a pointer can hold: the assertion classes at a schema position,
with what a constraint says of `null` where it is a member of a union, and
the value itself at a data position (#167). `allVals` stays the full domain
because the theorems quantify over every `Val`; a vector must not pair a value
with a position it cannot occur at. -/
def domain (p : Pointer) : List Val :=
  if locate p = .alternative then [.anySchema, .neverSchema, .nullOnly, .nullToo, .other]
  else if schemaPosition p then [.anySchema, .neverSchema, .other]
  else [.tru, .fls, .null, .other]

/-- Every change kind a pointer can hold: one value from its domain in each
position, and every *unequal* pair of them. A `changed` record with equal
values is not emitted: the comparison never produces one (equal canonical forms
are no fact at all), and a schema-position `Val` is the assertion class, so it
cannot carry the boolean-ness the keyword rows would read from such a record.
The retarget record, whose kind is `changed other other` at a pair's root, is
emitted explicitly by the component vectors. -/
def allRebounded : List Kind :=
  [false, true].flatMap fun came => [false, true].map fun went => .rebounded came went

def kindsAt (p : Pointer) : List Kind :=
  (if locate p = .bound && p.getLast? == some "multipleOf" then allRebounded else []) ++
  (domain p).map .added ++ (domain p).map .removed ++
    (domain p).flatMap fun a =>
      (domain p).filterMap fun b => if a = b then none else some (.changed a b)

/-- A pair of `type` keywords for each `Kind.retyped`. -/
def retypedNames (came went : Bool) : String × String :=
  match came, went with
  | false, false => ("integer | number", "number")
  | true, false => ("integer", "number")
  | false, true => ("integer | string", "string")
  | true, true => ("string", "integer")

/-- A pair of `multipleOf` values for each `Kind.rebounded`, spelled like a changed
type keyword: raw. -/
def reboundedJson : Bool → Bool → Json
  | false, false => toJson #[toJson "retyped", toJson (0 : Nat), toJson (2 : Nat)]
  | true, false => toJson #[toJson "retyped", toJson (4 : Nat), toJson (2 : Nat)]
  | false, true => toJson #[toJson "retyped", toJson (2 : Nat), toJson (4 : Nat)]
  | true, true => toJson #[toJson "retyped", toJson (2 : Nat), toJson (3 : Nat)]

def retypedJson (came went : Bool) : Json :=
  let (o, n) := retypedNames came went
  toJson #["retyped", o, n]

/-- One spelling of a kind at `p`, for the vectors whose point is the surface
and not the spelling: the first spelling of each value. -/
def kindJsonOne (p : Pointer) (k : Kind) : Json :=
  match k with
  | .added v => toJson #["added", (valNames p v).headD "other"]
  | .removed v => toJson #["removed", (valNames p v).headD "other"]
  | .changed a b =>
    toJson #["changed", (valNames p a).headD "other", (valNames p b).headD "other"]
  | .retyped came went => retypedJson came went
  | .rebounded came went => reboundedJson came went

/-- Every spelling of a kind at `p`: the spelling gate. -/
def kindJson (p : Pointer) (k : Kind) : List Json :=
  match k with
  | .added v => (valNames p v).map fun s => toJson #["added", s]
  | .removed v => (valNames p v).map fun s => toJson #["removed", s]
  | .changed a b =>
    (valNames p a).flatMap fun sa => (valNames p b).map fun sb =>
      toJson #["changed", sa, sb]
  | .retyped came went => [retypedJson came went]
  | .rebounded came went => [reboundedJson came went]

instance : Inhabited Val := ⟨.other⟩
instance : Inhabited Kind := ⟨.added .other⟩

/-- Pointers chosen for their boundaries. -/
def fixedPointers : List Pointer := [
  [], ["type"], ["items", "type"], ["properties", "a", "type"],
  ["properties", "type"], ["properties", "not"], ["properties", "enum"],
  ["properties", "required"], ["properties", "a"],
  ["required", "a"], ["required", "type"], ["enum", "x"], ["enum", "not"], ["enum"],
  ["items", "enum"], ["additionalProperties"], ["additionalProperties", "nullable"],
  ["nullable"], ["properties", "a", "nullable"], ["format"], ["allOf", "0"],
  ["allOf", "0", "required", "b"], ["items"], ["default", "type"],
  ["not"], ["not", "type"], ["not", "enum", "x"], ["items", "not", "nullable"],
  ["properties", "not", "type"], ["allOf", "not"], ["patternProperties", "^a", "type"],
  ["const"], ["const", "x"], ["properties", "a", "const"],
  ["prefixItems"], ["prefixItems", "0"], ["prefixItems", "0", "type"],
  ["dependentRequired", "a", "0"], ["unevaluatedProperties"],
  ["anyOf", "0", "not"], ["allOf", "items"], ["allOf", "0", "not"],
  ["multipleOf"], ["items", "multipleOf"], ["allOf", "0", "multipleOf"],
  ["not", "multipleOf"], ["properties", "multipleOf"], ["minLength"], ["pattern", "x"],
  ["default", "minimum"]
]

def vocabulary : List String := [
  "properties", "patternProperties", "allOf", "oneOf", "anyOf", "items",
  "additionalProperties", "not", "required", "enum", "type", "nullable",
  "format", "default", "a", "0", "x",
  "const", "prefixItems", "dependentRequired", "unevaluatedProperties",
  "minimum", "maxItems"
]

def genPointer : Gen Pointer := do
  let n ← below 6
  many n (pick vocabulary)

def genKind (p : Pointer) : Gen Kind := do
  let v ← pick (domain p)
  let w ← pick (domain p)
  pick [.added v, .removed v, .changed v w]

def ptrJson (p : Pointer) : Json := toJson p.toArray

/-- Pointers for the evidence vectors: a member, inside one, and neither. -/
def memberPointers : List Pointer := [
  ["anyOf", "0"], ["oneOf", "1"], ["allOf", "0"], ["items", "oneOf", "0"],
  ["oneOf", "0", "type"], ["oneOf", "0", "properties", "a"], ["oneOf", "0", "required", "a"],
  ["anyOf", "0", "enum", "x"], ["oneOf", "0", "nullable"],
  ["oneOf", "0", "additionalProperties"], ["oneOf"], ["prefixItems", "0"],
  ["not", "oneOf", "0"], ["properties", "a", "allOf", "1"], [],
  ["oneOf", "0", "multipleOf"]
]

def allRetyped : List Kind :=
  [false, true].flatMap fun came => [false, true].map fun went => .retyped came went

/-- What the vectors combine: all of the first three findings, and each of the
others with the ones its row reads beside it. -/
def evidences : List Evidence :=
  let two := [false, true]
  (two.flatMap fun o => two.flatMap fun n => two.map fun d => ⟨o, n, d, false, false, false, false⟩) ++
    (two.flatMap fun o => two.map fun n => ⟨o, n, false, true, false, false, false⟩) ++
    (two.flatMap fun o => two.map fun d => ⟨o, false, d, false, true, false, false⟩) ++
    (two.flatMap fun o => two.flatMap fun d => two.map fun u => ⟨o, false, d, false, u, true, false⟩) ++
    two.map fun o => ⟨o, false, false, false, false, false, true⟩

def evidenceCases : List Json :=
  memberPointers.flatMap fun p =>
    (kindsAt p ++ (if locate p = .type then allRetyped else [])).flatMap fun k =>
      evidences.map fun e =>
        case (toJson #[ptrJson p, kindJsonOne p k,
            toJson #[e.mayOverlap, e.nullOnBothSides, e.declaresProperties, e.acceptsNull,
              e.feedsUnevaluated, e.assertsNothing, e.siblingsUnclear]])
          (toJson #[toJson (sevName (requestSeverity p k e)),
            toJson (sevName (responseSeverity p k e)), toJson (overlapMatters p k e)])

/-- Sets of at most two types as the parser writes a `type` keyword, and a name
that is no type (Swagger 2.0's `file`). -/
def typeKeywords : List String :=
  let names := ["array", "boolean", "integer", "null", "number", "object", "string"]
  names ++ ["file", "file | string"] ++
    names.zipIdx.flatMap fun (a, i) => (names.drop (i + 1)).map fun b => a ++ " | " ++ b

def typeCases : List Json :=
  typeKeywords.flatMap fun o => typeKeywords.filterMap fun n =>
    if o == n then none else
    let k : Kind := match RefDiff.typeNames? (.str o), RefDiff.typeNames? (.str n) with
      | some a, some b => retype a b
      | _, _ => .changed .other .other
    some (case (toJson #[o, n]) (toJson #[sevName (requestSeverity ["type"] k),
      sevName (responseSeverity ["type"] k)]))

def locateCases (ps : List Pointer) : List Json :=
  ps.map fun p => case (ptrJson p)
    (toJson #[toJson (locName (locate p)), toJson (underNot p), toJson (schemaPosition p)])

def tableCases (f : Pointer → Kind → Severity) (pairs : List (Pointer × Kind)) : List Json :=
  pairs.flatMap fun (p, k) =>
    (kindJson p k).map fun kj => case (toJson #[ptrJson p, kj]) (toJson (sevName (f p k)))

def structural : List Change :=
  [.endpointAdded, .endpointRemoved false, .endpointRemoved true, .endpointMoved,
   .parameterAdded false, .parameterAdded true, .parameterRemoved,
   .parameterRequiredChanged false, .parameterRequiredChanged true,
   .parameterLocationChanged, .responseAdded, .responseRemoved,
   .operationIdChanged false false, .operationIdChanged false true,
   .operationIdChanged true false, .operationIdChanged true true,
   .deprecatedChanged false, .deprecatedChanged true,
   .requestMediaTypeAdded, .requestMediaTypeRemoved,
   .responseMediaTypeAdded, .responseMediaTypeRemoved]

/-- Every combination of the security rows' three inputs (#280). -/
def securityChanges : List Change :=
  [Acceptance.refused, .unclear, .accepted].flatMap fun o =>
    [Acceptance.refused, .unclear, .accepted].flatMap fun n =>
      [false, true].map fun i => .securityChanged o n i

def acceptanceName : Acceptance → String
  | .refused => "refused"
  | .unclear => "unclear"
  | .accepted => "accepted"

def changeJson : Change → Json
  | .endpointAdded => toJson #["endpoint_added"]
  | .endpointRemoved d => toJson #[toJson "endpoint_removed", toJson d]
  | .endpointMoved => toJson #["endpoint_moved"]
  | .parameterAdded r => toJson #[toJson "parameter_added", toJson r]
  | .parameterRemoved => toJson #["parameter_removed"]
  | .parameterRequiredChanged n => toJson #[toJson "parameter_required_changed", toJson n]
  | .parameterLocationChanged => toJson #["parameter_location_changed"]
  | .responseAdded => toJson #["response_added"]
  | .responseRemoved => toJson #["response_removed"]
  | .operationIdChanged o n => toJson #[toJson "operation_id_changed", toJson o, toJson n]
  | .deprecatedChanged n => toJson #[toJson "deprecated_changed", toJson n]
  | .requestMediaTypeAdded => toJson #["request_media_type_added"]
  | .requestMediaTypeRemoved => toJson #["request_media_type_removed"]
  | .responseMediaTypeAdded => toJson #["response_media_type_added"]
  | .responseMediaTypeRemoved => toJson #["response_media_type_removed"]
  | .securityChanged o n i =>
    toJson #[toJson "security_changed", toJson (acceptanceName o), toJson (acceptanceName n), toJson i]
  | _ => toJson #["schema"]

/-- A change's JSON, with a schema change carrying its pointer and kind. -/
def changeJsonAt : Change → Json
  | .parameterSchemaChanged p k _ =>
    toJson #[toJson "parameter_schema_changed", ptrJson p, kindJsonOne p k]
  | .requestSchemaChanged p k _ =>
    toJson #[toJson "request_schema_changed", ptrJson p, kindJsonOne p k]
  | .responseSchemaChanged p k _ =>
    toJson #[toJson "response_schema_changed", ptrJson p, kindJsonOne p k]
  | c => changeJson c

def directionName : Direction → String
  | .request => "request"
  | .response => "response"

def componentCases (pairs : List (Pointer × Kind)) : List Json :=
  [Direction.request, .response].flatMap fun d => [false, true].flatMap fun negated =>
    [false, true].flatMap fun unparsed =>
    -- The retarget record (a `$ref` pointed at another component) is a
    -- `Changed` at `/$ref`, pinned here as Review in every combination
    -- without `unparsed` (the flag is never set on it).
    (((["$ref"], Kind.changed .other .other) : Pointer × Kind) ::
        (kindsAt []).map (fun k => (([] : Pointer), k)) ++ pairs).flatMap fun (p, k) =>
      (kindJson p k).map fun kj =>
        case (toJson #[toJson (directionName d), toJson negated, ptrJson p, kj,
            toJson unparsed])
          (toJson (sevName (failClosed unparsed (severity (.componentSchemaChanged d negated p k)))))

/-- One change rated on both surfaces. -/
def surfaceCases (changes : List Change) : List Json :=
  changes.flatMap fun c =>
    [ case (toJson #[toJson "path", changeJsonAt c]) (toJson (sevName (severityOn .path c))),
      case (toJson #[toJson "webhook", changeJsonAt c]) (toJson (sevName (severityOn .webhook c))) ]

def schemaChanges (pairs : List (Pointer × Kind)) : List Change :=
  pairs.flatMap fun (p, k) =>
    [.parameterSchemaChanged p k, .requestSchemaChanged p k, .responseSchemaChanged p k]

def enumJson : EnumReport.Enum → Json
  | none => Json.null
  | some xs => toJson xs.toArray

def subsets : List (List Nat) :=
  [[], [0], [1], [0, 1], [1, 2], [0, 1, 2], [2, 0], [3]]

def enums : List EnumReport.Enum := none :: subsets.map some

def enumCases : List Json :=
  enums.flatMap fun o => enums.map fun n =>
    let out := (EnumReport.report o n).map fun (p, k) =>
      toJson #[toJson ("/" ++ "/".intercalate p), kindJsonOne p k,
        toJson (sevName (requestSeverity p k)), toJson (sevName (responseSeverity p k))]
    case (toJson #[enumJson o, enumJson n]) (toJson out.toArray)

/-- A reported change as `[pointer, tag, request verdict, response verdict]`. -/
def ratedJson (out : List (Pointer × Kind × Evidence)) : Json :=
  toJson (out.map fun (p, k, e) =>
    let tag := match k with
      | .added _ => "added"
      | .removed _ => "removed"
      | .changed _ _ | .retyped _ _ | .rebounded _ _ => "changed"
    toJson #[toJson ("/" ++ "/".intercalate p), toJson tag,
      toJson (sevName (requestSeverity p k e)),
      toJson (sevName (responseSeverity p k e))]).toArray

def noEvidence (out : List (Pointer × Kind)) : List (Pointer × Kind × Evidence) :=
  out.map fun (p, k) => (p, k, {})

/-- The schema object an `EnumConst.Spec` stands for. -/
def enumConstJson (s : EnumConst.Spec) : Json :=
  Json.mkObj ((match s.const with
      | some c => [("const", toJson c)]
      | none => []) ++
    (match s.enum with
      | some xs => [("enum", toJson xs.toArray)]
      | none => []))

def enumConstSpecs : List EnumConst.Spec :=
  (none :: ([[], [0], [1], [0, 1], [1, 2]] : List (List Nat)).map some).flatMap fun e =>
    ([none, some 0, some 1, some 3] : List (Option Nat)).map fun c => ⟨e, c⟩

def enumConstCases : List Json :=
  enumConstSpecs.flatMap fun o => enumConstSpecs.map fun n =>
    case (toJson #[enumConstJson o, enumConstJson n]) (ratedJson (noEvidence (EnumConst.report o n)))

/-- The `oneOf` lists of the vectors. -/
inductive OneOf where
  /-- `[{"minLength": 1}]`, and with `null`, which its first member may accept too. -/
  | open | openNull
  /-- `[{"type": "string"}]`, and with `null`, which no other member admits. -/
  | alone | aloneNull
  deriving DecidableEq

def OneOf.hasNull : OneOf → Bool
  | .openNull | .aloneNull => true
  | _ => false

/-- What the model knows of the `null` member of one side's list, given the other
side's: a list that only one side writes is not aligned, and a member that both
write overlaps nothing only when that holds on both. -/
def branchOf (own : Option OneOf) (other : Option OneOf) : Option NullBranch.Branch :=
  own.map fun l =>
    if !l.hasNull then .missing
    else match other with
      | none => .open false
      | some r =>
        if r.hasNull then (if l == .aloneNull && r == .aloneNull then .alone else .open true)
        else if l == .aloneNull then .alone else .open false

/-- A schema object of the null-branch vectors: `oneOf` is filled in from the pair. -/
structure NullSpec where
  spec : NullBranch.Spec
  oneOf : Option OneOf

/-- The schema object a `NullSpec` stands for: `type: "string"` for
`hasType`, `allOf: [{}]` for `otherRejecting`, and an `anyOf` whose first
branch constrains strings only. The `null` member of a `oneOf` comes first. -/
def nullBranchJson (ns : NullSpec) : Json :=
  let s := ns.spec
  Json.mkObj ((match s.nullable with
      | some b => [("nullable", toJson b)]
      | none => []) ++
    (match s.anyOf with
      | some true => [("anyOf", toJson #[Json.mkObj [("minLength", toJson (1 : Nat))],
          Json.mkObj [("type", toJson "null")]])]
      | some false => [("anyOf", toJson #[Json.mkObj [("minLength", toJson (1 : Nat))]])]
      | none => []) ++
    (match ns.oneOf with
      | some l =>
        let member := match l with
          | .open | .openNull => Json.mkObj [("minLength", toJson (1 : Nat))]
          | .alone | .aloneNull => Json.mkObj [("type", toJson "string")]
        let null := if l.hasNull then #[Json.mkObj [("type", toJson "null")]] else #[]
        [("oneOf", toJson (null.push member))]
      | none => []) ++
    (if s.hasType then [("type", toJson "string")] else []) ++
    (if s.otherRejecting then [("allOf", toJson #[Json.mkObj []])] else []))

/-- Whether the schema object accepts `null` for certain (`Side.acceptsNull`).
`anyOf` always has a member that does, and `allOf: [{}]` accepts everything. -/
def NullSpec.sure (ns : NullSpec) : Bool :=
  ns.spec.nullable == some true || (!ns.spec.hasType && match ns.oneOf with
    | none | some .open | some .aloneNull => true
    | some .openNull | some .alone => false)

def nullBranchSpecs (oneOfs : List (Option OneOf)) : List NullSpec :=
  ([none, some true, some false] : List (Option Bool)).flatMap fun nu =>
    ([none, some true, some false] : List (Option Bool)).flatMap fun ao =>
      oneOfs.flatMap fun oo =>
        [false, true].flatMap fun ht => [false, true].map fun rj => ⟨⟨nu, ao, none, ht, rj⟩, oo⟩

/-- Every pair without a `oneOf`, then a third of the pairs in which exactly
one side writes one (the weak witness), in both directions, then a seventh of
those in which both do (their members are paired). -/
def nullBranchPairs : List (NullSpec × NullSpec) :=
  let plain := nullBranchSpecs [none]
  let withOneOf := nullBranchSpecs [some .openNull, some .open]
  let anyOneOf := nullBranchSpecs [some .openNull, some .open, some .aloneNull, some .alone]
  -- Every third one-sided pair, by position: enough to pair each spec with
  -- a dozen partners without tripling the vector file.
  let every (k : Nat) (ps : List (NullSpec × NullSpec)) :=
    (ps.zipIdx.filter fun (_, i) => i % k == 0).map (·.1)
  let third := every 3
  plain.flatMap (fun o => plain.map fun n => (o, n)) ++
  third (plain.flatMap fun o => withOneOf.map fun n => (o, n)) ++
  third (withOneOf.flatMap fun o => plain.map fun n => (o, n)) ++
  -- The same `oneOf` on both sides: no record stands for the keyword.
  anyOneOf.map (fun o => (o, { o with spec := { o.spec with nullable := none } })) ++
  anyOneOf.map (fun o => ({ o with spec := { o.spec with nullable := none } }, o)) ++
  every 7 (anyOneOf.flatMap fun o => anyOneOf.map fun n => (o, n))

def nullBranchCases : List Json :=
  nullBranchPairs.map fun (l, r) =>
    let o := { l.spec with oneOf := branchOf l.oneOf r.oneOf }
    let n := { r.spec with oneOf := branchOf r.oneOf l.oneOf }
    case (toJson #[nullBranchJson l, nullBranchJson r])
      (ratedJson (noEvidence (NullBranch.report o n) ++ NullBranch.oneOfReport o n (l.sure, r.sure)))

def seed : UInt64 := 0x5EEDD1FF

def vectors : Vectors :=
  run seed do
    let randomPtrs ← many 300 genPointer
    let fixedPairs := fixedPointers.flatMap fun p => (kindsAt p).map fun k => (p, k)
    let randomPairs ← many 300 (do let p ← genPointer; return (p, ← genKind p))
    let pairs := fixedPairs ++ randomPairs
    return {
      model := "Severity"
      seed := seed
      notes := [
        "Values are spelled the way the pointer's position writes them: at a schema position any_schema is \"true\", \"empty_object\" or \"annotation_only_object\" and never_schema is \"false\", \"not_empty\" or \"not_true\"; a member of a union is also \"null_only\" ({\"type\": \"null\"}) or \"null_too\" (a type with nullable: true); at a data position a value is \"true\", \"false\", \"null\" or \"other\" (the string \"x\"). A kind is emitted once per spelling of each value it carries.",
        "A pointer is its tokens; none contains '~' or '/', so the Rust pointer is \"/\" + tokens joined by \"/\" (\"\" for []).",
        "request/response: every fixed pointer with every kind its position can hold, then 300 random (pointer, kind) pairs; parameter: the random pairs only (same Rust table as request).",
        "component: [direction, negated, pointer, kind, unparsed]; the pointer is relative to the component; unparsed (#188) applies failClosed; the retarget record ([\"$ref\"], changed other other), the root with every kind, then the first 100 random pairs, for each direction and negated flag.",
        "severity_on: [surface, change], where a schema change is [tag, pointer, kind]; both surfaces for the three schema variants over every fixed pointer and for every structural change, so the surface delegation and the rows that do not move are both pinned.",
        "Changed with equal values is not emitted: diff_values never produces one, and a schema-position Val is the assertion class, so the boolean-ness a keyword row would read from it is not representable. The retarget record (changed other other) is emitted explicitly.",
        "evidence: [pointer, kind, [may_overlap, null_on_both_sides, declares_properties, accepts_null, feeds_unevaluated, asserts_nothing, siblings_unclear]]; output is [request verdict, response verdict, whether may_overlap decides one of them]. A kind [retyped, old, new] is a changed type keyword, or a changed multipleOf.",
        "retype: [old, new] type keywords as the parser writes them (names joined by \" | \"); output is [request verdict, response verdict].",
        "enum_report: the enum keyword of a root schema, old and new each absent (null) or a list of distinct integers; output is [pointer, kind, request verdict, response verdict] per reported change, in order.",
        "enum_const: [old, new] schema objects holding only enum and const (EnumConst.Spec); output is [pointer, tag, request verdict, response verdict] per reported change, in order.",
        "null_branch: [old, new] schema objects built from NullBranch.Spec (type: \"string\" for hasType, allOf: [{}] for otherRejecting); oneOf with or without a null branch, beside one that may accept null too or one that cannot; output is the records at /nullable, then the record at /oneOf itself or at its null branch, as [pointer, tag, request verdict, response verdict].",
        "bounds: [old, new] schema objects; output is [the reported bounds, the same where the pair is the root of a component seen through an overlay that writes type], each a list of [pointer, tag, request verdict, response verdict, finding] in the order of the pointers."
      ]
      fns := [
        { lean := "Severity.namedTypeSeverity", rust := "contract::named_type_severity",
          cases := ([[], [.nonBreaking], [.review], [.breaking],
            [.nonBreaking, .review], [.review, .breaking], [.breaking, .nonBreaking],
            [.nonBreaking, .nonBreaking]] : List (List Severity)).map fun xs =>
              case (toJson ((xs.map sevName).toArray)) (toJson (sevName (namedTypeSeverity xs))) },
        { lean := "Severity.locate, Severity.underNot, Severity.schemaPosition",
          rust := "diff::value::locate, diff::value::under_not, diff::value::schema_position",
          cases := locateCases (fixedPointers ++ randomPtrs) },
        { lean := "Severity.requestSeverity", rust := "diff::severity(RequestSchemaChanged)",
          cases := tableCases requestSeverity pairs },
        { lean := "Severity.requestSeverity", rust := "diff::severity(ParameterSchemaChanged)",
          cases := tableCases (fun p k => severity (.parameterSchemaChanged p k)) randomPairs },
        { lean := "Severity.responseSeverity", rust := "diff::severity(ResponseSchemaChanged)",
          cases := tableCases responseSeverity pairs },
        { lean := "Severity.severityOn", rust := "diff::severity_on",
          cases := surfaceCases (schemaChanges fixedPairs ++ structural ++ securityChanges) },
        { lean := "Severity.severity", rust := "diff::severity(structural ChangeKind)",
          cases := (structural ++ securityChanges).map fun c => case (changeJson c) (toJson (sevName (severity c))) },
        { lean := "Severity.severity", rust := "diff::severity(ComponentSchemaChanged)",
          cases := componentCases (randomPairs.take 100) },
        { lean := "Severity.requestSeverity, Severity.responseSeverity, Severity.overlapMatters",
          rust := "diff::severity and diff::overlap_matters with evidence",
          cases := evidenceCases },
        { lean := "Severity.retype", rust := "diff::severity on a type keyword",
          cases := typeCases },
        { lean := "EnumReport.report", rust := "diff::value::diff_values on an enum keyword",
          cases := enumCases },
        { lean := "EnumConst.report", rust := "diff::value::diff_values on enum and const",
          cases := enumConstCases },
        { lean := "NullBranch.report", rust := "diff::value::diff_values on the nullable keyword",
          cases := nullBranchCases },
        { lean := "RefDiff.boundRecords", rust := "diff::bounds::Bounds",
          cases := Bounds.cases }
      ]
    }

end Vimanam.Oracle.Severity
