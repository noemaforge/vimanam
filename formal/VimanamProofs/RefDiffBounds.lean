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
      | _, _ => none }

/-- Whether an end accepts a value that is written out (`bounds::accepts_value`). -/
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

/-- `RespelledRule::Bounds.voided_by`: a sibling that replaces a keyword of the end, or
one that the comparison of the end reads. -/
def voidsBounds (mask : List String) (e : Bounds.End) : Bool :=
  mask.any fun k => e.keywords.contains k || ["type", "format", "enum", "const"].contains k

/-- Whether a `$ref` leaves open whether the keyword `k` is in force. The walk writes
one as `""` where both sides follow one: a sibling of either side is there on both
(`go`), so a keyword neither has may be the target's. Beside any other reference
only its own side knows. -/
def leavesOpen (ok nk : List (String × J)) (k : String) : Bool :=
  let has (kvs : List (String × J)) (k : String) := (kvs.lookup k).isSome
  let marker := ok.lookup "$ref" == some (.str "") && nk.lookup "$ref" == some (.str "")
  if marker then !has ok k && !has nk k
  else (has ok "$ref" && !has ok k) || (has nk "$ref" && !has nk k)

/-- The bounds of `ok` and `nk` that are reported, by keyword. `mask` holds the siblings
through which the root of a component is seen. `consts` as in `respelled`. -/
def boundRecords (mask : List String) (ok nk : List (String × J)) (consts : Option J × Option J) :
    List (String × Move × Finding) :=
  let types := (typesOf ok).filter (typesOf nk).contains
  let c := contextOf ok nk types
  let (o, n) := ((ok.lookup · |>.map bval), (nk.lookup · |>.map bval))
  allEnds.flatMap fun e =>
    let written := e.keywords.filter fun k => (ok.lookup k).isSome || (nk.lookup k).isSome
    if written.all fun k => ok.lookup k == nk.lookup k then [] else
    let plain := voidsBounds mask e
    let isOpen := e.keywords.any (leavesOpen ok nk)
    let whole := if plain || isOpen then .unknown else e.move c o n
    let nothing := !plain && (!e.concerns.any types.contains || !isOpen &&
      (admittedValues ok consts.1).any fun values => values.all (End.acceptsValue e n))
    -- What a change from an unknown bound to one that refuses nothing says, a reader
    -- has to find out.
    let unread := written.filter fun k =>
      leavesOpen ok nk k && Bounds.ownMove k (o k) (n k) = .same
    e.records whole nothing o n ++ unread.map (·, .unknown, .none)

end Vimanam.RefDiff
