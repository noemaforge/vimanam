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
import VimanamProofs.Direction

namespace Vimanam.RefDiff

open Vimanam.Severity (Pointer Severity Loc Node underNot requestSeverity responseSeverity
  failClosed RemovalNotice removalSeverity schemaPosition schemaPosition_append locate
  locate_append_schema locate_of_schemaPosition inline severity severityOn classAt Val
  requestRow responseRow requestRule responseRule setRows requestKeyword responseKeyword
  requestSeverity_plain responseSeverity_plain bodyDropped requestSeverity_append_schema
  responseSeverity_append_schema failClosed_plain classRequest classResponse atDefault became)

/-! ## Grouped view -/

/-- A hop state: the component pair, the keys siblings mask at the hop, and
whether the hop is under a `not`. -/
structure St where
  old : String
  new : String
  mask : List String
  visibleBound : Bool
  neg : Bool
  /-- Reached through a member of a `oneOf` that may overlap another. -/
  mayOverlap : Bool := false
  /-- Reached beside or beneath siblings that leave open what is in force. -/
  siblingsUnclear : Bool := false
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
    | .request => requestSeverity r.ptr (c.kindAt r.ptr) c.evidence
    | .response => responseSeverity r.ptr (c.kindAt r.ptr) c.evidence

/-- Visible at a state: not under a masked top-level key. -/
def visible (mask : List String) (p : Pointer) : Bool :=
  match p with
  | [] => true
  | k :: _ => !mask.contains k

/-- A pair's own walk as a use sees it through an overlay with the keys `mask`
(`components::Seen`). An overlay that voids a respelling rule turns it off at the
root. Where the pair was compared as one member of a union, one that constrains
anything is seen beside the whole union instead (`Components::uncollapsed`). -/
def pairWalk (os ns : Side) (x y : String) (mask : List String := []) (visibleBound := false) : Out :=
  let (o, n) := (os.target x, ns.target y)
  walkPlain os ns o n (voidsSets mask) (voidsNull mask)
    (refuse := (visibleBound || voidsCollapsed mask) && (walk os ns o n).collapsedRoot) (bounds := voidsBounds mask)

/-- A pair's content, compared once: the targets walked from their roots with
`required` suppression applied over the pair's own comparison. -/
def Out.content (out : Out) : List (Pointer × Ch) × List Hop :=
  (suppress out.facts.toList, out.hops.toList)

/-- The state a hop leads to from a state (or from the use: `mask = []`,
`neg = false`). A hop at the owner's root inherits the outer mask. Any `not` on the
way reverses the directions beneath it, and any member that may overlap another
leaves them open, as siblings do that replace something of their target. -/
def next (mask : List String) (visibleBound neg mayOverlap siblingsUnclear : Bool) (h : Hop) : St :=
  { old := h.old, new := h.new
    mask := if h.at_.isEmpty && !h.inMember then sortDedup (mask ++ h.mask) else h.mask
    visibleBound := h.visibleBound || (h.at_.isEmpty && !h.inMember && visibleBound)
    neg := neg || underNot h.at_
    mayOverlap := mayOverlap || h.mayOverlap
    siblingsUnclear := siblingsUnclear || h.siblingsUnclear }

/-- Every state reachable from a use's own hops (breadth first, each state
once; there are finitely many). -/
partial def reach (os ns : Side) (todo : List St) (seen : List St) : List St :=
  match todo with
  | [] => seen.reverse
  | s :: rest =>
    if seen.contains s then reach os ns rest seen else
    let (_, hops) := (pairWalk os ns s.old s.new s.mask s.visibleBound).content
    let nxt := (hops.filter (visible s.mask ·.at_)).map (next s.mask s.visibleBound s.neg s.mayOverlap s.siblingsUnclear)
    reach os ns (rest ++ nxt) (s :: seen)

/-- Everything one use reaches, grouped by owner. -/
def groupedUse (os ns : Side) (u : Use) : List Rec :=
  let out := walk os ns u.old u.new
  let atUse := (suppress out.facts.toList).map fun (p, c) =>
    ({ use := u.id, dir := u.dir, owner := .use, ptr := p, ch := c, neg := false,
       closed := closedAt out.closed p } : Rec)
  let states := reach os ns (out.hops.toList.map (next [] false false false false)) []
  let fromPairs := states.flatMap fun s =>
    let out := pairWalk os ns s.old s.new s.mask s.visibleBound
    let (facts, _) := out.content
    let own := Owner.pair s.old s.new
    let unparsed := os.unparsed.contains s.old || ns.unparsed.contains s.new
    -- A bound that changed only as it is written (`Seen::only_open`).
    let facts := if s.siblingsUnclear && (s.visibleBound || !s.mask.isEmpty) then facts ++ out.unreported.toList
      else facts
    let vis := (facts.filter (visible s.mask ·.1)).map fun (p, c) =>
      -- Under `not` everything is Review whatever overlaps.
      let c := if s.mayOverlap && !s.neg then c.overlapping p else c
      let c := if s.siblingsUnclear && !s.neg then c.overlaid p else c
      ({ use := u.id, dir := u.dir, owner := own, ptr := p, ch := c, neg := s.neg,
         closed := unparsed || closedAt out.closed p } : Rec)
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
    if visible s.mask p then
      let c := if s.mayOverlap then c.overlapping p else c
      let c := if s.siblingsUnclear then c.overlaid p else c
      acc := { acc with facts := acc.facts.push (pre ++ p, c) }
  for p in cuts do
    if visible s.mask p then acc := { acc with cuts := acc.cuts.push (pre ++ p) }
  if fuel ≤ acc.facts.size then none
  let mut fuel := fuel - 1
  for h in hops do
    if visible s.mask h.at_ then
      let (acc', fuel') ← unfold cs (pre ++ h.at_) (next s.mask s.visibleBound s.neg s.mayOverlap s.siblingsUnclear h)
        (s :: stack) acc fuel
      acc := acc'
      fuel := fuel'
  return (acc, fuel)

/-- The per-path view of one use, with `required` suppression over the whole
resolved tree as `value_changes` applies it, and the cut pointers; `none`
past the budget. -/
def perPathUse (os ns : Side) (budget : Nat) (u : Use) :
    Option (List (Pointer × Ch) × List Pointer) := do
  let out := walk os ns u.old u.new
  let cs := contents os ns (reach os ns (out.hops.toList.map (next [] false false false false)) [])
  let mut acc : PathAcc := { facts := out.facts, cuts := out.cuts }
  let mut fuel := budget
  for h in out.hops do
    let (acc', fuel') ← unfold cs h.at_ (next [] false false false false h) [] acc fuel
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

/-! ## A pointer target matches its inline verdict (#167)

`component_matches_inline` (`Direction.lean`) does this for a declared
component: reporting its change once, at the component pair, gives each
occurrence's verdict. #167 puts the model's hardest new behaviour in the same
place for a *local JSON Pointer*: a `#/$defs/Pet` use is compared as a pointer
**pair**, so the change is reported at the pair's own relative pointer `p`, with
the pointer key as the owner — `#/components/schemas/A/$defs/B` is owned by
`"/components/schemas/A/$defs/B"`, never by the component `A` that contains it.

The theorem says that reporting changes nothing: the verdict the pair's record
gets is the verdict the same change inlined at `pre ++ p` gets, and conversely
a change an inlining would report cannot vanish.

Three hypotheses carry the proof, and each is a fact about the model rather than
a convenience:

* `schemaPosition pre` — the class rows are gated by the position predicate, so
  a `$ref` at a non-schema position (`allOf/not`) is rated at the pair by rows
  the inlined position does not have. `component_matches_inline` needs the same
  hypothesis for the same reason.
* `underNot pre = false` — `under_not` is pointer-local, so it composes across
  the hop: `underNot (pre ++ p) = underNot pre || underNot p`.
* `p ≠ []` — the pair's root is the exception, exactly as for a component: the
  response root rule fires at `[]` but not at the inlined `pre`, and `locate []`
  is `other` while `locate pre` can be a keyword location.

A retarget record is reported at the pair's root only (it is the target itself
that changed name), so `Ch.atPtr` excludes it here and `retarget_matches_inline`
states its inlined side. -/
theorem pointer_matches_inline (u : String) (d : Dir) (x y : String) (pre p : Pointer)
    (c : Ch) (hs : schemaPosition pre = true) (h : Vimanam.Severity.walk Node.schema pre = Node.schema)
    (hn : underNot pre = false) (hp : p ≠ []) (hc : c.atPtr = true) :
    (⟨u, d, .pair x y, p, c, false, false⟩ : Rec).severity
      = Vimanam.Severity.severity (Vimanam.Severity.inline d.toDirection (pre ++ p)
          (c.kindAt (pre ++ p)) c.evidence) := by
  have hsp : schemaPosition (pre ++ p) = schemaPosition p := schemaPosition_append pre p hs
  have hl : locate (pre ++ p) = locate p := locate_append_schema pre p h hp
  have hk : c.kindAt (pre ++ p) = c.kindAt p := by
    cases c <;> simp [Ch.kindAt, J.valAt, hsp, hl]
  have hr : (⟨u, d, .pair x y, p, c, false, false⟩ : Rec).severity = match d with
      | .request => requestSeverity p (c.kindAt p) c.evidence
      | .response => responseSeverity p (c.kindAt p) c.evidence := by
    cases c with
    | retargeted o n => simp [Ch.atPtr] at hc
    | added v e | removed v e | changed a b e | bounded a b m f e => simp [Rec.severity, failClosed_plain]
  rw [hr, hk]
  cases d
  · exact requestSeverity_append_schema pre p _ hs h hn hp _
  · exact responseSeverity_append_schema pre p _ hs h hn hp _

/-- A retarget record is Review, and its inlined form at a schema position is
Review too: a `$ref` pointed at another component changes a reference, which no
keyword names. -/
theorem retarget_matches_inline (d : Dir) (q : Pointer) (hs : schemaPosition q = true) :
    Vimanam.Severity.severity
      (Vimanam.Severity.inline d.toDirection q (.changed .other .other)) = .review := by
  have hc : ∀ ap, classAt true ap (.changed .other .other) = none := by decide
  have hr : ∀ l, l = .other ∨ l = .property ∨ l = .additionalProperties ∨
      l = .alternative ∨ l = .conjunct →
      requestRule l (.changed .other .other) = .review ∧
      responseRule l (.changed .other .other) = .review := by
    intro l
    cases l <;> simp [requestRule, responseRule, setRows, requestKeyword, responseKeyword,
      atDefault, became, Val.bool?]
  have hd : bodyDropped q (.changed .other .other) = false := by
    unfold bodyDropped; split <;> simp_all
  obtain ⟨h1, h2⟩ := hr _ (locate_of_schemaPosition q hs)
  cases d <;> cases hn : underNot q <;>
    simp [Vimanam.Severity.inline, Vimanam.Severity.severity, severityOn, Dir.toDirection,
      requestSeverity_plain, responseSeverity_plain, requestRow, responseRow, classRequest,
      classResponse, hs, hc, h1, h2, hd, hn]

end Vimanam.RefDiff
