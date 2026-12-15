/-
# Sanity checks (#181)

Every `#guard` of the reference model, one block per topic, with the helpers
they share. A `#guard` pins one rule of the definitions in the parts; see
formal/README.md, "Reference semantics of `$ref` diffs", for the rules.
-/
import VimanamProofs.RefDiffViews

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Severity)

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
#guard parsesAsSchema (.obj [("required", .null), ("x-y", .num "1"), ("not", .num "2")])
-- #188's repro: `required` is a string.
#guard !parsesAsSchema (.obj [("type", .str "object"), ("required", .str "a")])
#guard !parsesAsSchema (.obj [("properties", .obj [("a", .obj [("nullable", .str "yes")])])])
#guard !parsesAsSchema (.obj [("type", .num "1")])
#guard !parsesAsSchema (.bool true)

#guard (schemaNorm (.obj [("type", .arr [.str "string", .str "null"])])).render
  == "{\"type\":\"string\",\"nullable\":true}"
#guard (schemaNorm (.obj [("type", .arr [.str "null"])])).render == "{\"type\":\"null\"}"
#guard (schemaNorm (.obj [("not", .obj [("type", .arr [.str "string", .str "null"])])])).render
  == "{\"not\":{\"type\":[\"string\",\"null\"]}}"

/-! ## References -/

#guard refName? "#/definitions/a~01b" == some "a~1b"
#guard refName? "#/components/schemas/x~1y" == some "x/y"
#guard refName? "other.json#/X" == none

/-! ## The local walk -/

#guard
  let s : Side := ⟨[("A", .obj [("type", .str "string")])], [("A", .obj [("type", .str "string")])], []⟩
  let t : Side := ⟨[("A", .obj [("type", .str "integer")])], [("A", .obj [("type", .str "integer")])], []⟩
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
  let s : Side := ⟨[("B", b)], [("B", b)], []⟩
  let unrolled (inner : J) : J := .obj [("type", .str "object"), ("properties", .obj [
    ("data", .obj [("type", .str "object"), ("properties", .obj [
      ("data", inner), ("x", .obj [("type", .str "string")])])]),
    ("x", .obj [("type", .str "string")])])]
  let r := .obj [("$ref", .str "#/components/schemas/B")]
  let noop := walk s s r (unrolled r)
  let changed := walk s s r (unrolled (.obj [("type", .str "string")]))
  noop.facts.size == 0 && noop.hops.size == 1
    && changed.facts.toList.any fun (p, _) => p == ["properties", "data", "properties", "data", "type"]

/-! ## Endpoints -/

-- Paths Object extensions are metadata, even when their values resemble
-- PathItems with HTTP methods. They must not create oracle endpoints.
#guard
  let doc := .obj [("paths", .obj [
    ("/health", .obj [("get", .obj [])]),
    ("x-fake", .obj [("get", .obj [])]),
    ("x-owner", .str "team")])]
  (endpoints doc).map (fun e => (e.method, e.path)) == [("GET", "/health")]

/-! ## The grouped view -/

-- #188: an unparseable `definitions` entry is a component, kept as written.
#guard
  let bad (t : String) : J := .obj [("type", .str "object"),
    ("properties", .obj [("a", .obj [("type", .str t)])]), ("required", .str "a")]
  let doc (t : String) : J := .obj [("definitions", .obj [("Bad", bad t)])]
  ((side (doc "string")).comps.lookup "Bad").any (· == bad "string")
    && ((pairContent (side (doc "string")) (side (doc "integer")) "Bad" "Bad").1.map (·.1))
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
    && check (obj1 "prefixItems" (.arr [ref "P"])) ["prefixItems", "0", "type"]
    && check (obj1 "$defs" (obj1 "d" (obj1 "not" (ref "P")))) ["$defs", "d", "not", "type"]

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

end Vimanam.RefDiff
