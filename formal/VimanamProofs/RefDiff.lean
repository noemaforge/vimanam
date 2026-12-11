/-
# Reference semantics of the `$ref`-aware schema diff (#181)

An executable reference model of what `vimanam diff` is meant to report for
schemas that use `$ref`, written as the specification #181 lacks. It is an
oracle, not a proof development: `lake exe refdiff` evaluates it on spec pairs
and `scripts/formal/refdiff-harness.py` compares it with the Rust. The
definitions are `partial` (executable, not yet usable in proofs) and the
sanity checks are `#guard`s. formal/README.md, "Reference semantics of `$ref`
diffs", states the same rules in prose.

## The two views

* **Per path** (`perPath`): what fully inlining both sides and diffing the
  resolved trees by JSON pointer reports at one use, which is main's
  semantics, minus main's artifacts: cycle cuts are keyed by component *name*
  pair in lockstep (not by ref spelling, side by side), there is no 64-hop
  cap, and a cut contributes nothing (main compares the two literal `$ref`
  objects there).
* **Grouped** (`grouped`): the same changes regrouped by *owner*, the deepest
  component pair `(X_old, Y_new)` whose expansion produced the change (or the
  use site itself), with the pointer relative to the owner, the usage
  direction, and the set of uses that reach it. This is #181's intended
  output.

Both are computed from one local walk (`go`) that compares two schemas the
way `diff_values` does, except at a `$ref`:

1. **Both sides reference a declared component** (`X`, `Y`): a *hop*. The
   `$ref` keys are not compared. Every key that a sibling sets on either side
   (`mask`) is compared here, at the current owner, as the effective value:
   the sibling if that side has one, else the target's value (siblings win,
   as `utils::resolve_schema_value` merged them). Everything else belongs to
   the pair `(X, Y)`, compared once, at relative pointers.
2. **One side references a declared component, the other is an inline
   object**: the reference is expanded in place, one hop (target with
   siblings merged over it), and the walk continues at the same owner. Two
   sides can keep expanding each other forever (each facing the other's
   inline content); the walk is a function of the value pair it compares, so
   it stops where a pair it produced by expansion recurs deeper on the chain,
   and reports nothing there. A pair that recurs at the same pointer is an
   alias loop (`X = {"$ref": X, "type": "array"}`): its value is the fixpoint,
   the merged siblings without `$ref`.
3. **Anything else**, including a reference to an undeclared component and a
   reference facing a non-object or nothing, is compared as written.

Rules 1 and 2 apply only at schema positions of the `diff_values` grammar
(`Node.schema`). Where the walk leaves the grammar (`Node.opaq`, `Node.set`:
`default`, `const`, `enum` members, `if`, `prefixItems`, `$defs`, ...), a
reference is not a schema use the table can rate (#186): both sides are
inlined in full (`Side.inline`, components as deserialised, cut by name on
the chain or after `maxResolveDepth`) and compared as plain JSON (`rawCmp`)
at the current owner, where `locate` makes every change Review, as diffing
did before #182. A `required`/`enum` set keeps its members as written
(`setCmp`): a member written the same on both sides that holds a reference
is inlined and compared inside the member, Review; a member rewritten to the
same canonical content (retargeted, inlined, extracted) is one Review change
of the member; any other member is added or removed with the set's verdict.

A hop is a *state* `(X, Y, mask, neg)`. The pair's content is visible at a
state except under the masked top-level keys (overlay masking: a key a
sibling overrides at the hop comes from the sibling, not from the
component), and pairs nested in the content are reached under the same rule.
A nested hop at the pair's root (an alias, `X = {"$ref": Z}`) inherits the
outer mask. `neg` records that the hop sits under a `not` keyword in its
owner (or its owner was so reached); verdicts there are Review, as
`under_not` makes them for inline schemas.

## Abstractions and boundary

* JSON objects keep the order they were given; the CLI front end
  (`OracleExport/RefDiffMain.lean`) reads documents in spec order, as
  `serde_json` with `preserve_order` does. Media types (#154) are matched by
  `mediaKey`, so which uses exist does not depend on order; order fixes only
  the order of uses and records, and, when a side names no media type (a
  Swagger 2 side), which of the other side's media types is "the first that
  has a schema".
* Components are `components.schemas` then unclaimed `definitions`, in
  either kind of document (`side`). Component names come from
  `#/components/schemas/NAME` and `#/definitions/NAME` (decoded), as in
  `resolve::reference_name`.
* Numbers compare by `Lean.Json`'s rendering, not `serde_json`'s identity
  (`1` vs `1.0`, integers past `u64`): not specified.
* Endpoints match on `(METHOD, path)` only (moves are not paired, as in
  v1 output). A use is a non-body parameter (by `(name, in)`, then a
  location change), the request body, or a response status present on both
  sides, with the schemas `diff/mod.rs` takes for them (`uses`); a body or
  response with several media types is one use per media type both sides
  declare (`perMedia`, #154), and a media type one side lacks is a
  `MediaRec` with the media-type rows of `Severity.lean`. Schemas are
  read as `models::Schema` deserialisation leaves them (`schemaNorm`).
* References are hops only at schema positions of the `diff_values` grammar
  (`Node`); elsewhere (`default`, `if`, `prefixItems`, `$defs`, ...) they are
  inlined (#186, see above).
* Not modelled: parameter, request-body and response `$ref`s, non-object
  component targets beyond "compare as written", Swagger 2
  `consumes`/`produces`, and everything outside schema comparison
  (structural endpoint changes) except the media types a matched body or
  response gains or loses (`mediaChanges`, #154).
-/
import VimanamProofs.Severity

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Kind Val Severity Node Loc locate underNot
  requestSeverity responseSeverity failClosed)

/-! ## JSON -/

/-- A JSON value. A number is the text `Lean.Json` renders for it after
parsing (`OracleExport/RefDiffMain.lean`), which is not the Rust's
`serde_json` identity: `1` and `1.0`, or `100` and `1e2`, may compare equal
here and differ there, and integers past `u64` are exact here where
`serde_json` rounds them to `f64`. See formal/README.md, Not covered. -/
inductive J where
  | null
  | bool (b : Bool)
  | num (s : String)
  | str (s : String)
  | arr (xs : List J)
  | obj (kvs : List (String × J))
  deriving Inhabited, Repr

namespace J

/-- Structural equality; objects compare as maps (key order is ignored, as
`serde_json::Map` equality does). -/
partial def beq : J → J → Bool
  | .null, .null => true
  | .bool a, .bool b => a == b
  | .num a, .num b => a == b
  | .str a, .str b => a == b
  | .arr xs, .arr ys => xs.length == ys.length && (xs.zip ys).all fun (x, y) => beq x y
  | .obj a, .obj b =>
    a.length == b.length && a.all fun (k, v) =>
      match b.lookup k with
      | some w => beq v w
      | none => false
  | _, _ => false

instance : BEq J := ⟨beq⟩

/-- A JSON string literal. -/
def quote (s : String) : String :=
  let body := s.toList.foldl (fun acc c =>
    acc ++ match c with
      | '"' => "\\\""
      | '\\' => "\\\\"
      | '\n' => "\\n"
      | '\t' => "\\t"
      | '\r' => "\\r"
      | c => if c.toNat < 0x20 then
          "\\u00" ++ String.ofList [Nat.digitChar (c.toNat / 16), Nat.digitChar (c.toNat % 16)]
        else String.singleton c) ""
  "\"" ++ body ++ "\""

/-- Compact JSON text, as `serde_json`'s `to_string` writes it. -/
partial def render : J → String
  | .null => "null"
  | .bool b => if b then "true" else "false"
  | .num s => s
  | .str s => quote s
  | .arr xs => "[" ++ ",".intercalate (xs.map render) ++ "]"
  | .obj kvs => "{" ++ ",".intercalate (kvs.map fun (k, v) => quote k ++ ":" ++ render v) ++ "}"

def field? (j : J) (k : String) : Option J :=
  match j with
  | .obj kvs => kvs.lookup k
  | _ => none

def isObj : J → Bool
  | .obj _ => true
  | _ => false

def isNull : J → Bool
  | .null => true
  | _ => false

def keys : J → List String
  | .obj kvs => kvs.map (·.1)
  | _ => []

/-- What the severity table can observe of a value. -/
def val : J → Val
  | .bool true => .tru
  | .bool false => .fls
  | .null => .null
  | _ => .other

end J

/-- Sorted, without duplicates. -/
def sortDedup (xs : List String) : List String :=
  (xs.mergeSort (fun a b => decide (a ≤ b))).eraseDups

/-- The separator of a `type` union string (`models::TYPE_UNION_SEPARATOR`). -/
def unionSep : String := " | "

/-! ## Deserialisation (`models::Schema`)

The Rust reads every schema at a typed position (a component, a parameter,
media type or response `schema`, and recursively `properties` values,
`items`, `allOf`/`oneOf`/`anyOf` members and an object `additionalProperties`)
into `models::Schema` and serialises it back before comparing. That pass
changes two things the comparison sees: an OpenAPI 3.1 `type` array becomes a
`"a | b"` string (members deduplicated in order) whose `"null"` member moves
to `nullable: true`, and a typed key whose value is `null` disappears (it is
an `Option` that serialises as absent). Every other key (`not`, `default`,
`patternProperties`, ...) is kept as written, unnormalised. -/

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

/-- Whether `models::Schema` deserialises `j` (#188): an object whose typed
keys hold, when not `null`, the types the struct declares (`title`,
`description`, `format`, `$ref` strings; `type` a string or an array of
strings; `properties` an object of schemas; `items` a schema; `required` an
array of strings; `allOf`/`oneOf`/`anyOf` arrays of schemas; `enum` an
array; `nullable` a boolean; `additionalProperties` a boolean or a schema).
Every other key is an extension and holds anything. -/
partial def parsesAsSchema : J → Bool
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

/-! ## References -/

/-- Decodes one JSON pointer token (`~1` is `/`, then `~0` is `~`). -/
def decodeToken (t : String) : String := (t.replace "~1" "/").replace "~0" "~"

/-- Encodes one JSON pointer token. -/
def encodeToken (t : String) : String := (t.replace "~" "~0").replace "/" "~1"

/-- `p` with `pre` removed, if `p` starts with it. -/
def afterPrefix? (pre p : String) : Option String :=
  if p.startsWith pre then some (String.ofList (p.toList.drop pre.length)) else none

/-- The component a `$ref` names (`resolve::reference_name`): the two local
spellings are the same name. -/
def refName? (r : String) : Option String :=
  (afterPrefix? "#/components/schemas/" r <|> afterPrefix? "#/definitions/" r).map decodeToken

#guard refName? "#/definitions/a~01b" == some "a~1b"
#guard refName? "#/components/schemas/x~1y" == some "x/y"
#guard refName? "other.json#/X" == none

/-- One document's components: canonicalised (`comps`, what a hop
compares) and as deserialised (`raw`, what a reference outside the schema
grammar is replaced by: `DocResolver::component_value`). The same names. -/
structure Side where
  comps : List (String × J)
  raw : List (String × J)
  /-- The `definitions` entries that do not deserialise as a schema (#188). -/
  unparsed : List String := []

def Side.target (s : Side) (name : String) : J := (s.comps.lookup name).getD .null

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

/-- `j` as a reference to a component this side declares: the name and the
siblings (every key but `$ref`). An undeclared or external reference is
`none`: it stays a literal object. -/
def Side.declRef? (s : Side) (j : J) : Option (String × List (String × J)) :=
  match j with
  | .obj kvs =>
    match kvs.lookup "$ref" with
    | some (.str r) =>
      match refName? r with
      | some n => if (s.comps.lookup n).isSome then some (n, kvs.filter (·.1 != "$ref")) else none
      | none => none
    | _ => none
  | _ => none

/-- The value resolution gives `key` at the top of component `name`
(`DocResolver::resolved_key`): its own key, else, while the component is a
`$ref` to another declared component, that component's, hop by hop; `none`
at a cycle, an undeclared target or after `maxResolveDepth` hops, where
resolution leaves the reference literal. -/
partial def Side.resolvedKey (s : Side) (name key : String) : Option J :=
  let rec loop (seen : List String) (cur : J) : Option J :=
    match cur.field? key with
    | some v => some v
    | none =>
      match cur.field? "$ref" with
      | some (.str r) =>
        match refName? r with
        | some nxt =>
          if (s.comps.lookup nxt).isNone || seen.contains nxt || seen.length > maxResolveDepth then none
          else loop (nxt :: seen) (s.target nxt)
        | none => none
      | _ => none
  match s.comps.lookup name with
  | some t => loop [name] t
  | none => none

/-- An object without its `$ref` key. -/
def dropRef : J → J
  | .obj kvs => .obj (kvs.filter (·.1 != "$ref"))
  | j => j

/-- A target with siblings laid over it (siblings win). -/
def merge (t : J) (sibs : List (String × J)) : J :=
  if sibs.isEmpty then t else
  match t with
  | .obj tk => .obj ((tk.filter fun (k, _) => !(sibs.any (·.1 == k))) ++ sibs)
  | _ => .obj sibs

/-- `j` with every component reference replaced by its target as
deserialised (siblings merged over it), recursively, as
`DocResolver::inline` does outside the schema grammar (#186): a component
already on `stack` (by name), or past `maxResolveDepth` of them, stays the
object as written. -/
partial def Side.inline (s : Side) (stack : List String) (j : J) : J :=
  match s.declRef? j with
  | some (x, sibs) =>
    if stack.length ≥ maxResolveDepth || stack.contains x then j
    else s.inline (x :: stack) (merge ((s.raw.lookup x).getD .null) sibs)
  | none =>
    match j with
    | .obj kvs => .obj (kvs.map fun (k, v) => (k, s.inline stack v))
    | .arr xs => .arr (xs.map (s.inline stack))
    | j => j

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

/-- The severity table's view of a change. -/
def Ch.kind : Ch → Kind
  | .added v => .added v.val
  | .removed v => .removed v.val
  | .changed a b => .changed a.val b.val
  | .retargeted _ _ => .changed .other .other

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

/-- `canonicalize_schema` beneath `$defs`/`definitions` (which it treats as
maps of schemas though `diff_values` does not): applied to what inlining put
there, as the Rust canonicalises after inlining. Elsewhere outside the
grammar canonicalisation does not reach. -/
def canonOutside (p : Pointer) (j : J) : J :=
  match p.getLast?, j with
  | some k, .obj m => if k == "$defs" || k == "definitions" then .obj (m.map fun (n, s) => (n, canon s)) else j
  | _, _ => j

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
    for k in sortDedup mask do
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

/-- `diff_nodes` without references: objects key-wise, sets as sets, other
arrays by index, scalars by equality. -/
partial def plain (os ns : Side) (chain : List (Pointer × J × J)) (node : Node) (p : Pointer)
    (o n : J) : W Unit := do
  match o, n with
  | .obj ok, .obj nk =>
    -- In key order (`byKey`), as the Rust walks: see `spent`.
    for (k, ov) in byKey ok do
      goOpt os ns chain (node.child k) (p ++ [k]) (some ov) (nk.lookup k)
    for (k, nv) in byKey nk do
      if (ok.lookup k).isNone then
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

/-! ## Spec pairs: uses -/

inductive Dir where
  | request
  | response
  deriving DecidableEq, Repr, Inhabited

def Dir.name : Dir → String
  | .request => "request"
  | .response => "response"

/-- One schema use of a matched endpoint: `METHOD path` plus `param:IN:NAME`,
`body` or `response:STATUS`, the last two followed by ` media:TYPE` when
the body or response is compared media type by media type (#154). -/
structure Use where
  id : String
  dir : Dir
  old : J
  new : J
  deriving Inhabited

def methods : List String := ["get", "put", "post", "delete", "options", "head", "patch", "trace"]

/-- An endpoint: method (upper case), path, operation, path-level parameters. -/
structure Endpoint where
  method : String
  path : String
  op : J
  pathParams : List J

def endpoints (doc : J) : List Endpoint :=
  match doc.field? "paths" with
  | some (.obj ps) =>
    ps.filter (fun (path, _) => !path.startsWith "x-") |>.flatMap fun (path, item) =>
      let pp := match item.field? "parameters" with
        | some (.arr xs) => xs
        | _ => []
      methods.filterMap fun m =>
        (item.field? m).map fun op => ⟨m.toUpper, path, op, pp⟩
  | _ => []

-- Paths Object extensions are metadata, even when their values resemble
-- PathItems with HTTP methods. They must not create oracle endpoints.
#guard
  let doc := .obj [("paths", .obj [
    ("/health", .obj [("get", .obj [])]),
    ("x-fake", .obj [("get", .obj [])]),
    ("x-owner", .str "team")])]
  (endpoints doc).map (fun e => (e.method, e.path)) == [("GET", "/health")]

/-- The document's components (`parser::extract_schemas`): every
`components.schemas` entry, then every top-level `definitions` entry whose
name is not taken, in either OpenAPI version; as deserialised,
canonicalised. A `definitions` entry `models::Schema` cannot deserialise
(`parsesAsSchema`, #188) is a component all the same, as written: nothing is
normalised in it, and it is compared like any other (the report also names
it). Before #188 the Rust dropped it, so a change inside it went unreported. -/
def side (doc : J) : Side :=
  let entries (j : Option J) : List (String × J) := match j with
    | some (.obj kvs) => kvs
    | _ => []
  let comps := (entries ((doc.field? "components").bind (·.field? "schemas"))).map
    fun (k, v) => (k, schemaNorm v)
  let defs := (entries (doc.field? "definitions")).filter fun (k, _) => (comps.lookup k).isNone
  let all := comps ++ defs.map fun (k, v) => (k, if parsesAsSchema v then schemaNorm v else v)
  ⟨all.map fun (k, v) => (k, canon v), all,
    (defs.filter fun (_, v) => !parsesAsSchema v).map (·.1)⟩

/-- Endpoint matching: exact `(METHOD, path)`. Move pairing (operationId,
`v<digits>` segments) only renames the use in Markdown and v2 output; the v1
records the harness compares never pair moves, so the model does not. -/
def matchEndpoints (old new : List Endpoint) : List (Endpoint × Endpoint) :=
  old.filterMap fun o => (new.find? fun n => n.method == o.method && n.path == o.path).map (o, ·)

/-- A parameter's identity: `(name, in)`, each `""` when absent (serde
defaults). -/
def strOf : Option J → String
  | some (.str s) => s
  | _ => ""

def paramKey (p : J) : String × String := (strOf (p.field? "name"), strOf (p.field? "in"))

/-- `parser::dedup_parameters` over path-level then operation-level
parameters: one per `(name, in)`, in first-seen position, the last
declaration winning. -/
def params (e : Endpoint) : List J :=
  let ops := match e.op.field? "parameters" with
    | some (.arr xs) => xs
    | _ => []
  (e.pathParams ++ ops).foldl (fun acc p =>
    if acc.any (paramKey · == paramKey p) then
      acc.map fun q => if paramKey q == paramKey p then p else q
    else acc ++ [p]) []

/-- A typed `schema` field, as deserialised. -/
def schemaField? (j : J) : Option J := (j.field? "schema").bind fun
  | .null => none
  | s => some (schemaNorm s)

/-- `diff::parameter_schema_json`: the parameter's `schema`, else its inline
`type`/`format`/`items`/`enum` keys (kept as written), else `null`; in either
OpenAPI version. -/
def paramSchema (p : J) : J :=
  match schemaField? p with
  | some s => s
  | none =>
    match ["type", "format", "items", "enum"].filterMap fun k => (p.field? k).map (k, ·) with
    | [] => .null
    | kvs => .obj kvs

/-- `diff::diff_parameter_pair`: both `schema`s when both parameters have
one, else each side's `parameter_schema_json`. -/
def paramPair (po pn : J) : J × J :=
  match schemaField? po, schemaField? pn with
  | some a, some b => (a, b)
  | _, _ => (paramSchema po, paramSchema pn)

/-- `markdown::response_schema`: the response's own `schema`, else the first
media type that has one. The schema a response is compared by when its
media types are not matched one by one (`perMedia`). -/
def responseSchema (r : J) : J :=
  match schemaField? r with
  | some s => s
  | none =>
    match r.field? "content" with
    | some (.obj media) => (media.findSome? fun (_, m) => schemaField? m).getD .null
    | _ => .null

/-- A body or response schema with the media type it is declared under
(`none`: Swagger 2, where a body parameter or a response `schema` names no
media type). -/
abbrev Media := Option String × J

/-- Optional whitespace (RFC 9110 `OWS`): a space or a tab. -/
def ows (c : Char) : Bool := c == ' ' || c == '\t'

/-- `s` without leading and trailing `OWS`. -/
def owsTrim (s : String) : String :=
  String.ofList ((s.toList.dropWhile ows).reverse.dropWhile ows).reverse

/-- ASCII lower case (`str::to_ascii_lowercase`; `Char.toLower` maps only
`A`-`Z`). -/
def asciiLower (s : String) : String := s.map Char.toLower

/-- One `;`-separated parameter of a media-type key, as matched: trimmed of
`OWS`, its name (before the first `=`) in ASCII lower case, its value as
written. -/
def mediaParam (seg : String) : String :=
  match (owsTrim seg).splitOn "=" with
  | n :: v :: rest => asciiLower n ++ "=" ++ "=".intercalate (v :: rest)
  | [n] => asciiLower n
  | [] => ""

/-- The key a media type is matched by (`diff::media_key`, #154 review):
RFC 9110 §8.3.1 makes the type, the subtype and parameter names
case-insensitive, and allows `OWS` around `;`. So the `type/subtype` is
trimmed and lower-cased, and each parameter is `mediaParam`; parameter
values (`charset=UTF-8`), wildcards (`*/*`, `application/*`) and the set and
order of parameters stay as written, so changing one is a removal plus an
addition (conservative). A `;` inside a quoted value is not special. -/
def mediaKey (s : String) : String :=
  match s.splitOn ";" with
  | t :: ps => ";".intercalate (asciiLower (owsTrim t) :: ps.map mediaParam)
  | [] => ""

/-- The matching key of an entry (`none` for no media type). -/
def Media.key (m : Media) : Option String := m.1.map mediaKey

/-- The first entry per matching key, in order (`diff::body_entries`,
`diff::response_entries`). -/
def dedupMedia (xs : List Media) : List Media :=
  xs.foldl (fun acc x => if acc.any (·.key == x.key) then acc else acc ++ [x]) []

/-- The endpoint's request bodies (#154): every declared `in: body`
parameter (no media type), then the parser's synthetic body parameter per
`requestBody.content` entry, in spec order, one per media type (the first
wins); each schema `null` when the media type has none. -/
def bodies (e : Endpoint) : List Media :=
  let declared := ((params e).filter (·.field? "in" == some (.str "body"))).map fun p =>
    ((none : Option String), (schemaField? p).getD .null)
  let content := match (e.op.field? "requestBody").bind (·.field? "content") with
    | some (.obj ms) => ms.map fun (k, m) => (some k, (schemaField? m).getD .null)
    | _ => []
  dedupMedia (declared ++ content)

/-- A response's media types (#154): its own `schema` (no media type), else
every `content` entry in spec order; each schema `null` when the media type
has none. -/
def responseMedia (r : J) : List Media :=
  match schemaField? r with
  | some s => [(none, s)]
  | none =>
    match r.field? "content" with
    | some (.obj ms) => dedupMedia (ms.map fun (k, m) => (some k, (schemaField? m).getD .null))
    | _ => []

/-- Whether a body's or response's two sides are compared media type by
media type, matched by `mediaKey` (#154; `diff::per_media`). They are not,
and the one schema of each side is compared as before #154 (the first body,
or `responseSchema`), when a side names no media type (Swagger 2, so a
2-to-3 migration still compares its schemas), when a side has no media type
at all (a response that gained or lost its whole body: one root change), or
when each side has exactly one and it is the same one (by `mediaKey`: a
respelling such as `application/json` to `Application/JSON` is the same
media type, and reports nothing). So a spec whose
bodies and responses keep their single media type reports exactly what it
reported before. -/
def perMedia (o n : List Media) : Bool :=
  !((o ++ n).any (·.1.isNone)) && !o.isEmpty && !n.isEmpty &&
    !(o.length == 1 && n.length == 1 && o.map Media.key == n.map Media.key)

/-- The media types of `o` that `n` also has (by `mediaKey`), in `o`'s
order, with both schemas, named as the old side writes them. -/
def mediaPairs (o n : List Media) : List (String × J × J) :=
  o.filterMap fun x@(k, a) => k.bind fun k =>
    (n.find? (·.key == x.key)).map fun (_, b) => (k, a, b)

/-- The media types of `a` that `b` lacks (by `mediaKey`), in `a`'s order,
as `a` writes them. -/
def mediaOnly (a b : List Media) : List String :=
  a.filterMap fun x@(k, _) => k.bind fun k => if b.any (·.key == x.key) then none else some k

/-- A media type one side of a matched body or response lacks (#154). -/
structure MediaRec where
  /-- The body or response: `METHOD path body` or `METHOD path response:STATUS`. -/
  use : String
  dir : Dir
  mediaType : String
  /-- Added (only the new side has it), else removed. -/
  added : Bool
  deriving BEq, Inhabited, Repr

/-- `diff::severity` on the record (`Severity.lean`'s media-type rows). -/
def MediaRec.severity (r : MediaRec) : Severity :=
  Severity.severity <| match r.dir, r.added with
    | .request, true => .requestMediaTypeAdded
    | .request, false => .requestMediaTypeRemoved
    | .response, true => .responseMediaTypeAdded
    | .response, false => .responseMediaTypeRemoved

/-- One matched body or response: its schema uses (one, or one per shared
media type, `id` suffixed ` media:TYPE`) and its one-sided media types,
removals in old order then additions in new order. -/
def mediaUses (id : String) (dir : Dir) (o n : List Media) (single : J × J) :
    List Use × List MediaRec :=
  if perMedia o n then
    ((mediaPairs o n).map fun (k, a, b) =>
        ({ id := s!"{id} media:{k}", dir, old := canon a, new := canon b } : Use),
      (mediaOnly o n).map (fun k => { use := id, dir, mediaType := k, added := false }) ++
        (mediaOnly n o).map (fun k => { use := id, dir, mediaType := k, added := true }))
  else ([{ id, dir, old := canon single.1, new := canon single.2 }], [])

/-- `diff::diff_parameters`' pairing of non-body parameters: by `(name, in)`,
then a parameter that left one location for another under the same name,
when the name is unambiguous among the removed ones and has one unpaired
candidate among the added ones (a location change; its schema is still
compared, under the new location). -/
def pairParams (old new : List J) : List (J × J) :=
  let byKey := old.filterMap fun po => (new.find? (paramKey · == paramKey po)).map (po, ·)
  let removed := old.filter fun po => !(new.any (paramKey · == paramKey po))
  let added := new.filter fun pn => !(old.any (paramKey · == paramKey pn))
  let (moved, _) := removed.foldl (fun (acc, paired) po =>
    let name := (paramKey po).1
    let sameName := (removed.filter fun q => (paramKey q).1 == name).length
    let cands := (List.range added.length).filter fun i =>
      (paramKey added[i]!).1 == name && !paired.contains i
    match cands with
    | [i] => if sameName == 1 then (acc ++ [(po, added[i]!)], paired ++ [i]) else (acc, paired)
    | _ => (acc, paired)) (([] : List (J × J)), ([] : List Nat))
  byKey ++ moved

/-- Every schema use of one matched endpoint pair, as deserialised,
canonicalised, and its one-sided media types (#154). -/
def endpointUses (eo en : Endpoint) : List Use × List MediaRec :=
  let ep := s!"{en.method} {en.path}"
  let nonBody (e : Endpoint) := (params e).filter fun p => p.field? "in" != some (.str "body")
  let ps := (pairParams (nonBody eo) (nonBody en)).map fun (po, pn) =>
    let (so, sn) := paramPair po pn
    ({ id := s!"{ep} param:{(paramKey pn).2}:{(paramKey pn).1}"
       dir := .request, old := canon so, new := canon sn } : Use)
  let body : List Use × List MediaRec :=
    match bodies eo, bodies en with
    | bo@(b :: _), bn@(c :: _) => mediaUses s!"{ep} body" .request bo bn (b.2, c.2)
    | _, _ => ([], [])
  let resp : List (List Use × List MediaRec) :=
    match eo.op.field? "responses", en.op.field? "responses" with
    | some (.obj ro), some (.obj rn) =>
      ro.filterMap fun (status, r) =>
        (rn.lookup status).map fun r' =>
          mediaUses s!"{ep} response:{status}" .response (responseMedia r) (responseMedia r')
            (responseSchema r, responseSchema r')
    | _, _ => []
  (((ps ++ body.1 ++ resp.flatMap (·.1))).filter fun u => !(u.old.isNull && u.new.isNull),
    body.2 ++ resp.flatMap (·.2))

/-- Every schema use of every matched endpoint, as deserialised,
canonicalised. -/
def uses (oldDoc newDoc : J) : List Use :=
  (matchEndpoints (endpoints oldDoc) (endpoints newDoc)).flatMap fun (eo, en) =>
    (endpointUses eo en).1

/-- Every one-sided media type of every matched body and response (#154). -/
def mediaChanges (oldDoc newDoc : J) : List MediaRec :=
  (matchEndpoints (endpoints oldDoc) (endpoints newDoc)).flatMap fun (eo, en) =>
    (endpointUses eo en).2

/-! ## Grouped view -/

/-- A hop state: the component pair, the keys siblings mask at the hop, and
whether the hop is under a `not`. -/
structure St where
  old : String
  new : String
  mask : List String
  neg : Bool
  deriving BEq, Inhabited, Repr

/-- Who a change belongs to. -/
inductive Owner where
  | use
  | pair (old new : String)
  deriving BEq, Inhabited, Repr

/-- One reported change, as seen from one use. -/
structure Rec where
  use : String
  dir : Dir
  owner : Owner
  ptr : Pointer
  ch : Ch
  neg : Bool
  /-- The change fails closed (`Severity.failClosed`): its owner pair has a
  side that is a `definitions` entry that does not deserialise (#188), or it
  sits at or beneath a pointer its walk closed (`Out.closed`); never set on
  a retarget fact. -/
  closed : Bool := false
  deriving Inhabited

instance : BEq Rec where
  beq a b := a.use == b.use && a.dir == b.dir && a.owner == b.owner && a.ptr == b.ptr
    && a.ch == b.ch && a.neg == b.neg

/-- The verdict: Review under `not` and for retargets, otherwise the
direction's table on the owner-relative pointer; inside a pair with an
unparseable side (#188), or beneath a refused or unparsed one-sided
expansion, `failClosed` makes a Review Breaking. -/
def Rec.severity (r : Rec) : Severity :=
  match r.ch with
  | .retargeted _ _ => .review
  | c =>
    failClosed r.closed <|
    if r.neg then .review else
    match r.dir with
    | .request => requestSeverity r.ptr c.kind
    | .response => responseSeverity r.ptr c.kind

/-- Visible at a state: not under a masked top-level key. -/
def visible (mask : List String) (p : Pointer) : Bool :=
  match p with
  | [] => true
  | k :: _ => !mask.contains k

/-- A pair's content, compared once: the targets walked from their roots with
`required` suppression applied
over the pair's own comparison. -/
def pairContent (os ns : Side) (x y : String) : List (Pointer × Ch) × List Hop :=
  let out := walk os ns (os.target x) (ns.target y)
  (suppress out.facts.toList, out.hops.toList)

/-- Where a pair's own walk closed (`Out.closed`). -/
def pairClosed (os ns : Side) (x y : String) : Array Pointer :=
  (walk os ns (os.target x) (ns.target y)).closed

/-- The state a hop leads to from a state (or from the use: `mask = []`,
`neg = false`). A hop at the owner's root inherits the outer mask. -/
def next (mask : List String) (neg : Bool) (h : Hop) : St :=
  { old := h.old, new := h.new
    mask := if h.at_.isEmpty then sortDedup (mask ++ h.mask) else h.mask
    neg := neg || underNot h.at_ }

-- #188: an unparseable `definitions` entry is a component, kept as written.
#guard
  let bad (t : String) : J := .obj [("type", .str "object"),
    ("properties", .obj [("a", .obj [("type", .str t)])]), ("required", .str "a")]
  let doc (t : String) : J := .obj [("definitions", .obj [("Bad", bad t)])]
  ((side (doc "string")).comps.lookup "Bad").any (· == bad "string")
    && ((pairContent (side (doc "string")) (side (doc "integer")) "Bad" "Bad").1.map (·.1))
      == [["properties", "a", "type"]]

/-- Every state reachable from a use's own hops (breadth first, each state
once; there are finitely many). -/
partial def reach (os ns : Side) (todo : List St) (seen : List St) : List St :=
  match todo with
  | [] => seen.reverse
  | s :: rest =>
    if seen.contains s then reach os ns rest seen else
    let (_, hops) := pairContent os ns s.old s.new
    let nxt := (hops.filter (visible s.mask ·.at_)).map (next s.mask s.neg)
    reach os ns (rest ++ nxt) (s :: seen)

/-- Everything one use reaches, grouped by owner. -/
def groupedUse (os ns : Side) (u : Use) : List Rec :=
  let out := walk os ns u.old u.new
  let atUse := (suppress out.facts.toList).map fun (p, c) =>
    ({ use := u.id, dir := u.dir, owner := .use, ptr := p, ch := c, neg := false,
       closed := closedAt out.closed p } : Rec)
  let states := reach os ns (out.hops.toList.map (next [] false)) []
  let fromPairs := states.flatMap fun s =>
    let (facts, _) := pairContent os ns s.old s.new
    let own := Owner.pair s.old s.new
    let unparsed := os.unparsed.contains s.old || ns.unparsed.contains s.new
    let closed := pairClosed os ns s.old s.new
    let vis := (facts.filter (visible s.mask ·.1)).map fun (p, c) =>
      ({ use := u.id, dir := u.dir, owner := own, ptr := p, ch := c, neg := s.neg,
         closed := unparsed || closedAt closed p } : Rec)
    if s.old == s.new then vis
    else { use := u.id, dir := u.dir, owner := own, ptr := [], ch := .retargeted s.old s.new,
           neg := s.neg } :: vis
  (atUse ++ fromPairs).eraseDups

/-- The grouped view of a spec pair. -/
def grouped (oldDoc newDoc : J) : List Rec :=
  let (os, ns) := (side oldDoc, side newDoc)
  (uses oldDoc newDoc).flatMap (groupedUse os ns)

/-! ## Per-path view -/

/-- A pair's content as the per-path view needs it: changes, hops, and where
one-sided expansion was cut. -/
abbrev PairOut := List (Pointer × Ch) × List Hop × List Pointer

/-- Every pair's content, computed once per spec pair and looked up by name. -/
abbrev Contents := List ((String × String) × PairOut)

/-- The contents of every pair reachable from `states`. Unsuppressed: the
per-path view applies `required` suppression once, over the whole tree. -/
def contents (os ns : Side) (states : List St) : Contents :=
  (states.map fun s => (s.old, s.new)).eraseDups.map fun (x, y) =>
    let out := walk os ns (os.target x) (ns.target y)
    ((x, y), (out.facts.toList, out.hops.toList, out.cuts.toList))

/-- What the per-path unfolding of one use collected: changes at absolute
pointers, and the absolute pointers where it was cut. -/
structure PathAcc where
  facts : Array (Pointer × Ch) := #[]
  cuts : Array Pointer := #[]

/-- Per-path changes at one use: the lockstep unfolding, absolute pointers,
cut where a state repeats on its own path (beneath a repeat every change has
already been reported at a shallower position relative to the same pair).
`fuel` bounds the states visited and the changes collected; `none` when it
runs out (dense cycles have exponentially many paths, #152). -/
partial def unfold (cs : Contents) (pre : Pointer) (s : St) (stack : List St)
    (acc : PathAcc) (fuel : Nat) : Option (PathAcc × Nat) := do
  if stack.contains s then return ({ acc with cuts := acc.cuts.push pre }, fuel)
  let (facts, hops, cuts) := (cs.lookup (s.old, s.new)).getD ([], [], [])
  let mut acc := acc
  for (p, c) in facts do
    if visible s.mask p then acc := { acc with facts := acc.facts.push (pre ++ p, c) }
  for p in cuts do
    if visible s.mask p then acc := { acc with cuts := acc.cuts.push (pre ++ p) }
  if fuel ≤ acc.facts.size then none
  let mut fuel := fuel - 1
  for h in hops do
    if visible s.mask h.at_ then
      let (acc', fuel') ← unfold cs (pre ++ h.at_) (next s.mask s.neg h) (s :: stack) acc fuel
      acc := acc'
      fuel := fuel'
  return (acc, fuel)

/-- The per-path view of one use, with `required` suppression over the whole
resolved tree as `value_changes` applies it, and the cut pointers; `none`
past the budget. -/
def perPathUse (os ns : Side) (budget : Nat) (u : Use) :
    Option (List (Pointer × Ch) × List Pointer) := do
  let out := walk os ns u.old u.new
  let cs := contents os ns (reach os ns (out.hops.toList.map (next [] false)) [])
  let mut acc : PathAcc := { facts := out.facts, cuts := out.cuts }
  let mut fuel := budget
  for h in out.hops do
    let (acc', fuel') ← unfold cs h.at_ (next [] false h) [] acc fuel
    acc := acc'
    fuel := fuel'
  return (suppress acc.facts.toList |>.eraseDups, acc.cuts.toList.eraseDups)

/-! ## Sanity checks -/

private def ref (n : String) : J := .obj [("$ref", .str ("#/components/schemas/" ++ n))]
private def obj1 (k : String) (v : J) : J := .obj [(k, v)]
private def props (kvs : List (String × J)) : J := .obj [("type", .str "object"), ("properties", .obj kvs)]
private def oas3 (comps : List (String × J)) (resp : J) : J :=
  .obj [("openapi", .str "3.0.0"),
    ("paths", obj1 "/a" (obj1 "get" (obj1 "responses" (obj1 "200"
      (obj1 "content" (obj1 "application/json" (obj1 "schema" resp))))))),
    ("components", obj1 "schemas" (.obj comps))]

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


open Vimanam.Severity (RemovalNotice removalSeverity)

/-- Reference-walk rows have no exact local deprecation evidence. This also
protects their negation and fail-closed decisions. -/

def Rec.policySeverity (r : Rec) (policy : Option RemovalNotice) : Severity :=
  removalSeverity policy false (.present false) .absent r.severity


theorem reference_policy_unchanged (r : Rec) (policy : Option RemovalNotice) :
    r.policySeverity policy = r.severity := by
  simp [Rec.policySeverity, removalSeverity]

end Vimanam.RefDiff
