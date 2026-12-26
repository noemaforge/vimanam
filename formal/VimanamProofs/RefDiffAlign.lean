/-
# Pairing the members of a composition (#281, #283)

`anyOf: [A, B]` and `anyOf: [B, A]` are one schema, and a member that went away
says nothing about the one after it. This is the reference model of
`src/diff/align.rs`: which member of the old list is compared with which member
of the new one (`pairs`), when a schema is compared with one member of a union
(`collapse`), which members of a `oneOf` can be shown not to overlap
(`isolated`), and what a member without a partner says (`src/diff/align/says.rs`).

Both sides are rewritten rather than compared here: an **aligned list** is an
object whose keys say what each member is (`Member.key`), the same key on both
sides for a pair. The walk (`RefDiffWalk.lean`) reads that.

`RefDiffAlignProofs.lean` proves what is relied on: no member is compared twice,
equal members always meet, and a member that `isolated` answers yes for shares no
value with another one, given that the shapes are upper bounds
(`isolated_apart`). `Alignment.lean` says what follows for the accepted values.

## Boundary

* That `Side.shape` is an upper bound of what a schema accepts is not proved: it
  is a `partial def` over schemas, and the models do not define what one accepts.
* Members are paired by `title` too (`Marks.title`), but the walk compares
  canonicalised schemas, which have none, so no pair is ever found that way when
  the model runs. The Rust pairs before it canonicalises. `src/diff/align.rs`
  has tests for it.
* The Rust remembers what a component accepts (`Known`). The model works it out
  again.
-/
import VimanamProofs.RefDiffInline

namespace Vimanam.RefDiff

open Vimanam.Severity (Instance TypeName allInstances)

/-! ## Aligned lists -/

/-- The union keywords, in the order they are looked for (`align::UNIONS`). -/
def unionKeys : List String := ["anyOf", "oneOf"]

/-- `align::is_aligned_keyword`: a list whose order means nothing. The positions
of `prefixItems` do. -/
def isAlignedKeyword (k : String) : Bool := k == "allOf" || unionKeys.contains k

/-- `align::Place`: where a member is, which decides the pointer its changes are
reported at. -/
inductive MemberPlace where
  /-- The member of a union that is all that is left of it: at the pointer of the
  schema itself. -/
  | whole
  /-- Written by both sides: at its index in the new list. -/
  | both (index : Nat)
  /-- Written by the old side only: at its index there. -/
  | old (index : Nat)
  /-- Written by the new side only: at its index there. -/
  | new (index : Nat)
  deriving BEq, DecidableEq, Repr, Inhabited

/-- `align::Member`. -/
structure Member where
  place : MemberPlace
  mayOverlap : Bool := false
  declaresProperties : Bool := false
  /-- A member of a union that came and accepts `null`, or may, without writing
  so itself (`writesNull`). -/
  acceptsNull : Bool := false
  /-- A member that accepts `null`, of a union whose other side accepts it for
  certain. -/
  nullElsewhere : Bool := false
  feedsUnevaluated : Bool := false
  assertsNothing : Bool := false
  deriving BEq, DecidableEq, Repr, Inhabited

/-- The token of the member's pointer, `none` for `whole`. -/
def Member.index? (m : Member) : Option Nat :=
  match m.place with
  | .whole => none
  | .both i | .old i | .new i => some i

/-- One member with its schema on each side that has it. -/
structure Aligned where
  member : Member
  old : Option J
  new : Option J
  deriving Inhabited, Repr

/-- The order members are compared in: whole, both, old, new, each by index. -/
def Member.rank (m : Member) : Nat × Nat :=
  match m.place with
  | .whole => (0, 0)
  | .both i => (1, i)
  | .old i => (2, i)
  | .new i => (3, i)

def Member.before (a b : Member) : Bool :=
  let (ca, ia) := a.rank
  let (cb, ib) := b.rank
  ca < cb || (ca == cb && ia ≤ ib)

/-! ## What a schema can accept (`align::shape`)

An upper bound, so two members whose bounds do not meet do not overlap. -/

/-- `VALUES_LIMIT`, `TAG_VALUES_LIMIT`, `TAGS_LIMIT`, `LIST_LIMIT`, `HOPS`. -/
def valuesLimit : Nat := 256
def tagValuesLimit : Nat := 64
def tagsLimit : Nat := 32
def listLimit : Nat := 2 ^ 18
def alignHops : Nat := 6

/-- The values of one property, by text. -/
structure Tag where
  values : List String
  required : Bool
  deriving Inhabited, Repr

/-- `align::Shape`. -/
structure Shape where
  types : List Instance := allInstances
  /-- Every value accepted, by text, when they are written out. -/
  values : Option (List String) := none
  tags : List (String × Tag) := []
  deriving Inhabited, Repr

def typeNamed (s : String) : Option TypeName :=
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
def typeNames? : J → Option (List TypeName)
  | .str s => (s.splitOn unionSep).mapM typeNamed
  | .arr [] => none
  | .arr xs => xs.mapM fun
    | .str s => typeNamed s
    | _ => none
  | _ => none

def instancesOf (ts : List TypeName) : List Instance :=
  allInstances.filter (Vimanam.Severity.accepts ts)

/-- The text of a scalar and its type (`align::scalar`). -/
def scalar? : J → Option (String × Instance)
  | .null => some ("null", .null)
  | .bool b => some (toString b, .boolean)
  | .str s => some (J.quote s, .string)
  | .num s => some (s, if s.any (fun c => c == '.' || c == 'e' || c == 'E') then .fraction
      else .integer)
  | _ => none

/-- `align::written_values`: the types of the values that `const` or `enum` write
out, and their texts when all are scalars and at most `limit` are written, one
that is written twice counting twice. -/
def writtenValues (kvs : List (String × J)) (limit : Nat) :
    Option (List Instance × Option (List String)) :=
  let written : Option (List J) := match kvs.lookup "const", kvs.lookup "enum" with
    | some c, _ => some [c]
    | none, some (.arr xs) => some xs
    | _, _ => none
  written.map fun xs =>
    let texts := (xs.filterMap fun x => (scalar? x).map (·.1)).eraseDups
    let types := xs.flatMap fun x => match scalar? x, x with
      | some (_, t), _ => [t]
      | none, .arr _ => [.array]
      | none, _ => allInstances
    (types.eraseDups,
      if xs.all (fun x => (scalar? x).isSome) && xs.length ≤ limit then some texts else none)

/-- `align::bare_reference`: the key of a reference with nothing beside it that
says something. -/
def bareReference (kvs : List (String × J)) : Option String :=
  match kvs.lookup "$ref" with
  | some (.str r) =>
    if kvs.all fun (k, _) => !isSibling kvs k || isAnnotation k then (refKey? r).map (·.text) else none
  | _ => none

/-- What a bare reference stands for, when this side declares it. -/
def Side.follow (s : Side) (kvs : List (String × J)) : Option J :=
  match kvs.lookup "$ref" with
  | some (.str r) => match refKey? r with
    | some k => if (bareReference kvs).isSome && s.declares k then some (s.target k.text) else none
    | none => none
  | _ => none

def nullable (kvs : List (String × J)) : Bool := kvs.lookup "nullable" == some (.bool true)

/-- `align::property_values`. -/
def Side.propertyValues (s : Side) (hops : Nat) (j : J) : Option (List String) :=
  match j with
  | .obj kvs =>
    if (kvs.lookup "$ref").isSome then
      match hops with
      | 0 => none
      | hops + 1 => (s.follow kvs).bind (s.propertyValues hops)
    else do
      let texts ← (← writtenValues kvs tagValuesLimit).2
      return if nullable kvs then (texts ++ ["null"]).eraseDups else texts
  | _ => none
termination_by hops

/-- `align::finish`. -/
def finishShape (types : List Instance) (values : Option (List String))
    (tags : List (String × Tag)) (nullable : Bool) : Shape :=
  let tags := tags.mergeSort fun a b => decide (a.1 ≤ b.1)
  let rank (t : Tag) : Nat := (if t.required then 0 else 2) + if t.values.length == 1 then 0 else 1
  { types := if nullable then (types ++ [Instance.null]).eraseDups else types
    values := if nullable then values.map fun vs => (vs ++ ["null"]).eraseDups else values
    tags := if tags.length ≤ tagsLimit then tags
      else (tags.mergeSort fun a b => decide (rank a.2 ≤ rank b.2)).take tagsLimit }

/-- `align::join`: what at least one of the shapes accepts at most. -/
def joinShapes (shapes : List Shape) : Shape :=
  let values := shapes.foldl (fun (acc : Option (List String)) s => do
    let all := ((← acc) ++ (← s.values)).eraseDups
    if all.length ≤ valuesLimit then some all else none) (some [])
  let tags := match shapes.filter (·.types.contains .object) with
    | [] => []
    | first :: rest => rest.foldl (fun (acc : List (String × Tag)) s =>
        acc.filterMap fun (name, tag) => do
          let other ← s.tags.lookup name
          let values := (tag.values ++ other.values).eraseDups
          if values.length ≤ tagValuesLimit
          then some (name, ⟨values, tag.required && other.required⟩) else none) first.tags
  { types := (shapes.flatMap (·.types)).eraseDups, values, tags }

/-- What both of two shapes accept at most. `required` is the names the schema
that holds them requires. -/
def meetShapes (required : List String) (own other : Shape) : Shape :=
  { types := own.types.filter other.types.contains
    values := match own.values, other.values with
      | none, more => more
      | some a, some b => some (if b.length < a.length then b else a)
      | some a, none => some a
    tags := other.tags.foldl (fun tags (name, tag) =>
      if (tags.lookup name).isSome then
        tags.map fun (n, t) => (n, if n == name then { t with required := t.required || tag.required } else t)
      else tags ++ [(name, { tag with required := tag.required || required.contains name })])
      own.tags }

mutual

/-- `align::shape`: what `j` accepts at most. -/
partial def Side.shape (s : Side) (hops : Nat) (j : J) : Shape :=
  match j with
  | .bool false => { types := [] }
  | .obj kvs =>
    if (kvs.lookup "$ref").isSome then
      match hops, s.follow kvs with
      | hops + 1, some target => s.shape hops target
      | _, _ => {}
    else
      let types := ((kvs.lookup "type").bind typeNames?).map instancesOf |>.getD allInstances
      let (types, values) := match writtenValues kvs valuesLimit with
        | some (of, texts) => (types.filter of.contains, texts)
        | none => (types, none)
      let required := match kvs.lookup "required" with
        | some (.arr xs) => xs.filterMap fun x => match x with
          | J.str r => some r
          | _ => none
        | _ => []
      let tags := match kvs.lookup "properties" with
        | some (.obj ps) => ps.filterMap fun (name, p) =>
            (s.propertyValues hops p).map fun values => (name, ⟨values, required.contains name⟩)
        | _ => []
      let own : Shape := { types, values, tags }
      let all := match hops with
        | 0 => own
        | hops + 1 =>
          let own := (s.membersShapes hops kvs "allOf").foldl (meetShapes required) own
          unionKeys.foldl (fun own k =>
            if (kvs.lookup k).any fun v => match v with | J.arr _ => true | _ => false
            then meetShapes required own (joinShapes (s.membersShapes hops kvs k)) else own) own
      finishShape all.types all.values all.tags (nullable kvs)
  | _ => {}

partial def Side.membersShapes (s : Side) (hops : Nat) (kvs : List (String × J)) (k : String) :
    List Shape :=
  match kvs.lookup k with
  | some (.arr xs) => xs.map (s.shape hops)
  | _ => []

end

/-- How many of `shapes` accept an instance, and how many of those do not write
their values out. -/
def accepting (shapes : List Shape) (i : Instance) : Nat :=
  (shapes.filter (·.types.contains i)).length

def openTo (shapes : List Shape) (i : Instance) : Nat :=
  (shapes.filter fun s => s.types.contains i && s.values.isNone).length

/-- `told_apart`: an object that has a property every object among the members
must have, with values no other one gives it. -/
def toldApart (shapes : List Shape) (shape : Shape) : Bool :=
  let objects := shapes.filter (·.types.contains .object)
  shape.tags.any fun (name, tag) => tag.required &&
    objects.all (fun o => (o.tags.lookup name).any (·.required)) &&
    tag.values.all fun v =>
      (objects.filter fun o => (o.tags.lookup name).any (·.values.contains v)).length == 1

/-- `align::isolated_members`: for each member of a `oneOf`, whether no value it accepts
is accepted by another one. -/
def isolated (shapes : List Shape) : List Bool :=
  let written (s : Shape) := (s.values.map (·.length)).getD 0 +
    ((s.tags.filter (·.2.required)).map (·.2.values.length)).sum
  if (shapes.map written).sum > listLimit then shapes.map fun _ => false
  else shapes.map fun s =>
    (s.types.all fun i => match s.values with
      | none => accepting shapes i == 1 || (i == .object && toldApart shapes s)
      | some _ => openTo shapes i == 0) &&
    (s.values.getD []).all fun v =>
      (shapes.filter fun o => (o.values.getD []).contains v).length == 1

/-! ## What one member says (`align::says`) -/

/-- What a reference stands for, whatever is beside it, when this side declares
it. -/
def Side.refTarget (s : Side) (kvs : List (String × J)) : Option J :=
  match kvs.lookup "$ref" with
  | some (.str r) => match refKey? r with
    | some k => if s.declares k then some (s.target k.text) else none
    | none => none
  | _ => none

/-- Both of two answers hold, `none` being an unknown one. -/
def allOf3 (answers : List (Option Bool)) : Option Bool :=
  if answers.contains (some false) then some false
  else if answers.contains none then none else some true

/-- One of the answers holds. A union without members is no valid schema. -/
def anyOf3 (answers : List (Option Bool)) : Option Bool :=
  if answers.contains (some true) then some true
  else if answers.contains none || answers.isEmpty then none else some false

/-- Exactly one holds. Where several do, `oneOf` refuses the value, but two
members that are both nullable are written to accept `null`: unknown. -/
def oneOf3 (answers : List (Option Bool)) : Option Bool :=
  if answers.contains none || answers.isEmpty then none
  else match answers.count (some true) with
    | 0 => some false
    | 1 => some true
    | _ => none

/-- Whether a `const` or a member of an `enum` is `null`. One that holds a
reference may stand for any value. -/
def valueIsNull (j : J) : Option Bool :=
  match j with
  | .null => some true
  | j => if hasRef j then none else some false

mutual

/-- `align::accepts_null`: whether a schema accepts `null`, `none` when that is not
known. `nullable: true` accepts it whatever else is written. What is beside a
reference is ignored in OpenAPI 3.0 and holds as well in 3.1, so where that
decides, the answer is not known. -/
partial def Side.acceptsNull (s : Side) (hops : Nat) (j : J) : Option Bool :=
  match j with
  | .bool b => some b
  | .obj kvs =>
    if nullable kvs then some true
    else
      let own := s.keywordsAcceptNull hops kvs
      if (kvs.lookup "$ref").isSome then
        let target := match hops, s.refTarget kvs with
          | hops + 1, some target => s.acceptsNull hops target
          | _, _ => none
        if target == some false then some false
        else if own == some true then target else none
      else own
  | _ => none

partial def Side.keywordsAcceptNull (s : Side) (hops : Nat) (kvs : List (String × J)) :
    Option Bool :=
  let members (v : J) (of : List (Option Bool) → Option Bool) : Option Bool :=
    match hops, v with
    | hops + 1, .arr xs => of (xs.map (s.acceptsNull hops))
    | _, _ => none
  allOf3 <| kvs.map fun (k, v) => match k with
    | "type" => (typeNames? v).map (·.contains .null)
    | "const" => valueIsNull v
    | "enum" => match v with
      | .arr xs => if xs.isEmpty then some false else anyOf3 (xs.map valueIsNull)
      | _ => none
    | "allOf" => members v allOf3
    | "anyOf" => members v anyOf3
    | "oneOf" => members v oneOf3
    | "not" => match hops with
      | 0 => none
      | hops + 1 => (s.acceptsNull hops v).map (!·)
    | "if" | "$dynamicRef" | "$recursiveRef" => none
    | _ => some true

end

/-- `align::asserts_nothing`: whether a schema accepts everything, itself or
through references. -/
def Side.assertsNothing (s : Side) : Nat → J → Bool
  | hops, j => assertionAny j || match hops, j with
    | hops + 1, .obj kvs =>
      (kvs.all fun (k, _) => !isSibling kvs k || isAssertionFree k) &&
        (s.refTarget kvs).any (s.assertsNothing hops)
    | _, _ => false

/-- `align::Declares`. -/
inductive Declares where
  | nothing
  | onlyOptional
  | some
  deriving BEq, DecidableEq, Repr, Inhabited

/-- `align::Says`: what an `allOf` member says about properties, and whether it
evaluates items. -/
structure Says where
  properties : Declares := .nothing
  items : Bool := false
  deriving BEq, DecidableEq, Repr, Inhabited

/-- What a member that cannot be read may say. -/
def Says.unknown : Says := ⟨.some, true⟩

/-- `align::EVALUATES_NOTHING`, beside the keywords that assert nothing: what
these say no `unevaluated*` keyword reads. -/
def evaluatesNothing (k : String) : Bool :=
  isAssertionFree k || [
    "enum", "const", "not", "multipleOf", "maximum", "exclusiveMaximum", "minimum",
    "exclusiveMinimum", "maxLength", "minLength", "pattern", "maxItems", "minItems",
    "uniqueItems", "maxContains", "minContains", "maxProperties", "minProperties",
    "propertyNames", "dependentRequired", "contentEncoding", "contentMediaType",
    "contentSchema", "$defs", "definitions", "$id", "$anchor", "$dynamicAnchor",
    "$vocabulary", "discriminator", "xml", "externalDocs"].contains k

/-- `align::says`. -/
partial def Side.says (s : Side) (hops : Nat) (j : J) : Says :=
  match j with
  | .obj kvs =>
    if (kvs.lookup "$ref").isSome then
      match hops, s.follow kvs with
      | hops + 1, some target => s.says hops target
      | _, _ => .unknown
    else
      let step (acc : Option (Bool × Bool × Bool)) (kv : String × J) :
          Option (Bool × Bool × Bool) := do
        let (found, only, items) ← acc
        let (k, v) := kv
        let within (members : List J) : Option (Bool × Bool × Bool) := do
          let left ← match hops with
            | 0 => none
            | left + 1 => some left
          let said := members.map (s.says left)
          return (found || said.any (·.properties != .nothing),
            only && k == "allOf" && said.all (·.properties == .onlyOptional),
            items || said.any (·.items))
        if k == "properties" || k == "patternProperties" then
          return (found || (match v with | .obj (_ :: _) => true | _ => false), only, items)
        else if k == "additionalProperties" || k == "unevaluatedProperties" then
          return (found || !(v == .bool false), false, items)
        else if ["prefixItems", "items", "additionalItems", "unevaluatedItems",
            "contains"].contains k then
          return (found, false, items || !(v == .bool false))
        else if k == "type" then return (found, only && v == .str "object", items)
        else if k == "nullable" then return (found, only, items)
        else if k == "required" then return (found, only && v == .arr [], items)
        else if isAlignedKeyword k then
          within (match v with | .arr xs => xs | _ => [])
        else if ["if", "then", "else"].contains k then within [v]
        else if k == "dependentSchemas" || k == "dependencies" then
          within (match v with | .obj named => named.map (·.2) | _ => [])
        else if evaluatesNothing k then
          return (found, only && isAssertionFree k && k != "format", items)
        else none
      match kvs.foldl step (some (false, true, false)) with
      | none => .unknown
      | some (found, only, items) =>
        ⟨if !found then .nothing else if only then .onlyOptional else .some, items⟩
  | _ => {}

/-- `align::Member::feeds_unevaluated`: whether an `unevaluated*` keyword of either
document may read what a member evaluates. Which schema holds the keyword is not
looked for: it may be in any schema that refers to this one. -/
def feeds (os ns : Side) (said : Says) : Bool :=
  let written (k : String) := os.unevaluated.contains k || ns.unevaluated.contains k
  (said.properties != .nothing && written "unevaluatedProperties") ||
    (said.items && written "unevaluatedItems")

/-- What is known of a member without a partner, `mine` being the side that
writes it. `whole` is the two schemas that hold the lists. -/
def memberFacts (os ns : Side) (k : String) (whole : List (String × J) × List (String × J))
    (isOld : Bool) (x : J) (m : Member) : Member :=
  if k == "allOf" then
    let mine := if isOld then os else ns
    let said := mine.says alignHops x
    { m with
      declaresProperties := if isOld then said.properties != .nothing
        else said.properties == .onlyOptional
      feedsUnevaluated := feeds os ns said
      assertsNothing := !assertionAny x && mine.assertsNothing alignHops x }
  else if isOld then
    { m with nullElsewhere := isNullType x &&
        ns.acceptsNull alignHops (.obj whole.2) == some true }
  else
    -- `null` that the rest of the schema refuses does not come in here.
    let accepts := !writesNull x && ns.acceptsNull alignHops x != some false &&
      ns.acceptsNull alignHops (.obj whole.2) != some false
    { m with
      acceptsNull := accepts
      nullElsewhere := (accepts || writesNull x) &&
        os.acceptsNull alignHops (.obj whole.1) == some true }

/-! ## Pairing (`align::pairs`) -/

/-- `align::unwrapped`: `{"allOf": [X]}` with nothing else that asserts is
`X`. -/
def unwrapped : J → J
  | .obj kvs =>
    match h : kvs.lookup "allOf" with
    | some (.arr [only]) =>
      have : sizeOf only < sizeOf kvs := by
        have := sizeOf_lookup h
        simp at this; omega
      if kvs.all fun (k, _) => k == "allOf" || (isAssertionFree k && k != "format")
      then unwrapped only else .obj kvs
    | _ => .obj kvs
  | j => j
termination_by j => sizeOf j

/-- `align::raw_text`: a value as it is read, with sorted keys. -/
partial def Side.sorted (s : Side) (r : Reading) : J → J
  | .obj kvs => .obj (((s.readAs r kvs).map fun (k, v) => (k, s.sorted (r.entry k) v)).mergeSort
      fun a b => decide (a.1 ≤ b.1))
  | .arr xs => .arr (xs.map (s.sorted r.item))
  | j => j

/-- What two schemas share only when they are the same but for annotations and
the order of keys, sets and members (`align::text`). -/
partial def Side.normal (s : Side) : J → J
  | .bool true => .obj []
  | .bool false => .obj [("not", .obj [])]
  | .obj kvs =>
    let listed (sorted : Bool) (xs : List J) : J :=
      .arr (if sorted then xs.mergeSort fun a b => decide (a.render ≤ b.render) else xs)
    let entry (k : String) (v : J) : J := match v with
      | .obj named => if k == "properties" || k == "patternProperties" then
            .obj ((named.map fun (n, x) => (n, s.normal x)).mergeSort fun a b => decide (a.1 ≤ b.1))
          else if k == "items" || k == "additionalProperties" || k == "not" then s.normal v
          else s.sorted (.of k) v
      | .bool _ => if k == "items" || k == "additionalProperties" || k == "not" then s.normal v else v
      | .arr xs => if isAlignedKeyword k then listed true (xs.map s.normal)
          else if k == "prefixItems" then listed false (xs.map s.normal)
          else if k == "required" || k == "enum" then listed true (xs.map (·.sortKeys))
          else if k == "type" then canonType v
          else s.sorted (.of k) v
      | .str r => if k == "$ref" then match refKey? r with
              | some key => .arr [.str key.text]
              | none => v
          else if k == "type" then canonType v else v
      | v => v
    .obj ((((s.asRead kvs).filter fun (k, _) => !isAnnotation k).map fun (k, v) =>
      (k, entry k v)).mergeSort fun a b => decide (a.1 ≤ b.1))
  | j => j.sortKeys

def Side.textOf (s : Side) (j : J) : String := (s.normal j).render

/-- `align::Marks`: what a member is recognised by. -/
structure Marks where
  text : String
  reference : Option String
  /-- The properties with one value, `""` for the member itself. -/
  tags : List (String × String)
  title : Option String
  /-- Whether it is exactly `{"type": "null"}`, itself or through references. -/
  isNull : Bool
  deriving Inhabited, Repr

/-- `align::denotes_null`. -/
def Side.denotesNull (s : Side) : Nat → J → Bool
  | hops, j => isNullType j || match hops, j with
    | hops + 1, .obj kvs => (s.follow kvs).any (s.denotesNull hops)
    | _, _ => false

def marksOf (s : Side) (j : J) : Marks :=
  let own := unwrapped j
  let shape := s.shape alignHops own
  let itself := match shape.values with
    | some [v] => if v == "null" then [] else [("", v)]
    | _ => []
  { text := s.textOf own
    reference := match own.field? "$ref" with
      | some (.str r) => (refKey? r).map (·.text)
      | _ => none
    tags := itself ++ shape.tags.filterMap fun (name, tag) => match tag.values with
      | [v] => some (name, v)
      | _ => none
    title := none
    isNull := s.denotesNull alignHops j }

/-- One pair more, unless one of the two has a partner already. -/
def link (found : List (Nat × Nat)) (c : Nat × Nat) : List (Nat × Nat) :=
  if found.any (fun f => f.1 == c.1 || f.2 == c.2) then found else found ++ [c]

/-- Every pair of indices whose marks `fits`, first with first. -/
def candidates (old new : List Marks) (fits : Marks → Marks → Bool) : List (Nat × Nat) :=
  old.zipIdx.flatMap fun (a, i) => new.zipIdx.filterMap fun (b, j) =>
    if fits a b then some (i, j) else none

/-- Whether `mark` is on exactly one member of `ms`. -/
def unique {α : Type} [BEq α] (of : Marks → List α) (ms : List Marks) (mark : α) : Bool :=
  (ms.filter fun m => (of m).contains mark).length == 1

/-- Members that share a mark only they have. The marks of an old member are
tried in their order. -/
def byMark {α : Type} [BEq α] (of : Marks → List α) (old new : List Marks) :
    List (Nat × Nat) :=
  old.zipIdx.flatMap fun (a, i) => (of a).filterMap fun mark =>
    if unique of old mark && unique of new mark then
      (new.findIdx? fun b => (of b).contains mark).map (i, ·)
    else none

/-- The pairs that may be made, best first: the same schema; the same reference;
`null`, however it is written; one value of one property that one member of each list has; one `title` likewise;
position. `{"type": "null"}` is not paired by position with anything else. -/
def rules (old new : List Marks) : List (List (Nat × Nat)) :=
  [candidates old new fun a b => a.text == b.text,
   candidates old new fun a b => a.reference.isSome && a.reference == b.reference,
   candidates old new fun a b => a.isNull && b.isNull,
   byMark (·.tags) old new,
   byMark (·.title.toList) old new,
   candidates old new fun a b => !a.isNull && !b.isNull]

/-- `align::pairs`. -/
def pairs (old new : List Marks) : List (Nat × Nat) := (rules old new).flatten.foldl link []

/-! ## Aligning -/

/-- `align::align_list`: the members of both sides of the keyword `k`, or `none`
when comparing index by index says the same. `whole` is the two schemas that hold
them. -/
def alignList (os ns : Side) (whole : List (String × J) × List (String × J)) (k : String)
    (old new : List J) : Option (List Aligned) :=
  let oneOf := k == "oneOf"
  let same := old == new
  if same && !oneOf then none
  else if k != "allOf" && old.isEmpty != new.isEmpty then none
  else
    let marked := pairs (old.map (marksOf os)) (new.map (marksOf ns))
    let found := if same then (List.range old.length).map fun i => (i, i) else marked
    let apart (s : Side) (xs : List J) : List Bool :=
      if !oneOf || xs.length < 2 then xs.map fun _ => true
      else isolated (xs.map (s.shape alignHops))
    let (oldApart, newApart) := (apart os old, apart ns new)
    if old.length == new.length && found.length == old.length && found.all (fun f => f.1 == f.2)
        && oldApart.all id && newApart.all id
        && !(oneOf && (old ++ new).any isNullType) then none
    else
      let both := found.map fun (i, j) =>
        ({ member := { place := .both j, mayOverlap := !(oldApart[i]! && newApart[j]!) }
           old := some old[i]!, new := some new[j]! } : Aligned)
      -- A member that the other side writes too adds nothing.
      let repeated (s : Side) (x : J) (t : Side) (others : List J) : Bool :=
        !oneOf && others.any fun y => s.textOf x == t.textOf y
      let gone := old.zipIdx.filterMap fun (x, i) =>
        if found.any (·.1 == i) || repeated os x ns new then none else
        some ({ member := memberFacts os ns k whole true x
                  { place := .old i, mayOverlap := !oldApart[i]! }
                old := some x, new := none } : Aligned)
      let came := new.zipIdx.filterMap fun (x, j) =>
        if found.any (·.2 == j) || repeated ns x os old then none else
        some ({ member := memberFacts os ns k whole false x
                  { place := .new j, mayOverlap := !newApart[j]! }
                old := none, new := some x } : Aligned)
      some ((both ++ gone ++ came).mergeSort fun a b => a.member.before b.member)

/-- A schema object pair with the lists that were aligned. An aligned keyword is
in neither object any more. -/
structure Sides where
  old : List (String × J)
  new : List (String × J)
  lists : List (String × List Aligned) := []
  deriving Inhabited, Repr

/-- `align::align_lists`. -/
def alignLists (os ns : Side) (s : Sides) : Sides :=
  let whole := (s.old, s.new)
  ["allOf", "anyOf", "oneOf"].foldl (fun s k =>
    match s.old.lookup k, s.new.lookup k with
    | some (.arr a), some (.arr b) =>
      match alignList os ns whole k a b with
      | some members =>
        { old := s.old.filter (·.1 != k), new := s.new.filter (·.1 != k),
          lists := s.lists ++ [(k, members)] }
      | none => s
    | _, _ => s) s

/-! ## A schema and one member of a union (`align::align_collapsed`) -/

/-- `align::whole_keyword`. -/
def wholeKeyword (union : List (String × J)) (keys : List String) : Option String := do
  let k ← keys.find? fun k => (union.lookup k).isSome
  let members ← match union.lookup k with
    | some (.arr xs) => some xs
    | _ => none
  if !members.isEmpty && (k != "allOf" || members.length == 1) &&
      union.all (fun (o, _) => o == k || o == "nullable" || o == "discriminator" ||
        isAssertionFree o) then some k else none

/-- `align::names_union`: whether `j` refers to a schema that is a union. -/
def Side.namesUnion (s : Side) : Nat → J → Bool
  | hops, j =>
    let target := match unwrapped j with
      | .obj kvs => s.follow kvs
      | _ => none
    let union (t : J) := unionKeys.any fun k => (t.field? k).isSome
    match hops, target with
    | _, none => false
    | 0, some t => union t
    | hops + 1, some t => union t || s.namesUnion hops t

/-- `align::best_member`: the member of a union that `whole` is compared with. -/
def bestMember (ps us : Side) (whole : J) (members : List J) : Option Nat :=
  if members.length == 1 then some 0 else
  let own := marksOf ps whole
  let bare := match whole with
    | .obj kvs => (marksOf ps (.obj (kvs.filter (·.1 != "nullable")))).text
    | _ => own.text
  let marks := members.map (marksOf us)
  let only (fits : Marks → Bool) : Option Nat :=
    if (marks.filter fits).length == 1 then marks.findIdx? fits else none
  let marked := marks.findIdx? (·.text == own.text)
    <|> marks.findIdx? (·.text == bare)
    <|> marks.findIdx? (fun m => own.reference.isSome && m.reference == own.reference)
    <|> own.tags.findSome? (fun tag => only (·.tags.contains tag))
    <|> only (fun m => own.title.isSome && m.title == own.title)
  if marked.isSome then marked
  else if ps.namesUnion alignHops whole then none
  else
    let types := (ps.shape alignHops whole).types
    let accepted := members.map fun m =>
      if us.denotesNull alignHops m then [] else (us.shape alignHops m).types
    let same (a b : List Instance) := a.all b.contains && b.all a.contains
    accepted.findIdx? (same · types)
      <|> accepted.findIdx? (fun a => a.any types.contains)
      <|> members.findIdx? (!us.denotesNull alignHops ·)
      <|> some 0

/-- `align::collapse`: `old` and `new`, of which the one `unionIsOld` names is the
union by `k`, with the other one moved into the member that fits best. -/
def collapseBy (os ns : Side) (old new : List (String × J)) (k : String) (unionIsOld : Bool) :
    Option Sides := do
  let (union, plain) := if unionIsOld then (old, new) else (new, old)
  let (us, ps) := if unionIsOld then (os, ns) else (ns, os)
  let members ← match union.lookup k with
    | some (.arr xs) => some xs
    | _ => none
  if !plain.any fun (n, _) => n != "nullable" && !isAssertionFree n then none
  let outside (n : String) (nullableInside : Bool) : Bool :=
    if n == "nullable" then !nullableInside
    else if n == "format" then (union.lookup "format").isSome
    else isAssertionFree n
  let inner (nullableInside : Bool) := plain.filter fun (n, _) => !outside n nullableInside
  let chosen ← bestMember ps us (.obj (inner true)) members
  -- A union that is nullable itself decides that for the member too.
  let nullableOutside := nullable union
  let nullableInside := !nullableOutside && match unwrapped members[chosen]! with
    | .obj kvs => ((us.asRead kvs).lookup "nullable").isSome
    | _ => false
  let apart := if k == "oneOf" && members.length > 1
    then isolated (members.map (us.shape alignHops)) else members.map fun _ => true
  let list := members.zipIdx.map fun (m, i) =>
    let member : Member := { mayOverlap := !apart[i]!, place :=
      if i == chosen then (if unionIsOld then .whole else .both i)
      else if unionIsOld then .old i else .new i }
    let member := if i == chosen then member
      else memberFacts os ns k (old, new) unionIsOld m member
    let m := if i == chosen && nullableOutside then match m with
        | .obj kvs => .obj (kvs.filter (·.1 != "nullable"))
        | m => m
      else m
    let other := if i == chosen then some (J.obj (inner nullableInside)) else none
    ({ member, old := if unionIsOld then some m else other,
       new := if unionIsOld then other else some m } : Aligned)
  let wide := union.filter (·.1 != k)
  let narrow := plain.filter fun (n, _) => outside n nullableInside
  let lists := [(k, list.mergeSort fun a b => a.member.before b.member)]
  return if unionIsOld then ⟨wide, narrow, lists⟩ else ⟨narrow, wide, lists⟩

/-- `align::align_collapsed`: a schema that became one member of a union, or was
one. -/
def collapse (os ns : Side) (old new : List (String × J)) : Option Sides :=
  let (old, new) := (os.asRead old, ns.asRead new)
  let never (kvs : List (String × J)) := assertion (.obj kvs) == .never
  if never old || never new then none else
  let hasUnion (kvs : List (String × J)) := unionKeys.any fun k => (kvs.lookup k).isSome
  let side (keys : List String) : Option (String × Bool) :=
    [(old, new, true), (new, old, false)].findSome? fun (union, plain, unionIsOld) => do
      let k ← wholeKeyword union keys
      if (plain.lookup k).isNone && (k == "allOf" || !hasUnion plain)
      then some (k, unionIsOld) else none
  [side unionKeys, side ["allOf"]].findSome? fun
    | some (k, unionIsOld) => collapseBy os ns old new k unionIsOld
    | none => none

end Vimanam.RefDiff
