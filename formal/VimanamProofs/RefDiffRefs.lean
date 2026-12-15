/-
# References and components (#181)

How a `$ref` names a component (`refName?`), one document's components
(`Side`, `side`), the overlay `merge`, and the one-sided expansion
`Side.inline` with its `maxResolveDepth` and `expansionBudget` limits. Split
out of `RefDiff.lean`; the module doc there states the whole specification.
-/
import VimanamProofs.RefDiffSchema

namespace Vimanam.RefDiff

/-! ## References -/

/-- The component a `$ref` names (`resolve::reference_name`): the two local
spellings are the same name. -/
def refName? (r : String) : Option String :=
  (afterPrefix? "#/components/schemas/" r <|> afterPrefix? "#/definitions/" r).map decodeToken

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

/-! ## A document's components -/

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

end Vimanam.RefDiff
