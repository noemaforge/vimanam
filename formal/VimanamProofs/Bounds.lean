/-
# Bounds compared by what they accept (#284)

`minimum`, `maximum`, their exclusive forms, the length and count limits,
`uniqueItems`, `multipleOf` and `pattern` (`src/diff/bounds.rs`). Each refuses
some instances of one type, so a schema that writes a tighter one refuses more.
The keywords fall into **ends**, each a set of values one or two keywords
describe: `minimum` and `exclusiveMinimum` are the lower end of a number. An end
is compared as a whole, since OpenAPI 3.0's `minimum: 5, exclusiveMinimum: true`
and 3.1's `exclusiveMinimum: 5` are one bound.

What is reported stays a change of a keyword. The verdict of such a record comes
from the keyword's own two values (`ownMove`), so the record says itself why it
is Breaking. `report` keeps the records whose own move is that of the whole end.
Where none says it, the ones that cannot say anything by themselves
(`exclusiveMinimum` from `true` to `6`) carry the direction as a finding, which
is in the record and its ID.

## What is proved

* `threshold_spec`, `atInteger_spec`, `clamp_spec`: the number an end is reduced
  to accepts exactly the instances that its keywords accept.
* `relate_same_iff`, `relate_tightened_iff`, `relate_loosened_iff`: comparing two
  such numbers says exactly whether instances were lost or gained.
* `numeric_report_says_whole`: an end that was tightened reports at least one
  record, and every record says so; the same for one that was loosened. So a
  tightened bound is never silent and never rated by a keyword that moved the
  other way.
* `old_format_spec`: a limit that says what the old `format` said refuses nothing.
* `strictest_spec`: what is chosen of the keywords beside a `$ref` and those of its
  target accepts what both accept.
* `multiple_spec`, `multipleAtInteger_spec`: the same for `multipleOf`, by
  divisibility.
* `tightened_rows`, `loosened_rows`, `both_rows`, `unclear_rows`: the four rows.

## Boundary

One schema object as it is in force. What a `$ref` that is not followed says beside
the keywords is not known, so there the end is compared keyword by keyword
(`RefDiffBounds.lean`). The model computes with every digit that was written. The Rust
has two limits that it does not have, and past both the change is `unknown`, which is
Review: a number has to fit in 128 bits, and a `multipleOf` that is no integer has to
have at most 15 digits, since one that was read from YAML was rounded.
-/
import VimanamProofs.Severity

namespace Vimanam.Bounds

open Vimanam.Severity (Kind Instance Severity requestRule responseRule)

/-- What became of the values a bound accepts (`bounds::Move`). -/
inductive Move
  | same
  /-- It refuses values it accepted, and accepts none it refused. -/
  | tightened
  | loosened
  /-- Values were lost and others came: `multipleOf` from 2 to 3. -/
  | both
  /-- Not known: a value that is no bound, or another `pattern`. -/
  | unknown
  deriving DecidableEq, Repr

/-- The severity table's view of it. -/
def Move.kind : Move → Kind
  | .tightened => .rebounded false true
  | .loosened => .rebounded true false
  | .both => .rebounded true true
  | .same | .unknown => .rebounded false false

/-! ## The rows -/

theorem tightened_rows : requestRule .bound Move.tightened.kind = .breaking ∧
    responseRule .bound Move.tightened.kind = .nonBreaking := by decide

theorem loosened_rows : requestRule .bound Move.loosened.kind = .nonBreaking ∧
    responseRule .bound Move.loosened.kind = .review := by decide

theorem both_rows : requestRule .bound Move.both.kind = .breaking ∧
    responseRule .bound Move.both.kind = .review := by decide

theorem unclear_rows : requestRule .bound Move.unknown.kind = .review ∧
    responseRule .bound Move.unknown.kind = .review := by decide

/-! ## Numbers -/

/-- A JSON number, `m / 10 ^ e`. -/
structure Dec where
  m : Int
  e : Nat
  deriving DecidableEq, Repr

/-- `d` in units of `1 / 10 ^ scale`, exact when `scale ≥ d.e`. -/
def Dec.at (d : Dec) (scale : Nat) : Int := d.m * 10 ^ (scale - d.e)

/-- What the value of a bound keyword says. -/
inductive BVal
  | num (d : Dec)
  | flag (b : Bool)
  | text (s : String)
  | other
  deriving DecidableEq, Repr

def scaleOf (vs : List (Option BVal)) : Nat :=
  vs.foldl (fun s v => match v with
    | some (.num d) => max s d.e
    | _ => s) 0

/-! ## One end of a range

Everything below is about lower ends. An upper end is one of the negated numbers.
Numbers are in units of `1 / u`, instances and thresholds in units of `1 / (2 * u)`,
so there is an instance strictly between a bound and the next number written. -/

/-- The exclusive keyword of an end: absent, 3.0's modifier, 3.1's number. -/
inductive Excl
  | absent
  | flag (b : Bool)
  | num (v : Int)
  deriving DecidableEq, Repr

/-- The keywords of a lower end. -/
structure Written where
  incl : Option Int := none
  excl : Excl := .absent
  deriving DecidableEq, Repr

/-- The meaning of the keywords: whether they accept the instance `x`. The modifier
without an inclusive bound does nothing. -/
def Written.accepts (w : Written) (x : Int) : Prop :=
  (∀ v, w.incl = some v → if w.excl = .flag true then 2 * v < x else 2 * v ≤ x) ∧
  (∀ v, w.excl = .num v → 2 * v < x)

/-- The larger of two thresholds, where `none` refuses nothing. -/
def maxOpt : Option Int → Option Int → Option Int
  | none, b => b
  | a, none => a
  | some a, some b => some (max a b)

/-- The least instance accepted (`bounds::threshold`). -/
def Written.threshold (w : Written) : Option Int :=
  match w.excl with
  | .absent | .flag false => w.incl.map (2 * ·)
  | .flag true => w.incl.map (2 * · + 1)
  | .num v => maxOpt (w.incl.map (2 * ·)) (some (2 * v + 1))

/-- Whether a threshold accepts an instance. -/
def passes : Option Int → Int → Prop
  | none, _ => True
  | some t, x => t ≤ x

theorem passes_maxOpt (a b : Option Int) (x : Int) :
    passes (maxOpt a b) x ↔ passes a x ∧ passes b x := by
  cases a <;> cases b <;> simp [maxOpt, passes]
  omega

/-- The threshold accepts what the keywords accept. -/
theorem threshold_spec (w : Written) (x : Int) : passes w.threshold x ↔ w.accepts x := by
  rcases w with ⟨incl, excl⟩
  rcases incl with _ | i <;> rcases excl with _ | (_ | _) | v <;>
    simp [Written.threshold, Written.accepts, passes, maxOpt] <;> omega

/-- The least integer accepted, back in the units of thresholds: `minimum: 1.5` and
`minimum: 2` accept the same integers. -/
def atInteger (u : Int) (t : Option Int) : Option Int :=
  t.map fun t => 2 * u * (-(-t / (2 * u)))

/-- For an integer nothing changes (`u` units are one). -/
theorem atInteger_spec (u : Int) (hu : 0 < u) (t : Option Int) (n : Int) :
    passes (atInteger u t) (2 * u * n) ↔ passes t (2 * u * n) := by
  cases t with
  | none => simp [atInteger, passes]
  | some t =>
    simp only [atInteger, passes, Option.map_some]
    have h2 : (0 : Int) < 2 * u := by omega
    rw [Int.mul_le_mul_left h2]
    constructor
    · intro h
      have h1 : -n ≤ -t / (2 * u) := by omega
      have := (Int.le_ediv_iff_mul_le h2).mp h1
      have e : -n * (2 * u) = -(2 * u * n) := by rw [Int.neg_mul, Int.mul_comm]
      omega
    · intro h
      have e : -n * (2 * u) = -(2 * u * n) := by rw [Int.neg_mul, Int.mul_comm]
      have : -n * (2 * u) ≤ -t := by omega
      have := (Int.le_ediv_iff_mul_le h2).mpr this
      omega

/-- What the `format` of both versions refuses anyway changes nothing: an instance
in its range passes the clamped threshold when it passes the other one. -/
theorem clamp_spec (t limit : Option Int) (x : Int) (h : passes limit x) :
    passes (maxOpt t limit) x ↔ passes t x := by
  rw [passes_maxOpt]; exact ⟨fun h => h.1, fun k => ⟨k, h⟩⟩

/-- Two thresholds compared (`bounds::relate`). -/
def relate : Option Int → Option Int → Move
  | none, none => .same
  | none, some _ => .tightened
  | some _, none => .loosened
  | some a, some b => if a < b then .tightened else if b < a then .loosened else .same

/-- **Silent exactly when nothing changed.** -/
theorem relate_same_iff (a b : Option Int) :
    relate a b = .same ↔ ∀ x, passes a x ↔ passes b x := by
  rcases a with _ | a <;> rcases b with _ | b <;> simp only [relate, passes]
  · simp
  · simp only [true_iff]
    exact ⟨fun h => by simp at h, fun h => absurd (h (b - 1)) (by omega)⟩
  · simp only [iff_true]
    exact ⟨fun h => by simp at h, fun h => absurd (h (a - 1)) (by omega)⟩
  · constructor
    · intro h x
      split at h
      · simp at h
      · split at h
        · simp at h
        · omega
    · intro h
      have h1 := h a
      have h2 := h b
      have : a = b := by omega
      simp [this]

/-- Which keywords of an end are in force where a `$ref` has siblings (`bounds::in_force`):
the siblings with what they leave of the target's, the siblings, or the target's. -/
inductive Pick
  | laid | own | target
  deriving DecidableEq, Repr

/-- The second threshold if it refuses more. -/
def stricter (a b : Pick × Option Int) : Pick × Option Int :=
  if relate a.2 b.2 = .tightened then b else a

theorem stricter_spec (a b : Pick × Option Int) (x : Int) :
    passes (stricter a b).2 x ↔ passes a.2 x ∧ passes b.2 x := by
  rcases a with ⟨_, _ | a⟩ <;> rcases b with ⟨_, _ | b⟩ <;> simp only [stricter, relate, passes]
  · simp
  · simp
  · simp
  · by_cases h : a < b
    · simp [h]; omega
    · by_cases h' : b < a <;> simp [h, h'] <;> omega

/-- The strictest of the three, given the threshold of each. -/
def strictest (laid own target : Option Int) : Pick × Option Int :=
  stricter (stricter (.laid, laid) (.own, own)) (.target, target)

/-- **The strictest one accepts what all of them accept.** So whatever a sibling or the
target newly refuses is refused by what is compared. -/
theorem strictest_spec (laid own target : Option Int) (x : Int) :
    passes (strictest laid own target).2 x ↔
      passes laid x ∧ passes own x ∧ passes target x := by
  rw [strictest, stricter_spec, stricter_spec, and_assoc]

/-- The strictest one, whether it says all that the siblings and the target say, and the
stricter of these two, which is another one only where they say more laid over each other
than each for itself. -/
def chosen (laid own target : Option Int) : Pick × Bool × Pick :=
  let apart := (stricter (.own, own) (.target, target)).1
  let pick := (strictest laid own target).1
  if relate (stricter (.own, own) (.target, target)).2 laid = .tightened then (pick, false, apart)
  else (pick, true, pick)

/-- **Where it says all, it is what both accept**, however the two are read. -/
theorem chosen_all (laid own target : Option Int) (x : Int)
    (h : (chosen laid own target).2.1 = true) :
    passes (strictest laid own target).2 x ↔ passes own x ∧ passes target x := by
  rw [strictest_spec]
  have hs := stricter_spec (.own, own) (.target, target)
  simp only [chosen] at h
  split at h
  · simp at h
  · rename_i hn
    generalize (stricter (Pick.own, own) (Pick.target, target)).2 = s at hs hn
    have hl : passes s x → passes laid x := by
      clear h hs
      rcases s with _ | s <;> rcases laid with _ | l <;> simp only [relate, passes] at hn ⊢
      · simp
      · simp at hn
      · simp
      · by_cases hlt : s < l
        · simp [hlt] at hn
        · omega
    exact ⟨fun ⟨_, h⟩ => h, fun h => ⟨hl ((hs x).mpr h), h⟩⟩

/-- **Tightened exactly when values were lost and none came.** -/
theorem relate_tightened_iff (a b : Option Int) :
    relate a b = .tightened ↔ (∃ x, passes a x ∧ ¬ passes b x) ∧ ∀ x, passes b x → passes a x := by
  rcases a with _ | a <;> rcases b with _ | b <;> simp only [relate, passes]
  · simp
  · simp only [true_and, true_iff, implies_true, and_true]
    exact ⟨b - 1, by omega⟩
  · simp
  · constructor
    · intro h
      split at h
      · exact ⟨⟨a, by omega⟩, fun x _ => by omega⟩
      · split at h <;> simp at h
    · rintro ⟨⟨x, h⟩, _⟩
      simp [show a < b by omega]

/-- **And loosened when it is so the other way round.** -/
theorem relate_loosened_iff (a b : Option Int) :
    relate a b = .loosened ↔ relate b a = .tightened := by
  rcases a with _ | a <;> rcases b with _ | b <;> simp only [relate] <;> try simp
  by_cases h : a < b
  · simp [h, Int.lt_asymm h]
  · by_cases h' : b < a <;> simp [h, h']

/-- **A limit that is no stricter than what the old side wrote and its `format` refuses
nothing that the old side accepted** (`bounds::Context::passes_old_format`). -/
theorem old_format_spec (old limit new : Option Int)
    (h : relate (maxOpt old limit) new ≠ .tightened) (x : Int)
    (hx : passes old x) (hl : passes limit x) : passes new x := by
  have hm := (passes_maxOpt old limit x).mpr ⟨hx, hl⟩
  generalize maxOpt old limit = m at *
  rcases m with _ | m <;> rcases new with _ | n <;> simp only [relate, passes] at *
  · simp at h
  · by_cases h' : m < n
    · simp [h'] at h
    · omega

/-! ## What each keyword says by itself -/

/-- `bounds::own_move` of the inclusive keyword. -/
def inclMove (o n : Option Int) : Move := relate o n

/-- `bounds::own_move` of the exclusive keyword: the modifier and the number are
different statements, and what became of one that turned into the other depends on
the inclusive keyword. -/
def exclMove : Excl → Excl → Move
  | .flag true, .num _ | .num _, .flag true => .unknown
  | .flag true, .flag true => .same
  | .flag true, _ => .loosened
  | _, .flag true => .tightened
  | o, n => relate (match o with | .num v => some v | _ => none)
      (match n with | .num v => some v | _ => none)

/-- The threshold with what is known beside the keywords: whether only integers
count, and the limit that the `format` of both versions sets. -/
def Written.effective (w : Written) (integer : Option Int) (limit : Option Int) : Option Int :=
  maxOpt (match integer with
    | some u => atInteger u w.threshold
    | none => w.threshold) limit

/-- The move of the end as a whole. -/
def wholeMove (integer limit : Option Int) (o n : Written) : Move :=
  relate (o.effective integer limit) (n.effective integer limit)

/-! ## The report -/

/-- What a record says beside its values (`Evidence::refuses_nothing`,
`tightens_bound`, `loosens_bound`). -/
inductive Finding
  | none
  | refusesNothing
  | tightens
  | loosens
  deriving DecidableEq, Repr

/-- `bounds::Bounds::of`: which of the keywords that differ are reported, given what
each says by itself, and the move of the end. -/
def report {K : Type} (whole : Move) (own : List (K × Move)) : List (K × Move × Finding) :=
  let natural := (own.filter (·.2 ≠ .same)).map fun (k, m) => (k, m, Finding.none)
  if whole = .same then []
  else if whole = .unknown then natural
  else
    let says := own.filter (·.2 = whole)
    let vague := own.filter fun r => r.2 = .unknown || r.2 = .both
    let finding : Finding := if whole = .tightened then .tightens else .loosens
    if !says.isEmpty then says.map fun (k, m) => (k, m, .none)
    else if !vague.isEmpty && whole ≠ .both then vague.map fun (k, _) => (k, whole, finding)
    else natural

/-- Every record says the whole when some keyword says it or can be told. -/
theorem report_says_whole {K : Type} (whole : Move) (own : List (K × Move))
    (hw : whole = .tightened ∨ whole = .loosened)
    (h : ∃ r ∈ own, r.2 = whole ∨ r.2 = .unknown ∨ r.2 = .both) :
    report whole own ≠ [] ∧ ∀ r ∈ report whole own, r.2.1 = whole := by
  have h1 : whole ≠ .same := by rcases hw with h | h <;> simp [h]
  have h2 : whole ≠ .unknown := by rcases hw with h | h <;> simp [h]
  have h3 : whole ≠ .both := by rcases hw with h | h <;> simp [h]
  simp only [report, h1, h2, ite_false]
  split
  · next hs =>
    constructor
    · simpa using hs
    · intro r hr
      simp only [List.mem_map, List.mem_filter, decide_eq_true_eq] at hr
      obtain ⟨a, ⟨_, ha⟩, rfl⟩ := hr
      exact ha
  · next hs =>
    have hv : (own.filter fun r => r.2 = .unknown || r.2 = .both) ≠ [] := by
      obtain ⟨r, hr, hm⟩ := h
      have hn : r.2 ≠ whole := by
        intro he
        apply hs
        simp only [Bool.not_eq_true', List.isEmpty_eq_false_iff]
        exact List.ne_nil_of_mem (List.mem_filter.mpr ⟨hr, by simp [he]⟩)
      exact List.ne_nil_of_mem (List.mem_filter.mpr ⟨hr, by simpa [hn] using hm⟩)
    rw [show (!(own.filter fun r => r.2 = .unknown || r.2 = .both).isEmpty && decide (whole ≠ .both)) = true by simp [hv, h3]]
    simp only [ite_true]
    constructor
    · simpa using hv
    · intro r hr
      simp only [List.mem_map] at hr
      obtain ⟨a, _, rfl⟩ := hr
      rfl

/-! ### Some keyword of a range says it, or cannot tell -/

theorem atInteger_mono (u : Int) (hu : 0 < u) (a b : Int) (h : a ≤ b) :
    2 * u * (-(-a / (2 * u))) ≤ 2 * u * (-(-b / (2 * u))) := by
  have h2 : (0 : Int) < 2 * u := by omega
  rw [Int.mul_le_mul_left h2]
  have := Int.ediv_le_ediv h2 (show -b ≤ -a by omega)
  omega

/-- Thresholds in order: `a` refuses no more than `b`. -/
def le : Option Int → Option Int → Prop
  | none, _ => True
  | some _, none => False
  | some a, some b => a ≤ b

theorem effective_mono (integer limit : Option Int) (hu : ∀ u, integer = some u → 0 < u)
    (o n : Written) (h : le o.threshold n.threshold) :
    le (o.effective integer limit) (n.effective integer limit) := by
  have base : ∀ a b : Option Int, le a b → le (maxOpt a limit) (maxOpt b limit) := by
    intro a b hab
    cases a <;> cases b <;> cases limit <;> simp_all [le, maxOpt] <;> omega
  unfold Written.effective
  apply base
  cases integer with
  | none => exact h
  | some u =>
    have hu := hu u rfl
    cases ho : o.threshold <;> cases hn : n.threshold <;> simp_all [atInteger, le]
    exact atInteger_mono u hu _ _ h

theorem relate_tightened_not_le {a b : Option Int} (h : relate a b = .tightened) : ¬ le b a := by
  rcases a with _ | a <;> rcases b with _ | b <;> simp only [relate, le] at * <;> try simp_all
  by_cases h' : a < b
  · omega
  · by_cases h'' : b < a <;> simp [h', h''] at h

theorem relate_loosened_not_le {a b : Option Int} (h : relate a b = .loosened) : ¬ le a b := by
  rcases a with _ | a <;> rcases b with _ | b <;> simp only [relate, le] at * <;> try simp_all
  by_cases h' : a < b
  · simp [h'] at h
  · by_cases h'' : b < a
    · omega
    · simp [h', h''] at h

/-- When neither keyword was tightened or is unclear, the end refuses no more. -/
theorem not_tightened (o n : Written)
    (hi : inclMove o.incl n.incl ≠ .tightened)
    (he : exclMove o.excl n.excl ≠ .tightened ∧ exclMove o.excl n.excl ≠ .unknown) :
    le n.threshold o.threshold := by
  rcases o with ⟨oi, oe⟩
  rcases n with ⟨ni, ne⟩
  rcases oi with _ | oi <;> rcases ni with _ | ni <;>
    rcases oe with _ | (_ | _) | ov <;> rcases ne with _ | (_ | _) | nv <;>
    simp_all [inclMove, exclMove, relate, Written.threshold, le, maxOpt] <;>
    (repeat' split at *) <;> simp_all <;> omega

theorem inclMove_flip (o n : Option Int) :
    inclMove o n = .loosened → inclMove n o = .tightened := (relate_loosened_iff o n).mp

theorem exclMove_flip (o n : Excl) :
    (exclMove n o = .tightened → exclMove o n = .loosened) ∧
    (exclMove n o = .unknown → exclMove o n = .unknown) := by
  rcases o with _ | (_ | _) | ov <;> rcases n with _ | (_ | _) | nv <;>
    simp [exclMove, relate] <;> (repeat' split) <;> simp_all <;> omega

/-- The records of a range: its keywords that say something by themselves. -/
def rangeReport (integer limit : Option Int) (o n : Written) : List (Bool × Move × Finding) :=
  report (wholeMove integer limit o n)
    [(false, inclMove o.incl n.incl), (true, exclMove o.excl n.excl)]

/-- **An end of a range that was tightened is reported, and every record of it says
so; the same for one that was loosened.** Whatever `integer` and `limit` add. -/
theorem numeric_report_says_whole (integer limit : Option Int)
    (hu : ∀ u, integer = some u → 0 < u) (o n : Written)
    (hw : wholeMove integer limit o n = .tightened ∨ wholeMove integer limit o n = .loosened) :
    rangeReport integer limit o n ≠ [] ∧
    ∀ r ∈ rangeReport integer limit o n, r.2.1 = wholeMove integer limit o n := by
  apply report_says_whole _ _ hw
  simp only [List.mem_cons, List.not_mem_nil, or_false, exists_eq_or_imp, exists_eq_left]
  rcases hw with h | h
  · rw [h]
    by_cases hi : inclMove o.incl n.incl = .tightened
    · exact .inl (.inl hi)
    · by_cases he : exclMove o.excl n.excl = .tightened
      · exact .inr (.inl he)
      · by_cases hx : exclMove o.excl n.excl = .unknown
        · exact .inr (.inr (.inl hx))
        · exact absurd (effective_mono integer limit hu n o (not_tightened o n hi ⟨he, hx⟩))
            (relate_tightened_not_le h)
  · rw [h]
    have h' := relate_loosened_not_le h
    by_cases hi : inclMove n.incl o.incl = .tightened
    · exact .inl (.inl ((relate_loosened_iff _ _).mpr hi))
    · by_cases he : exclMove n.excl o.excl = .tightened
      · exact .inr (.inl ((exclMove_flip _ _).1 he))
      · by_cases hx : exclMove n.excl o.excl = .unknown
        · exact .inr (.inr (.inl ((exclMove_flip _ _).2 hx)))
        · exact absurd (effective_mono integer limit hu o n (not_tightened n o hi ⟨he, hx⟩)) h'

/-! ## `multipleOf` -/

/-- Two divisors compared, `none` being an absent one (`bounds::relate_divisors`). -/
def relateMultiples : Option Int → Option Int → Move
  | none, none => .same
  | none, some _ => .tightened
  | some _, none => .loosened
  | some a, some b =>
    if a ∣ b ∧ b ∣ a then .same
    else if a ∣ b then .tightened
    else if b ∣ a then .loosened
    else .both

/-- **Loosened or the same exactly when every multiple stays one.** -/
theorem multiple_spec (a b : Int) :
    (relateMultiples (some a) (some b) = .loosened ∨ relateMultiples (some a) (some b) = .same) ↔
      ∀ x, a ∣ x → b ∣ x := by
  constructor
  · intro h x hx
    have : b ∣ a := by
      unfold relateMultiples at h
      by_cases hb : b ∣ a
      · exact hb
      · by_cases ha : a ∣ b <;> simp [ha, hb] at h
    exact Int.dvd_trans this hx
  · intro h
    have hb := h a (Int.dvd_refl a)
    by_cases ha : a ∣ b <;> simp [relateMultiples, ha, hb]

/-- The divisor of the integers among the multiples of `a / u`: `a` reduced by what
it has in common with `u`. `multipleOf: 0.5` refuses no integer. -/
def multipleAtInteger (u : Int) (a : Int) : Int := a / Int.gcd a u

theorem multipleAtInteger_spec (u a : Int) (ha : 0 < a) (n : Int) :
    a ∣ n * u ↔ multipleAtInteger u a ∣ n := by
  obtain ⟨a', ha'⟩ := Int.gcd_dvd_left (a := a) (b := u)
  obtain ⟨u', hu'⟩ := Int.gcd_dvd_right (a := a) (b := u)
  have hg : 0 < Int.gcd a u := Int.gcd_pos_of_ne_zero_left u (by omega)
  unfold multipleAtInteger
  generalize hd : Int.gcd a u = g at *
  have hgi : (0 : Int) < g := by exact_mod_cast hg
  have hco : Int.gcd a' u' = 1 := by
    have h1 : Int.gcd (g * a') (g * u') = g := by rw [← ha', ← hu']; exact hd
    rw [Int.gcd_mul_left, Int.natAbs_natCast] at h1
    exact Nat.eq_of_mul_eq_mul_left hg (by omega)
  have hq : a / (g : Int) = a' := by rw [ha']; exact Int.mul_ediv_cancel_left _ (by omega)
  rw [hq]
  constructor
  · intro h
    have h2 : (g : Int) * a' ∣ g * (n * u') := by
      rw [← ha', Int.mul_left_comm, ← hu']; exact h
    have h3 : a' ∣ n * u' := Int.dvd_of_mul_dvd_mul_left (by omega) h2
    have h4 : Int.gcd a' n = a'.natAbs := by
      rw [← Int.gcd_mul_left_right_of_gcd_eq_one hco]
      exact Int.gcd_eq_natAbs_left h3
    have h5 : ((Int.gcd a' n : Nat) : Int) ∣ n := Int.gcd_dvd_right ..
    rw [h4] at h5
    exact Int.natAbs_dvd.mp h5
  · rintro ⟨k, rfl⟩
    exact ⟨k * u', by rw [ha', hu']; simp only [Int.mul_assoc, Int.mul_left_comm]⟩

/-- The move of a whole `multipleOf` where only integers count: none written is `1`
there. -/
def wholeMultiples (u : Int) (o n : Option Int) : Move :=
  let reduced (d : Option Int) := some ((d.map (multipleAtInteger u)).getD 1)
  relateMultiples (reduced o) (reduced n)

theorem relateMultiples_flip (a b : Option Int) :
    (relateMultiples a b = .loosened → relateMultiples b a = .tightened) ∧
    (relateMultiples a b = .both → relateMultiples b a = .both) := by
  rcases a with _ | a <;> rcases b with _ | b <;> simp only [relateMultiples] <;> try simp
  by_cases h : a ∣ b <;> by_cases h' : b ∣ a <;> simp [h, h']

/-- When every multiple stays one, no integer is refused either. -/
theorem wholeMultiples_mono (u : Int) (o n : Option Int)
    (ho : ∀ a, o = some a → 0 < a) (hn : ∀ a, n = some a → 0 < a)
    (h : relateMultiples o n ≠ .tightened ∧ relateMultiples o n ≠ .both) :
    wholeMultiples u o n ≠ .tightened := by
  have key : ∀ a b : Int, (∀ x, a ∣ x → b ∣ x) →
      relateMultiples (some a) (some b) ≠ .tightened := by
    intro a b hab hc
    rcases (multiple_spec a b).mpr hab with h | h <;> simp [h] at hc
  rcases o with _ | a <;> rcases n with _ | b
  · exact key _ _ fun x hx => hx
  · simp [relateMultiples] at h
  · exact key _ _ fun x _ => Int.one_dvd x
  · refine key _ _ fun x hx => ?_
    have hr : relateMultiples (some a) (some b) = .loosened ∨
        relateMultiples (some a) (some b) = .same := by
      unfold relateMultiples at *
      by_cases h1 : a ∣ b <;> by_cases h2 : b ∣ a <;> simp_all
    have hd := (multiple_spec a b).mp hr
    exact (multipleAtInteger_spec u b (hn b rfl) x).mp
      (hd _ ((multipleAtInteger_spec u a (ho a rfl) x).mpr hx))

/-- **A `multipleOf` that was tightened is reported as that**, also where only integers
count, by its record itself or by what stands beside it. -/
theorem multiple_report_says_whole {K : Type} (k : K) (u : Int) (o n : Option Int)
    (ho : ∀ a, o = some a → 0 < a) (hn : ∀ a, n = some a → 0 < a)
    (hw : wholeMultiples u o n = .tightened) :
    report (wholeMultiples u o n) [(k, relateMultiples o n)] ≠ [] ∧
    ∀ r ∈ report (wholeMultiples u o n) [(k, relateMultiples o n)], r.2.1 = .tightened := by
  have h := report_says_whole (wholeMultiples u o n) [(k, relateMultiples o n)] (.inl hw) (by
    refine ⟨_, List.mem_singleton.mpr rfl, ?_⟩
    rw [hw]
    by_cases h1 : relateMultiples o n = .tightened
    · exact .inl h1
    · by_cases h2 : relateMultiples o n = .both
      · exact .inr (.inr h2)
      · exact absurd hw (wholeMultiples_mono u o n ho hn ⟨h1, h2⟩))
  exact ⟨h.1, fun r hr => (h.2 r hr).trans hw⟩

/-! ## The keywords (`src/diff/bounds.rs`)

What `RefDiffBounds.lean` and the oracle evaluate, over the values as written. -/

/-- One end: the keywords that say together what is refused (`bounds::End`). -/
inductive End
  | lower | upper
  | minLength | maxLength | minItems | maxItems | minProperties | maxProperties
  | uniqueItems | multipleOf | pattern
  deriving DecidableEq, Repr

/-- `diff::value::RespelledRule::of_keyword for bounds`. -/
def endOf? : String → Option End
  | "minimum" | "exclusiveMinimum" => some .lower
  | "maximum" | "exclusiveMaximum" => some .upper
  | "minLength" => some .minLength
  | "maxLength" => some .maxLength
  | "minItems" => some .minItems
  | "maxItems" => some .maxItems
  | "minProperties" => some .minProperties
  | "maxProperties" => some .maxProperties
  | "uniqueItems" => some .uniqueItems
  | "multipleOf" => some .multipleOf
  | "pattern" => some .pattern
  | _ => none

/-- `bounds::End::keywords`. -/
def End.keywords : End → List String
  | .lower => ["minimum", "exclusiveMinimum"]
  | .upper => ["maximum", "exclusiveMaximum"]
  | .minLength => ["minLength"]
  | .maxLength => ["maxLength"]
  | .minItems => ["minItems"]
  | .maxItems => ["maxItems"]
  | .minProperties => ["minProperties"]
  | .maxProperties => ["maxProperties"]
  | .uniqueItems => ["uniqueItems"]
  | .multipleOf => ["multipleOf"]
  | .pattern => ["pattern"]

def allEnds : List End :=
  [.lower, .upper, .minLength, .maxLength, .minItems, .maxItems, .minProperties,
   .maxProperties, .uniqueItems, .multipleOf, .pattern]

/-- The table's locations and the ends name the same keywords. -/
theorem bound_keywords : allEnds.all (fun e => e.keywords.all fun k =>
    endOf? k == some e && Severity.locate [k] == .bound) = true := by decide

/-- The instances an end says something about (`bounds::End::concerns`). -/
def End.concerns : End → List Instance
  | .lower | .upper | .multipleOf => [.integer, .fraction]
  | .minLength | .maxLength | .pattern => [.string]
  | .minItems | .maxItems | .uniqueItems => [.array]
  | .minProperties | .maxProperties => [.object]

/-- The keywords of an end of a range in units of `1 / 10 ^ scale`, negated for an
upper one; `none` when a value is no bound. -/
def written? (scale : Nat) (upper : Bool) (incl excl : Option BVal) : Option Written := do
  let at_ (d : Dec) : Int := if upper then -(d.at scale) else d.at scale
  let i ← match incl with
    | none => some none
    | some (.num d) => some (some (at_ d))
    | _ => none
  let e ← match excl with
    | none => some .absent
    | some (.flag b) => some (.flag b)
    | some (.num d) => some (.num (at_ d))
    | _ => none
  return ⟨i, e⟩

/-- A count: what is refused below (`minLength`), or above and negated. Lengths are
integers and not negative, so `minLength: 0` refuses nothing. -/
def count? (upper : Bool) (v : Option BVal) : Option (Option Int) :=
  match v with
  | none => some none
  | some (.num d) =>
    let u : Int := 10 ^ d.e
    if upper then some (some (-(d.m / u)))
    else
      let least := -(-d.m / u)
      some (if least ≤ 0 then none else some least)
  | _ => none

/-- A divisor in units of `1 / 10 ^ scale`, which is positive. -/
def divisor? (scale : Nat) : Option BVal → Option (Option Int)
  | none => some none
  | some (.num d) => if d.m > 0 then some (some (d.at scale)) else none
  | _ => none

/-- Patterns that every string matches. A `.` matches no line break, so `^.*$` is
none of them. -/
def trivialPatterns : List String := ["", ".*", "^.*", ".*$"]

def relateFlags (o n : Option BVal) : Move :=
  match o.getD (.flag false), n.getD (.flag false) with
  | .flag a, .flag b => if a = b then .same else if b then .tightened else .loosened
  | _, _ => .unknown

def relatePatterns (o n : Option BVal) : Move :=
  let read (v : Option BVal) : Option (Option String) := match v with
    | none => some none
    | some (.text s) => some (if trivialPatterns.contains s then none else some s)
    | _ => none
  match read o, read n with
  | some none, some none => .same
  | some none, some (some _) => .tightened
  | some (some _), some none => .loosened
  | some (some a), some (some b) => if a = b then .same else .unknown
  | _, _ => .unknown

/-- `bounds::own_move`: what the change of the keyword `k` from `o` to `n` says by
itself. -/
def ownMove (k : String) (o n : Option BVal) : Move :=
  let scale := scaleOf [o, n]
  let count (upper : Bool) := match count? upper o, count? upper n with
    | some a, some b => relate a b
    | _, _ => .unknown
  let range (upper excl : Bool) :=
    let read v := if excl then written? scale upper none v else written? scale upper v none
    match read o, read n with
    | some a, some b => if excl then exclMove a.excl b.excl else inclMove a.incl b.incl
    | _, _ => .unknown
  match k with
  | "minimum" => range false false
  | "exclusiveMinimum" => range false true
  | "maximum" => range true false
  | "exclusiveMaximum" => range true true
  | "minLength" | "minItems" | "minProperties" => count false
  | "maxLength" | "maxItems" | "maxProperties" => count true
  | "uniqueItems" => relateFlags o n
  | "multipleOf" => match divisor? scale o, divisor? scale n with
    | some a, some b => relateMultiples a b
    | _, _ => .unknown
  | "pattern" => relatePatterns o n
  | _ => .unknown

/-- What is known of the object the keywords are in (`bounds::Context`). -/
structure Context where
  /-- Only integers are accepted on both sides. -/
  integer : Bool := false
  /-- The bits of the widest integer `format`, when both sides write one. -/
  bits : Option Nat := none
  /-- The bits of the old side's own. -/
  oldBits : Option Nat := none
  deriving Repr

/-- The limit of `format: int32` or `int64` as a threshold. -/
def formatLimit (bits : Option Nat) (upper : Bool) (u : Int) : Option Int :=
  bits.map fun bits =>
    let most : Int := 2 ^ (bits - 1)
    2 * u * (if upper then -(most - 1) else -most)

/-- The move of a whole end, given both sides' keywords (`bounds::whole_move`). -/
def End.move (e : End) (c : Context) (o n : String → Option BVal) : Move :=
  let range (upper : Bool) (incl excl : String) :=
    let scale := scaleOf [o incl, o excl, n incl, n excl]
    let u : Int := 10 ^ scale
    match written? scale upper (o incl) (o excl), written? scale upper (n incl) (n excl) with
    | some a, some b => wholeMove (if c.integer then some u else none) (formatLimit c.bits upper u) a b
    | _, _ => .unknown
  match e with
  | .lower => range false "minimum" "exclusiveMinimum"
  | .upper => range true "maximum" "exclusiveMaximum"
  | .multipleOf =>
    let scale := scaleOf [o "multipleOf", n "multipleOf"]
    match divisor? scale (o "multipleOf"), divisor? scale (n "multipleOf") with
    | some a, some b =>
      if c.integer then wholeMultiples (10 ^ scale) a b else relateMultiples a b
    | _, _ => .unknown
  | e => (e.keywords.map fun k => ownMove k (o k) (n k)).headD .unknown

/-- Whether the end of a range that the new side writes lets everything through that the
old side's `format`, and what it wrote, did (`bounds::Context::passes_old_format`). -/
def End.passesOldFormat (e : End) (c : Context) (o n : String → Option BVal) : Bool :=
  let range (upper : Bool) (incl excl : String) :=
    let scale := scaleOf [o incl, o excl, n incl, n excl]
    let u : Int := 10 ^ scale
    let integer := if c.integer then some u else none
    match written? scale upper (o incl) (o excl), written? scale upper (n incl) (n excl) with
    | some a, some b => c.oldBits.isSome && relate
        (a.effective integer (formatLimit c.oldBits upper u)) (b.effective integer none) ≠ .tightened
    | _, _ => false
  match e with
  | .lower => range false "minimum" "exclusiveMinimum"
  | .upper => range true "maximum" "exclusiveMaximum"
  | _ => false

/-- What the keywords `b` beside a `$ref` and those of its target `t` say together about
an end, whether that is all they say, and what they say if none of them is about one of
the other side (`bounds::in_force`). Two patterns, or two divisors neither of which
divides the other, are both in force and no keyword says both. And an
`exclusiveMinimum: true` on one side may be about the `minimum` of the other or about
nothing (`chosen_all`). -/
def End.inForce (e : End) (b t : String → Option BVal) : Pick × Bool × Pick :=
  let laid (k : String) := b k <|> t k
  let range (upper : Bool) (incl excl : String) :=
    if (b incl).isNone && (b excl).isNone || (t incl).isNone && (t excl).isNone then
      (Pick.laid, true, Pick.laid)
    else
      let scale := scaleOf [b incl, b excl, t incl, t excl]
      let read (w : String → Option BVal) := written? scale upper (w incl) (w excl)
      match read laid, read b, read t with
      | some l, some o, some t => chosen l.threshold o.threshold t.threshold
      | _, _, _ => (.laid, false, .laid)
  match e with
  | .lower => range false "minimum" "exclusiveMinimum"
  | .upper => range true "maximum" "exclusiveMaximum"
  | e =>
    let k := e.keywords.headD ""
    if (b k).isNone || (t k).isNone then (.laid, true, .laid)
    else match ownMove k (b k) (t k) with
      | .tightened => (.target, true, .target)
      | .same | .loosened => (.own, true, .own)
      | .both | .unknown => (.own, false, .own)

/-- Whether an end accepts an instance it says something about, by the number (or the
count) that it is: `none` for one that cannot be told (`bounds::accepts`). -/
def End.acceptsNumber (e : End) (w : String → Option BVal) (v : Dec) : Bool :=
  let range (upper : Bool) (incl excl : String) :=
    let scale := scaleOf [w incl, w excl, some (.num v)]
    match written? scale upper (w incl) (w excl) with
    | some a =>
      let x := 2 * (if upper then -(v.at scale) else v.at scale)
      match a.threshold with
      | some t => decide (t ≤ x)
      | none => true
    | none => false
  let count (upper : Bool) (k : String) := match count? upper (w k) with
    | some (some t) => decide (t ≤ if upper then -(v.at v.e) else v.at v.e)
    | some none => true
    | none => false
  match e with
  | .lower => range false "minimum" "exclusiveMinimum"
  | .upper => range true "maximum" "exclusiveMaximum"
  | .minLength => count false "minLength"
  | .minItems => count false "minItems"
  | .minProperties => count false "minProperties"
  | .maxLength => count true "maxLength"
  | .maxItems => count true "maxItems"
  | .maxProperties => count true "maxProperties"
  | .multipleOf =>
    let scale := scaleOf [w "multipleOf", some (.num v)]
    match divisor? scale (w "multipleOf") with
    | some (some d) => decide (d ∣ v.at scale)
    | some none => true
    | none => false
  | .uniqueItems | .pattern => false

/-- The records of one end (`bounds::Bounds::of`). `whole` is `unknown` where the
keywords are compared one by one. `nothing`: the bound refuses nothing that the old
version accepted, so no record of it is Breaking. -/
def End.records (e : End) (whole : Move) (nothing : Bool) (o n : String → Option BVal) :
    List (String × Move × Finding) :=
  let own := e.keywords.map fun k => (k, ownMove k (o k) (n k))
  (report whole own).map fun (k, m, f) =>
    if nothing && (m = .tightened || m = .both) then (k, .unknown, .refusesNothing) else (k, m, f)

/-- A bound that refuses nothing is Review either way, and any other record keeps its
move. -/
theorem nothing_is_review (e : End) (whole : Move) (o n : String → Option BVal) :
    ∀ r ∈ e.records whole true o n, r.2.1 ≠ .tightened ∧ r.2.1 ≠ .both := by
  intro r hr
  simp only [End.records, List.mem_map] at hr
  obtain ⟨⟨k, m, f⟩, _, rfl⟩ := hr
  cases m <;> simp

end Vimanam.Bounds
