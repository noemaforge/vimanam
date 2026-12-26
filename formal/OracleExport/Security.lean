/-
# Oracle vectors for `Security.lean`

`Security.verdict` against the whole comparison: the Rust test builds an
OpenAPI document with one operation from each side, compares the two with
`diff::diff`, and expects the model's severity for the one security change, or
none (`null`). Reading the schemes, writing flows out, normalising and rating
are all replayed.

The inputs are the cases `Security.security_rows` and `Security.name_rows`
prove, then random sides. Most random pairs are a side and a small edit of it,
because two unrelated sides are nearly always Breaking. A second family renames,
splits and merges schemes with one definition, some with an extension that
differs, and some with a name that another operation uses or that is not
declared.
-/
import VimanamProofs.Security
import OracleExport.Severity

namespace Vimanam.Oracle.Security

open Lean Vimanam.Severity Vimanam.Security Vimanam.Oracle

instance : Inhabited Cred := ⟨.mutualTls⟩

def strings (kind : String) (n : Nat) : Json := toJson s!"{kind}{n}"

/-- What is compared of a scheme's definition, `none` when it is not declared. -/
def credJson : List Cred → Option Json
  | [.apiKey l n] => some (Json.mkObj [("type", "apiKey"),
      ("in", toJson (["header", "query", "cookie"].getD l "header")), ("name", strings "key" n)])
  | [.http s f] => some (Json.mkObj ([("type", ("http" : Json)),
      ("scheme", toJson (["basic", "bearer"].getD s "digest"))] ++
        (if f = 0 then [] else [("bearerFormat", strings "format" f)])))
  | [.mutualTls] => some (Json.mkObj [("type", "mutualTLS")])
  | [.openId u] => some (Json.mkObj [("type", "openIdConnect"),
      ("openIdConnectUrl", strings "https://example.com/oidc" u)])
  | [.unknown (some d)] => some (Json.mkObj [("type", strings "custom" d)])
  | [.unknown none] | [] => none
  | cs => some (Json.mkObj [("type", "oauth2"), ("flows", Json.mkObj (cs.map fun c =>
      match c with
      | .oauth2 f u r =>
        (["clientCredentials", "password"].getD f "implicit",
          Json.mkObj ([("scopes", Json.mkObj [])] ++
            (u.map fun u => ("tokenUrl", strings "https://example.com/token" u)).toList ++
            (r.map fun r => ("refreshUrl", strings "https://example.com/refresh" r)).toList))
      | _ => ("x-unused", Json.null)))])

/-- A scheme's definition. All that is not compared is an extension. -/
def schemeJson (s : Scheme) : Option Json :=
  (credJson s.credentials).map fun j =>
    if s.rest = 0 then j else j.setObjVal! "x-note" (strings "note" s.rest)

def reqJson (r : Req) : Json :=
  toJson (r.map fun alt => Json.mkObj (alt.map fun (name, scopes) =>
    (s!"s{name}", toJson (scopes.map fun x => s!"scope{x}")))).toArray

def optJson : Option Req → Json
  | none => Json.null
  | some r => reqJson r

/-- `{schemes, document, operation, elsewhere}`: `document` and `operation` are
`null` where not written, `elsewhere` is the requirement of another operation. -/
def sideJson (s : Side) : Json :=
  Json.mkObj [
    ("schemes", Json.mkObj (s.schemes.zipIdx.filterMap fun (cs, i) =>
      (schemeJson cs).map fun j => (s!"s{i}", j))),
    ("document", optJson s.document),
    ("operation", optJson s.operation),
    ("elsewhere", reqJson (s.elsewhere.map fun name => [(name, [])]))]

/-! ## Random sides -/

def genCreds : Gen (List Cred) := do
  pick [[], [.apiKey 0 0], [.apiKey 0 0], [.apiKey 1 0], [.apiKey 0 1], [.http 0 0], [.http 1 0],
    [.http 1 1], [.mutualTls], [.openId 0], [.openId 1], [.unknown (some 0)], [.unknown (some 1)],
    [.oauth2 0 (some 0) none], [.oauth2 0 (some 0) none], [.oauth2 0 (some 1) none], [.oauth2 0 none none], [.oauth2 1 (some 0) none],
    [.oauth2 0 (some 0) (some 0)], [.oauth2 0 (some 0) (some 1)],
    [.oauth2 0 (some 0) none, .oauth2 1 (some 0) none], [.oauth2 0 (some 0) (some 0), .oauth2 1 (some 1) none]]

/-- Mostly without fields that are not compared. -/
def genScheme : Gen Scheme := do
  return ⟨← genCreds, ← pick [0, 0, 0, 1]⟩

/-- Distinct names in ascending order: an alternative is a JSON object. -/
def genAlt : Gen (List (Nat × List Nat)) := do
  let names ← pick [[], [0], [0], [1], [1], [2], [0, 1], [0, 1], [1, 2], [0, 1, 2]]
  names.mapM fun n => do return (n, ← pick [[], [], [0], [1], [0, 1], [1, 0, 1]])

def genReq : Gen Req := do many (← pick [0, 1, 1, 1, 2, 2, 3]) genAlt

def genOptReq : Gen (Option Req) := do
  if (← below 3) = 0 then return none
  return some (← genReq)

def genSide : Gen Side := do
  return ⟨← many 3 genScheme, ← genOptReq, ← genOptReq, []⟩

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

/-- Five names, of which each document declares some, all but a few with one
definition, and small requirements of up to three schemes, some with scopes:
renames, splits and merges, and alternatives that need several schemes when a
caller has too few. Now and then a requirement uses a name that is not declared,
or another operation uses one. -/
def genNamed : Gen (Side × Side) := do
  let usual ← pick [[.http 1 0], [.apiKey 0 0], [.oauth2 0 (some 0) none],
    [.oauth2 0 (some 0) none, .oauth2 1 (some 0) none], [.oauth2 0 none none], [.unknown (some 0)]]
  let side : Gen Side := do
    let schemes ← many 5 do
      match ← below 8 with
      | 0 | 1 | 2 | 3 => return .of []
      | 4 => genScheme
      | 5 => return ⟨usual, 1⟩
      | _ => return .of usual
    let anyName := (← below 8) = 0
    let names := (List.range 5).filter fun n => anyName || declared schemes n
    let withScopes := (← below 3) = 0
    let alt : Gen (List (Nat × List Nat)) := do
      let some' ← many (← pick [1, 1, 2, 3]) (pick (if names.isEmpty then [0, 1] else names))
      ((List.range 5).filter some'.contains).mapM fun n => do
        return (n, ← if withScopes then pick [[], [0], [1], [0, 1]] else pure [])
    let elsewhere ← if (← below 4) = 0 then many 1 (below 5) else pure []
    return ⟨schemes, none, some (← many (← pick [1, 1, 2]) alt), elsewhere⟩
  return (← side, ← side)

/-! ## The file -/

def rows : List (Side × Side) :=
  let on (cs : List Cred) (r : Option Req) : Side := ⟨[.of cs], none, r, []⟩
  let key := on [.apiKey 0 0] (some [[(0, [])]])
  let open' := on [.apiKey 0 0] none
  let token (scopes : List Nat) := on [.oauth2 0 (some 0) none] (some [[(0, scopes)]])
  let flows (cs : List Cred) := on cs (some [[(0, [])]])
  [(open', key), (key, open'), (key, on [.apiKey 0 0] (some [])),
   (key, on [.apiKey 0 0] (some [[(0, [])], []])), (on [.apiKey 0 0] (some [[(0, [])], []]), key),
   (token [0], token [0, 1]), (token [0, 1], token [0]), (token [0, 1], token [1, 0, 1]),
   (key, flows [.apiKey 1 0]), (key, ⟨[.of [], .of [.apiKey 0 0]], none, some [[(1, [])]], []⟩),
   (key, flows []), (flows [], key), (flows [], ⟨[.of [], .of []], none, some [[(1, [])]], []⟩),
   (flows [.oauth2 0 (some 0) none], flows [.oauth2 0 (some 1) none]),
   (flows [.oauth2 0 (some 0) none], flows [.oauth2 0 (some 0) (some 0)]),
   (flows [.oauth2 0 (some 0) (some 0)], flows [.oauth2 0 (some 0) none]),
   (flows [.oauth2 0 (some 0) none, .oauth2 1 (some 0) none], flows [.oauth2 0 (some 0) none]),
   (flows [.oauth2 0 (some 0) none], flows [.oauth2 0 (some 0) none, .oauth2 1 (some 0) none]),
   (flows [.openId 0], flows [.openId 1]),
   (⟨[.of [.apiKey 0 0]], none, none, []⟩, ⟨[.of [.apiKey 0 0]], some [[(0, [])]], none, []⟩),
   (⟨[.of [.apiKey 0 0]], some [[(0, [])]], none, []⟩, ⟨[.of [.apiKey 0 0]], none, some [[(0, [])]], []⟩)]

/-- The rows of `Security.name_rows`. -/
def nameRows : List (Side × Side) :=
  let bearer (rest : Nat) : Scheme := ⟨[.http 1 0], rest⟩
  let only (names : List Nat) (r : Req) : Side :=
    ⟨(List.range 4).map fun n => if n ∈ names then bearer 0 else .of [], none, some r, []⟩
  let one (n : Nat) (scheme : Scheme) : Side :=
    ⟨(List.range 2).map fun m => if m = n then scheme else .of [], none, some [[(n, [])]], []⟩
  let user : List (Nat × List Nat) := [(0, [])]
  let admin : List (Nat × List Nat) := [(1, [])]
  let third : List (Nat × List Nat) := [(2, [])]
  [(only [0, 1] [user], only [0, 1] [admin]),
   (only [0, 1] [user], only [0, 1] [user ++ admin]),
   (only [0, 1] [user, admin], only [0, 1] [admin]),
   (only [0, 1] [user], only [1] [admin]), (only [0] [user], only [1] [admin]),
   (only [0, 1] [user], only [2] [third]), (only [0] [user], only [1, 2] [admin]),
   (only [0] [user], only [1, 2] []), (only [0, 1] [user ++ admin], only [2] [third]),
   (one 0 (bearer 1), one 1 (bearer 1)), (one 0 (bearer 0), one 1 (bearer 1)),
   (one 0 (bearer 1), one 1 (bearer 2)), (one 0 (bearer 0), one 0 (bearer 1)),
   (only [0] [user], ⟨[.of [], bearer 0, bearer 1], none, some [admin], []⟩),
   (only [0] [user], ⟨[.of [], bearer 0, bearer 1], none, some [third], []⟩),
   (only [0] [user], only [1, 2] [admin ++ third]), (only [1, 2] [admin ++ third], only [0] [user]),
   (only [0] [user], only [1, 2] [admin, third]),
   (one 0 (.of [.http 1 0]), one 1 (.of [.http 1 1])),
   (one 0 (.of [.openId 0]), one 1 (.of [.openId 1])),
   (one 0 (.of [.oauth2 0 none none]), one 1 (.of [.oauth2 0 none none])),
   ({ only [0] [user] with elsewhere := [1] }, only [1] [admin]),
   (only [0] [user], { only [1] [admin] with elsewhere := [0] }),
   ({ only [0] [user] with elsewhere := [0] }, { only [1] [admin] with elsewhere := [1] }),
   ({ only [0] [user] with document := some [admin] }, only [1] [admin]),
   (only [0] [user, admin], only [1] [admin])]

def seed : UInt64 := 0x5EC0280

def vectors : Vectors :=
  run seed do
    let pairs := rows ++ nameRows ++ (← many 800 genPair) ++ (← many 900 genNamed)
    return {
      model := "Security"
      seed := seed
      notes := [
        "[surface, old, new]: the operation's surface and the two sides. schemes is the document's securitySchemes, document its security and operation the operation's own; null where it is not written. elsewhere is the security of a second operation, which is not compared.",
        "The output is the severity of the one security change, or null when none is reported.",
        "The rows of Security.security_rows and Security.name_rows and their neighbours, then 800 random pairs, most of them a side and one or two edits of it, then 900 pairs of sides whose schemes mostly share one definition; each on both surfaces."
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
