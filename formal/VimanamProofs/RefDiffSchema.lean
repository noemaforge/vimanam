/-
# Schema deserialisation and canonicalisation (#181)

`schemaNorm` and `parsesAsSchema` read a value as `models::Schema` leaves it
(a 3.1 `type` array becomes a union string, `"null"` moves to `nullable`, a
typed `null` disappears, #188), and `canon` applies
`utils::canonicalize_schema_value`. Split out of `RefDiff.lean`; the module
doc there states the whole specification.
-/
import VimanamProofs.RefDiffJson

namespace Vimanam.RefDiff

/-! ## Deserialisation (`models::Schema`)

The Rust reads every schema at a typed position (a component, a parameter,
media type or response `schema`, and recursively `properties` values,
`items`, `allOf`/`oneOf`/`anyOf` members and an object `additionalProperties`)
into `models::Schema` and serialises it back before comparing. That pass
changes two things the comparison sees: an OpenAPI 3.1 `type` array becomes a
`"a | b"` string (members deduplicated in order) whose `"null"` member moves
to `nullable: true`, and a typed key whose value is `null` disappears (it is
an `Option` that serialises as absent). Every other key (`not`, `default`,
`patternProperties`, ...) is kept as written, unnormalised. A boolean is a
schema (#167) and passes through both functions as written: `schemaNorm`'s
rewrites are all in the object arm. -/

/-- The typed keys of `models::Schema`; a `null` value of one is dropped. -/
def typedKeys : List String :=
  ["title", "description", "type", "format", "$ref", "properties", "items", "required",
   "allOf", "oneOf", "anyOf", "enum", "nullable", "additionalProperties"]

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
      if typedKeys.contains k && v.isNull then none
      else if k == "type" then (normType v).map (k, ·)
      else if k == "properties" then
        some (k, match v with
          | .obj m => .obj (m.map fun (n, x) => (n, schemaNorm x))
          | v => v)
      else if k == "items" then some (k, schemaNorm v)
      else if k == "allOf" || k == "oneOf" || k == "anyOf" then
        some (k, match v with
          | .arr xs => .arr (xs.map schemaNorm)
          | v => v)
      else if k == "additionalProperties" then
        some (k, if v.isObj then schemaNorm v else v)
      else some (k, v)
    .obj (normNull kvs)
  | j => j

/-- Whether `models::Schema` deserialises `j` (#188): a boolean (#167: JSON
Schema 2020-12 §4.3.2 makes `true` and `false` schemas, at every schema
position including a component root), or an object whose typed keys hold, when
not `null`, the types the struct declares (`title`, `description`, `format`,
`$ref` strings; `type` a string or an array of strings; `properties` an object
of schemas; `items` a schema; `required` an array of strings;
`allOf`/`oneOf`/`anyOf` arrays of schemas; `enum` an array; `nullable` a
boolean; `additionalProperties` a boolean or a schema). Every other key is an
extension and holds anything. -/
partial def parsesAsSchema : J → Bool
  | .bool _ => true
  | .obj kvs => kvs.all fun (k, v) =>
    let str : J → Bool := fun
      | .str _ => true
      | _ => false
    v.isNull ||
    if k == "title" || k == "description" || k == "format" || k == "$ref" then str v
    else if k == "type" then
      match v with
      | .str _ => true
      | .arr xs => xs.all str
      | _ => false
    else if k == "properties" then
      match v with
      | .obj m => m.all fun (_, x) => parsesAsSchema x
      | _ => false
    else if k == "items" then parsesAsSchema v
    else if k == "required" then
      match v with
      | .arr xs => xs.all str
      | _ => false
    else if k == "allOf" || k == "oneOf" || k == "anyOf" then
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
    else if k == "additionalProperties" then
      match v with
      | .bool _ => true
      | v => parsesAsSchema v
    else true
  | _ => false

/-! ## Canonicalisation (`utils::canonicalize_schema_value`) -/

def annotationKeys : List String := ["description", "title", "example", "examples", "deprecated"]
def schemaMapKeys : List String := ["properties", "patternProperties", "definitions", "$defs"]
def schemaKeys : List String := ["items", "additionalProperties", "not"]
def schemaListKeys : List String := ["allOf", "oneOf", "anyOf"]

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

/-- Strips annotations (`description`, `title`, `example(s)`, `deprecated`,
`x-*`) from schema objects, recursing through the schema grammar, and sorts
`required` and `enum` arrays by their JSON text (`SET_KEYS`). At a schema
position the walk compares them as sets, where order does not matter; under
`$defs`/`definitions`, which this recursion reaches and `diff_values` does
not treat as schemas, they are compared by index, where it does. Applied before
references are followed, which is equivalent to main's resolve-then-
canonicalise because stripping is per key at fixed grammar positions and
merging a reference keeps every key at its position. -/
partial def canon : J → J
  | .obj kvs =>
    .obj <| (kvs.filter fun (k, _) => !(k.startsWith "x-" || annotationKeys.contains k)).map
      fun (k, v) =>
        if schemaMapKeys.contains k then
          (k, match v with
            | .obj m => .obj (m.map fun (n, s) => (n, canon s))
            | v => v)
        else if schemaKeys.contains k then (k, canon v)
        else if schemaListKeys.contains k then
          (k, match v with
            | .arr xs => .arr (xs.map canon)
            | v => v)
        else if k == "type" then (k, canonType v)
        else if k == "required" || k == "enum" then
          (k, match v with
            | .arr xs => .arr (xs.mergeSort (fun a b => decide (a.render ≤ b.render)))
            | v => v)
        else (k, v)
  | j => j

end Vimanam.RefDiff
