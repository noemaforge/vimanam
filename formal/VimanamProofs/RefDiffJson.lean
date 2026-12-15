/-
# JSON values and pointer tokens (#181)

The value type `J` the `$ref` reference model compares, its rendering as
compact JSON (`serde_json`'s `to_string`), the object accessors the model
reads, and the JSON Pointer token codec. Split out of `RefDiff.lean`, which
imports the parts and states the whole specification in its module doc;
formal/README.md, "Reference semantics of `$ref` diffs", states it in prose.
-/
import VimanamProofs.Severity

namespace Vimanam.RefDiff

open Vimanam.Severity (Val)

/-! ## JSON -/

/-- A JSON value. A number is the text `Lean.Json` renders for it after
parsing (`OracleExport/RefDiffMain.lean`, `JsonNumber.toString`), which
normalises: `1`, `1.0` and `1e0` all render `"1"`, and `100` and `1e2` render
`"100"`. That is JSON Schema 2020-12 §4.2.2's mathematical equality stated by
the decoder, and `numEq` is where the model relies on it. The residual
difference from `serde_json` is precision, not respelling: the model is exact
(arbitrary precision) while the Rust holds an `i64`/`u64` or an `f64`, so the
Rust equates two literals whose `f64` representations coincide
(`1.0000000000000001` and `1`, and an integer past `2^64` beside its rounded
neighbour) where the model does not. See formal/README.md, Not covered. -/
inductive J where
  | null
  | bool (b : Bool)
  | num (s : String)
  | str (s : String)
  | arr (xs : List J)
  | obj (kvs : List (String × J))
  deriving Inhabited, Repr

namespace J

/-- Mathematical equality of two number texts (JSON Schema 2020-12 §4.2.2: `1`
and `1.0` are the same number). The decoder already normalises them
(`JsonNumber.toString`), so this is the same answer *stated* rather than
inherited: it is where the agreement is pinned, so a change to the decoder shows
up here instead of silently changing what the model compares. -/
def numEq (a b : String) : Bool := a == b

/-- Structural equality; objects compare as maps (key order is ignored, as
`serde_json::Map` equality does), and numbers by `numEq`. -/
partial def beq : J → J → Bool
  | .null, .null => true
  | .bool a, .bool b => a == b
  | .num a, .num b => numEq a b
  | .str a, .str b => a == b
  | .arr xs, .arr ys => xs.length == ys.length && (xs.zip ys).all fun (x, y) => beq x y
  | .obj a, .obj b =>
    a.length == b.length && a.all fun (k, v) =>
      match b.lookup k with
      | some w => beq v w
      | none => false
  | _, _ => false

instance : BEq J := ⟨beq⟩

/-- A JSON string literal. -/
def quote (s : String) : String :=
  let body := s.toList.foldl (fun acc c =>
    acc ++ match c with
      | '"' => "\\\""
      | '\\' => "\\\\"
      | '\n' => "\\n"
      | '\t' => "\\t"
      | '\r' => "\\r"
      | c => if c.toNat < 0x20 then
          "\\u00" ++ String.ofList [Nat.digitChar (c.toNat / 16), Nat.digitChar (c.toNat % 16)]
        else String.singleton c) ""
  "\"" ++ body ++ "\""

/-- Compact JSON text, as `serde_json`'s `to_string` writes it. -/
partial def render : J → String
  | .null => "null"
  | .bool b => if b then "true" else "false"
  | .num s => s
  | .str s => quote s
  | .arr xs => "[" ++ ",".intercalate (xs.map render) ++ "]"
  | .obj kvs => "{" ++ ",".intercalate (kvs.map fun (k, v) => quote k ++ ":" ++ render v) ++ "}"

def field? (j : J) (k : String) : Option J :=
  match j with
  | .obj kvs => kvs.lookup k
  | _ => none

def isObj : J → Bool
  | .obj _ => true
  | _ => false

def isNull : J → Bool
  | .null => true
  | _ => false

def isBool : J → Bool
  | .bool _ => true
  | _ => false

def keys : J → List String
  | .obj kvs => kvs.map (·.1)
  | _ => []

/-- What the severity table can observe of a value. -/
def val : J → Val
  | .bool true => .tru
  | .bool false => .fls
  | .null => .null
  | _ => .other

end J

/-- Sorted, without duplicates. -/
def sortDedup (xs : List String) : List String :=
  (xs.mergeSort (fun a b => decide (a ≤ b))).eraseDups

/-- The separator of a `type` union string (`models::TYPE_UNION_SEPARATOR`). -/
def unionSep : String := " | "

/-! ## Pointer tokens -/

/-- Decodes one JSON pointer token (`~1` is `/`, then `~0` is `~`). -/
def decodeToken (t : String) : String := (t.replace "~1" "/").replace "~0" "~"

/-- Encodes one JSON pointer token. -/
def encodeToken (t : String) : String := (t.replace "~" "~0").replace "/" "~1"

/-- `p` with `pre` removed, if `p` starts with it. -/
def afterPrefix? (pre p : String) : Option String :=
  if p.startsWith pre then some (String.ofList (p.toList.drop pre.length)) else none

end Vimanam.RefDiff
