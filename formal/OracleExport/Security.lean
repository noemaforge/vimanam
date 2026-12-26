/-
# Oracle vectors for `Security.lean`

`Security.verdict` against the whole comparison: the Rust test builds an
OpenAPI document with one operation from each side, compares the two with
`diff::diff`, and expects the model's severity for the one security change, or
none (`null`). Reading the schemes, writing flows out, normalising and rating
are all replayed.

The inputs are the cases `Security.security_rows` proves, then random sides.
Most random pairs are a side and a small edit of it, because two unrelated
sides are nearly always Breaking.
-/
import VimanamProofs.Security
import OracleExport.Severity

namespace Vimanam.Oracle.Security

open Lean Vimanam.Severity Vimanam.Security Vimanam.Oracle

instance : Inhabited Cred := ⟨.mutualTls⟩

def strings (kind : String) (n : Nat) : Json := toJson s!"{kind}{n}"

/-- A scheme's definition, `none` when it is not declared. -/
def schemeJson : List Cred → Option Json
  | [.apiKey l n] => some (Json.mkObj [("type", "apiKey"),
      ("in", toJson (["header", "query", "cookie"].getD l "header")), ("name", strings "key" n)])
  | [.http s] => some (Json.mkObj [("type", "http"),
      ("scheme", toJson (["basic", "bearer"].getD s "digest"))])
  | [.mutualTls] => some (Json.mkObj [("type", "mutualTLS")])
  | [.openId u] => some (Json.mkObj [("type", "openIdConnect"),
      ("openIdConnectUrl", strings "https://example.com/oidc" u)])
  | [.unknown (some d)] => some (Json.mkObj [("type", strings "custom" d)])
  | [.unknown none] | [] => none
  | cs => some (Json.mkObj [("type", "oauth2"), ("flows", Json.mkObj (cs.map fun c =>
      match c with
      | .oauth2 f u r =>
        (["clientCredentials", "password"].getD f "implicit",
          Json.mkObj ([("tokenUrl", strings "https://example.com/token" u),
              ("scopes", Json.mkObj [])] ++
            (r.map fun r => ("refreshUrl", strings "https://example.com/refresh" r)).toList))
      | _ => ("x-unused", Json.null)))])

def reqJson (r : Req) : Json :=
  toJson (r.map fun alt => Json.mkObj (alt.map fun (name, scopes) =>
    (s!"s{name}", toJson (scopes.map fun x => s!"scope{x}")))).toArray

def optJson : Option Req → Json
  | none => Json.null
  | some r => reqJson r

/-- `{schemes, document, operation}`, the last two `null` where not written. -/
def sideJson (s : Side) : Json :=
  Json.mkObj [
    ("schemes", Json.mkObj (s.schemes.zipIdx.filterMap fun (cs, i) =>
      (schemeJson cs).map fun j => (s!"s{i}", j))),
    ("document", optJson s.document),
    ("operation", optJson s.operation)]

/-! ## Random sides -/

def genScheme : Gen (List Cred) := do
  pick [[], [.apiKey 0 0], [.apiKey 0 0], [.apiKey 1 0], [.apiKey 0 1], [.http 0], [.http 1],
    [.mutualTls], [.openId 0], [.openId 1], [.unknown (some 0)], [.unknown (some 1)],
    [.oauth2 0 0 none], [.oauth2 0 0 none], [.oauth2 0 1 none], [.oauth2 1 0 none],
    [.oauth2 0 0 (some 0)], [.oauth2 0 0 (some 1)],
    [.oauth2 0 0 none, .oauth2 1 0 none], [.oauth2 0 0 (some 0), .oauth2 1 1 none]]

/-- Distinct names in ascending order: an alternative is a JSON object. -/
def genAlt : Gen (List (Nat × List Nat)) := do
  let names ← pick [[], [0], [0], [1], [1], [2], [0, 1], [0, 1], [1, 2], [0, 1, 2]]
  names.mapM fun n => do return (n, ← pick [[], [], [0], [1], [0, 1], [1, 0, 1]])

def genReq : Gen Req := do many (← pick [0, 1, 1, 1, 2, 2, 3]) genAlt

def genOptReq : Gen (Option Req) := do
  if (← below 3) = 0 then return none
  return some (← genReq)

def genSide : Gen Side := do
  return ⟨← many 3 genScheme, ← genOptReq, ← genOptReq⟩

/-- One edit of a requirement: an alternative added in front, dropped, or
replaced, or the list turned round. -/
def editReq (r : Req) : Gen Req := do
  match ← below 4 with
  | 0 => return (← genAlt) :: r
  | 1 => return r.drop 1
  | 2 => return (← genAlt) :: r.drop 1
  | _ => return r.reverse

def edit (s : Side) : Gen Side := do
  match ← below 5 with
  | 0 | 1 =>
    let i ← below 3
    let c ← genScheme
    return { s with schemes := s.schemes.set i c }
  | 2 => return { s with document := ← s.document.mapM editReq }
  | 3 => return { s with operation := ← s.operation.mapM editReq }
  -- The operation writes out what it inherited, or the other way round.
  | _ => return { s with operation := s.document, document := s.operation }

def genPair : Gen (Side × Side) := do
  let old ← genSide
  match ← below 6 with
  | 0 => return (old, ← genSide)
  | 1 => return (old, ← edit (← edit old))
  | _ => return (old, ← edit old)

/-! ## The file -/

def rows : List (Side × Side) :=
  let on (cs : List Cred) (r : Option Req) : Side := ⟨[cs], none, r⟩
  let key := on [.apiKey 0 0] (some [[(0, [])]])
  let open' := on [.apiKey 0 0] none
  let token (scopes : List Nat) := on [.oauth2 0 0 none] (some [[(0, scopes)]])
  let flows (cs : List Cred) := on cs (some [[(0, [])]])
  [(open', key), (key, open'), (key, on [.apiKey 0 0] (some [])),
   (key, on [.apiKey 0 0] (some [[(0, [])], []])), (on [.apiKey 0 0] (some [[(0, [])], []]), key),
   (token [0], token [0, 1]), (token [0, 1], token [0]), (token [0, 1], token [1, 0, 1]),
   (key, flows [.apiKey 1 0]), (key, ⟨[[], [.apiKey 0 0]], none, some [[(1, [])]]⟩),
   (key, flows []), (flows [], key), (flows [], ⟨[[], []], none, some [[(1, [])]]⟩),
   (flows [.oauth2 0 0 none], flows [.oauth2 0 1 none]),
   (flows [.oauth2 0 0 none], flows [.oauth2 0 0 (some 0)]),
   (flows [.oauth2 0 0 (some 0)], flows [.oauth2 0 0 none]),
   (flows [.oauth2 0 0 none, .oauth2 1 0 none], flows [.oauth2 0 0 none]),
   (flows [.oauth2 0 0 none], flows [.oauth2 0 0 none, .oauth2 1 0 none]),
   (flows [.openId 0], flows [.openId 1]),
   (⟨[[.apiKey 0 0]], none, none⟩, ⟨[[.apiKey 0 0]], some [[(0, [])]], none⟩),
   (⟨[[.apiKey 0 0]], some [[(0, [])]], none⟩, ⟨[[.apiKey 0 0]], none, some [[(0, [])]]⟩)]

def seed : UInt64 := 0x5EC0280

def vectors : Vectors :=
  run seed do
    let pairs := rows ++ (← many 800 genPair)
    return {
      model := "Security"
      seed := seed
      notes := [
        "[surface, old, new]: the operation's surface and the two sides. schemes is the document's securitySchemes, document its security and operation the operation's own; null where it is not written.",
        "The output is the severity of the one security change, or null when none is reported.",
        "The rows of Security.security_rows and their neighbours, then 800 random pairs, most of them a side and one or two edits of it; each on both surfaces."
      ]
      fns := [
        { lean := "Security.verdict", rust := "diff::diff on an operation's security",
          cases := pairs.flatMap fun (old, new) => [Surface.path, .webhook].map fun s =>
            case (toJson #[toJson (Severity.surfaceName s), sideJson old, sideJson new])
              (match verdict s old new with
                | none => Json.null
                | some v => toJson (Severity.sevName v)) }
      ]
    }

end Vimanam.Oracle.Security
