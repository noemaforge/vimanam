/-
# Schema deserialisation and canonicalisation (#181, #167)

`schemaNorm` and `parsesAsSchema` read a value as `models::Schema` leaves it
(a 3.1 `type` array becomes a union string, `"null"` moves to `nullable`, a
typed `null` disappears except `const`, whose present `null` is a value, and
the 3.1 typed keywords validate and recurse through their schema positions,
#188), and `canon` applies `utils::canonicalize_schema_value`. Split out of
`RefDiff.lean`; the module doc there states the whole specification.
-/
import VimanamProofs.RefDiffJson

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Val Node Assertion schemaPosition)

/-! ## Deserialisation (`models::Schema`)

The Rust reads every schema at a typed position (a component, a parameter,
media type or response `schema`, and recursively `properties`/`patternProperties`
values, `items`, `allOf`/`oneOf`/`anyOf`/`prefixItems` members, `not`,
`if`/`then`/`else`, and an object `additionalProperties`/`unevaluatedProperties`/
`unevaluatedItems`) into `models::Schema` and serialises it back before
comparing. That pass changes two things the comparison sees: an OpenAPI 3.1
`type` array becomes a `"a | b"` string (members deduplicated in order) whose
`"null"` member moves to `nullable: true`, and a typed key whose value is `null`
disappears (it is an `Option` that serialises as absent) — except `const`,
whose present `null` is a value (`deserialize_present_value`). The other typed
keys (`title`, `description`, `format`, `$ref`, `dependentRequired`,
`contentEncoding`, `contentMediaType`, `examples`, `exclusiveMinimum`,
`exclusiveMaximum`) are validated and kept as written. Every other key (for
example `$defs`, `dependentSchemas`, `contains`, `propertyNames`,
`contentSchema`, `default`, `pattern`) is an extension kept as written,
unnormalised. A boolean is a schema (#167) and passes through both functions
as written: `schemaNorm`'s rewrites are all in the object arm. -/

/-- The typed keys of `models::Schema`; a `null` value of one is dropped,
except `const`, whose present `null` is a value (`deserialize_present_value`). -/
def typedKeys : List String :=
  ["title", "description", "type", "format", "$ref", "properties", "items", "required",
   "allOf", "oneOf", "anyOf", "enum", "nullable", "additionalProperties",
   "const", "prefixItems", "patternProperties", "dependentRequired", "not",
   "if", "then", "else", "unevaluatedProperties", "unevaluatedItems",
   "contentEncoding", "contentMediaType", "examples", "exclusiveMinimum",
   "exclusiveMaximum"]

/-- `deserialize_optional_type`: a string stays, an array of strings becomes
its members (deduplicated in order) joined by `" | "`, nothing for `[]`. -/
def normType : J → Option J
  | .arr xs =>
    let members := (xs.filterMap fun
      | .str m => some m
      | _ => none).eraseDups
    if members.isEmpty then none else some (.str (unionSep.intercalate members))
  | j => some j

/-- `Schema::normalize_null_type`: a union with a `"null"` member keeps the
other members and sets `nullable: true`; a lone `"null"` stays. -/
def normNull (kvs : List (String × J)) : List (String × J) :=
  match kvs.lookup "type" with
  | some (.str t) =>
    let members := t.splitOn unionSep
    if members.length > 1 && members.contains "null" then
      let rest := unionSep.intercalate (members.filter (· != "null"))
      let kvs := kvs.map fun (k, v) => if k == "type" then (k, .str rest) else (k, v)
      if (kvs.lookup "nullable").isSome then
        kvs.map fun (k, v) => if k == "nullable" then (k, .bool true) else (k, v)
      else kvs ++ [("nullable", .bool true)]
    else kvs
  | _ => kvs

/-- A schema as `models::Schema` deserialisation leaves it. -/
partial def schemaNorm : J → J
  | .obj kvs =>
    let kvs := kvs.filterMap fun (k, v) =>
      if k == "const" then some (k, v)
      else if typedKeys.contains k && v.isNull then none
      else if k == "type" then (normType v).map (k, ·)
      else if k == "properties" || k == "patternProperties" then
        some (k, match v with
          | .obj m => .obj (m.map fun (n, x) => (n, schemaNorm x))
          | v => v)
      else if k == "items" || k == "not" || k == "if" || k == "then" || k == "else" then
        some (k, schemaNorm v)
      else if k == "allOf" || k == "oneOf" || k == "anyOf" || k == "prefixItems" then
        some (k, match v with
          | .arr xs => .arr (xs.map schemaNorm)
          | v => v)
      else if k == "additionalProperties" || k == "unevaluatedProperties"
          || k == "unevaluatedItems" then
        some (k, if v.isObj then schemaNorm v else v)
      else some (k, v)
    .obj (normNull kvs)
  | j => j

/-- Whether `models::Schema` deserialises `j` (#188): a boolean (#167: JSON
Schema 2020-12 §4.3.2 makes `true` and `false` schemas, at every schema
position including a component root), or an object whose typed keys hold, when
not `null`, the types the struct declares (`title`, `description`, `format`,
`$ref`, `contentEncoding`, `contentMediaType` strings; `type` a string or an
array of strings; `properties`/`patternProperties` an object of schemas;
`items`/`not`/`if`/`then`/`else` a schema; `required` an array of strings;
`allOf`/`oneOf`/`anyOf`/`prefixItems` arrays of schemas; `enum` an array;
`nullable` a boolean; `additionalProperties`/`unevaluatedProperties`/
`unevaluatedItems` a boolean or a schema; `dependentRequired` an object of
string arrays; `const`, `examples`, `exclusiveMinimum` and `exclusiveMaximum`
any JSON value). Every other key is an extension and holds anything. -/
partial def parsesAsSchema : J → Bool
  | .bool _ => true
  | .obj kvs => kvs.all fun (k, v) =>
    let str : J → Bool := fun
      | .str _ => true
      | _ => false
    v.isNull ||
    if k == "title" || k == "description" || k == "format" || k == "$ref"
        || k == "contentEncoding" || k == "contentMediaType" then str v
    else if k == "type" then
      match v with
      | .str _ => true
      | .arr xs => xs.all str
      | _ => false
    else if k == "properties" || k == "patternProperties" then
      match v with
      | .obj m => m.all fun (_, x) => parsesAsSchema x
      | _ => false
    else if k == "items" || k == "not" || k == "if" || k == "then" || k == "else" then
      parsesAsSchema v
    else if k == "required" then
      match v with
      | .arr xs => xs.all str
      | _ => false
    else if k == "allOf" || k == "oneOf" || k == "anyOf" || k == "prefixItems" then
      match v with
      | .arr xs => xs.all parsesAsSchema
      | _ => false
    else if k == "enum" then
      match v with
      | .arr _ => true
      | _ => false
    else if k == "nullable" then
      match v with
      | .bool _ => true
      | _ => false
    else if k == "additionalProperties" || k == "unevaluatedProperties"
        || k == "unevaluatedItems" then
      match v with
      | .bool _ => true
      | v => parsesAsSchema v
    else if k == "dependentRequired" then
      match v with
      | .obj m => m.all fun (_, x) =>
        match x with
        | .arr ys => ys.all str
        | _ => false
      | _ => false
    else true
  | _ => false

/-! ## Canonicalisation (`utils::canonicalize_schema_value`) -/

def annotationKeys : List String :=
  ["description", "title", "example", "deprecated", "$schema"]
def schemaMapKeys : List String :=
  ["properties", "patternProperties", "definitions", "$defs", "dependentSchemas"]
def schemaKeys : List String :=
  ["items", "additionalProperties", "not", "unevaluatedProperties", "unevaluatedItems",
   "if", "then", "else", "contains", "propertyNames", "contentSchema"]
def schemaListKeys : List String := ["allOf", "oneOf", "anyOf", "prefixItems"]

/-- A `type` array is a set: sorted by its JSON text, deduplicated; so is a
`"a | b"` union string's member list (`utils::canonicalize_type_union`). -/
def canonType : J → J
  | .arr xs =>
    let sorted := xs.mergeSort (fun a b => decide (a.render ≤ b.render))
    .arr (sorted.foldr (fun x acc => if acc.head?.any (· == x) then acc else x :: acc) [])
  | .str s =>
    if (s.splitOn unionSep).length > 1 then .str (unionSep.intercalate (sortDedup (s.splitOn unionSep)))
    else .str s
  | j => j

/-- Whether canonicalisation drops the key `k` of a schema object. -/
def isAnnotation (k : String) : Bool := k.startsWith "x-" || annotationKeys.contains k

mutual

/-- Strips annotations (`description`, `title`, `example`, `deprecated`,
`$schema`, `x-*`) from schema objects, recursing through the schema grammar, and sorts
`required` and `enum` arrays by their JSON text (`SET_KEYS`). Schema-level
`examples` is semantic (#167) and is kept, not stripped. The recursion follows
`schemaMapKeys` (named schema maps, including `dependentSchemas`),
`schemaKeys` (single nested schemas, including the 3.1 applicators `if`/`then`/
`else`, `contains`, `propertyNames`, `contentSchema`, `unevaluatedProperties`
and `unevaluatedItems`) and `schemaListKeys` (including `prefixItems`); unknown
keys such as `dependentRequired` are left untouched. At a schema position the
walk compares `required` and `enum` as sets, where order does not matter; under
`$defs`/`definitions`, which this recursion reaches and `diff_values` does not
treat as schemas, they are compared by index, where it does. Applied before
references are followed, which is equivalent to main's resolve-then-
canonicalise because stripping is per key at fixed grammar positions and
merging a reference keeps every key at its position. -/
def canon : J → J
  | .obj kvs => .obj (canonFields kvs)
  | j => j
termination_by j => (sizeOf j, 1)

/-- `canon` of a schema object's entries. -/
def canonFields : List (String × J) → List (String × J)
  | [] => []
  | (k, v) :: rest =>
    if isAnnotation k then canonFields rest else (k, canonKeyword k v) :: canonFields rest
termination_by kvs => (sizeOf kvs, 0)

/-- What canonicalising a schema object does to the value of its keyword `k`
(`utils::canonicalize_keyword`). -/
def canonKeyword (k : String) (v : J) : J :=
  if schemaMapKeys.contains k then
    match v with
    | .obj m => .obj (canonMap m)
    | v => v
  else if schemaKeys.contains k then canon v
  else if schemaListKeys.contains k then
    match v with
    | .arr xs => .arr (canonList xs)
    | v => v
  else if k == "type" then canonType v
  else if k == "required" || k == "enum" then
    match v with
    | .arr xs => .arr (xs.mergeSort (fun a b => decide (a.render ≤ b.render)))
    | v => v
  else v
termination_by (sizeOf v, 2)

/-- `canon` of each named schema. -/
def canonMap : List (String × J) → List (String × J)
  | [] => []
  | (n, s) :: rest => (n, canon s) :: canonMap rest
termination_by m => (sizeOf m, 0)

/-- `canon` of each listed schema. -/
def canonList : List J → List J
  | [] => []
  | x :: rest => canon x :: canonList rest
termination_by xs => (sizeOf xs, 0)

end

/-- Whether canonicalising a schema reaches the schemas in the value `v` of its
keyword `k`. Not in a malformed entry, which writes a list where a map of schemas
belongs or the reverse (#188): what is beneath stays as written, although the
comparison descends into it. -/
def canonReaches (k : String) : J → Bool
  | .obj _ => schemaMapKeys.contains k
  | .arr _ => schemaListKeys.contains k
  | _ => false

/-! ## Assertion classes (#167) -/

/-- The keys that assert nothing: the ones canonicalisation drops
(`annotationKeys`), plus `default`, `examples`, `readOnly`, `writeOnly`,
`format`, `$comment` and every `x-*`. Written as the annotation list plus the
rest, so a key cannot be added to canonicalisation and missed by the classifier.
The two lists are not the same and must not be merged: `format` is
assertion-free but still *compared* (a `/format` edit is Review), and
`default`/`examples` are assertion-free and semantic (#167). Assertion class
answers "can this make an instance invalid"; canonicalisation answers "is this
prose". The `content*` annotations are deliberately not here — they are
compared as Review anyway, and calling them *any* would let the
`additionalProperties` written-at-*any* row report `{}` →
`{"contentEncoding": "base64"}` Non-breaking instead of Review. Reporting more
is the safe direction. -/
def assertionFreeKeys : List String :=
  annotationKeys ++ ["default", "examples", "readOnly", "writeOnly", "format", "$comment"]

/-- Whether a key asserts nothing. -/
def isAssertionFree (k : String) : Bool :=
  k.startsWith "x-" || assertionFreeKeys.contains k

/-- Whether a value accepts everything, read one level deep: `true`, or an
object none of whose keys asserts. -/
def assertionAny : J → Bool
  | .bool true => true
  | .obj kvs => kvs.all fun (k, _) => isAssertionFree k
  | _ => false

/-- The assertion class of a schema-position value (JSON Schema 2020-12
§4.3.2). *any*: `true`, or an object none of whose keys asserts. *never*:
`false`, or an object whose only asserting key is `not` with an *any* value —
`{"not": {}}`, `{"not": true}`, `{"not": {"default": 5}}`. Anything else is a
constraint, and an unrecognised key counts as asserting, so the classification
reports more, never less. It is **one level deep**: `{"not": {"not": {}}}` and
`{"not": false}` accept everything too, but recognising that would mean
evaluating the schema rather than reading one key, so they are constraints. -/
def assertion : J → Assertion
  | .bool true => .any
  | .bool false => .never
  | .obj kvs =>
    if kvs.all (fun (k, _) => isAssertionFree k) then .any
    else match kvs.filter (fun (k, _) => !isAssertionFree k) with
      | [("not", v)] => if assertionAny v then .never else .constraint
      | _ => .constraint
  | _ => .constraint

/-- `value::is_null_type`: a schema that is exactly `{"type": "null"}`, but for
annotations. -/
def isNullType : J → Bool
  | .obj kvs => kvs.lookup "type" == some (.str "null") &&
      kvs.all fun (k, _) => k == "type" || isAnnotation k
  | _ => false

/-- `value::writes_null`: whether a schema says itself that it accepts `null`. -/
def writesNull (j : J) : Bool :=
  isNullType j || match j with
    | .obj kvs => kvs.lookup "nullable" == some (.bool true)
    | _ => false

/-- What the severity table observes of a value at a pointer: its assertion
class at a schema position, and for a constraint what it says of `null`; the
value itself at a data position. So `true`,
`{}` and `{"default": 5}` are one value where a schema is compared, and a
boolean at `/default`, `/const` or an `enum` member is data. `null` stays
`null` everywhere: it is an absent schema (a media type without one), which the
response table's root rule reads. -/
def J.valAt (p : Pointer) (j : J) : Val :=
  match j with
  | .null => .null
  | _ =>
    if schemaPosition p then
      match assertion j with
      | .constraint => if isNullType j then .nullOnly else if writesNull j then .nullToo else .other
      | a => Val.ofAssertion a
    else j.val

/-! ## The canonical comparison form (#167) -/

/-- The canonical comparison form of a schema-position value (JSON Schema
2020-12 §4.3.2): `true` is `{}` and `false` is `{"not": {}}`. The recursion
follows `Node.child`, so it descends exactly where the comparison walk descends,
and a boolean at a *value* position (`default: true`, an `enum` member, a
`const`, a `required` name) is left alone. Each rewrite removes one boolean
literal and introduces none (`{"not": {}}` holds no boolean), so it terminates
and `{"not": {"not": {}}}` is a fixed point. Comparison only: the model and the
report keep what the document wrote. -/
partial def canonAt : Node → J → J
  | .schema, .bool true => .obj []
  | .schema, .bool false => .obj [("not", .obj [])]
  | .schema, .obj kvs => .obj (kvs.map fun (k, v) => (k, canonAt (Node.child .schema k) v))
  | .propertyMap, .obj kvs => .obj (kvs.map fun (k, v) => (k, canonAt .schema v))
  | .schemaList _, .arr vs => .arr (vs.map (canonAt .schema))
  | _, v => v

/-- The canonical form of a schema-position value. -/
def canonAssertion (j : J) : J := canonAt .schema j

end Vimanam.RefDiff
