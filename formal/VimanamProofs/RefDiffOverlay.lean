/-
# What the siblings of a `$ref` leave open (#284)

A `type`, `format`, `enum`, `const` or `nullable` beside a `$ref` replaces the one of its
target in the comparison. JSON Schema has both in force, and OpenAPI 3.0 may ignore the
one beside it. So where the two differ, a change that the replaced one would show is not
reported, and what a changed bound does to the accepted values is not certain: its record
is not Non-breaking (`Severity.unlessOverlap`), and a bound that changed as it is written
is reported even if the comparison says nothing of it (`unreported`). Transcribes
`src/resolve/overlay.rs`, `bounds::unreported` and `DocResolver::written_bounds`.
-/
import VimanamProofs.RefDiffBounds

namespace Vimanam.RefDiff

open Vimanam.Severity (Instance allInstances)
open Vimanam.Bounds (Move Finding allEnds)

/-- What a schema says of `null`. -/
inductive Nulls
  | accepts
  /-- With `nullable: false`. -/
  | refuses
  /-- With a `type` that is not `null`. -/
  | excludes
  deriving DecidableEq, Repr

/-- What one schema object writes of one of the keywords. -/
inductive Said
  | types (names : List Instance)
  | text (s : String)
  | nulls (n : Nulls)
  deriving DecidableEq, Repr

/-- `overlay::replaces`: whether what a sibling says replaces something else that the
target says. `nullable: true` beside a target whose `type` leaves `null` out is how
OpenAPI 3.0 writes a nullable reference, so there it replaces nothing; and a `type` that
leaves `null` out decides it from 3.1 on. -/
def replaces (siblingsApply : Bool) : Said → Said → Bool
  | .nulls .accepts, .nulls .excludes => siblingsApply
  | .nulls .accepts, .nulls .refuses => true
  | .nulls .accepts, .nulls .accepts => false
  | .nulls _, .nulls .accepts => !siblingsApply
  | .nulls _, .nulls _ => false
  | above, below => above != below

/-- **A sibling that says what its target says replaces nothing.** -/
theorem replaces_self (applies : Bool) (s : Said) : replaces applies s s = false := by
  cases s with
  | nulls n => cases n <;> rfl
  | types _ | text _ => simp [replaces]

/-- **Nor does the nullable reference of OpenAPI 3.0**, `{"$ref": A, "nullable": true}`
where `A` has a `type` and says nothing of `null`. -/
theorem nullable_reference : replaces false (.nulls .accepts) (.nulls .excludes) = false := rfl

/-- The five things that are read. -/
def saidKeys : List String := ["type", "format", "enum", "const", "null"]

/-- `Overlays::said`: what the object `kvs` says of the one named `key`. -/
def saidOf (kvs : List (String × J)) (isReference : Bool) (key : String) : Option Said :=
  let text (j : J) := Said.text j.sortKeys.render
  match key with
  | "type" => (kvs.lookup key).map fun j => match typeNames? j with
    | some names =>
      let types := allInstances.filter (instancesOf names).contains
      .types (if types == [.null] then types else types.filter (· != .null))
    | none => text j
  | "enum" => (kvs.lookup key).map fun
    | .arr xs => .text (",".intercalate
        ((xs.map (·.sortKeys.render)).eraseDups.mergeSort fun a b => decide (a ≤ b)))
    | j => text j
  | "null" => match kvs.lookup "nullable" with
    | some (.bool true) => some (.nulls .accepts)
    | some (.bool false) =>
      if !isReference then some (.nulls .refuses)
      else if excludesNull kvs then some (.nulls .excludes) else none
    | _ => if excludesNull kvs then some (.nulls .excludes) else none
  | _ => (kvs.lookup key).map text

/-- `overlay::Target`: what the hops of the component `name` say of `key`, from the
outside in, without repeats. -/
def Side.saidBy (s : Side) (name key : String) : List Said :=
  (s.hops name).foldl (fun said hop => match hop with
    | .obj kvs => match saidOf kvs (s.declRef? hop).isSome key with
      | some x => if said.getLast? == some x then said else said ++ [x]
      | none => said
    | _ => said) []

/-- Whether one of a chain replaces the next. -/
def anyReplaces (applies : Bool) (said : List Said) : Bool :=
  (said.zip (said.drop 1)).any fun (a, b) => replaces applies a b

/-- What the siblings `sibs` of a reference to `name` and its hops say of `key`. -/
def Side.stack (s : Side) (name : String) (sibs : List (String × J)) (key : String) : List Said :=
  let own := saidOf sibs true key
  let below := s.saidBy name key
  if own == below.head? then below else own.toList ++ below

/-- `Overlays::is_unclear`: whether what the reference is compared as is not certain to be
what is in force, where the other side is an inline schema. -/
def Side.isUnclear (s : Side) (name : String) (sibs : List (String × J)) : Bool :=
  saidKeys.any fun key => anyReplaces s.siblingsApply (s.stack name sibs key)

/-- `Overlays::are_unclear`: the same for two references. Where both say the same
throughout, the same is in force on both sides, whatever that is. Where the siblings may
be ignored, a change of the target behind one is hidden as well. -/
def areUnclear (os ns : Side) (x y : String) (so sn : List (String × J)) : Bool :=
  (os.isUnclear x so || ns.isUnclear y sn) &&
    (saidKeys.any fun key => os.stack x so key != ns.stack y sn key) ||
  !(os.siblingsApply && ns.siblingsApply) && saidKeys.any fun key =>
    ((saidOf so true key).isSome || (saidOf sn true key).isSome) &&
      os.saidBy x key != ns.saidBy y key

/-- `DocResolver::written_bounds`: the bounds of a reference to `name`, its siblings' where
they are written, else the target's. -/
def Side.writtenBounds (s : Side) (name : String) (sibs : List (String × J)) (ends : List Bounds.End) :
    List (String × J) :=
  (ends.flatMap (·.keywords)).filterMap fun k =>
    (sibs.lookup k <|> s.resolvedKey name k).map (k, ·)

/-- The bounds of a pair as each side writes them. -/
abbrev Written := List (String × J) × List (String × J)

/-- `pair::first_written`: the bounds that the first of two references on the way writes,
and of the ends it has none of those of the second. -/
def firstWritten : Option Written → Option Written → Option Written
  | some a, some b =>
    let missing := allEnds.filter fun e => (endFields e a.1).isEmpty && (endFields e a.2).isEmpty
    some (a.1 ++ missing.flatMap (endFields · b.1), a.2 ++ missing.flatMap (endFields · b.2))
  | a, b => a <|> b

/-- `bounds::unreported`: the bounds that are written differently in `written`, where the
records `reported` say nothing of their end. None has a verdict of its own. -/
def unreported (written : List (String × J) × List (String × J)) (reported : List String) :
    List (String × Option J × Option J × Move × Finding) :=
  allEnds.flatMap fun e =>
    if e.keywords.any reported.contains then [] else
    e.keywords.filterMap fun k =>
      let (o, n) := (written.1.lookup k, written.2.lookup k)
      if o == n then none else some <|
      match Bounds.ownMove k (o.map bval) (n.map bval) with
      | .tightened | .both => (k, o, n, .unknown, .refusesNothing)
      | .loosened => (k, o, n, .loosened, .none)
      | .same | .unknown => (k, o, n, .unknown, .none)

end Vimanam.RefDiff
