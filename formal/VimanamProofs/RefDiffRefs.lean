/-
# References and components (#181, #167)

How a `$ref` names its target (`refKey?`: a declared component's name, or a
local JSON Pointer), one document's components and pointer targets (`Side`,
`side`), the overlay `merge`, and the one-sided expansion `Side.inline` with
its `maxResolveDepth` and `expansionBudget` limits. Split out of
`RefDiff.lean`; the module doc there states the whole specification.
-/
import VimanamProofs.RefDiffSchema

namespace Vimanam.RefDiff

/-! ## References

A reference's target is either a declared component's name or a local JSON
Pointer (#167: JSCORE §9.2.1 makes `#/…` a same-document pointer fragment, and
OAS 3.1.1 §4.3.1 requires parsing the whole document before deeming a
reference unresolvable). The two cannot be confused: a pointer key keeps its
leading `/`, and only a component name that itself contains a `/` can shadow
one — and components are looked up first, as `DocResolver` does. -/

/-- A `$ref`'s target: a declared component name, or a local JSON Pointer. -/
inductive RefKey where
  /-- A component's bare decoded name: `#/components/schemas/a~1b` is `a/b`. -/
  | name (n : String)
  /-- A local pointer's RFC 6901-encoded text, leading `/`: `#/$defs/X` is
  `/$defs/X`, and `#/$defs/a~1b` is `/$defs/a~1b` (distinct from
  `#/$defs/a/b` -> `/$defs/a/b`). -/
  | pointer (p : String)
  deriving DecidableEq, Repr, Inhabited

/-- The key as the string a `Side` is keyed by: the component name, or the
pointer text. -/
def RefKey.text : RefKey → String
  | .name n => n
  | .pointer p => p

/-- The decoded tokens of a local JSON Pointer fragment (`#/a~1b/c` is
`["a/b", "c"]`; `#/$defs//$defs/` keeps its empty tokens), `none` for a
reference that is not same-document (`other.json#/X`). -/
def pointerSegments? (r : String) : Option (List String) :=
  (afterPrefix? "#/" r).map fun rest => (rest.splitOn "/").map decodeToken

/-- The key a local `$ref` names (`resolve::reference_name`): a component's
bare name when `#/components/schemas/` or `#/definitions/` is followed by
exactly one token (`#/components/schemas/a~1b` is the name `a/b`); any other
local pointer as its RFC 6901-encoded text including the leading `/`
(`#/components/schemas/A/$defs/B` is `/components/schemas/A/$defs/B`;
`#/$defs/a~1b` is `/$defs/a~1b`, distinct from `#/$defs/a/b` ->
`/$defs/a/b`, #167 B-8); `none` for a reference that is not local.

`#/components/schemas/a/b` is a **pointer**, not the name `a/b`: RFC 6901
makes an unescaped `/` a token separator, so the escaped `a~1b` is the only
spelling of that component name. Before #167 the whole remainder was decoded
and the unescaped form reached the component named `a/b` too. -/
def refKey? (r : String) : Option RefKey :=
  match pointerSegments? r with
  | none => none
  | some segs =>
    match segs with
    | ["components", "schemas", t] => some (.name t)
    | ["definitions", t] => some (.name t)
    | _ => some (.pointer ("/" ++ "/".intercalate (segs.map encodeToken)))

/-- The decoded tokens of a `$ref` that is a local pointer rather than a
component name, `none` for a component name and for a non-local reference. -/
def pointerTokens? (r : String) : Option (List String) :=
  match refKey? r with
  | some (.pointer _) => pointerSegments? r
  | _ => none

/-- The value a decoded pointer addresses (`utils::resolve_ref`): objects by
key, arrays by index, `none` when the path leaves the document. -/
def pointerValue? (doc : J) (segs : List String) : Option J :=
  segs.foldl (fun acc seg =>
    acc.bind fun cur =>
      match cur with
      | .obj kvs => kvs.lookup seg
      | .arr xs => (seg.toNat?).bind fun i => xs[i]?
      | _ => none) (some doc)

/-- Every `$ref` string in `j`, in document order (`collect_pointer_targets`). -/
partial def refStrings : J → List String
  | .obj kvs => kvs.flatMap fun (k, v) =>
      (match k, v with
       | "$ref", .str r => [r]
       | _, _ => []) ++ refStrings v
  | .arr xs => xs.flatMap refStrings
  | _ => []

/-! ## A document's components and pointer targets -/

/-- One document's components and local pointer targets: canonicalised
(`comps`, `pointers`, what a hop compares) and as deserialised (`raw`,
`rawPointers`, what a reference outside the schema grammar is replaced by:
`DocResolver::component_value`). A key is the same in both. -/
structure Side where
  comps : List (String × J)
  raw : List (String × J)
  /-- The `definitions` entries that do not deserialise as a schema (#188). -/
  unparsed : List String := []
  /-- The local pointer targets the document references (#167), canonicalised:
  `ApiDocumentation.pointer_targets`, by RFC 6901-encoded pointer text. -/
  pointers : List (String × J) := []
  /-- The same targets, as deserialised. -/
  rawPointers : List (String × J) := []
  /-- The `unevaluated*` keywords the document writes anywhere
  (`models::Unevaluated`). -/
  unevaluated : List String := []
  /-- Whether what is beside a `$ref` holds as well as what its target says
  (`SourceText::siblings_apply`): from OpenAPI 3.1 on. -/
  siblingsApply : Bool := false

/-- A component's or pointer target's canonical value (components first: only
a component name containing a `/` can shadow a pointer key). -/
def Side.target (s : Side) (key : String) : J :=
  ((s.comps.lookup key <|> s.pointers.lookup key)).getD .null

/-- A component's or pointer target's value as deserialised. -/
def Side.rawTarget (s : Side) (key : String) : J :=
  ((s.raw.lookup key <|> s.rawPointers.lookup key)).getD .null

/-- Whether this side declares `k`: a name in `components.schemas` /
`definitions`, or a retained pointer target (#167). This is
`DocResolver::declares`, the gate of the walk's edge decision: an undeclared
key is compared as written (rule 3). A pointer target that did not deserialise
as a schema is not retained at all, so it stays literal rather than failing
closed; `unparsed` stays a `definitions` question. -/
def Side.declares (s : Side) (k : RefKey) : Bool :=
  match k with
  | .name n => (s.comps.lookup n).isSome
  | .pointer p => (s.pointers.lookup p).isSome

/-- `resolve::MAX_RESOLVE_DEPTH`. -/
def maxResolveDepth : Nat := 64

/-- `resolve::EXPANSION_BUDGET`: one-sided expansions one local walk may make
(#187 review). Cutting on a recurring pair bounds each chain, but not the
tree of chains: two cycles of lengths `a` and `b` facing each other branch
until the pair recurs, about `a·b` levels deep, so the walk is exponential
in that. Past the budget a one-sided reference is compared as written, which
always reports a `$ref` added or removed there, and everything at and beneath
it fails closed (`closeAt`): a cut never hides a Breaking change. -/
def expansionBudget : Nat := 4096

/-- Whether `nullable: false` is written (`refname::is_idle`). Beside a `$ref` it
in a schema says nothing: OpenAPI 3.0 ignores what is beside one, and 3.1 does not
know the keyword. So there it never overrides what the target says about `null`.
In data (`Reading.data`) it is a key like any other. -/
def idleNullable (kvs : List (String × J)) : Bool := kvs.lookup "nullable" == some (.bool false)

/-- Whether the key `k` of a reference object `kvs` says something beside the
`$ref`. -/
def isSibling (kvs : List (String × J)) (k : String) : Bool :=
  k != "$ref" && !(k == "nullable" && idleNullable kvs)

/-- What stands beside the `$ref` of the reference object `kvs`. -/
def siblings (kvs : List (String × J)) : List (String × J) := kvs.filter (isSibling kvs ·.1)

/-- `j` as a reference to a component or pointer target this side declares:
the key and the siblings (`siblings`). An undeclared or external
reference is `none`: it stays a literal object. -/
def Side.declRef? (s : Side) (j : J) : Option (String × List (String × J)) :=
  match j with
  | .obj kvs =>
    match kvs.lookup "$ref" with
    | some (.str r) =>
      match refKey? r with
      | some k => if s.declares k then some (k.text, siblings kvs) else none
      | none => none
    | _ => none
  | _ => none

/-- Whether the key `k` of the object `kvs` says nothing in a schema: a
`nullable: false` beside a reference this side declares. -/
def Side.idle (s : Side) (kvs : List (String × J)) (k : String) : Bool :=
  k == "nullable" && idleNullable kvs && (s.declRef? (.obj kvs)).isSome

/-- An object as a schema is read: without what is `idle`. -/
def Side.asRead (s : Side) (kvs : List (String × J)) : List (String × J) :=
  kvs.filter (!s.idle kvs ·.1)

def typeNamed (s : String) : Option Vimanam.Severity.TypeName :=
  match s with
  | "integer" => some .integer
  | "number" => some .number
  | "string" => some .string
  | "boolean" => some .boolean
  | "object" => some .object
  | "array" => some .array
  | "null" => some .null
  | _ => none

/-- The names a `type` keyword's value holds (`align::types_of_keyword`), `none`
when one of them is not a type. -/
def typeNames? : J → Option (List Vimanam.Severity.TypeName)
  | .str s => (s.splitOn unionSep).mapM typeNamed
  | .arr [] => none
  | .arr xs => xs.mapM fun
    | .str s => typeNamed s
    | _ => none
  | _ => none

/-- Whether the siblings of a reference have a `type` that is not `null`, so that the
target's `nullable: true` does not hold there (`refname::excludes_null`). A `type` of
`[string, "null"]` is read as `string` with `nullable: true`, so `type` alone does not
replace all that the target's said. -/
def excludesNull (kvs : List (String × J)) : Bool :=
  kvs.lookup "nullable" != some (.bool true) &&
    match (kvs.lookup "type").bind typeNames? with
    | some names => !names.contains .null
    | none => false

/-- The value resolution gives `key` at the top of component `name`
(`DocResolver::resolved_key`): its own key (one of its `siblings`, if it is a
reference), else, while the component is a `$ref` to another declared component or
pointer target, that target's, hop by hop; `none` at a cycle, an undeclared target
or after `maxResolveDepth` hops, where resolution leaves the reference literal. A
`nullable` stops at siblings that exclude `null` (`excludesNull`). -/
partial def Side.resolvedKey (s : Side) (name key : String) : Option J :=
  let rec loop (seen : List String) (cur : J) : Option J :=
    let own := match s.declRef? cur with
      | some (_, sibs) => sibs.lookup key
      | none => cur.field? key
    match own with
    | some v => some v
    | none =>
      if key == "nullable" && (s.declRef? cur).any (excludesNull ·.2) then none else
      match cur.field? "$ref" with
      | some (.str r) =>
        match refKey? r with
        | some k =>
          if !s.declares k || seen.contains k.text || seen.length > maxResolveDepth then none
          else loop (k.text :: seen) (s.target k.text)
        | none => none
      | _ => none
  match s.comps.lookup name <|> s.pointers.lookup name with
  | some t => loop [name] t
  | none => none

/-- What a declared reference that leads back to itself says: its siblings. -/
def Side.dropRef (s : Side) (j : J) : J :=
  match s.declRef? j with
  | some (_, sibs) => .obj sibs
  | none => j

/-- A target with siblings laid over it (siblings win, `DocResolver::merge_target`
and `resolve_schema_reference_merged`, #167 B-4). A bare reference is its
target whatever its JSON type; a `true` target leaves the siblings without
`$ref`, and a `false` target stays `false` (the conjunction with `false`
accepts nothing). -/
def merge (t : J) (sibs : List (String × J)) : J :=
  if sibs.isEmpty then t else
  match t with
  | .bool false => .bool false
  | .obj tk => .obj ((tk.filter fun (k, _) => !(sibs.any (·.1 == k))) ++ sibs)
  | _ => .obj sibs

/-- The target of a reference that meets an inline schema
(`DocResolver::merge_target`): `merge`, but a target that is no schema (#188)
stands there without the siblings, or nothing would be left that differs. -/
def laidUnder (t : J) (sibs : List (String × J)) : J :=
  match t with
  | .obj _ | .bool _ => merge t sibs
  | _ => t

/-! ## A document's components -/

/-- The document's components (`parser::extract_schemas`): every
`components.schemas` entry, then every top-level `definitions` entry whose
name is not taken, in either OpenAPI version; as deserialised,
canonicalised. A `definitions` entry `models::Schema` cannot deserialise
(`parsesAsSchema`, #188) is a component all the same, as written: nothing is
normalised in it, and it is compared like any other (the report also names
it). Before #188 the Rust dropped it, so a change inside it went unreported.

Then the local pointer targets the document references (#167,
`parser::collect_pointer_targets`): every `#/…` reference that is not a
component name, decoded, resolved against the document and retained when it
deserialises as a schema, in first-reference order. A pointer whose target
does not deserialise as a schema, or does not resolve, is not retained: its
reference stays literal, compared as written (rule 3), which is the behaviour
before #167. -/
def side (doc : J) : Side :=
  let entries (j : Option J) : List (String × J) := match j with
    | some (.obj kvs) => kvs
    | _ => []
  let comps := (entries ((doc.field? "components").bind (·.field? "schemas"))).map
    fun (k, v) => (k, schemaNorm v)
  let defs := (entries (doc.field? "definitions")).filter fun (k, _) => (comps.lookup k).isNone
  let all := comps ++ defs.map fun (k, v) => (k, if parsesAsSchema v then schemaNorm v else v)
  let ptrs := (refStrings doc).foldl (fun (acc : List (String × J)) r =>
    match pointerTokens? r with
    | some segs =>
      let p := "/" ++ "/".intercalate (segs.map encodeToken)
      if acc.any (·.1 == p) then acc
      else
        match pointerValue? doc segs with
        | some t => if parsesAsSchema t then acc ++ [(p, t)] else acc
        | none => acc
    | none => acc) []
  ⟨all.map fun (k, v) => (k, canon v), all,
    (defs.filter fun (_, v) => !parsesAsSchema v).map (·.1),
    ptrs.map fun (p, t) => (p, canon t), ptrs.map fun (p, t) => (p, schemaNorm t),
    ["unevaluatedProperties", "unevaluatedItems"].filter fun k =>
      (doc.render.splitOn k).length > 1,
    match doc.field? "openapi" with
    | some (.str v) => v.startsWith "3." && !v.startsWith "3.0"
    | _ => false⟩

end Vimanam.RefDiff
