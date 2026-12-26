/-
# Uses: endpoints, parameters, bodies and media types (#154, #167, #181)

Which schema positions of two documents are compared: endpoint matching on
`(METHOD, path)` over the Paths Object and the Webhooks Object (#167),
parameter pairing, bodies and responses, the direction inversion a webhook
needs, and the media-type matching `mediaKey`/`perMedia`/`mediaUses` with
their one-sided `MediaRec`s. Split out of `RefDiff.lean`; the module doc
there states the whole specification.
-/
import VimanamProofs.RefDiffJson
import VimanamProofs.RefDiffSchema

namespace Vimanam.RefDiff

open Vimanam.Severity (Severity)

/-! ## Spec pairs: uses -/

inductive Dir where
  | request
  | response
  deriving DecidableEq, Repr, Inhabited

def Dir.name : Dir → String
  | .request => "request"
  | .response => "response"

/-- The severity table's direction for a use's direction. -/
def Dir.toDirection : Dir → Vimanam.Severity.Direction
  | .request => .request
  | .response => .response

/-- One schema use of a matched endpoint: `METHOD path` plus `param:IN:NAME`,
`body` or `response:STATUS`, the last two followed by ` media:TYPE` when
the body or response is compared media type by media type (#154). -/
structure Use where
  id : String
  dir : Dir
  old : J
  new : J
  deriving Inhabited

def methods : List String := ["get", "put", "post", "delete", "options", "head", "patch", "trace"]

/-- The operation surface (#167): an operation of the Paths Object, or a
webhook (OAS 3.1.1 §4.8.1: a request the API provider initiates, which the
consumer implements). -/
inductive Surface where
  | path
  | webhook
  deriving DecidableEq, Repr, Inhabited

/-- An endpoint: method (upper case), path, operation, path-level parameters,
and the surface it came from. A webhook's `path` is its identity string
`webhooks/NAME` (§4.8.8 makes a path field name start with `/`, so the two
identities cannot collide), and it is not a URL template. -/
structure Endpoint where
  method : String
  path : String
  op : J
  pathParams : List J
  surface : Surface := .path

/-- Every operation of the document: the Paths Object's, then the Webhooks
Object's, each in spec order. `paths` filters `x-` keys, because §4.8.8 gives
that object a Specification Extensions clause; §4.8.1 defines `webhooks` as a
`Map[string, Path Item Object]` with none, so **every** key there is a
webhook, `x-newPet` included (#167). -/
def endpoints (doc : J) : List Endpoint :=
  let ofItem (surface : Surface) (path : String) (item : J) : List Endpoint :=
    let pp := match item.field? "parameters" with
      | some (.arr xs) => xs
      | _ => []
    methods.filterMap fun m =>
      (item.field? m).map fun op => ⟨m.toUpper, path, op, pp, surface⟩
  let paths :=
    match doc.field? "paths" with
    | some (.obj ps) =>
      ps.filter (fun (path, _) => !path.startsWith "x-") |>.flatMap fun (path, item) =>
        ofItem .path path item
    | _ => []
  let webhooks :=
    match doc.field? "webhooks" with
    | some (.obj ws) =>
      ws.flatMap fun (name, item) => ofItem .webhook ("webhooks/" ++ name) item
    | _ => []
  paths ++ webhooks

/-- Endpoint matching: exact `(METHOD, path)`. Move pairing (operationId,
`v<digits>` segments) only renames the use in Markdown and v2 output; the v1
records the harness compares never pair moves, so the model does not. A
webhook's identity (`webhooks/NAME`) cannot equal a path (§4.8.8: a path field
name starts with `/`), so the two surfaces never pair with each other. -/
def matchEndpoints (old new : List Endpoint) : List (Endpoint × Endpoint) :=
  old.filterMap fun o => (new.find? fun n => n.method == o.method && n.path == o.path).map (o, ·)

/-- A parameter's identity: `(name, in)`, each `""` when absent (serde
defaults). -/
def strOf : Option J → String
  | some (.str s) => s
  | _ => ""

def paramKey (p : J) : String × String := (strOf (p.field? "name"), strOf (p.field? "in"))

/-- `parser::dedup_parameters` over path-level then operation-level
parameters: one per `(name, in)`, in first-seen position, the last
declaration winning. -/
def params (e : Endpoint) : List J :=
  let ops := match e.op.field? "parameters" with
    | some (.arr xs) => xs
    | _ => []
  (e.pathParams ++ ops).foldl (fun acc p =>
    if acc.any (paramKey · == paramKey p) then
      acc.map fun q => if paramKey q == paramKey p then p else q
    else acc ++ [p]) []

/-- A typed `schema` field, as deserialised. -/
def schemaField? (j : J) : Option J := (j.field? "schema").bind fun
  | .null => none
  | s => some (schemaNorm s)

/-- What Swagger 2.0 writes beside a parameter's name
instead of a `schema`, as far as it is compared. -/
def inlineKeywords : List String :=
  ["type", "format", "items", "enum", "minimum", "exclusiveMinimum", "maximum",
   "exclusiveMaximum", "multipleOf", "minLength", "maxLength", "pattern", "minItems",
   "maxItems", "minProperties", "maxProperties", "uniqueItems"]

/-- `diff::parameter_schema_json`: the parameter's `schema`, else its inline
keywords (kept as written), else `null`; in either OpenAPI version. -/
def paramSchema (p : J) : J :=
  match schemaField? p with
  | some s => s
  | none =>
    match inlineKeywords.filterMap fun k => (p.field? k).map (k, ·) with
    | [] => .null
    | kvs => .obj kvs

/-- `diff::diff_parameter_pair`: both `schema`s when both parameters have
one, else each side's `parameter_schema_json`. -/
def paramPair (po pn : J) : J × J :=
  match schemaField? po, schemaField? pn with
  | some a, some b => (a, b)
  | _, _ => (paramSchema po, paramSchema pn)

/-- `markdown::response_schema`: the response's own `schema`, else the first
media type that has one. The schema a response is compared by when its
media types are not matched one by one (`perMedia`). -/
def responseSchema (r : J) : J :=
  match schemaField? r with
  | some s => s
  | none =>
    match r.field? "content" with
    | some (.obj media) => (media.findSome? fun (_, m) => schemaField? m).getD .null
    | _ => .null

/-- A body or response schema with the media type it is declared under
(`none`: Swagger 2, where a body parameter or a response `schema` names no
media type). -/
abbrev Media := Option String × J

/-- Optional whitespace (RFC 9110 `OWS`): a space or a tab. -/
def ows (c : Char) : Bool := c == ' ' || c == '\t'

/-- `s` without leading and trailing `OWS`. -/
def owsTrim (s : String) : String :=
  String.ofList ((s.toList.dropWhile ows).reverse.dropWhile ows).reverse

/-- ASCII lower case (`str::to_ascii_lowercase`; `Char.toLower` maps only
`A`-`Z`). -/
def asciiLower (s : String) : String := s.map Char.toLower

/-- One `;`-separated parameter of a media-type key, as matched: trimmed of
`OWS`, its name (before the first `=`) in ASCII lower case, its value as
written. -/
def mediaParam (seg : String) : String :=
  match (owsTrim seg).splitOn "=" with
  | n :: v :: rest => asciiLower n ++ "=" ++ "=".intercalate (v :: rest)
  | [n] => asciiLower n
  | [] => ""

/-- The key a media type is matched by (`diff::media_key`, #154 review):
RFC 9110 §8.3.1 makes the type, the subtype and parameter names
case-insensitive, and allows `OWS` around `;`. So the `type/subtype` is
trimmed and lower-cased, and each parameter is `mediaParam`; parameter
values (`charset=UTF-8`), wildcards (`*/*`, `application/*`) and the set and
order of parameters stay as written, so changing one is a removal plus an
addition (conservative). A `;` inside a quoted value is not special. -/
def mediaKey (s : String) : String :=
  match s.splitOn ";" with
  | t :: ps => ";".intercalate (asciiLower (owsTrim t) :: ps.map mediaParam)
  | [] => ""

/-- The matching key of an entry (`none` for no media type). -/
def Media.key (m : Media) : Option String := m.1.map mediaKey

/-- The first entry per matching key, in order (`diff::body_entries`,
`diff::response_entries`). -/
def dedupMedia (xs : List Media) : List Media :=
  xs.foldl (fun acc x => if acc.any (·.key == x.key) then acc else acc ++ [x]) []

/-- The endpoint's request bodies (#154): every declared `in: body`
parameter (no media type), then the parser's synthetic body parameter per
`requestBody.content` entry, in spec order, one per media type (the first
wins); each schema `null` when the media type has none. -/
def bodies (e : Endpoint) : List Media :=
  let declared := ((params e).filter (·.field? "in" == some (.str "body"))).map fun p =>
    ((none : Option String), (schemaField? p).getD .null)
  let content := match (e.op.field? "requestBody").bind (·.field? "content") with
    | some (.obj ms) => ms.map fun (k, m) => (some k, (schemaField? m).getD .null)
    | _ => []
  dedupMedia (declared ++ content)

/-- A response's media types (#154): its own `schema` (no media type), else
every `content` entry in spec order; each schema `null` when the media type
has none. -/
def responseMedia (r : J) : List Media :=
  match schemaField? r with
  | some s => [(none, s)]
  | none =>
    match r.field? "content" with
    | some (.obj ms) => dedupMedia (ms.map fun (k, m) => (some k, (schemaField? m).getD .null))
    | _ => []

/-- Whether a body's or response's two sides are compared media type by
media type, matched by `mediaKey` (#154; `diff::per_media`). They are not,
and the one schema of each side is compared as before #154 (the first body,
or `responseSchema`), when a side names no media type (Swagger 2, so a
2-to-3 migration still compares its schemas), when a side has no media type
at all (a response that gained or lost its whole body: one root change), or
when each side has exactly one and it is the same one (by `mediaKey`: a
respelling such as `application/json` to `Application/JSON` is the same
media type, and reports nothing). So a spec whose
bodies and responses keep their single media type reports exactly what it
reported before. -/
def perMedia (o n : List Media) : Bool :=
  !((o ++ n).any (·.1.isNone)) && !o.isEmpty && !n.isEmpty &&
    !(o.length == 1 && n.length == 1 && o.map Media.key == n.map Media.key)

/-- The media types of `o` that `n` also has (by `mediaKey`), in `o`'s
order, with both schemas, named as the old side writes them. -/
def mediaPairs (o n : List Media) : List (String × J × J) :=
  o.filterMap fun x@(k, a) => k.bind fun k =>
    (n.find? (·.key == x.key)).map fun (_, b) => (k, a, b)

/-- The media types of `a` that `b` lacks (by `mediaKey`), in `a`'s order,
as `a` writes them. -/
def mediaOnly (a b : List Media) : List String :=
  a.filterMap fun x@(k, _) => k.bind fun k => if b.any (·.key == x.key) then none else some k

/-- A media type one side of a matched body or response lacks (#154). -/
structure MediaRec where
  /-- The body or response: `METHOD path body` or `METHOD path response:STATUS`. -/
  use : String
  dir : Dir
  mediaType : String
  /-- Added (only the new side has it), else removed. -/
  added : Bool
  deriving BEq, Inhabited, Repr

/-- `diff::severity` on the record (`Severity.lean`'s media-type rows). No
surface is needed (#167): the four rows are identical for a path operation and
for a webhook (added Non-breaking, removed Breaking), so only `dir` decides
which pair of them applies. -/
def MediaRec.severity (r : MediaRec) : Severity :=
  Severity.severity <| match r.dir, r.added with
    | .request, true => .requestMediaTypeAdded
    | .request, false => .requestMediaTypeRemoved
    | .response, true => .responseMediaTypeAdded
    | .response, false => .responseMediaTypeRemoved

/-- One matched body or response: its schema uses (one, or one per shared
media type, `id` suffixed ` media:TYPE`) and its one-sided media types,
removals in old order then additions in new order. -/
def mediaUses (id : String) (dir : Dir) (o n : List Media) (single : J × J) :
    List Use × List MediaRec :=
  if perMedia o n then
    ((mediaPairs o n).map fun (k, a, b) =>
        ({ id := s!"{id} media:{k}", dir, old := canon a, new := canon b } : Use),
      (mediaOnly o n).map (fun k => { use := id, dir, mediaType := k, added := false }) ++
        (mediaOnly n o).map (fun k => { use := id, dir, mediaType := k, added := true }))
  else ([{ id, dir, old := canon single.1, new := canon single.2 }], [])

/-- `diff::diff_parameters`' pairing of non-body parameters: by `(name, in)`,
then a parameter that left one location for another under the same name,
when the name is unambiguous among the removed ones and has one unpaired
candidate among the added ones (a location change; its schema is still
compared, under the new location). -/
def pairParams (old new : List J) : List (J × J) :=
  let byKey := old.filterMap fun po => (new.find? (paramKey · == paramKey po)).map (po, ·)
  let removed := old.filter fun po => !(new.any (paramKey · == paramKey po))
  let added := new.filter fun pn => !(old.any (paramKey · == paramKey pn))
  let (moved, _) := removed.foldl (fun (acc, paired) po =>
    let name := (paramKey po).1
    let sameName := (removed.filter fun q => (paramKey q).1 == name).length
    let cands := (List.range added.length).filter fun i =>
      (paramKey added[i]!).1 == name && !paired.contains i
    match cands with
    | [i] => if sameName == 1 then (acc ++ [(po, added[i]!)], paired ++ [i]) else (acc, paired)
    | _ => (acc, paired)) (([] : List (J × J)), ([] : List Nat))
  byKey ++ moved

/-- Every schema use of one matched endpoint pair, as deserialised,
canonicalised, and its one-sided media types (#154).

**Direction (#167).** A webhook's `requestBody` and `parameters` are produced
by the API provider and must be accepted by the consumer, so they behave as a
**response**; its `responses` are sent by the consumer, so they behave as a
**request** (formal/README.md, "Webhooks (#167)"). The direction is per use,
and both endpoints of a pair agree on it because identity decides the surface:
a path starts with `/` (§4.8.8) and `webhooks/` does not.

`MediaRec` needs no surface: the four media-type rows of `Severity.lean` are
identical in both columns (added Non-breaking, removed Breaking), so a webhook
body's media types keep their verdicts and only the `dir` they are reported
under changes. -/
def endpointUses (eo en : Endpoint) : List Use × List MediaRec :=
  let ep := s!"{en.method} {en.path}"
  -- The provider writes the body and the parameters; the consumer writes the
  -- responses. A path operation is the other way round.
  let bodyDir : Dir := if en.surface == .webhook then .response else .request
  let respDir : Dir := if en.surface == .webhook then .request else .response
  let nonBody (e : Endpoint) := (params e).filter fun p => p.field? "in" != some (.str "body")
  let ps := (pairParams (nonBody eo) (nonBody en)).map fun (po, pn) =>
    let (so, sn) := paramPair po pn
    ({ id := s!"{ep} param:{(paramKey pn).2}:{(paramKey pn).1}"
       dir := bodyDir, old := canon so, new := canon sn } : Use)
  let body : List Use × List MediaRec :=
    match bodies eo, bodies en with
    | bo@(b :: _), bn@(c :: _) => mediaUses s!"{ep} body" bodyDir bo bn (b.2, c.2)
    | _, _ => ([], [])
  let resp : List (List Use × List MediaRec) :=
    match eo.op.field? "responses", en.op.field? "responses" with
    | some (.obj ro), some (.obj rn) =>
      ro.filterMap fun (status, r) =>
        (rn.lookup status).map fun r' =>
          mediaUses s!"{ep} response:{status}" respDir (responseMedia r) (responseMedia r')
            (responseSchema r, responseSchema r')
    | _, _ => []
  (((ps ++ body.1 ++ resp.flatMap (·.1))).filter fun u => !(u.old.isNull && u.new.isNull),
    body.2 ++ resp.flatMap (·.2))

/-- Every schema use of every matched endpoint, as deserialised,
canonicalised. -/
def uses (oldDoc newDoc : J) : List Use :=
  (matchEndpoints (endpoints oldDoc) (endpoints newDoc)).flatMap fun (eo, en) =>
    (endpointUses eo en).1

/-- Every one-sided media type of every matched body and response (#154). -/
def mediaChanges (oldDoc newDoc : J) : List MediaRec :=
  (matchEndpoints (endpoints oldDoc) (endpoints newDoc)).flatMap fun (eo, en) =>
    (endpointUses eo en).2

end Vimanam.RefDiff
