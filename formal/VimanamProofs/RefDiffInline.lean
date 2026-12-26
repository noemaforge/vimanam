/-
# Inlining outside the schema grammar, within a limit (#186)

Outside the positions the schema grammar knows (`if`, `$defs`, a `const`, an
`enum` member, ...) nothing is a reference edge, so each side's references are
replaced by their targets before the two values are compared. Cutting at a
target already on the chain (`stops`) ends that, but does not bound it: components that
all reference each other have exponentially many simple paths between them. This
module is the bounded algorithm, for one position (`settle`):

1. neither side holds a reference: compare them as written;
2. the two sides are certified the same (`certified`): nothing to compare;
3. the walk has nothing left, a side needs more than `inlineLimit`, or the two
   come out equal while a reference left in place stands for different places
   (`samePlaces`): cut, and the caller reports the position as a change that fails
   closed;
4. otherwise compare them inlined.

`RefDiffInlineProofs.lean` proves what is relied on: a comparison that is made
is made on exactly what unbounded inlining gives, one that is skipped is of
equal values, and the work is bounded whatever the documents hold. Every
function the proofs speak of is total. `reachable` is not: it only proposes a
certificate, which `Stable` checks.
-/
import VimanamProofs.RefDiffRefs

namespace Vimanam.RefDiff

/-- `resolve::INLINE_LIMIT`: how much the targets put in for the references of
one side of one position may add, in units of `weight`. What the document
writes at the position itself does not count. -/
def inlineLimit : Nat := 16384

/-- `resolve::INLINED_PER_EXPANSION`: how much inlining counts as one expansion
of `expansionBudget`. -/
def inlinedPerExpansion : Nat := 64

mutual

/-- The size of `j` as `inlineLimit` counts it (`inspect::weight`): every value
in it, itself included, and one more for every 64 bytes of a string or key. -/
def weight : J → Nat
  | .obj kvs => 1 + weightFields kvs
  | .arr xs => 1 + weightList xs
  | .str s => 1 + s.utf8ByteSize / 64
  | _ => 1

def weightFields : List (String × J) → Nat
  | [] => 0
  | (k, v) :: rest => k.utf8ByteSize / 64 + weight v + weightFields rest

def weightList : List J → Nat
  | [] => 0
  | x :: rest => weight x + weightList rest

end

mutual

/-- Whether `j` holds a `$ref` key anywhere (`inspect::contains_ref`). -/
def hasRef : J → Bool
  | .obj kvs => (kvs.lookup "$ref").isSome || hasRefFields kvs
  | .arr xs => hasRefList xs
  | _ => false

def hasRefFields : List (String × J) → Bool
  | [] => false
  | (_, v) :: rest => hasRef v || hasRefFields rest

def hasRefList : List J → Bool
  | [] => false
  | x :: rest => hasRef x || hasRefList rest

end

/-! ## How a value is read

What is beside a `$ref` means something else in a schema than in data: a
`nullable: false` there says nothing in a schema (`Side.idle`), and is a key like
any other in an `enum` member, a `const` or a `default`. So a value is inlined as
what its place makes it: `Reading.of` its keyword, and data wherever that is not
known to be a schema. -/

/-- `doc::Reading`. -/
inductive Reading where
  | schema
  /-- Named schemas (`$defs`). -/
  | named
  /-- A list of schemas (`allOf`). -/
  | listed
  | data
  deriving DecidableEq, Repr

/-- How the value of the schema keyword `k` is read. A set, a `type` and a keyword
that is not known (`""`: plain data) are data. -/
def Reading.of (k : String) : Reading :=
  if schemaMapKeys.contains k then .named
  else if schemaKeys.contains k then .schema
  else if schemaListKeys.contains k then .listed
  else .data

/-- How the entry `k` of an object is read. -/
def Reading.entry : Reading → String → Reading
  | .schema, k => .of k
  | .named, _ => .schema
  | _, _ => .data

/-- How the items of an array are read. -/
def Reading.item : Reading → Reading
  | .listed => .schema
  | _ => .data

/-- How the target of a reference is read: as a schema only where one stands. -/
def Reading.target : Reading → Reading
  | .schema => .schema
  | _ => .data

/-- An object as it is read. -/
def Side.readAs (s : Side) (r : Reading) (kvs : List (String × J)) : List (String × J) :=
  kvs.filter fun kv => !(r == .schema && s.idle kvs kv.1)

/-- Whether the key `k` of a reference object is laid over the target. -/
def Side.beside (s : Side) (r : Reading) (kvs : List (String × J)) (k : String) : Bool :=
  k != "$ref" && !(r == .schema && s.idle kvs k)

/-- `Side.declRef?`, with what is beside the `$ref` as it is read. -/
def Side.refAs? (s : Side) (r : Reading) : J → Option (String × List (String × J))
  | .obj kvs => (s.declRef? (.obj kvs)).map fun (x, _) => (x, kvs.filter (s.beside r kvs ·.1))
  | _ => none

theorem sizeOf_filter (p : String × J → Bool) : (l : List (String × J)) →
    sizeOf (l.filter p) ≤ sizeOf l
  | [] => by simp
  | kv :: rest => by
    have := sizeOf_filter p rest
    simp only [List.filter_cons]; split <;> simp only [List.cons.sizeOf_spec] <;> omega

theorem sizeOf_readAs (s : Side) (r : Reading) (kvs : List (String × J)) :
    sizeOf (s.readAs r kvs) ≤ sizeOf kvs := sizeOf_filter _ kvs

/-! ## Inlining -/

/-- A target being expanded, and its keywords that a sibling of the reference
overrides: what is written there is compared nowhere on this chain. -/
abbrev Opened := String × List String

/-- The keywords that the siblings `sibs` override in the target `t`, but for
annotations (`doc::overridden`). A target that is itself a reference passes its
siblings on, so there every one of them counts. -/
def hides (t : J) (sibs : List (String × J)) : List String :=
  match t with
  | .obj tk => (sibs.map (·.1)).filter fun k =>
      !isAnnotation k && ((tk.lookup "$ref").isSome || (tk.lookup k).isSome)
  | _ => []

/-- Whether a reference to `x` with the siblings `sibs` is not replaced:
`maxResolveDepth` targets are being expanded, or `x` is, and everything of it
that was overridden there is overridden here too. Not replacing it would otherwise
hide those keywords: overridden above, and not expanded here. -/
def stops (stack : List Opened) (x : String) (sibs : List (String × J)) : Bool :=
  stack.length ≥ maxResolveDepth ||
    stack.any fun e => e.1 == x && e.2.all fun k => (sibs.lookup k).isSome

/-- The reference `j` is, with its siblings, if it is to be replaced. One that
`stops` is an object like any other: what stands beside its `$ref` is compared
nowhere else, so the references in there are still replaced. -/
def Side.opens (s : Side) (stack : List Opened) (r : Reading) (j : J) :
    Option (String × List (String × J)) :=
  match s.refAs? r j with
  | some (x, sibs) => if stops stack x sibs then none else some (x, sibs)
  | none => none

theorem opens_some {s : Side} {stack : List Opened} {r : Reading} {j : J} {x : String}
    {sibs : List (String × J)} (h : s.opens stack r j = some (x, sibs)) :
    s.refAs? r j = some (x, sibs) ∧
      ∀ e : Opened, maxResolveDepth - (e :: stack).length < maxResolveDepth - stack.length := by
  unfold Side.opens at h
  split at h
  · rename_i hd
    split at h
    · cases h
    · rename_i hs
      cases h
      refine ⟨hd, fun e => ?_⟩
      simp only [stops, Bool.or_eq_true, decide_eq_true_eq, not_or] at hs
      simp only [List.length_cons]; omega
  · cases h

mutual

/-- `j` with every component or pointer-target reference replaced by its
target as deserialised (siblings merged over it), recursively, but for one that
`stops`. This is the specification; what runs is `Side.inlineWithin`. -/
def Side.inline (s : Side) (stack : List Opened) (r : Reading) (j : J) : J :=
  match h : s.opens stack r j with
  | some (x, sibs) =>
    have := (opens_some h).2 (x, hides (s.rawTarget x) sibs)
    s.inline ((x, hides (s.rawTarget x) sibs) :: stack) r.target (merge (s.rawTarget x) sibs)
  | none =>
    match j with
    | .obj kvs =>
      have := sizeOf_readAs s r kvs
      .obj (s.inlineFields stack r (s.readAs r kvs))
    | .arr xs => .arr (s.inlineList stack r xs)
    | j => j
termination_by (maxResolveDepth - stack.length, sizeOf j)

def Side.inlineFields (s : Side) (stack : List Opened) (r : Reading) :
    List (String × J) → List (String × J)
  | [] => []
  | (k, v) :: rest => (k, s.inline stack (r.entry k) v) :: s.inlineFields stack r rest
termination_by kvs => (maxResolveDepth - stack.length, sizeOf kvs)

def Side.inlineList (s : Side) (stack : List Opened) (r : Reading) : List J → List J
  | [] => []
  | x :: rest => s.inline stack r.item x :: s.inlineList stack r rest
termination_by xs => (maxResolveDepth - stack.length, sizeOf xs)

end

mutual

/-- What the targets `s.inline stack r j` puts in weigh together, each counted
whole whatever a sibling hides of it. Exponential in the document; stated for
the proofs and never evaluated. -/
def Side.inlineCost (s : Side) (stack : List Opened) (r : Reading) (j : J) : Nat :=
  match h : s.opens stack r j with
  | some (x, sibs) =>
    have := (opens_some h).2 (x, hides (s.rawTarget x) sibs)
    weight (s.rawTarget x) +
      s.inlineCost ((x, hides (s.rawTarget x) sibs) :: stack) r.target (merge (s.rawTarget x) sibs)
  | none =>
    match j with
    | .obj kvs =>
      have := sizeOf_readAs s r kvs
      s.inlineCostFields stack r (s.readAs r kvs)
    | .arr xs => s.inlineCostList stack r xs
    | _ => 0
termination_by (maxResolveDepth - stack.length, sizeOf j)

def Side.inlineCostFields (s : Side) (stack : List Opened) (r : Reading) : List (String × J) → Nat
  | [] => 0
  | (k, v) :: rest => s.inlineCost stack (r.entry k) v + s.inlineCostFields stack r rest
termination_by kvs => (maxResolveDepth - stack.length, sizeOf kvs)

def Side.inlineCostList (s : Side) (stack : List Opened) (r : Reading) : List J → Nat
  | [] => 0
  | x :: rest => s.inlineCost stack r.item x + s.inlineCostList stack r rest
termination_by xs => (maxResolveDepth - stack.length, sizeOf xs)

end

mutual

/-- `s.inline stack r j` and what is left of `left`, or `none` as soon as the
targets put in weigh more (`DocResolver::inline`). A target is weighed before
it is put in, so nothing larger than the limit is ever built. -/
def Side.inlineWithin (s : Side) (stack : List Opened) (r : Reading) (left : Nat) (j : J) : Option (J × Nat) :=
  match h : s.opens stack r j with
  | some (x, sibs) =>
    have := (opens_some h).2 (x, hides (s.rawTarget x) sibs)
    let target := s.rawTarget x
    if weight target ≤ left then
      s.inlineWithin ((x, hides (s.rawTarget x) sibs) :: stack) r.target (left - weight target)
        (merge target sibs)
    else none
  | none =>
    match j with
    | .obj kvs =>
      have := sizeOf_readAs s r kvs
      (s.inlineFieldsWithin stack r left (s.readAs r kvs)).map fun (kvs, left) => (.obj kvs, left)
    | .arr xs => (s.inlineListWithin stack r left xs).map fun (xs, left) => (.arr xs, left)
    | j => some (j, left)
termination_by (maxResolveDepth - stack.length, sizeOf j)

def Side.inlineFieldsWithin (s : Side) (stack : List Opened) (r : Reading) (left : Nat) :
    List (String × J) → Option (List (String × J) × Nat)
  | [] => some ([], left)
  | (k, v) :: rest =>
    match s.inlineWithin stack (r.entry k) left v with
    | none => none
    | some (v, left) => (s.inlineFieldsWithin stack r left rest).map fun (rest, left) =>
        ((k, v) :: rest, left)
termination_by kvs => (maxResolveDepth - stack.length, sizeOf kvs)

def Side.inlineListWithin (s : Side) (stack : List Opened) (r : Reading) (left : Nat) :
    List J → Option (List J × Nat)
  | [] => some ([], left)
  | x :: rest =>
    match s.inlineWithin stack r.item left x with
    | none => none
    | some (x, left) => (s.inlineListWithin stack r left rest).map fun (rest, left) =>
        (x :: rest, left)
termination_by xs => (maxResolveDepth - stack.length, sizeOf xs)

end

/-! ## Where a reference was left in place

A reference that `stops` stands for what was put in further up, so two that are
written the same are the same only when that was at the same place on both
sides. Otherwise two different schemas can come out equal: `T, U, T, ...` and
`T, T, T, ...`, each left at the second `T` it meets. -/

/-- A target being expanded, with the siblings of its reference and the length of
the path at which it was put in. -/
structure Place where
  opened : Opened
  sibs : List (String × J)
  depth : Nat

/-- What a reference to `x` with the siblings `sibs` stands for when it is left
in place (`Inlining::place`): the innermost place that covers it (`stops`), and
the keywords that only the siblings there added, which the target alone does not
have. Opened nowhere, and only stopped by the number of targets being expanded,
it is the same as nothing on the other side, whose `name` differs. -/
def placeOf (name : String) (stack : List Place) (x : String) (sibs : List (String × J)) : String :=
  match stack.find? fun e => e.opened.1 == x && e.opened.2.all fun k => (sibs.lookup k).isSome with
  | some e =>
    let added := (e.sibs.map (·.1)).filter fun k => !isAnnotation k && (sibs.lookup k).isNone
    s!"{e.depth} {(J.arr ((added.mergeSort fun a b => decide (a ≤ b)).map .str)).render}"
  | none => name

mutual

/-- `s.inline [] r j` with every reference that was left in place saying where its
target was opened (`placeOf`). `depth` is the length of the path to
`j`. -/
def Side.places (s : Side) (name : String) (stack : List Place) (depth : Nat) (r : Reading) (j : J) : J :=
  match h : s.opens (stack.map (·.opened)) r j with
  | some (x, sibs) =>
    have := by simpa using (opens_some h).2 (x, hides (s.rawTarget x) sibs)
    s.places name (⟨(x, hides (s.rawTarget x) sibs), sibs, depth⟩ :: stack) depth r.target
      (merge (s.rawTarget x) sibs)
  | none =>
    match j with
    | .obj kvs =>
      have := sizeOf_readAs s r kvs
      let out := s.placesFields name stack (depth + 1) r (s.readAs r kvs)
      match s.refAs? r (.obj kvs) with
      | some (x, sibs) => .obj <| out.map fun (k, v) =>
          (k, if k == "$ref" then .str s!"{v.render} {placeOf name stack x sibs}" else v)
      | none => .obj out
    | .arr xs => .arr (s.placesList name stack (depth + 1) r xs)
    | j => j
termination_by (maxResolveDepth - stack.length, sizeOf j)

def Side.placesFields (s : Side) (name : String) (stack : List Place) (depth : Nat)
    (r : Reading) :
    List (String × J) → List (String × J)
  | [] => []
  | (k, v) :: rest => (k, s.places name stack depth (r.entry k) v) :: s.placesFields name stack depth r rest
termination_by kvs => (maxResolveDepth - stack.length, sizeOf kvs)

def Side.placesList (s : Side) (name : String) (stack : List Place) (depth : Nat)
    (r : Reading) :
    List J → List J
  | [] => []
  | x :: rest => s.places name stack depth r.item x :: s.placesList name stack depth r rest
termination_by xs => (maxResolveDepth - stack.length, sizeOf xs)

end

/-- Whether every reference left in place in `o` and `n`, the values of the
keyword `k`, stands for the same place on both sides (`PairResolver::inline_pair`,
and `set_members` for a member written differently). Only asked when the two are
equal once inlined. The Rust writes a fingerprint in place of the added keywords. -/
def samePlaces (os ns : Side) (k : String) (o n : J) : Bool :=
  canonKeyword k (os.places "old" [] 0 (.of k) o) == canonKeyword k (ns.places "new" [] 0 (.of k) n)

/-! ## Certifying two positions the same

Two sides that are written the same, and whose targets are the same as far as
each is read, are the same once inlined, however large that is. The way a target
is read matters: as *data* (`default`, a `const`) everything in it counts; as a
*schema* (`if`, `$defs`) its annotations do not. -/

/-- A reference a value holds, with whether its target is read as a schema
there or as data; `barred` marks a place no certificate covers: a reference in a
set or a `type`, whose order inlining may change, or where a map or a list of
schemas is expected. -/
inductive TargetUse where
  | target (k : RefKey) (asSchema : Bool)
  | barred
  deriving DecidableEq, Repr

/-- The reference an object is, if it is one. -/
def ownUse (asSchema : Bool) (kvs : List (String × J)) : List TargetUse :=
  match kvs.lookup "$ref" with
  | some (.str r) => ((refKey? r).map (.target · asSchema)).toList
  | _ => []

/-- A value of an unexpected kind: certain only without references. -/
def barredIfRef (j : J) : List TargetUse := if hasRef j then [.barred] else []

mutual

/-- The uses in a value read as data (`certify::data_uses`). -/
def dataUses : J → List TargetUse
  | .obj kvs => ownUse false kvs ++ dataUsesFields kvs
  | .arr xs => dataUsesList xs
  | _ => []

def dataUsesFields : List (String × J) → List TargetUse
  | [] => []
  | (_, v) :: rest => dataUses v ++ dataUsesFields rest

def dataUsesList : List J → List TargetUse
  | [] => []
  | x :: rest => dataUses x ++ dataUsesList rest

end

mutual

/-- The uses in a value read as a schema (`certify::schema_uses`): none in its
annotations, which canonicalisation drops. -/
def schemaUses : J → List TargetUse
  | .obj kvs => ownUse true kvs ++ schemaUsesFields kvs
  | j => barredIfRef j
termination_by j => (sizeOf j, 1)

def schemaUsesFields : List (String × J) → List TargetUse
  | [] => []
  | (k, v) :: rest =>
    if isAnnotation k then schemaUsesFields rest else keywordUses k v ++ schemaUsesFields rest
termination_by kvs => (sizeOf kvs, 0)

/-- The uses in the value of the schema keyword `k`, as `canonKeyword` reads
it (`certify::keyword_uses`). -/
def keywordUses (k : String) (v : J) : List TargetUse :=
  if schemaMapKeys.contains k then
    match v with
    | .obj m => (if (m.lookup "$ref").isSome then [.barred] else []) ++ schemaUsesMap m
    | v => barredIfRef v
  else if schemaKeys.contains k then schemaUses v
  else if schemaListKeys.contains k then
    match v with
    | .arr xs => schemaUsesList xs
    | v => barredIfRef v
  else if k == "type" || k == "required" || k == "enum" then barredIfRef v
  else dataUses v
termination_by (sizeOf v, 2)

def schemaUsesMap : List (String × J) → List TargetUse
  | [] => []
  | (_, v) :: rest => schemaUses v ++ schemaUsesMap rest
termination_by m => (sizeOf m, 0)

def schemaUsesList : List J → List TargetUse
  | [] => []
  | x :: rest => schemaUses x ++ schemaUsesList rest
termination_by xs => (sizeOf xs, 0)

end

/-- Whether `P` certifies its uses: every target is declared by neither side,
or by both with the same value as it is read, and uses only targets in `P`. A
target read as a schema must be an object: what a sibling annotation does to a
reference to anything else shows after inlining. -/
def Stable (os ns : Side) (P : List TargetUse) : Bool :=
  P.all fun
    | .barred => false
    | .target k asSchema =>
      match os.declares k, ns.declares k with
      | false, false => true
      | true, true =>
        let (a, b) := (os.rawTarget k.text, ns.rawTarget k.text)
        if asSchema then
          a.isObj && b.isObj && canon a == canon b &&
            (schemaUses a ++ schemaUses b).all P.contains
        else a == b && (dataUses a ++ dataUses b).all P.contains
      | _, _ => false

/-- The uses reachable from `todo`: the certificate `Stable` is asked about.
Nothing is proved of it, since a wrong answer only fails the check. -/
partial def reachable (os ns : Side) (seen : List TargetUse) : List TargetUse → List TargetUse
  | [] => seen
  | u :: rest =>
    if seen.contains u then reachable os ns seen rest
    else
      let next (s : Side) : List TargetUse := match u with
        | .target k asSchema =>
          if !s.declares k then []
          else if asSchema then schemaUses (s.rawTarget k.text) else dataUses (s.rawTarget k.text)
        | .barred => []
      reachable os ns (u :: seen) (next os ++ next ns ++ rest)

/-- Whether everything `uses` reaches is the same on both sides. -/
def reachesSame (os ns : Side) (uses : List TargetUse) : Bool :=
  let P := reachable os ns [] uses
  Stable os ns P && uses.all P.contains

/-- Whether `o` and `n`, the values of the keyword `k` (`""`: plain data), are
certain to be the same once inlined (`PairResolver::equal_once_inlined`): as
data, or as `k` is read. -/
def certified (os ns : Side) (k : String) (o n : J) : Bool :=
  (o == n && reachesSame os ns (dataUses o ++ dataUses n)) ||
  (canonKeyword k o == canonKeyword k n &&
    reachesSame os ns (keywordUses k o ++ keywordUses k n))

/-! ## One position -/

/-- What becomes of a position. -/
inductive Settled where
  /-- The two sides are the same: there is nothing to compare. -/
  | same
  /-- The two values to compare. -/
  | compare (o n : J)
  /-- Too large to compare: it has to be reported. -/
  | cut
  deriving Inhabited

/-- Settles the position of the keyword `k` (`""`: plain data) when the walk
has `room` left, and says what that used (`PairResolver::outside_grammar`).
Giving up counts as much as the limit, since it takes as much work. -/
def settle (os ns : Side) (room : Nat) (k : String) (o n : J) : Settled × Nat :=
  if !hasRef o && !hasRef n then (.compare o n, 0)
  else if certified os ns k o n then (.same, 0)
  else if room == 0 then (.cut, 0)
  else match os.inlineWithin [] (.of k) inlineLimit o, ns.inlineWithin [] (.of k) inlineLimit n with
    | some (a, left), some (b, left') =>
      let (a, b) := (canonKeyword k a, canonKeyword k b)
      let used := (inlineLimit - left) + (inlineLimit - left')
      -- Equal, but only because each side was left at another place.
      if a == b && !samePlaces os ns k o n then (.cut, used) else (.compare a b, used)
    | _, _ => (.cut, inlineLimit)

/-- One value inlined for its side on its own, a set member only that side
writes, and what that used; `none` when it is too large. -/
def settleOne (s : Side) (room : Nat) (j : J) : Option J × Nat :=
  if !hasRef j then (some j, 0)
  else if room == 0 then (none, 0)
  else match s.inlineWithin [] .data inlineLimit j with
    | some (v, left) => (some v, inlineLimit - left)
    | none => (none, inlineLimit)

end Vimanam.RefDiff
