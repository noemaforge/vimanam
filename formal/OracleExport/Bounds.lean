/-
# Oracle vectors for `Bounds.lean` and `RefDiffBounds.lean` (#284)

Pairs of schema objects that hold bounds, against `diff_values`: which of the
keywords are reported, what each record says, and both verdicts. Every end is taken
through every pair of the ways to write it below, for numbers and for integers, and
then beside a `format`, a type the bound is not about, values that are written out and
a `$ref`. The Rust computes with 128-bit integers and the model without a limit, so
the numbers include ones that a float cannot tell apart.
-/
import VimanamProofs.RefDiffBounds
import OracleExport.Gen

namespace Vimanam.Oracle.Bounds

open Lean Vimanam.Severity Vimanam.RefDiff Vimanam.Bounds Vimanam.Oracle

abbrev Fields := List (String × J)

def pairs {α : Type} (xs : List α) : List (α × α) := xs.flatMap fun o => xs.map fun n => (o, n)

/-- A keyword absent, or with each of the values. -/
def ways (k : String) (vs : List J) : List Fields := [] :: vs.map fun v => [(k, v)]

def nums (xs : List String) : List J := xs.map .num

/-- An end of a range: the inclusive keyword with the exclusive one, as a modifier and
as a number. -/
def range (incl excl : String) (ns : List String) : List Fields :=
  (ways incl (nums ns)).flatMap fun a =>
    (ways excl ([.bool false, .bool true] ++ nums ns)).map fun b => a ++ b

def typed (t : String) (f : Fields) : Fields := ("type", .str t) :: f

/-- Every pair for `number` and for `integer`. -/
def numeric (ws : List Fields) : List (Fields × Fields) :=
  ["number", "integer"].flatMap fun t => (pairs ws).map fun (o, n) => (typed t o, typed t n)

def beside (extra : Fields) (ps : List (Fields × Fields)) : List (Fields × Fields) :=
  ps.map fun (o, n) => (o ++ extra, n ++ extra)

def specs : List (Fields × Fields) :=
  numeric (range "minimum" "exclusiveMinimum" ["0", "1", "0.5"]) ++
  numeric (range "maximum" "exclusiveMaximum" ["-1", "0", "-0.5"]) ++
  numeric (ways "multipleOf" (nums ["1", "2", "3", "4", "0.5", "1.5", "0.1", "0.3", "0"] ++
    [.str "2"])) ++
  -- Past what a float can tell apart.
  numeric (ways "minimum" (nums ["9007199254740992", "9007199254740993"])) ++
  numeric (ways "multipleOf" (nums ["9007199254740993", "3002399751580331"])) ++
  pairs (range "minimum" "exclusiveMinimum" ["9223372036854775806", "9223372036854775807"]) ++
  (["minLength", "minItems", "minProperties", "maxLength", "maxItems", "maxProperties"].flatMap
    fun k => pairs (ways k (nums ["0", "1", "2", "1.5"] ++ [.null]))) ++
  pairs (ways "uniqueItems" [.bool false, .bool true, .num "1"]) ++
  pairs (ways "pattern" [.str "", .str ".*", .str "^.*$", .str "^a$", .num "1"]) ++
  -- The limit of a `format`, on both sides or on one.
  (["int32", "int64"].flatMap fun f =>
    beside [("format", .str f)] (
      (pairs (range "maximum" "exclusiveMaximum"
        ["2147483646", "2147483647", "2147483648", "9223372036854775807"])
        |>.zipIdx |>.filter (·.2 % 3 == 0) |>.map (·.1)) ++
      pairs (ways "minimum" (nums ["-2147483649", "-2147483648", "-9223372036854775808"])))) ++
  ((pairs (ways "maximum" (nums ["2147483647", "9223372036854775807"]))).flatMap fun (o, n) =>
    [(o ++ [("format", .str "int32")], n ++ [("format", .str "int64")]),
     (o ++ [("format", .str "int32")], n)]) ++
  -- A type that the bound is not about, on one side or on both.
  (allEnds.flatMap fun e => e.keywords.flatMap fun k =>
    let v : J := if k == "pattern" then .str "^a$" else if k == "uniqueItems" then .bool true
      else .num "2"
    ["boolean", "null | string", "integer | object", "array"].flatMap fun t =>
      [(typed t [], typed t [(k, v)]), (typed t [(k, v)], typed t []),
       (typed "boolean" [], typed t [(k, v)])]) ++
  -- Values that are written out.
  (let listed (vs : List J) : List (String × J) := [("enum", .arr vs)]
   [[.num "1", .num "2"], [.num "0.5", .str "ab"], [.str "", .null, .arr [.num "1"]],
    [.obj [("a", .num "1")], .bool true, .num "-4"], [.num "0"]].flatMap fun vs =>
     allEnds.flatMap fun e => e.keywords.flatMap fun k =>
       (if k == "pattern" then [.str "^a$"] else if k == "uniqueItems" then [.bool true]
         else nums ["0", "0.5", "1", "2"]).flatMap fun v =>
         [(listed vs, listed vs ++ [(k, v)]), (("const", vs.headD .null) :: [], [(k, v)])]) ++
  -- Beside a `$ref` that was not followed, which may say what a side does not write.
  beside [("$ref", .str "other.json#/X")]
    (pairs (range "minimum" "exclusiveMinimum" ["0", "1"]) ++
      pairs (range "maximum" "exclusiveMaximum" ["0", "1"]))

def findingName : Finding → String
  | .none => "none"
  | .refusesNothing => "refuses_nothing"
  | .tightens => "tightens_bound"
  | .loosens => "loosens_bound"

def severityName : Severity.Severity → String
  | .breaking => "breaking"
  | .nonBreaking => "non_breaking"
  | .review => "review"

/-- The records of bounds of a pair, in the order of their pointers. `plain` as in
`boundRecords`. -/
def reported (plain : Bool) (o n : Fields) : Json :=
  let records := boundRecords plain o n (o.lookup "const", n.lookup "const")
  let sorted := records.mergeSort fun a b => decide (a.1 ≤ b.1)
  toJson (sorted.map fun (k, m, f) =>
    let tag := match o.lookup k, n.lookup k with
      | none, _ => "added"
      | _, none => "removed"
      | _, _ => "changed"
    toJson #["/" ++ k, tag, severityName (requestSeverity [k] m.kind),
      severityName (responseSeverity [k] m.kind), findingName f]).toArray

def json (fs : Fields) : Json := (Json.parse (J.obj fs).render).toOption.getD .null

def cases : List Json :=
  specs.filterMap fun (o, n) =>
    if J.beq (.obj o) (.obj n) then none
    else some (case (toJson #[json o, json n]) (toJson #[reported false o n, reported true o n]))

end Vimanam.Oracle.Bounds
