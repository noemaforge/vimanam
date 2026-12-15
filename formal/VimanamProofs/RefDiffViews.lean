/-
# The grouped and per-path views (#181)

A record `Rec` and its verdict, the hop state `St` and its reach, the grouped
view (`grouped`, `groupedUse`) and the per-path view (`perPathUse`,
`unfold`), and the removal overlay's `Rec.policySeverity` with
`reference_policy_unchanged`. Split out of `RefDiff.lean`; the module doc
there states the whole specification.
-/
import VimanamProofs.RefDiffWalk
import VimanamProofs.RefDiffUses

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Severity Loc underNot requestSeverity responseSeverity
  failClosed RemovalNotice removalSeverity)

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
    | .request => requestSeverity r.ptr (c.kindAt r.ptr)
    | .response => responseSeverity r.ptr (c.kindAt r.ptr)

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

/-! ## The removal overlay (#211) -/

/-- Reference-walk rows have no exact local deprecation evidence. This also
protects their negation and fail-closed decisions. -/

def Rec.policySeverity (r : Rec) (policy : Option RemovalNotice) : Severity :=
  removalSeverity policy false (.present false) .absent r.severity


theorem reference_policy_unchanged (r : Rec) (policy : Option RemovalNotice) :
    r.policySeverity policy = r.severity := by
  simp [Rec.policySeverity, removalSeverity]

end Vimanam.RefDiff
