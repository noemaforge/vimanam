/-
# The bounds of a schema object pair (#284)

Reads the keywords of `Bounds.lean` from two schema objects and says which of them
are reported, and how (`bounds::Bounds::of` in `src/diff/bounds.rs`). What else the
object says is read here: the `type` and `format` of both sides, the values it lists,
and whether a `$ref` leaves open what stands beside a bound.
-/
import VimanamProofs.Bounds
import VimanamProofs.RefDiffAlign

namespace Vimanam.RefDiff

open Vimanam.Severity (Instance allInstances)
open Vimanam.Bounds

/-- A JSON number's text (`JsonNumber.toString`) as the number it is. -/
def decOf (s : String) : Dec :=
  let (sign, s) := if s.startsWith "-" then (-1, String.ofList (s.toList.drop 1)) else ((1 : Int), s)
  let (digits, power) := match (s.replace "E" "e").splitOn "e" with
    | [d, p] => (d, ((p.replace "+" "").toInt?).getD 0)
    | _ => (s, 0)
  let (whole, fraction) := match digits.splitOn "." with
    | [w, f] => (w, f)
    | _ => (digits, "")
  let m := sign * (((whole ++ fraction).toNat?).getD 0 : Nat)
  let power := power - fraction.length
  if power < 0 then ⟨m, power.natAbs⟩ else ⟨m * 10 ^ power.natAbs, 0⟩

def bval : J → BVal
  | .num s => .num (decOf s)
  | .bool b => .flag b
  | .str s => .text s
  | _ => .other

/-- The kinds of instance that the `type` of one object accepts. -/
def typesOf (kvs : List (String × J)) : List Instance :=
  ((kvs.lookup "type").bind typeNames?).map instancesOf |>.getD allInstances

/-- The bits of `format: int32` and `int64`. -/
def formatBits (kvs : List (String × J)) : Option Nat :=
  match kvs.lookup "format" with
  | some (.str "int32") => some 32
  | some (.str "int64") => some 64
  | _ => none

/-- `bounds::Context::of`. -/
def contextOf (ok nk : List (String × J)) (types : List Instance) : Context :=
  { integer := types.contains .integer && !types.contains .fraction
    bits := match formatBits ok, formatBits nk with
      | some a, some b => some (max a b)
      | _, _ => none
    oldBits := formatBits ok }

/-- Whether an end accepts a value that is written out (`bounds::accepts`). -/
def End.acceptsValue (e : Bounds.End) (w : String → Option BVal) : J → Bool
  | .num s => !e.concerns.contains .integer || e.acceptsNumber w (decOf s)
  | .str s => !e.concerns.contains .string || e.acceptsNumber w ⟨s.length, 0⟩
  | .arr xs => !e.concerns.contains .array || e.acceptsNumber w ⟨xs.length, 0⟩
  | .obj kvs => !e.concerns.contains .object || e.acceptsNumber w ⟨kvs.length, 0⟩
  | _ => true

/-- `value::admitted_values`: the finite set of values the `enum` and `const`
keywords of one schema object accept, the `enum` members narrowed to the `const`
value when both are written. `c` is the `const` as the Rust sees it after
localizing (`localConsts`). `none` when neither is present, when `enum` is not
an array, or when a value still holds a reference. -/
def admittedValues (kvs : List (String × J)) (c : Option J) : Option (List J) :=
  if (c.map hasRef).getD false then none
  else match kvs.lookup "enum", c with
    | none, none => none
    | none, some v => some [v]
    | some (.arr xs), none => if xs.any hasRef then none else some xs
    | some (.arr xs), some v => if xs.any hasRef then none else some (xs.filter (· == v))
    | some _, _ => none

/-- `bounds::BESIDE`: what the comparison of a bound reads beside it. -/
def besideKeys : List String := ["type", "format", "enum", "const"]

/-- `RespelledRule::Bounds.voided_by`: a sibling that replaces something the comparison
of the component's bounds read. -/
def voidsBounds (mask : List String) : Bool := mask.any besideKeys.contains

/-- Whether a `$ref` that was not followed leaves open whether the keyword `k` is in
force. -/
def leavesOpen (ok nk : List (String × J)) (k : String) : Bool :=
  [ok, nk].any fun kvs => (kvs.lookup "$ref").isSome && (kvs.lookup k).isNone

/-- The bounds of `ok` and `nk` that are reported, by keyword. `plain`: the root of a
component as it is seen through siblings that void the rule (`voidsBounds`). `consts` as in
`respelled`. `beside`: what stands beside the bounds in two references that were followed
(`bounds::note`), which is written in neither object. -/
def boundRecords (plain : Bool) (ok nk : List (String × J)) (consts : Option J × Option J)
    (beside : Option (List (String × J) × List (String × J)) := none) :
    List (String × Move × Finding) :=
  let (ob, nb) := beside.getD (ok, nk)
  let values := match beside with
    | some (ob, _) => admittedValues ob (ob.lookup "const")
    | none => admittedValues ok consts.1
  let types := (typesOf ob).filter (typesOf nb).contains
  let c := contextOf ob nb types
  let (o, n) := ((ok.lookup · |>.map bval), (nk.lookup · |>.map bval))
  let leavesOpen (k : String) := beside.isNone && leavesOpen ok nk k
  allEnds.flatMap fun e =>
    let written := e.keywords.filter fun k => (ok.lookup k).isSome || (nk.lookup k).isSome
    if written.all fun k => ok.lookup k == nk.lookup k then [] else
    let isOpen := e.keywords.any leavesOpen
    let whole := if plain || isOpen then .unknown else e.move c o n
    let nothing := !plain && (!e.concerns.any types.contains || !isOpen &&
      (e.passesOldFormat c o n || values.any fun values => values.all (End.acceptsValue e n)))
    -- What a change from an unknown bound to one that refuses nothing says, a reader
    -- has to find out.
    let unread := written.filter fun k =>
      leavesOpen k && Bounds.ownMove k (o k) (n k) = .same
    e.records whole nothing o n ++ unread.map (·, .unknown, .none)

/-! ## Beside a `$ref` -/

/-- The keywords of the end `e` in `kvs`. -/
def endFields (e : Bounds.End) (kvs : List (String × J)) : List (String × J) :=
  kvs.filter (e.keywords.contains ·.1)

/-- `bounds::in_force`: what the siblings `b` and the target's keywords `t` say together
about `e`, whether that is all they say, and what they say apart if it is something
else. -/
def inForce (e : Bounds.End) (b t : List (String × J)) :
    List (String × J) × Bool × Option (List (String × J)) :=
  let read (kvs : List (String × J)) (k : String) := (kvs.lookup k).map bval
  let (pick, all, apart) := e.inForce (read b) (read t)
  let fields : Pick → List (String × J)
    | .laid => e.keywords.filterMap fun k => (b.lookup k <|> t.lookup k).map (k, ·)
    | .own => endFields e b
    | .target => endFields e t
  (fields pick, all, if apart == pick then none else some (fields apart))

/-- `bounds::moves_of`: what became of all numbers, and of the integers alone. -/
def movesOf (e : Bounds.End) (ok nk : List (String × J)) : Move × Move :=
  let of (integer : Bool) :=
    e.move { integer } (fun k => (ok.lookup k).map bval) fun k => (nk.lookup k).map bval
  (of false, of true)

/-- `bounds::disagree`: whether two readings of one pair leave open what became of it. -/
def disagree (a b : Move × Move) : Bool :=
  let any (m : Move) := [a.1, a.2, b.1, b.2].any fun x => x == m || x == .both || x == .unknown
  a != b && any .tightened && any .loosened

/-- `DocResolver::hops`: the component `name` and, while it is a reference to another
declared one, that one, as far as `Side.resolvedKey` goes. -/
partial def Side.hops (s : Side) (name : String) : List J :=
  let rec loop (seen : List String) (cur : J) : List J :=
    cur :: match cur.field? "$ref" with
      | some (.str r) =>
        match refKey? r with
        | some k =>
          if !s.declares k || seen.contains k.text || seen.length > maxResolveDepth then []
          else loop (k.text :: seen) (s.target k.text)
        | none => []
      | _ => []
  loop [name] (s.target name)

/-- Carry the reading in separate schema objects through aliases, even when the
next hop writes no limit of its own (`InForce::with_siblings`). -/
def withSiblings (e : Bounds.End) (own below : List (String × J))
    (apart : Option (List (String × J))) :=
  let (laid, all, other) := inForce e own below
  match apart with
  | none => (laid, all, other)
  | some separate =>
    let (kvs, _, alt) := inForce e own separate
    let strict := alt.getD kvs
    (laid, all, if strict == laid then none else some strict)

/-- `DocResolver::bounds_of`: both readings of the limit, whether it says all,
and whether the component is itself a reference. -/
def Side.boundsOf (s : Side) (name : String) (e : Bounds.End) :=
  let hops := s.hops name
  let (kvs, all, apart) := hops.foldr (fun hop (kvs, all, apart) => match hop with
    | .obj own => let (kvs, a, alt) := withSiblings e own kvs apart; (kvs, all && a, alt)
    | _ => (kvs, all, apart)) ([], true, none)
  (kvs, all, decide (hops.length > 1), apart)

/-- One end of a bound where two references have siblings (`pair::BoundPair`). -/
structure BoundPair where
  end_ : Bounds.End
  old : List (String × J)
  new : List (String × J)
  /-- Whether these say all that a change of the targets' own keywords does. Where the
  siblings are ignored (OpenAPI 3.0), what became of the targets is what counts, and the
  worse of the two verdicts is the one to show. -/
  hidesTarget : Bool
  /-- Whether it depends on how the siblings are read what became of the end. -/
  isOpen : Bool

/-- `PairResolver::bounds_in_force`. -/
def boundPair (os ns : Side) (x y : String) (so sn : List (String × J)) (e : Bounds.End) :
    BoundPair :=
  let (ot, oAll, oChain, otApart) := os.boundsOf x e
  let (nt, nAll, nChain, ntApart) := ns.boundsOf y e
  let (o, oa, oApart) := withSiblings e so ot otApart
  let (n, na, nApart) := withSiblings e sn nt ntApart
  let asIgnored := !oChain && !nChain &&
    let ofTargets := (movesOf e ot nt).1
    (ofTargets == .same || movesOf e o n == (ofTargets, ofTargets))
  let laid := movesOf e o n
  let (oApart', nApart') := (oApart.getD o, nApart.getD n)
  let apart := movesOf e oApart' nApart'
  -- If only what they say apart shows a change of the siblings, it is that one.
  let asApart := apart != laid && laid == (.same, .same) &&
    e.keywords.any fun k => so.lookup k != sn.lookup k
  { end_ := e, old := if asApart then oApart' else o, new := if asApart then nApart' else n
    -- Where both readings agree, one record says it all.
    hidesTarget := oAll && nAll && (oa || oApart.isSome) && (na || nApart.isSome) &&
      apart == laid && (os.siblingsApply && ns.siblingsApply || asIgnored)
    isOpen := disagree laid apart }

/-- `doc::says_more`: whether the keywords `below` say more of a change from or to
`other` than `beside` do. -/
def saidMore (e : Bounds.End) (below beside other : List (String × J)) (isOld : Bool) : Bool :=
  let rank : Move → Nat
    | .same => 0
    | .loosened => 1
    | _ => 2
  let moves (side : List (String × J)) :=
    if isOld then movesOf e side other else movesOf e other side
  max (rank (moves below).1) (rank (moves below).2) >
    min (rank (moves beside).1) (rank (moves beside).2)

/-- `doc::BESIDE_LIMIT`: the weight up to which a keyword of a target is looked at. -/
def besideLimit : Nat := 256

/-- `DocResolver::merge_target`: `laidUnder`, but a bound of the target that is stricter
than the sibling stays, and a sibling `type` without `null` takes the target's `nullable`
away. OpenAPI 3.0 does not say whether the siblings hold, so there `null` is what differs
from `other`: the inline schema that the reference meets, on the new side where the
reference `isOld`. With the ends of which it is not certain what is in
force, and of these the ones that the siblings say nothing changed of and the target alone
does. -/
def Side.laidUnder (s : Side) (t : J) (sibs : List (String × J)) (other : J) (isOld : Bool) :
    J × List Bounds.End × List Bounds.End :=
  let other := match other with | .obj kvs => kvs | _ => []
  match RefDiff.laidUnder t sibs, t with
  | .obj merged, .obj below =>
    let nullable (kvs : List (String × J)) := kvs.lookup "nullable" == some (.bool true)
    let merged :=
      if excludesNull sibs && nullable below && (s.siblingsApply || nullable other)
      then merged.filter (·.1 != "nullable") else merged
    let moves (e : Bounds.End) (side : List (String × J)) :=
      if isOld then movesOf e side other else movesOf e other side
    let (merged, opened, silent) := allEnds.foldl (fun (merged, opened, silent) e =>
      if (endFields e sibs).isEmpty then (merged, opened, silent) else
      let (kvs, all, _) := inForce e sibs below
      let isCertain := all && s.siblingsApply
      if (endFields e below).isEmpty then
        -- Another hop may write it.
        let isLast := (s.declRef? t).isNone
        let same := (moves e sibs).1 == .same || (moves e sibs).2 == .same
        if isCertain || !isLast then (merged, opened, silent)
        else if disagree (moves e sibs) (moves e below) then (merged, opened ++ [e], silent)
        else if same && saidMore e below sibs other isOld then
          (merged, opened ++ [e], silent ++ [e])
        else (merged, opened, silent)
      else
      let opened := if !isCertain && disagree (moves e kvs) (moves e below)
        then opened ++ [e] else opened
      let kvs := if !isCertain && saidMore e below kvs other isOld then endFields e below else kvs
      (merged.filter (!e.keywords.contains ·.1) ++ kvs, opened, silent)) (merged, [], [])
    (.obj merged, opened, silent)
  | j, _ => (j, [], [])

end Vimanam.RefDiff
