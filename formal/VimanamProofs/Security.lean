/-
# Security requirements (#280)

Models `src/diff/security.rs`: how `diff` compares what two versions of an
operation require of their caller, and proves the verdicts of the security rows
(`Severity.securitySeverity`) against the meaning of a requirement.

A requirement is a list of alternatives, each a list of schemes with scopes. A
caller is what it sends (`Caller`), and `Satisfies` says when a requirement lets
it in, without reference to how the comparison works. The theorems:

* `fare_accepted_iff`: `fare old new` is `accepted` exactly when every caller
  that satisfies `old` satisfies `new`.
* `path_nonBreaking_sound`, `path_breaking_witness`: a Non-breaking verdict
  leaves every old caller in, and a Breaking one names a caller that was let in
  and is not any more.
* `unreported_iff`: no change is reported exactly when the same callers are let
  in, so a reordering, a duplicate, a rename and an absorbed alternative are
  silent and nothing else is.
* `webhook_nonBreaking_sound`, `webhook_inherited_not_breaking`: the webhook
  column reads old and new swapped, because the API provider is the caller.
* `drop_absorbed_old`, `drop_absorbed_new`: an alternative that asks for more
  than another one can be dropped on either side (`normalized`).
* `fareSides_eq`: the Rust compares scheme by scheme, which gives the same answer
  as comparing with every combination of flows written out.
* `satisfies_expand`: writing an OAuth 2.0 scheme out per flow (`expand`) keeps
  its meaning: any one flow satisfies the scheme.

## Abstractions

* Names, scopes, URLs and header names are natural numbers. That a header name
  or an HTTP scheme is case-insensitive, and that Swagger 2 spells `http` basic
  and the flows differently, is not modelled (Rust unit tests cover it).
* All URLs of a flow but the refresh URL are one number: they are compared
  alike.
* An unknown definition is a number, or `none` for an undeclared scheme.

## Boundary

Not modelled: reading the schemes from a document (`$ref`,
`securityDefinitions`), the limit on what is compared (past it a change is
reported as `refused` both ways), and the details a change reports. The oracle
replays `verdict` through the Rust on whole documents.
-/
import VimanamProofs.Severity

namespace Vimanam.Security

open Vimanam.Severity

/-! ## `Acceptance` as an order -/

/-- The derived `Ord` of the Rust: refused < unclear < accepted. -/
def rank : Acceptance → Nat
  | .refused => 0
  | .unclear => 1
  | .accepted => 2

def lower (a b : Acceptance) : Acceptance := if rank a ≤ rank b then a else b
def higher (a b : Acceptance) : Acceptance := if rank a ≤ rank b then b else a

/-- `.map(f).min().unwrap_or(Accepted)`. -/
def worst {α : Type} (f : α → Acceptance) (xs : List α) : Acceptance :=
  xs.foldr (fun x acc => lower (f x) acc) .accepted

/-- `.map(f).max().unwrap_or(Refused)`. -/
def best {α : Type} (f : α → Acceptance) (xs : List α) : Acceptance :=
  xs.foldr (fun x acc => higher (f x) acc) .refused

/-! ## Credentials -/

/-- `Credential`: what satisfies a scheme. -/
inductive Cred
  | apiKey (location name : Nat)
  | http (scheme : Nat)
  | mutualTls
  | openId (url : Nat)
  | oauth2 (flow url : Nat) (refresh : Option Nat)
  | unknown (definition : Option Nat)
  deriving DecidableEq, Repr

/-- One scheme of an alternative, by one of its credentials (`Need`). -/
structure Need where
  scheme : Nat
  cred : Cred
  scopes : List Nat
  deriving DecidableEq, Repr

/-- `(same, alike)` of `Credential::meets`. -/
def credMeets (sameName : Bool) : Cred → Cred → Bool × Bool
  | .openId u, .openId v => (u == v, true)
  | .oauth2 f u r, .oauth2 g v s =>
    (f == g && u == v && (r == s || r.isNone), f == g)
  | .unknown d, .unknown e => (d == e && (d.isSome || sameName), true)
  | .unknown _, _ => (false, true)
  | _, .unknown _ => (false, true)
  | a, b => (a == b, false)

/-- `Need::meets`: whether sending `held` is sending what `asked` calls for. -/
def meets (held asked : Need) : Acceptance :=
  if asked.scopes.all (held.scopes.contains ·) then
    let r := credMeets (held.scheme == asked.scheme) held.cred asked.cred
    if r.1 then .accepted
    else if r.2 && held.scheme == asked.scheme then .unclear
    else .refused
  else .refused

abbrev Alt := List Need

/-- What a caller sends. -/
abbrev Caller := List Need

/-- How a caller that sends `held` fares with an alternative, credential by
credential. -/
def altMeets (held asked : Alt) : Acceptance :=
  worst (fun need => best (fun sent => meets sent need) held) asked

/-- The worst off caller of `held`, by the alternative of `asked` that suits it
best. This is the specification of `fareWritten`, which is the Rust. -/
def fare (held asked : List Alt) : Acceptance :=
  worst (fun sent => best (altMeets sent) asked) held

/-! ## Documents -/

/-- A requirement as written: alternatives of (scheme name, scopes). -/
abbrev Req := List (List (Nat × List Nat))

/-- One document and the operation compared in it. A scheme without credentials
is not declared. -/
structure Side where
  schemes : List (List Cred)
  document : Option Req
  operation : Option Req
  deriving Repr

/-- `Side::scheme`. -/
def credentials (schemes : List (List Cred)) (name : Nat) : List Cred :=
  match schemes[name]? with
  | some (c :: cs) => c :: cs
  | _ => [.unknown none]

/-- One alternative written out per credential of each scheme. -/
def expand (creds : Nat → List Cred) : List (Nat × List Nat) → List Alt
  | [] => [[]]
  | (name, scopes) :: rest =>
    (creds name).flatMap fun c => (expand creds rest).map fun alt => ⟨name, c, scopes⟩ :: alt

/-- `Need::met_by`, over everything the caller sends: a scheme is met through any
one of its credentials. -/
def needMet (creds : Nat → List Cred) (sent : Caller) (need : Nat × List Nat) : Acceptance :=
  best (fun s => best (fun c => meets s ⟨need.1, c, need.2⟩) (creds need.1)) sent

/-- The Rust's `fare`: only the callers are written out per credential, so that
the work does not grow with the square of the combinations. -/
def fareWritten (creds : Nat → List Cred) (callers : List Caller) (asked : Req) : Acceptance :=
  worst (fun sent => best (fun alt => worst (needMet creds sent) alt) asked) callers

/-- The effective requirement: the operation's, else the document's; without
one a caller may send nothing. -/
def Side.effective (s : Side) : Req :=
  match s.operation.getD (s.document.getD []) with
  | [] => [[]]
  | r => r

/-- How the callers of `held` fare with the requirement of `asked`. -/
def fareSides (held asked : Side) : Acceptance :=
  fareWritten (credentials asked.schemes)
    (held.effective.flatMap (expand (credentials held.schemes))) asked.effective

/-- `Side::callers` on the effective requirement: its alternatives, one per
choice of credentials. -/
def Side.alternatives (s : Side) : List Alt :=
  s.effective.flatMap (expand (credentials s.schemes))

/-- The change `Security::diff_endpoint` reports, if any. -/
def report (surface : Surface) (old new : Side) : Option Change :=
  if fareSides old new = .accepted ∧ fareSides new old = .accepted then none
  else some (.securityChanged (fareSides old new) (fareSides new old)
    (surface == .webhook && (old.operation.isNone || new.operation.isNone)))

/-- Its verdict. -/
def verdict (surface : Surface) (old new : Side) : Option Severity :=
  (report surface old new).map (severityOn surface)

/-! ## What a requirement means -/

/-- The requirement lets the caller in: for some alternative, everything it
asks for is among what the caller sends. -/
def Satisfies (c : Caller) (r : List Alt) : Prop :=
  ∃ alt ∈ r, ∀ need ∈ alt, ∃ sent ∈ c, meets sent need = .accepted

/-! ## The order lemmas -/

theorem rank_injective {a b : Acceptance} (h : rank a = rank b) : a = b := by
  cases a <;> cases b <;> simp_all [rank]

theorem le_worst {α : Type} (f : α → Acceptance) (xs : List α) (t : Nat) (ht : t ≤ 2) :
    t ≤ rank (worst f xs) ↔ ∀ x ∈ xs, t ≤ rank (f x) := by
  induction xs with
  | nil => simp [worst, rank, ht]
  | cons x xs ih =>
    simp only [worst, List.foldr_cons, List.forall_mem_cons] at *
    rw [← ih]
    unfold lower
    split <;> omega

theorem le_best {α : Type} (f : α → Acceptance) (xs : List α) (t : Nat) (ht : 0 < t) :
    t ≤ rank (best f xs) ↔ ∃ x ∈ xs, t ≤ rank (f x) := by
  induction xs with
  | nil => simp [best, rank]; omega
  | cons x xs ih =>
    simp only [best, List.foldr_cons, List.mem_cons, exists_eq_or_imp] at *
    rw [← ih]
    unfold higher
    split <;> omega

theorem rank_le_two (a : Acceptance) : rank a ≤ 2 := by cases a <;> simp [rank]

theorem rank_accepted (a : Acceptance) : a = .accepted ↔ 2 ≤ rank a := by
  cases a <;> simp [rank]

theorem worst_accepted {α : Type} (f : α → Acceptance) (xs : List α) :
    worst f xs = .accepted ↔ ∀ x ∈ xs, f x = .accepted := by
  simp only [rank_accepted]
  exact le_worst f xs 2 (by omega)

theorem best_accepted {α : Type} (f : α → Acceptance) (xs : List α) :
    best f xs = .accepted ↔ ∃ x ∈ xs, f x = .accepted := by
  simp only [rank_accepted]
  exact le_best f xs 2 (by omega)

theorem best_flatMap {α β : Type} (f : β → Acceptance) (g : α → List β) (xs : List α) :
    best f (xs.flatMap g) = best (fun x => best f (g x)) xs := by
  apply rank_injective
  have key : ∀ t, 0 < t →
      (t ≤ rank (best f (xs.flatMap g)) ↔ t ≤ rank (best (fun x => best f (g x)) xs)) := by
    intro t ht
    simp only [le_best _ _ _ ht, List.mem_flatMap]
    constructor
    · rintro ⟨y, ⟨x, hx, hy⟩, h⟩; exact ⟨x, hx, y, hy, h⟩
    · rintro ⟨x, hx, y, hy, h⟩; exact ⟨y, ⟨x, hx, hy⟩, h⟩
  have a := key (rank (best f (xs.flatMap g)))
  have b := key (rank (best (fun x => best f (g x)) xs))
  omega

/-- The Rust's shortcut is exact: meeting a scheme through its best credential
is meeting the best of the alternatives it is written out to. -/
theorem needs_met_eq (creds : Nat → List Cred) (sent : Caller) (alt : List (Nat × List Nat)) :
    worst (needMet creds sent) alt = best (altMeets sent) (expand creds alt) := by
  apply rank_injective
  have key : ∀ t, 0 < t → t ≤ 2 → (t ≤ rank (worst (needMet creds sent) alt) ↔
      t ≤ rank (best (altMeets sent) (expand creds alt))) := by
    intro t ht ht2
    rw [le_worst _ _ _ ht2, le_best _ _ _ ht]
    simp only [altMeets, le_worst _ _ _ ht2, needMet, le_best _ _ _ ht]
    induction alt with
    | nil => simp [expand]
    | cons head rest ih =>
      obtain ⟨name, scopes⟩ := head
      rw [List.forall_mem_cons, ih]
      constructor
      · rintro ⟨⟨s, hs, c, hc, h1⟩, tail, htail, h2⟩
        refine ⟨⟨name, c, scopes⟩ :: tail, ?_, ?_⟩
        · simp only [expand, List.mem_flatMap, List.mem_map]
          exact ⟨c, hc, tail, htail, rfl⟩
        · simp only [List.forall_mem_cons]
          exact ⟨⟨s, hs, h1⟩, h2⟩
      · rintro ⟨full, hfull, h⟩
        simp only [expand, List.mem_flatMap, List.mem_map] at hfull
        obtain ⟨c, hc, tail, htail, rfl⟩ := hfull
        simp only [List.forall_mem_cons] at h
        obtain ⟨⟨s, hs, h1⟩, h2⟩ := h
        exact ⟨⟨s, hs, c, hc, h1⟩, tail, htail, h2⟩
  have a := key (rank (worst (needMet creds sent) alt))
  have b := key (rank (best (altMeets sent) (expand creds alt)))
  have := rank_le_two (worst (needMet creds sent) alt)
  have := rank_le_two (best (altMeets sent) (expand creds alt))
  omega

theorem fareSides_eq (held asked : Side) :
    fareSides held asked = fare held.alternatives asked.alternatives := by
  simp only [fareSides, fareWritten, fare, Side.alternatives, best_flatMap, needs_met_eq]

/-! ## `meets` is reflexive and transitive where it accepts -/

theorem credMeets_refl (c : Cred) : (credMeets true c c).1 = true := by
  cases c <;> simp [credMeets]

theorem meets_refl (n : Need) : meets n n = .accepted := by
  simp [meets, credMeets_refl]

theorem meets_accepted (a b : Need) :
    meets a b = .accepted ↔
      (∀ x ∈ b.scopes, x ∈ a.scopes) ∧
      (credMeets (a.scheme == b.scheme) a.cred b.cred).1 = true := by
  unfold meets
  by_cases h : b.scopes.all (a.scopes.contains ·)
  · have h' : ∀ x ∈ b.scopes, x ∈ a.scopes := by simpa using h
    simp only [h, ite_true]
    split
    · simp_all
    · split <;> simp_all
  · have h' : ¬ ∀ x ∈ b.scopes, x ∈ a.scopes := by simpa using h
    simp [h']

theorem credMeets_trans (a b c : Need)
    (hab : (credMeets (a.scheme == b.scheme) a.cred b.cred).1 = true)
    (hbc : (credMeets (b.scheme == c.scheme) b.cred c.cred).1 = true) :
    (credMeets (a.scheme == c.scheme) a.cred c.cred).1 = true := by
  obtain ⟨na, ca, sa⟩ := a
  obtain ⟨nb, cb, sb⟩ := b
  obtain ⟨nc, cc, sc⟩ := c
  cases ca <;> cases cb <;> simp [credMeets] at hab <;>
    cases cc <;> simp [credMeets] at hbc ⊢ <;> grind

theorem meets_trans (a b c : Need) (hab : meets a b = .accepted) (hbc : meets b c = .accepted) :
    meets a c = .accepted := by
  rw [meets_accepted] at *
  exact ⟨fun x hx => hab.1 x (hbc.1 x hx), credMeets_trans a b c hab.2 hbc.2⟩

/-! ## The comparison against the meaning -/

theorem altMeets_accepted (held asked : Alt) :
    altMeets held asked = .accepted ↔
      ∀ need ∈ asked, ∃ sent ∈ held, meets sent need = .accepted := by
  simp [altMeets, worst_accepted, best_accepted]

/-- `fare` accepts exactly when no caller is left behind. -/
theorem fare_accepted_iff (old new : List Alt) :
    fare old new = .accepted ↔ ∀ c, Satisfies c old → Satisfies c new := by
  simp only [fare, worst_accepted, best_accepted, altMeets_accepted]
  constructor
  · rintro h c ⟨alt, halt, hc⟩
    obtain ⟨to, hto, hmeets⟩ := h alt halt
    refine ⟨to, hto, fun need hneed => ?_⟩
    obtain ⟨between, hbetween, h1⟩ := hmeets need hneed
    obtain ⟨sent, hsent, h2⟩ := hc between hbetween
    exact ⟨sent, hsent, meets_trans _ _ _ h2 h1⟩
  · intro h alt halt
    exact h alt ⟨alt, halt, fun need hneed => ⟨need, hneed, meets_refl need⟩⟩

/-- A refused caller is a real one: some old alternative, sent in full, let its
caller in and no longer does. -/
theorem fare_refused_witness (old new : List Alt) (h : fare old new = .refused) :
    ∃ c ∈ old, Satisfies c old ∧ ¬ Satisfies c new := by
  have hnot : ¬ ∀ alt ∈ old, best (altMeets alt) new = .accepted := by
    intro hall
    have := (worst_accepted (fun alt => best (altMeets alt) new) old).mpr hall
    simp [fare] at h
    simp [this] at h
  simp only [Classical.not_forall] at hnot
  obtain ⟨alt, halt, hbest⟩ := hnot
  refine ⟨alt, halt, ⟨alt, halt, fun need hneed => ⟨need, hneed, meets_refl need⟩⟩, ?_⟩
  rintro ⟨to, hto, hmeets⟩
  exact hbest ((best_accepted _ _).mpr ⟨to, hto, (altMeets_accepted _ _).mpr hmeets⟩)

/-- A Non-breaking security change keeps every caller of the operation. -/
theorem path_nonBreaking_sound (old new : Side)
    (h : verdict .path old new = some .nonBreaking) :
    ∀ c, Satisfies c old.alternatives → Satisfies c new.alternatives := by
  rw [← fare_accepted_iff]
  unfold verdict report at h
  simp only [fareSides_eq] at h
  split at h
  · simp at h
  · simp only [Option.map_some, severityOn, Option.some.injEq] at h
    cases hf : fare old.alternatives new.alternatives <;> simp_all [securitySeverity]

/-- A Breaking security change turns a caller away. -/
theorem path_breaking_witness (old new : Side)
    (h : verdict .path old new = some .breaking) :
    ∃ c, Satisfies c old.alternatives ∧ ¬ Satisfies c new.alternatives := by
  have hf : fare old.alternatives new.alternatives = .refused := by
    unfold verdict report at h
    simp only [fareSides_eq] at h
    split at h
    · simp at h
    · simp only [Option.map_some, severityOn, Option.some.injEq] at h
      cases hf : fare old.alternatives new.alternatives <;> simp_all [securitySeverity]
  obtain ⟨c, _, hc⟩ := fare_refused_witness _ _ hf
  exact ⟨c, hc⟩

/-- Nothing is reported exactly when both requirements let the same callers in. -/
theorem unreported_iff (s : Surface) (old new : Side) :
    report s old new = none ↔
      ∀ c, Satisfies c old.alternatives ↔ Satisfies c new.alternatives := by
  have same : (∀ c, Satisfies c old.alternatives ↔ Satisfies c new.alternatives) ↔
      fare old.alternatives new.alternatives = .accepted ∧
        fare new.alternatives old.alternatives = .accepted := by
    rw [fare_accepted_iff, fare_accepted_iff]
    exact ⟨fun h => ⟨fun c => (h c).mp, fun c => (h c).mpr⟩, fun h c => ⟨h.1 c, h.2 c⟩⟩
  rw [same]
  unfold report
  simp only [fareSides_eq]
  split <;> simp_all

/-- A webhook's caller is the provider: a Non-breaking change keeps the old
check of the consumer satisfied by whatever the provider now sends. -/
theorem webhook_nonBreaking_sound (old new : Side)
    (h : verdict .webhook old new = some .nonBreaking) :
    ∀ c, Satisfies c new.alternatives → Satisfies c old.alternatives := by
  rw [← fare_accepted_iff]
  unfold verdict report at h
  simp only [fareSides_eq] at h
  split at h
  · simp at h
  · simp only [Option.map_some, severityOn, Option.some.injEq] at h
    cases hf : fare new.alternatives old.alternatives <;> simp_all [securitySeverity]
    split at h <;> simp at h

/-- The document's requirement never makes a webhook change Breaking. -/
theorem webhook_inherited_not_breaking (old new : Side)
    (hi : old.operation = none ∨ new.operation = none) :
    verdict .webhook old new ≠ some .breaking := by
  unfold verdict report
  split
  · simp
  · have : (old.operation.isNone || new.operation.isNone) = true := by
      rcases hi with h | h <;> simp [h]
    simp only [this, Option.map_some, severityOn]
    cases fareSides new old <;> simp [securitySeverity]

/-! ## Normalisation -/

/-- `less` asks for no more than `more`: `asks_less` of `normalized`, on
schemes one document defines. -/
def AsksLess (less more : Alt) : Prop :=
  ∀ n ∈ less, ∃ m ∈ more, m.scheme = n.scheme ∧ m.cred = n.cred ∧ ∀ x ∈ n.scopes, x ∈ m.scopes

theorem meets_more_held (n m need : Need) (hs : m.scheme = n.scheme) (hc : m.cred = n.cred)
    (hx : ∀ x ∈ n.scopes, x ∈ m.scopes) : rank (meets n need) ≤ rank (meets m need) := by
  unfold meets
  rw [hs, hc]
  by_cases h : need.scopes.all (n.scopes.contains ·)
  · have h' : need.scopes.all (m.scopes.contains ·) := by
      simp at h ⊢; exact fun x hxn => hx x (h x hxn)
    simp only [h, h', ite_true]
    exact Nat.le_refl _
  · rw [ite_eq_right h]; exact Nat.zero_le _

theorem meets_less_asked (sent n m : Need) (hs : m.scheme = n.scheme) (hc : m.cred = n.cred)
    (hx : ∀ x ∈ n.scopes, x ∈ m.scopes) : rank (meets sent m) ≤ rank (meets sent n) := by
  unfold meets
  rw [hs, hc]
  by_cases h : m.scopes.all (sent.scopes.contains ·)
  · have h' : n.scopes.all (sent.scopes.contains ·) := by
      simp at h ⊢; exact fun x hxn => h x (hx x hxn)
    simp only [h, h', ite_true]
    exact Nat.le_refl _
  · rw [ite_eq_right h]; exact Nat.zero_le _

theorem altMeets_more_held (less more asked : Alt) (h : AsksLess less more) :
    rank (altMeets less asked) ≤ rank (altMeets more asked) := by
  by_cases h0 : rank (altMeets less asked) = 0
  · omega
  · refine (le_worst _ asked _ (rank_le_two _)).mpr fun need hneed => ?_
    have h1 := (le_worst _ asked _ (rank_le_two (altMeets less asked))).mp (Nat.le_refl _) need hneed
    rw [le_best _ _ _ (by omega)] at h1 ⊢
    obtain ⟨n, hn, hle⟩ := h1
    obtain ⟨m, hm, hs, hc, hx⟩ := h n hn
    exact ⟨m, hm, Nat.le_trans hle (meets_more_held n m need hs hc hx)⟩

theorem altMeets_less_asked (sent less more : Alt) (h : AsksLess less more) :
    rank (altMeets sent more) ≤ rank (altMeets sent less) := by
  by_cases h0 : rank (altMeets sent more) = 0
  · omega
  · refine (le_worst _ less _ (rank_le_two _)).mpr fun n hn => ?_
    obtain ⟨m, hm, hs, hc, hx⟩ := h n hn
    have h1 := (le_worst _ more _ (rank_le_two (altMeets sent more))).mp (Nat.le_refl _) m hm
    rw [le_best _ _ _ (by omega)] at h1 ⊢
    obtain ⟨s, hs', hle⟩ := h1
    exact ⟨s, hs', Nat.le_trans hle (meets_less_asked s n m hs hc hx)⟩

/-- On the old side, an alternative that asks for more than another one can be
dropped. -/
theorem drop_absorbed_old (less more : Alt) (old new : List Alt) (hl : less ∈ old)
    (h : AsksLess less more) : fare (more :: old) new = fare old new := by
  apply rank_injective
  have key : ∀ t, t ≤ 2 → (t ≤ rank (fare (more :: old) new) ↔ t ≤ rank (fare old new)) := by
    intro t ht
    rw [fare, fare, le_worst _ _ _ ht, le_worst _ _ _ ht, List.forall_mem_cons]
    constructor
    · exact fun hh => hh.2
    · refine fun hh => ⟨?_, hh⟩
      have h1 := hh less hl
      by_cases h0 : t = 0
      · omega
      · rw [le_best _ _ _ (by omega)] at h1 ⊢
        obtain ⟨to, hto, hle⟩ := h1
        exact ⟨to, hto, Nat.le_trans hle (altMeets_more_held less more to h)⟩
  have a := (key _ (rank_le_two _)).mp (Nat.le_refl _)
  have b := (key _ (rank_le_two _)).mpr (Nat.le_refl _)
  omega

/-- On the new side likewise. -/
theorem drop_absorbed_new (less more : Alt) (old new : List Alt) (hl : less ∈ new)
    (h : AsksLess less more) : fare old (more :: new) = fare old new := by
  apply rank_injective
  have key : ∀ t, t ≤ 2 → (t ≤ rank (fare old (more :: new)) ↔ t ≤ rank (fare old new)) := by
    intro t ht
    rw [fare, fare, le_worst _ _ _ ht, le_worst _ _ _ ht]
    refine forall_congr' fun sent => forall_congr' fun _ => ?_
    by_cases h0 : t = 0
    · simp [h0]
    · rw [le_best _ _ _ (by omega), le_best _ _ _ (by omega)]
      simp only [List.mem_cons, exists_eq_or_imp]
      constructor
      · rintro (hm | hx)
        · exact ⟨less, hl, Nat.le_trans hm (altMeets_less_asked sent less more h)⟩
        · exact hx
      · exact Or.inr
  have a := (key _ (rank_le_two _)).mp (Nat.le_refl _)
  have b := (key _ (rank_le_two _)).mpr (Nat.le_refl _)
  omega

/-! ## OAuth 2.0 flows -/

/-- Writing a scheme out per credential keeps its meaning: each scheme of the
alternative has to be satisfied through any one of its credentials. -/
theorem satisfies_expand (creds : Nat → List Cred) (alt : List (Nat × List Nat)) (c : Caller) :
    Satisfies c (expand creds alt) ↔
      ∀ need ∈ alt, ∃ cred ∈ creds need.1, ∃ sent ∈ c,
        meets sent ⟨need.1, cred, need.2⟩ = .accepted := by
  induction alt with
  | nil => simp [expand, Satisfies]
  | cons head rest ih =>
    obtain ⟨name, scopes⟩ := head
    simp only [List.forall_mem_cons, ← ih]
    constructor
    · rintro ⟨alt, halt, hc⟩
      simp only [expand, List.mem_flatMap, List.mem_map] at halt
      obtain ⟨cred, hcred, tail, htail, rfl⟩ := halt
      simp only [List.forall_mem_cons] at hc
      exact ⟨⟨cred, hcred, hc.1⟩, ⟨tail, htail, hc.2⟩⟩
    · rintro ⟨⟨cred, hcred, h1⟩, ⟨tail, htail, h2⟩⟩
      refine ⟨⟨name, cred, scopes⟩ :: tail, ?_, ?_⟩
      · simp only [expand, List.mem_flatMap, List.mem_map]
        exact ⟨cred, hcred, tail, htail, rfl⟩
      · simp only [List.forall_mem_cons]
        exact ⟨h1, h2⟩

/-! ## Rows -/

/-- The rows of issue #280 and of the scheme definitions, one operation each:
none → a key; a key → a key or nothing; a scope added; a scope dropped; the
key in another place under the same name; the scheme renamed; a flow's URL
changed; a flow dropped. -/
theorem security_rows :
    let key : Side := ⟨[[.apiKey 0 0]], none, some [[(0, [])]]⟩
    let none' : Side := ⟨[[.apiKey 0 0]], none, none⟩
    let withScopes (scopes : List Nat) : Side := ⟨[[.oauth2 0 0 none]], none, some [[(0, scopes)]]⟩
    let flows (cs : List Cred) : Side := ⟨[cs], none, some [[(0, [])]]⟩
    verdict .path none' key = some .breaking ∧
    verdict .path key none' = some .nonBreaking ∧
    verdict .path key ⟨[[.apiKey 0 0]], none, some [[(0, [])], []]⟩ = some .nonBreaking ∧
    verdict .path (withScopes [0]) (withScopes [0, 1]) = some .breaking ∧
    verdict .path (withScopes [0, 1]) (withScopes [0]) = some .nonBreaking ∧
    verdict .path key ⟨[[.apiKey 1 0]], none, some [[(0, [])]]⟩ = some .breaking ∧
    verdict .path key ⟨[[], [.apiKey 0 0]], none, some [[(1, [])]]⟩ = none ∧
    verdict .path (flows [.oauth2 0 0 none]) (flows [.oauth2 0 1 none]) = some .review ∧
    verdict .path (flows [.oauth2 0 0 none, .oauth2 1 0 none]) (flows [.oauth2 0 0 none])
      = some .breaking ∧
    verdict .webhook none' ⟨[[.apiKey 0 0]], none, some []⟩ = none ∧
    verdict .webhook key ⟨[[.apiKey 0 0]], none, some []⟩ = some .breaking ∧
    verdict .webhook ⟨[[.apiKey 0 0]], none, some []⟩ key = some .nonBreaking := by
  decide

end Vimanam.Security
