/-
# Sanity checks (#181)

Every `#guard` of the reference model, one block per topic, with the helpers
they share. A `#guard` pins one rule of the definitions in the parts; see
formal/README.md, "Reference semantics of `$ref` diffs", for the rules.
-/
import VimanamProofs.RefDiffViews

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Severity isIndex schemaPosition requestSeverity)

/-! ## Guard helpers -/

private def ref (n : String) : J := .obj [("$ref", .str ("#/components/schemas/" ++ n))]
private def obj1 (k : String) (v : J) : J := .obj [(k, v)]
private def props (kvs : List (String × J)) : J := .obj [("type", .str "object"), ("properties", .obj kvs)]
private def oas3 (comps : List (String × J)) (resp : J) : J :=
  .obj [("openapi", .str "3.0.0"),
    ("paths", obj1 "/a" (obj1 "get" (obj1 "responses" (obj1 "200"
      (obj1 "content" (obj1 "application/json" (obj1 "schema" resp))))))),
    ("components", obj1 "schemas" (.obj comps))]

/-! ## Deserialisation -/

#guard parsesAsSchema (.obj [("type", .str "object"), ("required", .arr [.str "a"])])
#guard parsesAsSchema (.obj [("required", .null), ("x-y", .num "1")])
-- #167 B-17: `not` is a typed schema now, so a malformed value rejects.
#guard !parsesAsSchema (.obj [("not", .num "2")])
-- #188's repro: `required` is a string.
#guard !parsesAsSchema (.obj [("type", .str "object"), ("required", .str "a")])
#guard !parsesAsSchema (.obj [("properties", .obj [("a", .obj [("nullable", .str "yes")])])])
#guard !parsesAsSchema (.obj [("type", .num "1")])
-- #167: a boolean is a schema, at a component root like anywhere else. This
-- guard read `!parsesAsSchema (.bool true)` before #167.
#guard parsesAsSchema (.bool true)
#guard parsesAsSchema (.bool false)

#guard (schemaNorm (.obj [("type", .arr [.str "string", .str "null"])])).render
  == "{\"type\":\"string\",\"nullable\":true}"
#guard (schemaNorm (.obj [("type", .arr [.str "null"])])).render == "{\"type\":\"null\"}"
-- #167: `not` is a typed schema, so `schemaNorm` recurses into it.
#guard (schemaNorm (.obj [("not", .obj [("type", .arr [.str "string", .str "null"])])])).render
  == "{\"not\":{\"type\":\"string\",\"nullable\":true}}"
-- A boolean schema is not rewritten as `{}` (#167).
#guard (schemaNorm (.bool true)).render == "true"
#guard (schemaNorm (.bool false)).render == "false"

-- #167 B-17: the new typed schema positions are normalised recursively.
#guard (schemaNorm (.obj [("prefixItems", .arr [.obj [("type", .arr [.str "string", .str "null"])]])])).render
  == "{\"prefixItems\":[{\"type\":\"string\",\"nullable\":true}]}"
#guard (schemaNorm (.obj [("patternProperties", .obj [
    ("^x", .obj [("type", .arr [.str "string", .str "null"])])])])).render
  == "{\"patternProperties\":{\"^x\":{\"type\":\"string\",\"nullable\":true}}}"
#guard (schemaNorm (.obj [("if", .obj [("type", .arr [.str "integer", .str "null"])])])).render
  == "{\"if\":{\"type\":\"integer\",\"nullable\":true}}"
#guard (schemaNorm (.obj [("unevaluatedProperties", .obj [("type", .arr [.str "string", .str "null"])])])).render
  == "{\"unevaluatedProperties\":{\"type\":\"string\",\"nullable\":true}}"

-- #167 B-17: a typed `null` disappears, except `const` whose present `null`
-- is a value (`deserialize_present_value`).
#guard (schemaNorm (.obj [("prefixItems", .null), ("not", .null), ("examples", .null),
    ("const", .null)])).render == "{\"const\":null}"
#guard parsesAsSchema (.obj [("const", .null), ("examples", .obj [("Example 1", .num "1")]),
    ("exclusiveMinimum", .bool true), ("exclusiveMaximum", .str "x")])

-- #167 B-17: the new typed keys validate their shapes and accept booleans
-- where `models::Schema` does.
#guard !parsesAsSchema (.obj [("not", .num "5")])
#guard !parsesAsSchema (.obj [("prefixItems", .obj [])])
#guard !parsesAsSchema (.obj [("prefixItems", .arr [.num "5"])])
#guard !parsesAsSchema (.obj [("patternProperties", .obj [("a", .num "5")])])
#guard !parsesAsSchema (.obj [("dependentRequired", .obj [("a", .str "b")])])
#guard !parsesAsSchema (.obj [("unevaluatedProperties", .num "5")])
#guard !parsesAsSchema (.obj [("contentEncoding", .num "1")])
#guard !parsesAsSchema (.obj [("contentMediaType", .bool true)])
#guard parsesAsSchema (.obj [("not", .bool true), ("if", .bool false),
    ("prefixItems", .arr [.bool true, .obj [("type", .str "string")]]),
    ("patternProperties", .obj [("^x", .bool false)]),
    ("dependentRequired", .obj [("a", .arr [.str "b"])]),
    ("unevaluatedProperties", .bool false), ("unevaluatedItems", .obj []),
    ("contentEncoding", .str "base64"), ("contentMediaType", .str "application/json")])

/-! ## Canonicalisation -/

-- #167: schema-level `examples` is semantic and survives canonicalisation;
-- `example` is still an annotation and is stripped.
#guard canon (.obj [("description", .str "d"), ("example", .str "e"),
    ("examples", .arr [.str "e"]), ("x-note", .bool true), ("type", .str "string")])
  == .obj [("examples", .arr [.str "e"]), ("type", .str "string")]
#guard !annotationKeys.contains "examples" && isAssertionFree "examples"
#guard assertion (.obj [("examples", .arr [.str "x"])]) == .any
-- #167 Q-2/B-10: `$schema` is an annotation, so canonicalisation drops it
-- and it asserts nothing.
#guard annotationKeys.contains "$schema" && isAssertionFree "$schema"
#guard canon (.obj [("$schema", .str "https://json-schema.org/draft/2020-12/schema"),
    ("type", .str "string")]) == .obj [("type", .str "string")]
#guard assertion (.obj [("$schema", .str "x")]) == .any

-- #167: `prefixItems` is a schema list: annotations inside its members are
-- stripped and nested `required` lists are sorted.
#guard canon (.obj [("prefixItems", .arr [.obj [
    ("description", .str "x"), ("required", .arr [.str "b", .str "a"])]])])
  == .obj [("prefixItems", .arr [.obj [("required", .arr [.str "a", .str "b"])]])]

-- #167: `if`/`then`/`else` hold single schemas and are canonicalised
-- recursively.
#guard canon (.obj [
    ("if", .obj [("description", .str "c"), ("type", .str "b | a")]),
    ("then", .obj [("example", .num "1")]),
    ("else", .obj [("title", .str "t"), ("type", .str "number")])])
  == .obj [("if", .obj [("type", .str "a | b")]),
           ("then", .obj []),
           ("else", .obj [("type", .str "number")])]

-- #167: `dependentSchemas` is a named schema map: the names are data (a key
-- called `description` stays), and the values are canonicalised recursively.
#guard canon (.obj [("dependentSchemas", .obj [
    ("a", .obj [("description", .str "x"), ("required", .arr [.str "b", .str "a"])]),
    ("description", .obj [("title", .str "t"), ("type", .str "string")])])])
  == .obj [("dependentSchemas", .obj [
    ("a", .obj [("required", .arr [.str "a", .str "b"])]),
    ("description", .obj [("type", .str "string")])])]

-- #167: `dependentRequired` is not a schema keyword: its name lists stay
-- untouched and the grammar does not walk it.
#guard canon (.obj [("dependentRequired", .obj [("a", .arr [.str "b", .str "a"])])])
  == .obj [("dependentRequired", .obj [("a", .arr [.str "b", .str "a"])])]
#guard !schemaPosition ["dependentRequired", "a", "0"]
  && Vimanam.Severity.locate ["dependentRequired", "a", "0"] == .other

-- #167: canonicalisation after inlining reaches the 3.1 applicators too, and
-- still leaves `dependentRequired` alone.
#guard canonKeyword "if" (.obj [("description", .str "x"), ("type", .str "string")])
  == .obj [("type", .str "string")]
#guard canonKeyword "dependentSchemas" (.obj [
    ("a", .obj [("description", .str "x"), ("type", .str "string")])])
  == .obj [("a", .obj [("type", .str "string")])]
#guard canonKeyword "dependentRequired" (.obj [("a", .arr [.str "b", .str "a"])])
  == .obj [("a", .arr [.str "b", .str "a"])]

-- A target inlined under `if` is canonicalised after inlining, so a
-- description-only change inside it is no fact.
#guard
  let r := .obj [("if", ref "P")]
  let req (d : String) : J := .obj [
    ("openapi", .str "3.1.0"),
    ("paths", obj1 "/a" (obj1 "post" (obj1 "requestBody" (obj1 "content"
      (obj1 "application/json" (obj1 "schema" r)))))),
    ("components", obj1 "schemas" (obj1 "P" (.obj [("type", .str "string"),
      ("description", .str d)])))]
  (grouped (req "old") (req "new")).isEmpty

/-! ## References -/

#guard refKey? "#/definitions/a~01b" == some (.name "a~1b")
#guard refKey? "#/components/schemas/x~1y" == some (.name "x/y")
#guard refKey? "other.json#/X" == none

-- #167: a local pointer is a key of its own, its RFC 6901-encoded text with
-- the leading `/`, so it cannot be confused with a component name.
#guard refKey? "#/$defs/X" == some (.pointer "/$defs/X")
#guard refKey? "#/components/schemas/A/$defs/B"
  == some (.pointer "/components/schemas/A/$defs/B")
#guard refKey? "#/$defs//$defs/" == some (.pointer "/$defs//$defs/")
-- An unescaped `/` is a token separator (RFC 6901), so this is a pointer and
-- not the component named `a/b`; only `a~1b` names that component.
#guard refKey? "#/components/schemas/a/b" == some (.pointer "/components/schemas/a/b")
-- #167 B-8: pointer keys are RFC 6901-encoded, so escaped and nested paths
-- are distinct keys.
#guard refKey? "#/$defs/a~1b" == some (.pointer "/$defs/a~1b")
#guard refKey? "#/$defs/a/b" == some (.pointer "/$defs/a/b")
#guard refKey? "#/$defs/a~01b" == some (.pointer "/$defs/a~01b")

-- A pointer target is retained only when it resolves and deserialises as a
-- schema; an unresolvable or malformed one leaves the reference literal.
#guard
  let doc := .obj [
    ("paths", obj1 "/a" (obj1 "get" (obj1 "responses" (obj1 "200"
      (obj1 "content" (obj1 "application/json" (obj1 "schema"
        (obj1 "properties" (.obj [
          ("a", .obj [("$ref", .str "#/$defs/Pet")]),
          ("b", .obj [("$ref", .str "#/$defs/Missing")]),
          ("c", .obj [("$ref", .str "#/$defs/NotASchema")])]))))))))),
    ("$defs", .obj [("Pet", obj1 "type" (.str "string")),
                    ("NotASchema", obj1 "type" (.num "1"))])]
  ((side doc).pointers.map (·.1)) == ["/$defs/Pet"]

-- #167 B-8: escaped and nested pointer targets are separate keys, and a
-- change to one is reported against its own owner.
#guard
  let doc (escaped nested : String) : J := .obj [
    ("openapi", .str "3.1.0"),
    ("paths", obj1 "/a" (obj1 "get" (obj1 "responses" (obj1 "200"
      (obj1 "content" (obj1 "application/json" (obj1 "schema"
        (obj1 "properties" (.obj [
          ("escaped", .obj [("$ref", .str "#/$defs/a~1b")]),
          ("nested", .obj [("$ref", .str "#/$defs/a/b")])]))))))))),
    ("$defs", .obj [
      ("a/b", obj1 "type" (.str escaped)),
      ("a", .obj [("b", obj1 "type" (.str nested))])])]
  ((side (doc "string" "integer")).pointers.map (·.1))
      == ["/$defs/a~1b", "/$defs/a/b"]
    && ((grouped (doc "string" "integer") (doc "string" "boolean")).map fun r =>
        (r.owner, r.ptr)) == [(.pair "/$defs/a/b" "/$defs/a/b", ["type"])]
    && ((grouped (doc "string" "integer") (doc "boolean" "integer")).map fun r =>
        (r.owner, r.ptr)) == [(.pair "/$defs/a~1b" "/$defs/a~1b", ["type"])]

-- #167 B-4: boolean targets with `$ref` siblings merge as resolution does:
-- `true` leaves the siblings without `$ref`, and `false` stays `false`.
#guard merge (.bool true) [("type", .str "string")] == .obj [("type", .str "string")]
#guard merge (.bool false) [("description", .str "d")] == .bool false
#guard merge (.bool false) [] == .bool false
-- A target that is no schema stands for itself where a schema meets it (#188).
#guard laidUnder (.str "s") [("description", .str "d")] == .str "s"
#guard laidUnder (.bool true) [("type", .str "string")] == .obj [("type", .str "string")]
#guard merge (.obj [("type", .str "string"), ("format", .str "date")])
    [("type", .str "integer")] == .obj [("format", .str "date"), ("type", .str "integer")]

/-! ## The local walk -/

#guard
  let s : Side :=
    { comps := [("A", .obj [("type", .str "string")])]
      raw := [("A", .obj [("type", .str "string")])]
      unparsed := [] }
  let t : Side :=
    { comps := [("A", .obj [("type", .str "integer")])]
      raw := [("A", .obj [("type", .str "integer")])]
      unparsed := [] }
  let r := .obj [("$ref", .str "#/components/schemas/A"), ("nullable", .bool true)]
  let out := walk s t r r
  -- The sibling is compared at the use (unchanged); the target via a hop.
  out.facts.size == 0 && out.hops.size == 1 && out.hops[0]!.mask == ["nullable"]

-- #187: a one-sided expansion is cut where the compared value pair recurs,
-- never by component name. `B` is recursive through `data`; unrolling it
-- inline once is no change, and changing the unrolled copy's `data.data`
-- to a string is a change there (both were a name cut in the Rust before).
#guard
  let b : J := .obj [("type", .str "object"), ("properties", .obj [
    ("data", .obj [("$ref", .str "#/components/schemas/B")]), ("x", .obj [("type", .str "string")])])]
  let s : Side :=
    { comps := [("B", b)]
      raw := [("B", b)]
      unparsed := [] }
  let unrolled (inner : J) : J := .obj [("type", .str "object"), ("properties", .obj [
    ("data", .obj [("type", .str "object"), ("properties", .obj [
      ("data", inner), ("x", .obj [("type", .str "string")])])]),
    ("x", .obj [("type", .str "string")])])]
  let r := .obj [("$ref", .str "#/components/schemas/B")]
  let noop := walk s s r (unrolled r)
  let changed := walk s s r (unrolled (.obj [("type", .str "string")]))
  noop.facts.size == 0 && noop.hops.size == 1
    && changed.facts.toList.any fun (p, _) => p == ["properties", "data", "properties", "data", "type"]

/-! ## Schema positions (#167) -/

-- The index rule: only a non-empty run of ASCII digits names an element of a
-- composition list.
#guard isIndex "0" && isIndex "10" && isIndex "000"
#guard !isIndex "" && !isIndex "not" && !isIndex "+5" && !isIndex " 5"
  && !isIndex "1.0"

#guard schemaPosition [] && schemaPosition ["properties", "a"]
  && schemaPosition ["allOf", "0"] && schemaPosition ["anyOf", "0", "not"]
#guard !schemaPosition ["allOf", "not"] && !schemaPosition ["allOf", "items"]
  && !schemaPosition ["allOf"] && !schemaPosition ["enum", "0"]
#guard schemaPosition ["prefixItems", "0"] && !schemaPosition ["prefixItems"]

/-! ## The assertion-class rows (#167) -/

-- A request body schema: `true` → `false` is one Breaking class record at the
-- pointer, `true` ↔ `{}` is nothing (one assertion, two spellings), and
-- `true` → `{"type": "string"}` is the `type` row, exactly as
-- `{}` → `{"type": "string"}` is.
#guard
  let req (t : J) : J := .obj [("openapi", .str "3.1.0"),
    ("paths", obj1 "/a" (obj1 "post" (obj1 "requestBody" (obj1 "content"
      (obj1 "application/json" (obj1 "schema" t))))))]
  let g (o n : J) := grouped (req o) (req n)
  let a := g (.bool true) (.bool false)
  let b := g (.bool true) (.obj [])
  let c := g (.bool true) (obj1 "type" (.str "string"))
  a.length == 1 && a[0]!.severity == .breaking && a[0]!.ptr == []
    && b.isEmpty
    && c.length == 1 && c[0]!.severity == .breaking && c[0]!.ptr == ["type"]

-- The record shape decides which rule applies. A one-sided record at
-- `additionalProperties` is a class pair (its absent value is *any*); a
-- two-sided `Changed` is one only when a side accepts nothing, so the keyword
-- rows rate it and the pointer moves into the keyword.
#guard
  let req (ap : J) : J := .obj [("openapi", .str "3.1.0"),
    ("paths", obj1 "/a" (obj1 "post" (obj1 "requestBody" (obj1 "content"
      (obj1 "application/json" (obj1 "schema"
        (obj1 "properties" (obj1 "a" (obj1 "additionalProperties" ap)))))))))]
  let g (o n : J) := grouped (req o) (req n)
  let anyAny := g (.bool true) (.obj [])            -- respelling: nothing
  let becameNever := g (.obj []) (obj1 "not" (.obj []))
  let leftNever := g (.bool false) (.bool true)
  let toType := g (.bool true) (obj1 "type" (.str "string"))
  let fromType := g (obj1 "type" (.str "string")) (.obj [])
  let toFormat := g (.bool true) (obj1 "format" (.str "date"))
  let addedNever := g .null (.bool false)
  anyAny.isEmpty
    && becameNever.length == 1 && becameNever[0]!.severity == .breaking
    && leftNever.length == 1 && leftNever[0]!.severity == .review
    && toType.length == 1 && toType[0]!.severity == .breaking
      && toType[0]!.ptr == ["properties", "a", "additionalProperties", "type"]
    && fromType.length == 1 && fromType[0]!.severity == .breaking
    && toFormat.length == 1 && toFormat[0]!.severity == .review
      && toFormat[0]!.ptr == ["properties", "a", "additionalProperties", "format"]
    && addedNever.length == 1 && addedNever[0]!.severity == .breaking

-- `pointer_matches_inline`'s `schemaPosition pre` hypothesis is not decoration:
-- a `$ref` at `allOf/not` is not a schema position, so the pair's record at
-- `properties/a` is rated by the class rows while the inlined one at
-- `allOf/not/properties/a` is rated by the keyword rows.
#guard
  requestSeverity ["properties", "a"] (.changed .anySchema .neverSchema) == .breaking
    && requestSeverity ["allOf", "not", "properties", "a"] (.changed .tru .fls) == .review

/-! ## Endpoints -/

-- Paths Object extensions are metadata, even when their values resemble
-- PathItems with HTTP methods. They must not create oracle endpoints.
#guard
  let doc := .obj [("paths", .obj [
    ("/health", .obj [("get", .obj [])]),
    ("x-fake", .obj [("get", .obj [])]),
    ("x-owner", .str "team")])]
  (endpoints doc).map (fun e => (e.method, e.path)) == [("GET", "/health")]

-- #167: a webhook is an operation whose identity is `webhooks/NAME`. The
-- Webhooks Object has no Specification Extensions clause (§4.8.1 defines it as
-- a map), so unlike `paths` an `x-…` key is a webhook, not metadata.
#guard
  let doc := .obj [("webhooks", .obj [
    ("newPet", .obj [("post", .obj [])]),
    ("x-newPet", .obj [("post", .obj [])])])]
  (endpoints doc).map (fun e => (e.method, e.path))
    == [("POST", "webhooks/newPet"), ("POST", "webhooks/x-newPet")]

-- #167: a webhook body is a response-directional use — the provider writes it
-- and the consumer must accept it — so a widening there breaks the consumer.
#guard
  let doc := .obj [("openapi", .str "3.1.0"),
    ("webhooks", .obj [("newPet", .obj [("post", .obj [
      ("requestBody", .obj [("content", .obj [("application/json",
        .obj [("schema", obj1 "type" (.str "string"))])])]),
      ("responses", .obj [("200", .obj [("description", .str "ok")])])])])])]
  ((uses doc doc).map (fun u => (u.id, u.dir))) == [("POST webhooks/newPet body", .response)]

-- … and a webhook's response is request-directional: the consumer sends it.
#guard
  let doc := .obj [("openapi", .str "3.1.0"),
    ("webhooks", .obj [("newPet", .obj [("post", .obj [
      ("responses", .obj [("200", .obj [("content", .obj [("application/json",
        .obj [("schema", obj1 "type" (.str "string"))])])])])])])])]
  ((uses doc doc).map (fun u => (u.id, u.dir)))
    == [("POST webhooks/newPet response:200", .request)]

-- A webhook parameter is provider-written too, so its schema is rated by the
-- response table: an `enum` member added is Review there, Non-breaking inline.
#guard
  let doc (e : List String) : J := .obj [("openapi", .str "3.1.0"),
    ("webhooks", .obj [("newPet", .obj [("post", .obj [
      ("parameters", .arr [.obj [("name", .str "x"), ("in", .str "query"),
        ("schema", obj1 "enum" (.arr (e.map .str)))]]),
      ("responses", .obj [("200", .obj [("description", .str "ok")])])])])])]
  let g := grouped (doc ["a"]) (doc ["a", "b"])
  ((uses (doc ["a"]) (doc ["a", "b"])).map (fun u => (u.id, u.dir)))
      == [("POST webhooks/newPet param:query:x", .response)]
    && g.length == 1 && g[0]!.dir == .response && g[0]!.severity == .review

-- A webhook and a path are distinct identities even when the names agree
-- (§4.8.8: a path field name starts with `/`), so a webhook is never paired
-- with a path operation — which would compare a provider-initiated body with
-- a consumer-supplied one.
#guard
  let resp (t : String) : J := obj1 "responses" (obj1 "200" (obj1 "content"
    (obj1 "application/json" (obj1 "schema" (obj1 "type" (.str t))))))
  let doc := .obj [("paths", obj1 "/webhooks/newPet" (obj1 "post" (resp "string"))),
    ("webhooks", .obj [("newPet", obj1 "post" (resp "integer"))])]
  ((uses doc doc).map (fun u => (u.id, u.dir)))
      == [("POST /webhooks/newPet response:200", .response),
          ("POST webhooks/newPet response:200", .request)]
    && ((grouped doc doc).map (fun r => (r.use, r.dir))) == []

/-! ## The grouped view -/

-- #188: an unparseable `definitions` entry is a component, kept as written.
#guard
  let bad (t : String) : J := .obj [("type", .str "object"),
    ("properties", .obj [("a", .obj [("type", .str t)])]), ("required", .str "a")]
  let doc (t : String) : J := .obj [("definitions", .obj [("Bad", bad t)])]
  ((side (doc "string")).comps.lookup "Bad").any (· == bad "string")
    && ((pairWalk (side (doc "string")) (side (doc "integer")) "Bad" "Bad").content.1.map (·.1))
      == [["properties", "a", "type"]]

/-! ## Spec pairs -/

-- A change inside a component reached twice is one grouped record, at the
-- pair, relative pointer.
#guard
  let r := props [("a", ref "T"), ("b", ref "T")]
  let g := grouped (oas3 [("T", props [("x", obj1 "type" (.str "string"))])] r)
    (oas3 [("T", props [("x", obj1 "type" (.str "integer"))])] r)
  g.length == 1 && g[0]!.owner == .pair "T" "T" && g[0]!.ptr == ["properties", "x", "type"]
    && g[0]!.severity == .breaking

-- A self-reference terminates and reports once.
#guard
  let t (ty : String) := props [("self", ref "T"), ("x", obj1 "type" (.str ty))]
  let g := grouped (oas3 [("T", t "string")] (ref "T")) (oas3 [("T", t "boolean")] (ref "T"))
  g.length == 1

-- A sibling overriding `type` masks the component's `type` change at that use.
#guard
  let pinned := .obj [("$ref", .str "#/definitions/T"), ("type", .str "object")]
  let g := grouped (oas3 [("T", obj1 "type" (.str "object"))] pinned)
    (oas3 [("T", obj1 "type" (.str "array"))] pinned)
  g.isEmpty

-- A retarget to an identical component is one Review fact.
#guard
  let same := props [("x", obj1 "type" (.str "string"))]
  let g := grouped (oas3 [("P", same), ("D", same)] (ref "P")) (oas3 [("P", same), ("D", same)] (ref "D"))
  g.length == 1 && g[0]!.severity == .review

-- Outside the grammar (#186) a reference is inlined at the use, not a hop:
-- one Review record at its full pointer, as before #182.
#guard
  let check (r : J) (ptr : Pointer) :=
    let g := grouped (oas3 [("P", obj1 "type" (.str "string"))] r)
      (oas3 [("P", obj1 "type" (.str "integer"))] r)
    g.length == 1 && g[0]!.owner == .use && g[0]!.ptr == ptr && g[0]!.severity == .review
  check (.obj [("type", .str "object"), ("default", ref "P")]) ["default", "type"]
    && check (obj1 "if" (ref "P")) ["if", "type"]
    && check (obj1 "$defs" (obj1 "d" (obj1 "not" (ref "P")))) ["$defs", "d", "not", "type"]

-- #167: `prefixItems` is a composition list in the walk's grammar, so a
-- reference at `prefixItems/0` is a hop with the element's own keyword rows,
-- not an inlined use-site change (#186's list used to include it).
#guard
  let r := obj1 "prefixItems" (.arr [ref "P"])
  let g := grouped (oas3 [("P", obj1 "type" (.str "string"))] r)
    (oas3 [("P", obj1 "type" (.str "integer"))] r)
  g.length == 1 && g[0]!.owner == .pair "P" "P" && g[0]!.ptr == ["type"]
    && g[0]!.severity == .breaking

-- #167: a `#/$defs/X` use is a hop to a declared pointer target, so a change
-- inside `X` is reported once at the pair, at relative pointers — not inlined
-- at the use as it was before #167.
#guard
  let doc (t : String) : J := .obj [
    ("openapi", .str "3.1.0"),
    ("paths", obj1 "/a" (obj1 "get" (obj1 "responses" (obj1 "200"
      (obj1 "content" (obj1 "application/json" (obj1 "schema"
        (obj1 "properties" (obj1 "pet" (.obj [("$ref", .str "#/$defs/Pet")])))))))))),
    ("$defs", obj1 "Pet" (props [("x", obj1 "type" (.str t))]))]
  let g := grouped (doc "string") (doc "integer")
  g.length == 1 && g[0]!.owner == .pair "/$defs/Pet" "/$defs/Pet"
    && g[0]!.ptr == ["properties", "x", "type"] && g[0]!.severity == .breaking

-- A nested pointer (`#/components/schemas/A/$defs/B`) is a key of its own: the
-- component `A` is not what the use reaches.
#guard
  let doc (t : String) : J := .obj [
    ("openapi", .str "3.1.0"),
    ("paths", obj1 "/a" (obj1 "get" (obj1 "responses" (obj1 "200"
      (obj1 "content" (obj1 "application/json" (obj1 "schema"
        (.obj [("$ref", .str "#/components/schemas/A/$defs/B")])))))))),
    ("components", obj1 "schemas" (obj1 "A"
      (obj1 "$defs" (obj1 "B" (props [("x", obj1 "type" (.str t))])))))]
  let g := grouped (doc "string") (doc "integer")
  g.length == 1
    && g[0]!.owner == .pair "/components/schemas/A/$defs/B" "/components/schemas/A/$defs/B"
    && g[0]!.ptr == ["properties", "x", "type"]

-- A set member holding a reference: membership by the written member, the
-- component's change inside it, Review (not an enum member removed).
#guard
  let r := .obj [("type", .str "object"), ("enum", .arr [ref "P"])]
  let g := grouped (oas3 [("P", obj1 "type" (.str "string"))] r)
    (oas3 [("P", obj1 "type" (.str "integer"))] r)
  g.length == 1 && g[0]!.ptr.length == 3 && g[0]!.ptr.getLast? == some "type"
    && g[0]!.severity == .review

-- A member retargeted to an identically shaped component, or inlined, is
-- one Review change of the member, not a member removed plus one added.
#guard
  let ab := [("A", obj1 "type" (.str "string")), ("B", obj1 "type" (.str "string"))]
  let enum1 (m : J) := .obj [("type", .str "string"), ("enum", .arr [m])]
  let g := grouped (oas3 ab (enum1 (ref "A"))) (oas3 ab (enum1 (ref "B")))
  let h := grouped (oas3 ab (enum1 (ref "A"))) (oas3 ab (enum1 (obj1 "type" (.str "string"))))
  let k := grouped (oas3 ab (enum1 (ref "A"))) (oas3 [("A", obj1 "type" (.str "integer"))] (enum1 (ref "A")))
  g.length == 1 && g[0]!.severity == .review && g[0]!.ptr.length == 2
    && h.length == 1 && h[0]!.severity == .review
    && k.length == 1 && k[0]!.ptr.getLast? == some "type"

-- A member is a value: inlining to `{"code": 1}` from a component that also
-- has a `description` is a different value, so a replacement, not a rewrite.
#guard
  let a := [("A", .obj [("code", .num "1"), ("description", .str "x")])]
  let enum1 (m : J) := .obj [("enum", .arr [m])]
  let g := grouped (oas3 a (enum1 (ref "A"))) (oas3 a (enum1 (obj1 "code" (.num "1"))))
  g.length == 2 && g.all fun r => match r.ch with
    | .added _ | .removed _ => true
    | _ => false

-- An inlined self-reference stops at the component already on the chain.
#guard
  let t (ty : String) := .obj [("type", .str ty), ("default", ref "T")]
  let g := grouped (oas3 [("T", t "object")] (ref "T")) (oas3 [("T", t "array")] (ref "T"))
  g.length == 2 && g.all (·.owner == .pair "T" "T")

-- Under `not`, a component's enum narrowing is Review, as it is inline.
#guard
  let r := obj1 "not" (ref "E")
  let g := grouped (oas3 [("E", obj1 "enum" (.arr [.str "a", .str "b"]))] r)
    (oas3 [("E", obj1 "enum" (.arr [.str "a"]))] r)
  g.length == 1 && g[0]!.neg && g[0]!.severity == .review

-- #154: media types match by `mediaKey`, in spec order; a one-sided media
-- type is a record of its own, never a schema change of another one.
#guard
  let m (k : String) (t : String) : Media := (some k, obj1 "type" (.str t))
  let o := [m "application/json" "string", m "application/xml" "string"]
  let n := [m "application/xml" "integer", m "text/plain" "string"]
  let (us, ms) := mediaUses "GET /a response:200" .response o n (.null, .null)
  perMedia o n && us.map (·.id) == ["GET /a response:200 media:application/xml"]
    && ms == [{ use := "GET /a response:200", dir := .response, mediaType := "application/json",
                added := false },
              { use := "GET /a response:200", dir := .response, mediaType := "text/plain",
                added := true }]
    && ms.map (·.severity) == [.breaking, .nonBreaking]

-- A single media type on both sides, or none on one side, or a side without
-- media types (Swagger 2) keeps the comparison from before #154: one use,
-- without a media-type suffix.
#guard
  let m (k : Option String) : Media := (k, obj1 "type" (.str "string"))
  !perMedia [m (some "application/json")] [m (some "application/json")]
    && !perMedia [] [m (some "a/b"), m (some "c/d")]
    && !perMedia [m none] [m (some "a/b"), m (some "c/d")]
    && perMedia [m (some "application/json")] [m (some "application/xml")]
    && perMedia [m (some "application/json")] [m (some "application/json"), m (some "a/b")]
    && perMedia [m (some "application/json")] [m (some "application/json; charset=utf-8")]
    && !perMedia [m (some "application/json")] [m (some "Application/JSON")]
    && !perMedia [m (some "text/plain;charset=utf-8")] [m (some "TEXT/Plain ; Charset=utf-8")]
    && perMedia [m (some "text/plain;charset=utf-8")] [m (some "text/plain;charset=UTF-8")]
    && perMedia [m (some "*/*")] [m (some "application/json")]

-- Matching is case-insensitive where RFC 9110 says so; a matched media type
-- is named as the old side writes it.
#guard
  mediaKey "Application/JSON ; Charset=UTF-8;q=1" == "application/json;charset=UTF-8;q=1"
    && mediaKey "*/*" == "*/*" && mediaKey "a/b;" == "a/b;"
    && (let m (k t : String) : Media := (some k, obj1 "type" (.str t))
        let o := [m "Application/JSON" "string", m "application/xml" "string"]
        let n := [m "application/xml" "string", m "application/json" "integer"]
        let (us, ms) := mediaUses "GET /a response:200" .response o n (.null, .null)
        us.map (·.id) == ["GET /a response:200 media:Application/JSON",
          "GET /a response:200 media:application/xml"] && ms.isEmpty)

-- Two media types of one response reaching the same component: one grouped
-- record per media-type use, both in the response direction.
#guard
  let both (t : String) : J := .obj [("openapi", .str "3.0.0"),
    ("paths", obj1 "/a" (obj1 "get" (obj1 "responses" (obj1 "200"
      (obj1 "content" (.obj [("application/json", obj1 "schema" (ref "T")),
        ("application/xml", obj1 "schema" (ref "T"))])))))),
    ("components", obj1 "schemas" (obj1 "T" (props [("x", obj1 "type" (.str t))])))]
  let g := grouped (both "string") (both "integer")
  g.map (·.use) == ["GET /a response:200 media:application/json",
    "GET /a response:200 media:application/xml"]
    && g.all fun r => r.owner == .pair "T" "T" && r.dir == .response && r.severity == .breaking

/-! ## Inlining within the limit (`settle`) -/

private def twoSides (o n : J) : Side × Side :=
  (⟨[("T", canon o)], [("T", o)], [], [], [], [], false⟩, ⟨[("T", canon n)], [("T", n)], [], [], [], [], false⟩)
private def toT (more : List (String × J) := []) : J :=
  .obj (("$ref", .str "#/components/schemas/T") :: more)
private def said (d : String) : J := .obj [("type", .str "string"), ("description", .str d)]

-- A description is no change where the target is a schema, and is one in data.
#guard let (o, n) := twoSides (said "a") (said "b"); certified o n "if" toT toT
#guard let (o, n) := twoSides (said "a") (said "b"); !certified o n "default" toT toT
-- A changed target is never certified, however it is reached.
#guard let (o, n) := twoSides (.obj [("maxLength", .num "1")]) (.obj [("maxLength", .num "2")])
  !certified o n "if" toT toT && !certified o n "const" toT toT
-- The place the certificate has to refuse: beside a boolean target even a
-- description decides what inlining gives (`{}` or `true`).
#guard let (o, n) := twoSides (.bool true) (.bool true)
  let a := toT [("description", .str "x")]
  !certified o n "if" a toT && !(canonKeyword "if" (o.inline [] .schema a) == n.inline [] .schema toT)
-- `nullable: false` beside a reference says nothing in a schema, wherever one is
-- inlined; in data, also in the data of such a schema, it is a key like any other.
#guard let (o, n) := twoSides (said "a") (said "a")
  let a := toT [("nullable", .bool false)]
  let same (k : String) (f : J → J) := match (settle o n 9 k (f a) (f toT)).1 with
    | .compare x y => x == y
    | .same => true
    | .cut => false
  schemaKeys.all (fun k => same k id && same k (obj1 "contains"))
    && schemaMapKeys.all (same · (obj1 "x")) && schemaListKeys.all (same · fun x => .arr [x])
    && ["default", "const", "example", "enum", "x"].all (!same · id)
    && !same "if" (obj1 "const") && !same "default" (obj1 "not") && !same "$defs" id
-- Without room a changed position is cut and an unchanged one is not.
#guard let (o, n) := twoSides (said "a") (.obj [])
  (match (settle o n 0 "if" toT toT).1 with | .cut => true | _ => false)
#guard let (o, _) := twoSides (said "a") (.obj [])
  (match (settle o o 0 "if" toT toT).1 with | .same => true | _ => false)

end Vimanam.RefDiff
