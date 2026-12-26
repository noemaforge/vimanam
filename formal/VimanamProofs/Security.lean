/-
# Security requirements (#280)

Models `src/diff/security.rs`: how `diff` compares what two versions of an
operation require of their caller, and proves the verdicts of the security rows
(`Severity.securitySeverity`) against the meaning of a requirement.

A requirement is a list of alternatives, each a list of schemes with scopes. A
caller is what it sends (`Caller`): credentials, each for one scheme. `Satisfies`
says when a requirement lets it in, without reference to how the comparison
works.

A scheme's name is its identity, so a credential for one scheme is no use for
another one with the same definition. The meaning of the two documents is
therefore stated in the names of the old one: `origin` maps a new name to the
old name of the same scheme, which is the name itself unless the scheme was
renamed. `origin_justified` says when that is, and nothing else makes two names
one.

* `other_name_refused`: a name that either document declares beside the other one
  is another scheme, whatever its definition.
* `origin_justified`: a rename pairs one name that only the old document declares
  with one that only the new one does, both completely defined and the same, and
  no third name fits.
* `fareSides_accepted_iff`, `fareSides_back_accepted_iff`: the comparison answers
  `accepted` exactly when every caller that satisfies the one requirement
  satisfies the other.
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

* Names, scopes, URLs, header names and bearer formats are natural numbers. That
  a header name or an HTTP scheme is case-insensitive, and that Swagger 2 spells
  `http` basic and the flows differently, is not modelled (Rust unit tests cover
  it).
* The URLs a flow needs are one number, `none` when one is missing: they are
  compared alike.
* An unknown definition is a number, or `none` for an undeclared scheme.

## Boundary

Not modelled: reading the schemes from a document (`$ref`,
`securityDefinitions`), the limit on what is compared (past it a change is
reported as `refused` both ways, unless one side asks for nothing), and the
details a change reports. The oracle replays `verdict` through the Rust on whole
documents.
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

/-- `Credential`: what satisfies a scheme. `http` has the scheme's
`bearerFormat` as well, which only tells renames apart. -/
inductive Cred
  | apiKey (location name : Nat)
  | http (scheme format : Nat)
  | mutualTls
  | openId (url : Nat)
  | oauth2 (flow : Nat) (url refresh : Option Nat)
  | unknown (definition : Option Nat)
  deriving DecidableEq, Repr

/-- `Scheme::is_complete`, for one credential. -/
def Cred.complete : Cred → Bool
  | .unknown _ => false
  | .oauth2 _ url _ => url.isSome
  | _ => true

/-- One scheme of an alternative, by one of its credentials (`Need`). -/
structure Need where
  scheme : Nat
  cred : Cred
  scopes : List Nat
  deriving DecidableEq, Repr

/-- `Credential::meets`: whether sending `held` for a scheme is sending what
`asked` calls for, when the two are one scheme. -/
def credMeets : Cred → Cred → Acceptance
  | .openId u, .openId v => if u = v then .accepted else .unclear
  | .oauth2 f u r, .oauth2 g v s =>
    if f = g then if u = v ∧ (r = s ∨ r = none) then .accepted else .unclear else .refused
  | .unknown d, .unknown e => if d = e then .accepted else .unclear
  | .unknown _, _ => .unclear
  | _, .unknown _ => .unclear
  | .http s _, .http t _ => if s = t then .accepted else .refused
  | a, b => if a = b then .accepted else .refused

/-- `Need::met_by` for one credential. `same` is `Name::is`: whether two names,
the first one of the callers' document, are one scheme. -/
def meets (same : Nat → Nat → Acceptance) (held asked : Need) : Acceptance :=
  if asked.scopes.all (held.scopes.contains ·) then
    lower (same held.scheme asked.scheme) (credMeets held.cred asked.cred)
  else .refused

abbrev Alt := List Need

/-- What a caller sends. -/
abbrev Caller := List Need

/-- How a caller that sends `held` fares with an alternative, credential by
credential. -/
def altMeets (same : Nat → Nat → Acceptance) (held asked : Alt) : Acceptance :=
  worst (fun need => best (fun sent => meets same sent need) held) asked

/-- The worst off caller of `held`, by the alternative of `asked` that suits it
best. This is the specification of `fareWritten`, which is the Rust. -/
def fare (same : Nat → Nat → Acceptance) (held asked : List Alt) : Acceptance :=
  worst (fun sent => best (altMeets same sent) asked) held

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

/-- The document declares the scheme. -/
def declared (schemes : List (List Cred)) (name : Nat) : Bool :=
  match schemes[name]? with
  | some (_ :: _) => true
  | _ => false

/-- The names that only `here` declares, with this definition: one entry of
`candidates` in `renames`. -/
def candidates (here there : List (List Cred)) (definition : List Cred) : List Nat :=
  (List.range here.length).filter fun n =>
    declared here n && !declared there n && credentials here n == definition

/-- `Name::is`, with `renames`: whether the scheme that `here` calls `m` is the
one that `there` calls `n`. -/
def sameScheme (here there : List (List Cred)) (m n : Nat) : Acceptance :=
  if m = n then .accepted
  else if (credentials here m).all Cred.complete ∧
      m ∈ candidates here there (credentials here m) ∧
      n ∈ candidates there here (credentials here m) then
    if (candidates here there (credentials here m)).length = 1 ∧
        (candidates there here (credentials here m)).length = 1 then .accepted
    else .unclear
  else .refused

/-- One alternative written out per credential of each scheme. -/
def expand (creds : Nat → List Cred) : List (Nat × List Nat) → List Alt
  | [] => [[]]
  | (name, scopes) :: rest =>
    (creds name).flatMap fun c => (expand creds rest).map fun alt => ⟨name, c, scopes⟩ :: alt

/-- `Need::met_by`, over everything the caller sends: a scheme is met through any
one of its credentials. -/
def needMet (same : Nat → Nat → Acceptance) (creds : Nat → List Cred) (sent : Caller) (need : Nat × List Nat) : Acceptance :=
  best (fun s => best (fun c => meets same s ⟨need.1, c, need.2⟩) (creds need.1)) sent

/-- The Rust's `fare`: only the callers are written out per credential, so that
the work does not grow with the square of the combinations. -/
def fareWritten (same : Nat → Nat → Acceptance) (creds : Nat → List Cred)
    (callers : List Caller) (asked : Req) : Acceptance :=
  worst (fun sent => best (fun alt => worst (needMet same creds sent) alt) asked) callers

/-- The effective requirement: the operation's, else the document's; without
one a caller may send nothing. -/
def Side.effective (s : Side) : Req :=
  match s.operation.getD (s.document.getD []) with
  | [] => [[]]
  | r => r

/-- How the callers of `held` fare with the requirement of `asked`. -/
def fareSides (held asked : Side) : Acceptance :=
  fareWritten (sameScheme held.schemes asked.schemes) (credentials asked.schemes)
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

/-- Sending `sent` is sending what `need` calls for: it is for the same scheme,
the scheme takes that credential, and it has every scope. -/
def Covers (sent need : Need) : Prop :=
  sent.scheme = need.scheme ∧ credMeets sent.cred need.cred = .accepted ∧
    ∀ x ∈ need.scopes, x ∈ sent.scopes

/-- The requirement lets the caller in: for some alternative, everything it
asks for is among what the caller sends. -/
def Satisfies (c : Caller) (r : List Alt) : Prop :=
  ∃ alt ∈ r, ∀ need ∈ alt, ∃ sent ∈ c, Covers sent need

/-- The old name of the scheme that the new document calls `n`: another name if
the scheme was renamed, else `n`. -/
def origin (old new : List (List Cred)) (n : Nat) : Nat :=
  ((List.range old.length).find? fun m => m != n && sameScheme old new m n == .accepted).getD n

/-- The requirement with its schemes called what `name` calls them. -/
def Side.meaning (s : Side) (name : Nat → Nat) : List Alt :=
  s.alternatives.map (·.map fun need => { need with scheme := name need.scheme })

/-- The old requirement lets the caller in. -/
def LetsInOld (old : Side) (c : Caller) : Prop := Satisfies c (old.meaning id)

/-- The new requirement lets in the caller, whose credentials go by the names of
the old document. -/
def LetsInNew (old new : Side) (c : Caller) : Prop :=
  Satisfies c (new.meaning (origin old.schemes new.schemes))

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
theorem needs_met_eq (same : Nat → Nat → Acceptance) (creds : Nat → List Cred) (sent : Caller) (alt : List (Nat × List Nat)) :
    worst (needMet same creds sent) alt = best (altMeets same sent) (expand creds alt) := by
  apply rank_injective
  have key : ∀ t, 0 < t → t ≤ 2 → (t ≤ rank (worst (needMet same creds sent) alt) ↔
      t ≤ rank (best (altMeets same sent) (expand creds alt))) := by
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
  have a := key (rank (worst (needMet same creds sent) alt))
  have b := key (rank (best (altMeets same sent) (expand creds alt)))
  have := rank_le_two (worst (needMet same creds sent) alt)
  have := rank_le_two (best (altMeets same sent) (expand creds alt))
  omega

theorem fareSides_eq (held asked : Side) :
    fareSides held asked =
      fare (sameScheme held.schemes asked.schemes) held.alternatives asked.alternatives := by
  simp only [fareSides, fareWritten, fare, Side.alternatives, best_flatMap, needs_met_eq]

/-! ## `Covers` is reflexive and transitive -/

theorem lower_accepted (a b : Acceptance) :
    lower a b = .accepted ↔ a = .accepted ∧ b = .accepted := by
  cases a <;> cases b <;> decide

theorem credMeets_refl (c : Cred) : credMeets c c = .accepted := by
  cases c <;> simp [credMeets]

theorem credMeets_trans (a b c : Cred) (hab : credMeets a b = .accepted)
    (hbc : credMeets b c = .accepted) : credMeets a c = .accepted := by
  cases a <;> cases b <;> simp [credMeets] at hab <;>
    cases c <;> simp [credMeets] at hbc ⊢ <;> grind

theorem covers_refl (n : Need) : Covers n n :=
  ⟨rfl, credMeets_refl _, fun _ hx => hx⟩

theorem covers_trans (a b c : Need) (hab : Covers a b) (hbc : Covers b c) : Covers a c :=
  ⟨hab.1.trans hbc.1, credMeets_trans _ _ _ hab.2.1 hbc.2.1,
    fun x hx => hab.2.2 x (hbc.2.2 x hx)⟩

theorem meets_accepted (same : Nat → Nat → Acceptance) (a b : Need) :
    meets same a b = .accepted ↔
      same a.scheme b.scheme = .accepted ∧ credMeets a.cred b.cred = .accepted ∧
        ∀ x ∈ b.scopes, x ∈ a.scopes := by
  unfold meets
  by_cases h : b.scopes.all (a.scopes.contains ·)
  · have h' : ∀ x ∈ b.scopes, x ∈ a.scopes := by simpa using h
    simp only [h, ite_true, lower_accepted]
    exact ⟨fun ⟨x, y⟩ => ⟨x, y, h'⟩, fun ⟨x, y, _⟩ => ⟨x, y⟩⟩
  · have h' : ¬ ∀ x ∈ b.scopes, x ∈ a.scopes := by simpa using h
    simp [h']

theorem altMeets_accepted (same : Nat → Nat → Acceptance) (held asked : Alt) :
    altMeets same held asked = .accepted ↔
      ∀ need ∈ asked, ∃ sent ∈ held, meets same sent need = .accepted := by
  simp [altMeets, worst_accepted, best_accepted]

/-! ## Renames -/

theorem mem_candidates (here there : List (List Cred)) (definition : List Cred) (n : Nat) :
    n ∈ candidates here there definition ↔
      n < here.length ∧ declared here n = true ∧ declared there n = false ∧
        credentials here n = definition := by
  simp [candidates, and_assoc]

/-- What `sameScheme` says of two different names. -/
theorem sameScheme_other (here there : List (List Cred)) (m n : Nat) (hne : m ≠ n)
    (h : sameScheme here there m n ≠ .refused) :
    (credentials here m).all Cred.complete = true ∧
      m ∈ candidates here there (credentials here m) ∧
      n ∈ candidates there here (credentials here m) := by
  unfold sameScheme at h
  simp only [hne, ite_false] at h
  split at h
  · assumption
  · exact absurd rfl h

/-- It does not matter which document is read first. -/
theorem sameScheme_comm (here there : List (List Cred)) (m n : Nat) :
    sameScheme here there m n = sameScheme there here n m := by
  by_cases hne : m = n
  · simp [sameScheme, hne]
  · have hne' : ¬ n = m := fun h => hne h.symm
    by_cases h : n ∈ candidates there here (credentials here m)
    · have hc : credentials there n = credentials here m := ((mem_candidates _ _ _ _).mp h).2.2.2
      simp only [sameScheme, hne, hne', ite_false, hc]
      simp only [and_comm (a := m ∈ _), and_comm (a := (candidates here there _).length = 1)]
    · have h' : ¬ m ∈ candidates here there (credentials there n) ∨
          ¬ n ∈ candidates there here (credentials there n) := by
        by_cases h1 : m ∈ candidates here there (credentials there n)
        · refine Or.inr fun h2 => h ?_
          rwa [((mem_candidates _ _ _ _).mp h1).2.2.2]
        · exact Or.inl h1
      simp only [sameScheme, hne, hne', ite_false]
      rw [ite_eq_right (fun hh => h hh.2.2), ite_eq_right (fun hh => ?_)]
      rcases h' with h' | h'
      · exact h' hh.2.2
      · exact h' hh.2.1

/-- A name that either document declares beside the other one is another scheme:
a client of `user` is no client of `admin`, though both are bearer tokens. -/
theorem other_name_refused (old new : List (List Cred)) (m n : Nat) (hne : m ≠ n)
    (h : declared new m = true ∨ declared old n = true) : sameScheme old new m n = .refused := by
  apply Classical.byContradiction
  intro hr
  obtain ⟨_, hm, hn⟩ := sameScheme_other old new m n hne hr
  have hm := ((mem_candidates _ _ _ _).mp hm).2.2.1
  have hn := ((mem_candidates _ _ _ _).mp hn).2.2.1
  rcases h with h | h <;> simp_all

theorem eq_of_length_one {l : List Nat} (h : l.length = 1) {a b : Nat} (ha : a ∈ l) (hb : b ∈ l) :
    a = b := by
  obtain ⟨x, rfl⟩ := List.length_eq_one_iff.mp h
  simp_all

/-- Two different names are one scheme for certain only through a rename. -/
theorem sameScheme_renamed (old new : List (List Cred)) (m n : Nat) (hne : m ≠ n)
    (h : sameScheme old new m n = .accepted) :
    (credentials old m).all Cred.complete = true ∧
      m ∈ candidates old new (credentials old m) ∧
      n ∈ candidates new old (credentials old m) ∧
      (candidates old new (credentials old m)).length = 1 ∧
      (candidates new old (credentials old m)).length = 1 := by
  have hs := sameScheme_other old new m n hne (by simp [h])
  unfold sameScheme at h
  simp only [hne, ite_false, hs, and_self, ite_true] at h
  split at h
  · rename_i h1; exact ⟨hs.1, hs.2.1, hs.2.2, h1.1, h1.2⟩
  · simp at h

theorem origin_cases (old new : List (List Cred)) (n : Nat) :
    origin old new n = n ∨
      (origin old new n ≠ n ∧ sameScheme old new (origin old new n) n = .accepted) := by
  unfold origin
  cases h : (List.range old.length).find? fun m => m != n && sameScheme old new m n == .accepted with
  | none => simp
  | some m =>
    have := List.find?_some h
    simp at this
    exact Or.inr ⟨by simpa using this.1, by simpa using this.2⟩

/-- When a new name stands for another old one: only the old document declares
the one and only the new one the other, their definitions are complete and the
same, and no third name on either side fits. -/
theorem origin_justified (old new : List (List Cred)) (n : Nat) (h : origin old new n ≠ n) :
    declared old (origin old new n) = true ∧ declared new (origin old new n) = false ∧
      declared new n = true ∧ declared old n = false ∧
      credentials new n = credentials old (origin old new n) ∧
      (credentials new n).all Cred.complete = true ∧
      (∀ m ∈ candidates old new (credentials new n), m = origin old new n) ∧
      (∀ k ∈ candidates new old (credentials new n), k = n) := by
  have hs := ((origin_cases old new n).resolve_left h).2
  obtain ⟨hc, hm, hn, hl, hr⟩ := sameScheme_renamed old new _ n h hs
  have hm' := (mem_candidates _ _ _ _).mp hm
  have hn' := (mem_candidates _ _ _ _).mp hn
  refine ⟨hm'.2.1, hm'.2.2.1, hn'.2.1, hn'.2.2.1, hn'.2.2.2, ?_, ?_, ?_⟩
  · rw [hn'.2.2.2]; exact hc
  · rw [hn'.2.2.2]; exact fun m hmm => eq_of_length_one hl hmm hm
  · rw [hn'.2.2.2]; exact fun k hk => eq_of_length_one hr hk hn

theorem undeclared_credentials (schemes : List (List Cred)) (n : Nat)
    (h : declared schemes n = false) : credentials schemes n = [.unknown none] := by
  unfold declared at h
  unfold credentials
  split <;> simp_all

/-- For credentials that match, two names are one scheme exactly when they have
one origin. -/
theorem sameScheme_iff_origin (old new : List (List Cred)) (m n : Nat) (c d : Cred)
    (hc : c ∈ credentials old m) (hd : d ∈ credentials new n)
    (h : credMeets c d = .accepted ∨ credMeets d c = .accepted) :
    sameScheme old new m n = .accepted ↔ m = origin old new n := by
  by_cases hmn : m = n
  · subst hmn
    simp only [sameScheme, ite_true, true_iff]
    apply Classical.byContradiction
    intro ho
    have ho : origin old new m ≠ m := fun h => ho h.symm
    obtain ⟨_, _, _, hold, _, hcomplete, _⟩ := origin_justified old new m ho
    rw [undeclared_credentials old m hold] at hc
    have hd := List.all_eq_true.mp hcomplete d hd
    simp at hc
    subst hc
    cases d <;> simp_all [credMeets, Cred.complete]
  · constructor
    · intro hs
      obtain ⟨_, hm, hn, hl, _⟩ := sameScheme_renamed old new m n hmn hs
      have hn' := ((mem_candidates _ _ _ _).mp hn).2.2.2
      have hlt := ((mem_candidates _ _ _ _).mp hm).1
      have ho : origin old new n ≠ n := by
        unfold origin
        cases hf : (List.range old.length).find? fun m =>
            m != n && sameScheme old new m n == .accepted with
        | none =>
          have := List.find?_eq_none.mp hf m (by simpa using hlt)
          simp [hmn, hs] at this
        | some k =>
          have := List.find?_some hf
          simp at this
          simpa using this.1
      have hu := (origin_justified old new n ho).2.2.2.2.2.2.1 m
      rw [hn'] at hu
      exact hu hm
    · intro ho
      rcases origin_cases old new n with h1 | h1
      · exact absurd (ho.trans h1) hmn
      · rw [ho]; exact h1.2

/-! ## The comparison against the meaning -/

theorem expand_cred (creds : Nat → List Cred) (alt : List (Nat × List Nat)) (out : Alt)
    (h : out ∈ expand creds alt) : ∀ need ∈ out, need.cred ∈ creds need.scheme := by
  induction alt generalizing out with
  | nil => simp [expand] at h; simp [h]
  | cons head rest ih =>
    simp only [expand, List.mem_flatMap, List.mem_map] at h
    obtain ⟨c, hc, tail, htail, rfl⟩ := h
    simp only [List.forall_mem_cons]
    exact ⟨hc, ih tail htail⟩

theorem alternatives_cred (s : Side) (alt : Alt) (h : alt ∈ s.alternatives) :
    ∀ need ∈ alt, need.cred ∈ credentials s.schemes need.scheme := by
  simp only [Side.alternatives, List.mem_flatMap] at h
  obtain ⟨written, _, h⟩ := h
  exact expand_cred _ _ _ h

/-- `fare` accepts exactly when no caller is left behind, if `f` and `g` give the
two sides common names. -/
theorem fare_accepted_iff (same : Nat → Nat → Acceptance) (held asked : List Alt)
    (f g : Need → Need)
    (common : ∀ alt ∈ held, ∀ a ∈ alt, ∀ alt' ∈ asked, ∀ b ∈ alt',
      (meets same a b = .accepted ↔ Covers (f a) (g b))) :
    fare same held asked = .accepted ↔
      ∀ c, Satisfies c (held.map (·.map f)) → Satisfies c (asked.map (·.map g)) := by
  simp only [fare, worst_accepted, best_accepted, altMeets_accepted, Satisfies, List.mem_map]
  constructor
  · rintro h c ⟨_, ⟨alt, halt, rfl⟩, hc⟩
    obtain ⟨to, hto, hmeets⟩ := h alt halt
    refine ⟨_, ⟨to, hto, rfl⟩, ?_⟩
    simp only [List.mem_map, forall_exists_index, and_imp, forall_apply_eq_imp_iff₂] at hc ⊢
    intro need hneed
    obtain ⟨between, hbetween, h1⟩ := hmeets need hneed
    obtain ⟨sent, hsent, h2⟩ := hc between hbetween
    exact ⟨sent, hsent, covers_trans _ _ _ h2
      ((common alt halt between hbetween to hto need hneed).mp h1)⟩
  · intro h alt halt
    obtain ⟨_, ⟨to, hto, rfl⟩, hmeets⟩ := h (alt.map f) ⟨_, ⟨alt, halt, rfl⟩,
      fun need hneed => ⟨need, hneed, covers_refl need⟩⟩
    refine ⟨to, hto, fun need hneed => ?_⟩
    obtain ⟨sent, hsent, hcov⟩ := hmeets (g need) (List.mem_map_of_mem hneed)
    obtain ⟨a, ha, rfl⟩ := List.mem_map.mp hsent
    exact ⟨a, ha, (common alt halt a ha to hto need hneed).mpr hcov⟩

/-- Forward: `accepted` exactly when the new requirement lets every caller of the
old one in. -/
theorem fareSides_accepted_iff (old new : Side) :
    fareSides old new = .accepted ↔ ∀ c, LetsInOld old c → LetsInNew old new c := by
  rw [fareSides_eq]
  refine fare_accepted_iff _ _ _ _ _ fun alt halt a ha alt' halt' b hb => ?_
  have hac := alternatives_cred old alt halt a ha
  have hbc := alternatives_cred new alt' halt' b hb
  simp only [meets_accepted, Covers, id]
  constructor
  · rintro ⟨h1, h2, h3⟩
    exact ⟨(sameScheme_iff_origin _ _ _ _ _ _ hac hbc (Or.inl h2)).mp h1, h2, h3⟩
  · rintro ⟨h1, h2, h3⟩
    exact ⟨(sameScheme_iff_origin _ _ _ _ _ _ hac hbc (Or.inl h2)).mpr h1, h2, h3⟩

/-- Backward: the same for the callers of the new requirement. -/
theorem fareSides_back_accepted_iff (old new : Side) :
    fareSides new old = .accepted ↔ ∀ c, LetsInNew old new c → LetsInOld old c := by
  rw [fareSides_eq]
  refine fare_accepted_iff _ _ _ _ _ fun alt halt b hb alt' halt' a ha => ?_
  have hbc := alternatives_cred new alt halt b hb
  have hac := alternatives_cred old alt' halt' a ha
  simp only [meets_accepted, Covers, id]
  rw [sameScheme_comm]
  constructor
  · rintro ⟨h1, h2, h3⟩
    exact ⟨((sameScheme_iff_origin _ _ _ _ _ _ hac hbc (Or.inr h2)).mp h1).symm, h2, h3⟩
  · rintro ⟨h1, h2, h3⟩
    exact ⟨(sameScheme_iff_origin _ _ _ _ _ _ hac hbc (Or.inr h2)).mpr h1.symm, h2, h3⟩

/-! ## The verdicts -/

/-- A Non-breaking security change keeps every caller of the operation. -/
theorem path_nonBreaking_sound (old new : Side)
    (h : verdict .path old new = some .nonBreaking) :
    ∀ c, LetsInOld old c → LetsInNew old new c := by
  rw [← fareSides_accepted_iff]
  unfold verdict report at h
  split at h
  · simp at h
  · simp only [Option.map_some, severityOn, Option.some.injEq] at h
    cases hf : fareSides old new <;> simp_all [securitySeverity]

/-- A Breaking security change turns a caller away. -/
theorem path_breaking_witness (old new : Side)
    (h : verdict .path old new = some .breaking) :
    ∃ c, LetsInOld old c ∧ ¬ LetsInNew old new c := by
  have hf : ¬ fareSides old new = .accepted := by
    unfold verdict report at h
    split at h
    · simp at h
    · simp only [Option.map_some, severityOn, Option.some.injEq] at h
      cases hf : fareSides old new <;> simp_all [securitySeverity]
  rw [fareSides_accepted_iff] at hf
  simpa only [Classical.not_forall, Classical.not_imp, exists_prop] using hf

/-- Nothing is reported exactly when both requirements let the same callers in. -/
theorem unreported_iff (s : Surface) (old new : Side) :
    report s old new = none ↔ ∀ c, LetsInOld old c ↔ LetsInNew old new c := by
  have same : (∀ c, LetsInOld old c ↔ LetsInNew old new c) ↔
      fareSides old new = .accepted ∧ fareSides new old = .accepted := by
    rw [fareSides_accepted_iff, fareSides_back_accepted_iff]
    exact ⟨fun h => ⟨fun c => (h c).mp, fun c => (h c).mpr⟩, fun h c => ⟨h.1 c, h.2 c⟩⟩
  rw [same]
  unfold report
  split <;> simp_all

/-- A webhook's caller is the provider: a Non-breaking change keeps the old
check of the consumer satisfied by whatever the provider now sends. -/
theorem webhook_nonBreaking_sound (old new : Side)
    (h : verdict .webhook old new = some .nonBreaking) :
    ∀ c, LetsInNew old new c → LetsInOld old c := by
  rw [← fareSides_back_accepted_iff]
  unfold verdict report at h
  split at h
  · simp at h
  · simp only [Option.map_some, severityOn, Option.some.injEq] at h
    cases hf : fareSides new old <;> simp_all [securitySeverity]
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

theorem meets_more_held (same : Nat → Nat → Acceptance) (n m need : Need) (hs : m.scheme = n.scheme) (hc : m.cred = n.cred)
    (hx : ∀ x ∈ n.scopes, x ∈ m.scopes) : rank (meets same n need) ≤ rank (meets same m need) := by
  unfold meets
  rw [hs, hc]
  by_cases h : need.scopes.all (n.scopes.contains ·)
  · have h' : need.scopes.all (m.scopes.contains ·) := by
      simp at h ⊢; exact fun x hxn => hx x (h x hxn)
    simp only [h, h', ite_true]
    exact Nat.le_refl _
  · rw [ite_eq_right h]; exact Nat.zero_le _

theorem meets_less_asked (same : Nat → Nat → Acceptance) (sent n m : Need) (hs : m.scheme = n.scheme) (hc : m.cred = n.cred)
    (hx : ∀ x ∈ n.scopes, x ∈ m.scopes) : rank (meets same sent m) ≤ rank (meets same sent n) := by
  unfold meets
  rw [hs, hc]
  by_cases h : m.scopes.all (sent.scopes.contains ·)
  · have h' : n.scopes.all (sent.scopes.contains ·) := by
      simp at h ⊢; exact fun x hxn => h x (hx x hxn)
    simp only [h, h', ite_true]
    exact Nat.le_refl _
  · rw [ite_eq_right h]; exact Nat.zero_le _

theorem altMeets_more_held (same : Nat → Nat → Acceptance) (less more asked : Alt) (h : AsksLess less more) :
    rank (altMeets same less asked) ≤ rank (altMeets same more asked) := by
  by_cases h0 : rank (altMeets same less asked) = 0
  · omega
  · refine (le_worst _ asked _ (rank_le_two _)).mpr fun need hneed => ?_
    have h1 := (le_worst _ asked _ (rank_le_two (altMeets same less asked))).mp (Nat.le_refl _) need hneed
    rw [le_best _ _ _ (by omega)] at h1 ⊢
    obtain ⟨n, hn, hle⟩ := h1
    obtain ⟨m, hm, hs, hc, hx⟩ := h n hn
    exact ⟨m, hm, Nat.le_trans hle (meets_more_held same n m need hs hc hx)⟩

theorem altMeets_less_asked (same : Nat → Nat → Acceptance) (sent less more : Alt) (h : AsksLess less more) :
    rank (altMeets same sent more) ≤ rank (altMeets same sent less) := by
  by_cases h0 : rank (altMeets same sent more) = 0
  · omega
  · refine (le_worst _ less _ (rank_le_two _)).mpr fun n hn => ?_
    obtain ⟨m, hm, hs, hc, hx⟩ := h n hn
    have h1 := (le_worst _ more _ (rank_le_two (altMeets same sent more))).mp (Nat.le_refl _) m hm
    rw [le_best _ _ _ (by omega)] at h1 ⊢
    obtain ⟨s, hs', hle⟩ := h1
    exact ⟨s, hs', Nat.le_trans hle (meets_less_asked same s n m hs hc hx)⟩

/-- On the old side, an alternative that asks for more than another one can be
dropped. -/
theorem drop_absorbed_old (same : Nat → Nat → Acceptance) (less more : Alt) (old new : List Alt) (hl : less ∈ old)
    (h : AsksLess less more) : fare same (more :: old) new = fare same old new := by
  apply rank_injective
  have key : ∀ t, t ≤ 2 → (t ≤ rank (fare same (more :: old) new) ↔ t ≤ rank (fare same old new)) := by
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
        exact ⟨to, hto, Nat.le_trans hle (altMeets_more_held same less more to h)⟩
  have a := (key _ (rank_le_two _)).mp (Nat.le_refl _)
  have b := (key _ (rank_le_two _)).mpr (Nat.le_refl _)
  omega

/-- On the new side likewise. -/
theorem drop_absorbed_new (same : Nat → Nat → Acceptance) (less more : Alt) (old new : List Alt) (hl : less ∈ new)
    (h : AsksLess less more) : fare same old (more :: new) = fare same old new := by
  apply rank_injective
  have key : ∀ t, t ≤ 2 → (t ≤ rank (fare same old (more :: new)) ↔ t ≤ rank (fare same old new)) := by
    intro t ht
    rw [fare, fare, le_worst _ _ _ ht, le_worst _ _ _ ht]
    refine forall_congr' fun sent => forall_congr' fun _ => ?_
    by_cases h0 : t = 0
    · simp [h0]
    · rw [le_best _ _ _ (by omega), le_best _ _ _ (by omega)]
      simp only [List.mem_cons, exists_eq_or_imp]
      constructor
      · rintro (hm | hx)
        · exact ⟨less, hl, Nat.le_trans hm (altMeets_less_asked same sent less more h)⟩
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
        Covers sent ⟨need.1, cred, need.2⟩ := by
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
    let withScopes (scopes : List Nat) : Side :=
      ⟨[[.oauth2 0 (some 0) none]], none, some [[(0, scopes)]]⟩
    let flows (cs : List Cred) : Side := ⟨[cs], none, some [[(0, [])]]⟩
    verdict .path none' key = some .breaking ∧
    verdict .path key none' = some .nonBreaking ∧
    verdict .path key ⟨[[.apiKey 0 0]], none, some [[(0, [])], []]⟩ = some .nonBreaking ∧
    verdict .path (withScopes [0]) (withScopes [0, 1]) = some .breaking ∧
    verdict .path (withScopes [0, 1]) (withScopes [0]) = some .nonBreaking ∧
    verdict .path key ⟨[[.apiKey 1 0]], none, some [[(0, [])]]⟩ = some .breaking ∧
    verdict .path key ⟨[[], [.apiKey 0 0]], none, some [[(1, [])]]⟩ = none ∧
    verdict .path (flows [.oauth2 0 (some 0) none]) (flows [.oauth2 0 (some 1) none])
      = some .review ∧
    verdict .path (flows [.oauth2 0 (some 0) none, .oauth2 1 (some 0) none])
      (flows [.oauth2 0 (some 0) none]) = some .breaking ∧
    verdict .webhook none' ⟨[[.apiKey 0 0]], none, some []⟩ = none ∧
    verdict .webhook key ⟨[[.apiKey 0 0]], none, some []⟩ = some .breaking ∧
    verdict .webhook ⟨[[.apiKey 0 0]], none, some []⟩ key = some .nonBreaking := by
  decide

/-- One definition under several names: the operation asks for another one; for
one more; for one fewer; the first name goes and the second one was there
before; the name goes and a new one comes; two go and one comes; one goes and
two come; the name and the `bearerFormat` change; the name and the URL change;
a name with an incomplete definition changes. -/
theorem name_rows :
    let bearer : List Cred := [.http 1 0]
    let two (r : Req) : Side := ⟨[bearer, bearer], none, some r⟩
    let only (names : List Nat) (r : Req) : Side :=
      ⟨(List.range 4).map fun n => if n ∈ names then bearer else [], none, some r⟩
    let one (n : Nat) (cs : List Cred) : Side :=
      ⟨(List.range 2).map fun m => if m = n then cs else [], none, some [[(n, [])]]⟩
    verdict .path (two [[(0, [])]]) (two [[(1, [])]]) = some .breaking ∧
    verdict .path (two [[(0, [])]]) (two [[(0, []), (1, [])]]) = some .breaking ∧
    verdict .path (two [[(0, [])], [(1, [])]]) (two [[(1, [])]]) = some .breaking ∧
    verdict .path (only [0, 1] [[(0, [])]]) (only [1] [[(1, [])]]) = some .breaking ∧
    verdict .path (only [0] [[(0, [])]]) (only [1] [[(1, [])]]) = none ∧
    verdict .path (only [0, 1] [[(0, [])]]) (only [2] [[(2, [])]]) = some .review ∧
    verdict .path (only [0] [[(0, [])]]) (only [1, 2] [[(1, [])]]) = some .review ∧
    verdict .path (only [0] [[(0, [])]]) (only [1, 2] []) = some .nonBreaking ∧
    verdict .path (one 0 [.http 1 0]) (one 1 [.http 1 1]) = some .breaking ∧
    verdict .path (one 0 [.openId 0]) (one 1 [.openId 1]) = some .breaking ∧
    verdict .path (one 0 [.oauth2 0 none none]) (one 1 [.oauth2 0 none none])
      = some .breaking := by
  decide

end Vimanam.Security
