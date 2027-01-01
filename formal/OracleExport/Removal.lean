/- Generated input pairs for the CLI deprecation overlay. The ordinary
adapter oracles exercise base verdicts; these pairs exercise policy evidence
and make each guard observable independently. -/
import OracleExport.Severity
import VimanamProofs.Protobuf

open Lean Vimanam.Severity
namespace Vimanam.Oracle.Removal

def dates : RemovalNotice := ⟨30, some 1, some 31⟩

structure Args where
  days : Nat := 30
  oldDate : Option String := some "2024-02-01"
  evaluationDate : Option String := some "2024-03-02"
  notice : Option RemovalNotice := some dates
  excludeExtension : Option String := none

def Args.json (a : Args) : Json := Json.mkObj [
  ("days", if a.notice.isSome then toJson a.days else Json.null),
  ("old_date", toJson a.oldDate), ("evaluation_date", toJson a.evaluationDate),
  ("exclude_extension", toJson a.excludeExtension)]

def pair (name ext old new target : String) (args : Args) (base expected : Severity)
    (exact : Bool := false) (gate : Option Nat := none) : Json :=
  case (Json.mkObj [("name", toJson name), ("extension", toJson ext),
    ("old", toJson old), ("new", toJson new), ("target", toJson target),
    ("args", args.json), ("exact", toJson exact)])
    (Json.mkObj [("base", toJson (Oracle.Severity.sevName base)),
      ("severity", toJson (Oracle.Severity.sevName expected)), ("gate", toJson gate)])

def oas (paths : String) : String :=
  "{\"openapi\":\"3.1.0\",\"info\":{\"title\":\"Test\",\"version\":\"1\"},\"paths\":{" ++
    paths ++ "}}"

def operation (path extra : String) : String :=
  (toJson path).compress ++ ":{\"get\":{\"responses\":{\"200\":{\"description\":\"ok\"}}" ++
    extra ++ "}}"

def endpointCase (name : String) (args : Args) (deprecated : Bool) (extra := "") : Json :=
  let old := oas (operation "/old" ((if deprecated then ",\"deprecated\":true" else "") ++ extra))
  let verdict := openApiRemovalSeverity args.notice true (.present deprecated) .absent
    (.endpointRemoved deprecated)
  pair name "json" old (oas "") "endpoint_removed" args .breaking verdict false
    (some (if verdict == .breaking then 3 else 0))

def param (extra : String) : String :=
  ",\"parameters\":[{\"name\":\"old\",\"in\":\"query\",\"schema\":{\"type\":\"string\"}" ++
    extra ++ "}]"

def paramCase (name marker : String) (exactEvidence : Bool) : Json :=
  let old := oas (operation "/old" (param marker))
  let new := oas (operation "/old" "")
  let result := openApiRemovalSeverity (some dates) exactEvidence (.present true) .absent
    .parameterRemoved
  pair name "json" old new "parameter_removed" {} .breaking result false
    (some (if result == .breaking then 3 else 0))

def graphql (name old new target : String) (kind : GraphqlRemoval)
    (deprecated : Bool := true) : Json :=
  let verdict := graphqlRemovalSeverity (some dates) kind (.present deprecated) .absent .breaking
  pair name "graphql" old new target {} .breaking verdict false
    (some (if verdict == .breaking then 3 else 0))

def proto (name old new target : String) (subject : Vimanam.Protobuf.RemovalSubject)
    (deprecated : Bool) (gate : Nat) : Json :=
  let header := "syntax = \"proto2\"; package api; "
  let old := header ++ old
  let new := header ++ new
  let impacts := match subject with
    | .rpc => (Vimanam.Protobuf.classify false .operationRemoved .other).2
    | _ => [Vimanam.Protobuf.Impact.source]
  let expected := Vimanam.Protobuf.removalVerdict (some dates) subject (.present deprecated)
    .absent .breaking impacts
  let verdict := if expected == .review then Severity.review else Severity.breaking
  pair name "proto" old new target {} .breaking verdict false (some gate)


def queryParam := "{\"name\":\"old\",\"in\":\"query\",\"deprecated\":true,\"schema\":{\"type\":\"string\"}}"
def headerParam := "{\"name\":\"old\",\"in\":\"header\",\"schema\":{\"type\":\"string\"}}"

def schemaWithParams (params : List String) : String :=
  oas (operation "/old" (",\"parameters\":[" ++ ",".intercalate params ++ "]"))

def parameterFixture (name old new : String) (direct marked : Bool) : Json :=
  let result := openApiRemovalSeverity (some dates) direct (.present marked) .absent .parameterRemoved
  pair name "json" old new "parameter_removed" {} .breaking result false
    (some (if result == .breaking then 3 else 0))

def introQuery (marked : Bool) (old : Bool) : String :=
  let field (name : String) (deprecated : Bool) :=
    Json.mkObj [("name", toJson name), ("args", toJson (#[] : Array Json)),
      ("type", Json.mkObj [("kind", toJson "SCALAR"), ("name", toJson "Int")]),
      ("isDeprecated", toJson deprecated)]
  let fields := (if old then [field "old" marked] else []) ++ [field "keep" false]
  (Json.mkObj [("__schema", Json.mkObj [("queryType", Json.mkObj [("name", toJson "Query")]),
    ("types", toJson #[Json.mkObj [("kind", toJson "OBJECT"), ("name", toJson "Query"),
      ("fields", toJson fields)]])])]).compress


def sharedDoc (markedProperty : Bool) : String :=
  let fields := if markedProperty then "{\"old\":{\"type\":\"string\",\"deprecated\":true}}" else "{}"
  let inlineSchema := "{\"type\":\"object\",\"properties\":" ++ fields ++ "}"
  let shared := "{\"$ref\":\"#/components/schemas/Shared\"}"
  let content (schema : String) := "\"content\":{\"application/json\":{\"schema\":" ++ schema ++ "}}"
  let paths := "\"/same\":{\"post\":{\"requestBody\":{" ++ content shared ++ "},\"responses\":{" ++
    "\"200\":{\"description\":\"ok\"," ++ content shared ++ "}," ++
    "\"400\":{\"description\":\"err\"," ++ content ("{\"not\":" ++ inlineSchema ++ "}") ++ "}}}}"
  (oas paths).dropEnd 1 |>.toString |> fun schema =>
    schema ++ ",\"components\":{\"schemas\":{\"Shared\":" ++ inlineSchema ++ "}}}"

def templateRename (name oldPath newPath : String) : Json :=
  let pathParam (paramName : String) := ",\"parameters\":[{\"name\":" ++ (toJson paramName).compress ++
    ",\"in\":\"path\",\"required\":true,\"schema\":{\"type\":\"string\"}}]"
  let old := oas (operation oldPath (",\"deprecated\":true" ++ pathParam "id"))
  let new := oas (operation newPath (pathParam "widgetId"))
  pair name "json" old new "endpoint_removed" {} .breaking
    (openApiRemovalSeverity (some dates) false (.present true) .absent (.endpointRemoved true))
    false (some 3)

def mandatoryCases : List Json := [
  endpointCase "mature-leap-day-boundary" {} true,
  endpointCase "policy-off" { notice := none, oldDate := none, evaluationDate := none } true,
  endpointCase "old-deprecation-missing" {} false,
  endpointCase "non-native-sunset" {} false ",\"x-sunset\":\"2020-01-01\"",
  endpointCase "missing-old-date" { oldDate := none, notice := some ⟨30, none, some 31⟩ } true,
  endpointCase "missing-evaluation-date"
    { evaluationDate := none, notice := some ⟨30, some 1, none⟩ } true,
  endpointCase "premature"
    { evaluationDate := some "2024-03-01", notice := some ⟨30, some 1, some 30⟩ } true,
  endpointCase "reversed-dates"
    { evaluationDate := some "2024-01-01", notice := some ⟨30, some 1, some 0⟩ } true,
  let args : Args := {}
  let old := oas (operation "/old" ",\"deprecated\":true,\"operationId\":\"route\"")
  let new := oas (operation "/new" ",\"operationId\":\"route\"")
  pair "move" "json" old new "endpoint_moved" args .breaking
    (openApiRemovalSeverity args.notice true (.present true) .absent .endpointMoved) false (some 3),
  let args : Args := {}
  let old := oas (operation "/old" ",\"deprecated\":true,\"operationId\":\"route\"")
  let new := oas (operation "/new" ",\"operationId\":\"route\"")
  pair "move-in-exact-mode" "json" old new "endpoint_removed" args .breaking
    (openApiRemovalSeverity args.notice false (.present true) .absent (.endpointRemoved true))
    true (some 3),
  let args : Args := {}
  let old := oas (operation "/old" ",\"deprecated\":true,\"operationId\":\"route\"")
  let new := oas (operation "/new1" ",\"operationId\":\"route\"" ++ "," ++
    operation "/new2" ",\"operationId\":\"route\"")
  pair "ambiguous-operation-id-move" "json" old new "endpoint_removed" args .breaking
    (openApiRemovalSeverity args.notice false (.present true) .absent (.endpointRemoved true))
    false (some 3),
  let args : Args := {}
  let old := oas (operation "/old" ",\"deprecated\":true,\"operationId\":\"route\"" ++ "," ++
    operation "/existing" ",\"operationId\":\"previous\"")
  let new := oas (operation "/existing" ",\"operationId\":\"route\"")
  pair "operation-id-reused-at-existing-coordinate" "json" old new "endpoint_removed" args .breaking
    (openApiRemovalSeverity args.notice false (.present true) .absent (.endpointRemoved true))
    false (some 3),
  let args : Args := { excludeExtension := some "x-internal=true" }
  let old := oas (operation "/old" ",\"deprecated\":true,\"operationId\":\"route\"" ++ "," ++
    operation "/existing" ",\"operationId\":\"previous\",\"x-internal\":true")
  let new := oas (operation "/existing" ",\"operationId\":\"route\",\"x-internal\":true")
  pair "operation-id-reused-at-excluded-coordinate" "json" old new "endpoint_removed" args .breaking
    (openApiRemovalSeverity args.notice false (.present true) .absent (.endpointRemoved true))
    false (some 3),
  let args : Args := { excludeExtension := some "x-internal=true" }
  let old := oas (operation "/old" (",\"operationId\":\"route\",\"parameters\":[" ++ queryParam ++ "]"))
  let new := oas (operation "/old" ",\"operationId\":\"replacement\",\"x-internal\":true" ++
    "," ++ operation "/new" ",\"operationId\":\"route\"")
  pair "parameter-on-operation-moved-after-filtering" "json" old new "parameter_removed" args .breaking
    (openApiRemovalSeverity args.notice false (.present true) .absent .parameterRemoved)
    false (some 3),
  let old := oas (operation "/old" (",\"operationId\":\"route\",\"parameters\":[" ++ queryParam ++ "]"))
  let new := oas (operation "/old" ",\"operationId\":\"replacement\"" ++ "," ++
    operation "/new" (",\"operationId\":\"route\",\"parameters\":[" ++ queryParam ++ "]"))
  pair "parameter-on-operation-id-reused-at-another-coordinate" "json" old new
    "parameter_removed" {} .breaking
    (openApiRemovalSeverity (some dates) false (.present true) .absent .parameterRemoved)
    false (some 3),
  let old := oas (operation "/old" (",\"operationId\":\"route\",\"parameters\":[" ++ queryParam ++ "]"))
  let new := oas (operation "/old" ",\"operationId\":\"route\"" ++ "," ++
    operation "/new" (",\"operationId\":\"route\",\"parameters\":[" ++ queryParam ++ "]"))
  pair "parameter-with-id-held-at-both-coordinates" "json" old new
    "parameter_removed" {} .breaking
    (openApiRemovalSeverity (some dates) false (.present true) .absent .parameterRemoved)
    false (some 3),
  let old := oas (operation "/old" (",\"operationId\":\"route\",\"parameters\":[" ++ queryParam ++ "]"))
  let new := oas (operation "/old" ",\"operationId\":\"route\"")
  pair "parameter-on-operation-id-unchanged-at-same-coordinate" "json" old new
    "parameter_removed" {} .breaking
    (openApiRemovalSeverity (some dates) true (.present true) .absent .parameterRemoved)
    false (some 0),
  let old := oas (operation "/old" (",\"operationId\":\"route\",\"parameters\":[" ++ queryParam ++ "]"))
  let new := oas (operation "/old" ",\"operationId\":\"replacement\"")
  pair "parameter-on-operation-id-renamed-at-same-coordinate" "json" old new
    "parameter_removed" {} .breaking
    (openApiRemovalSeverity (some dates) true (.present true) .absent .parameterRemoved)
    false (some 3),
  let old := oas (operation "/old" (",\"operationId\":\"\",\"parameters\":[" ++ queryParam ++ "]"))
  let new := oas (operation "/old" ",\"operationId\":\"\"" ++ "," ++
    operation "/new" ",\"operationId\":\"\"")
  pair "empty-operation-id-does-not-suggest-a-parameter-move" "json" old new
    "parameter_removed" {} .breaking
    (openApiRemovalSeverity (some dates) true (.present true) .absent .parameterRemoved)
    false (some 0),
  let args : Args := {}
  let old := oas (operation "/v1/route" ",\"deprecated\":true")
  let new := oas (operation "/v2/route" "" ++ "," ++ operation "/v3/route" "")
  pair "ambiguous-version-move" "json" old new "endpoint_removed" args .breaking
    (openApiRemovalSeverity args.notice false (.present true) .absent (.endpointRemoved true))
    false (some 3),
  templateRename "template-parameter-rename" "/widgets/{id}" "/widgets/{widgetId}",
  templateRename "version-and-template-parameter-rename" "/v1/widgets/{id}" "/v2/widgets/{widgetId}",
  let args : Args := {}
  let target := operation "/target" ",\"deprecated\":true"
  let old := oas (target ++ ",\"/alias\":{\"$ref\":\"#/paths/~1target\"}")
  pair "old-referenced-path-operation" "json" old (oas target) "endpoint_removed" args .breaking
    (openApiRemovalSeverity args.notice false (.present true) .absent (.endpointRemoved true))
    false (some 3),
  let args : Args := {}
  let old := oas (operation "/old" ",\"deprecated\":true")
  let new := oas "\"/old\":{\"$ref\":\"#/components/pathItems/Missing\"}"
  pair "new-referenced-path-operation" "json" old new "endpoint_removed" args .breaking
    (openApiRemovalSeverity args.notice false (.present true) .absent (.endpointRemoved true))
    false (some 3),
  let args : Args := {}
  pair "swap-addition" "json" (oas "") (oas (operation "/old" ",\"deprecated\":true"))
    "endpoint_added" args .nonBreaking
    (removalSeverity args.notice true .absent (.present true) .nonBreaking) false (some 0),
  let args : Args := {}
  pair "same-change-deprecation" "json" (oas (operation "/old" ""))
    (oas (operation "/old" ",\"deprecated\":true")) "deprecated_changed" args .nonBreaking
    (openApiRemovalSeverity args.notice true (.present false) (.present true) (.deprecatedChanged true))
    false (some 0),
  paramCase "local-parameter" ",\"deprecated\":true" true,
  paramCase "parameter-schema-is-not-parameter"
    ",\"x-sunset\":\"2020-01-01\"" false,
  parameterFixture "existing-same-name-other-location" (schemaWithParams [queryParam, headerParam])
    (schemaWithParams [headerParam]) true true,
  parameterFixture "path-inherited-parameter"
    (oas ("\"/old\":{\"parameters\":[" ++ queryParam ++ "],\"get\":{}}"))
    (oas (operation "/old" "")) true true,
  parameterFixture "path-annotation-shadowed-by-operation"
    (oas ("\"/old\":{\"parameters\":[" ++ queryParam ++ "],\"get\":{\"parameters\":[" ++
      queryParam.replace "\"deprecated\":true" "\"deprecated\":false" ++ "]}}"))
    (oas (operation "/old" "")) true false,
  parameterFixture "parameter-schema-deprecation"
    (schemaWithParams [queryParam.replace "\"deprecated\":true,\"schema\":{\"type\":\"string\"}"
      "\"schema\":{\"type\":\"string\",\"deprecated\":true}"])
    (schemaWithParams []) true false,
  parameterFixture "ambiguous-new-reference"
    (schemaWithParams [queryParam])
    (schemaWithParams ["{\"$ref\":\"#/components/parameters/Missing\"}"]) false true,
  parameterFixture "referenced-parameter"
    ((oas (operation "/old" ",\"parameters\":[{\"$ref\":\"#/components/parameters/Shared\"}]")).dropEnd 1
      |>.toString |> fun schema => schema ++ ",\"components\":{\"parameters\":{\"Shared\":" ++ queryParam ++ "}}}")
    (schemaWithParams []) false true,
  let result := graphqlRemovalSeverity (some dates) .operation (.present true) .absent .breaking
  pair "graphql-introspection-operation" "json" (introQuery true true) (introQuery true false)
    "FIELD_REMOVED" {} .breaking result false (some 0),
  let schemaChange := Change.responseSchemaChanged ["not", "properties", "old"] (.removed .other)
  pair "negated-and-shared-schema-properties" "json" (sharedDoc true) (sharedDoc false)
    "response_schema_changed" {} (severity schemaChange)
    (openApiRemovalSeverity (some dates) true (.present true) .absent schemaChange) false (some 3),
  graphql "graphql-operation" "type Query { old: Int @deprecated keep: Int }"
    "type Query { keep: Int }" "FIELD_REMOVED" .operation,
  graphql "graphql-output" "type Query { q: Q } type Q { old: Int @deprecated keep: Int }"
    "type Query { q: Q } type Q { keep: Int }" "FIELD_REMOVED" .outputField,
  graphql "graphql-argument" "type Query { q(old: Int @deprecated): Int }"
    "type Query { q: Int }" "ARG_REMOVED" .argument,
  graphql "graphql-input" "type Query { q(in: I): Int } input I { old: Int @deprecated keep: Int }"
    "type Query { q(in: I): Int } input I { keep: Int }" "INPUT_FIELD_REMOVED" .inputField,
  graphql "graphql-enum" "type Query { q: E } enum E { OLD @deprecated KEEP }"
    "type Query { q: E } enum E { KEEP }" "ENUM_VALUE_REMOVED" .enumValue,
  graphql "graphql-unmarked" "type Query { old: Int keep: Int @deprecated }"
    "type Query { keep: Int @deprecated }" "FIELD_REMOVED" .operation false,
  graphql "graphql-type" "type Query { keep: Int } type Old { a: Int @deprecated }"
    "type Query { keep: Int }" "TYPE_REMOVED" .other,
  proto "protobuf-field" "message M { optional int32 old = 1 [deprecated=true]; }"
    "message M { reserved 1; }" "FIELD_NO_DELETE" (.numbered true true true false false) true 0,
  proto "protobuf-unreserved" "message M { optional int32 old = 1 [deprecated=true]; }"
    "message M {}" "FIELD_NO_DELETE" (.numbered true false true false false) true 3,
  proto "protobuf-required" "message M { required int32 old = 1 [deprecated=true]; }"
    "message M { reserved 1; }" "FIELD_NO_DELETE" (.numbered true true true false true) true 3,
  proto "protobuf-moved" "message M { optional int32 old = 1 [deprecated=true]; }"
    "message M { reserved 1; optional int32 old = 2; }" "FIELD_NO_DELETE"
    (.numbered true true true true false) true 3,
  proto "protobuf-parent" "message M { optional int32 old = 1 [deprecated=true]; }" ""
    "FIELD_NO_DELETE" (.numbered false false true false false) true 3,
  proto "protobuf-enum" "enum E { OLD = 1 [deprecated=true]; KEEP = 2; }"
    "enum E { reserved 1; KEEP = 2; }" "ENUM_VALUE_NO_DELETE"
    (.numbered true true true false false) true 0,
  proto "protobuf-unmarked" "message M { optional int32 old = 1; }"
    "message M { reserved 1; }" "FIELD_NO_DELETE" (.numbered true true true false false) false 3,
  proto "protobuf-rpc" "message M {} service S { rpc Old(M) returns (M) { option deprecated = true; } }"
    "message M {} service S {}" "RPC_NO_DELETE" .rpc true 3
]

def generatedNoticeCases : List Json :=
  (List.range 6).flatMap fun d =>
    [false, true].map fun marked =>
      let day := 25 + d
      let evaluation := "2024-01-" ++ toString day
      endpointCase (s!"generated-notice-{day}-{marked}")
        { days := 27, oldDate := some "2024-01-01", evaluationDate := some evaluation,
          notice := some ⟨27, some 1, some day⟩ } marked


/-- One guard at a time is false, with all co-conditions true. The CLI
always supplies a valid descriptor; the table additionally tests abstract
wire combinations and an occupied reserved number in isolation. -/
def protobufGuards : List Json :=
  let vector := fun (name : String) (parent reserved vacant nameSurvives required wire : Bool) =>
    let impacts := if wire then [Vimanam.Protobuf.Impact.wire, .source] else [.source]
    let verdict := Vimanam.Protobuf.removalVerdict (some dates)
      (.numbered parent reserved vacant nameSurvives required)
      (.present true) .absent .breaking impacts
    case (Json.mkObj [("name", toJson name), ("parent", toJson parent),
      ("reserved", toJson reserved), ("vacant", toJson vacant), ("name_survives", toJson nameSurvives),
      ("required", toJson required), ("wire", toJson wire)])
      (toJson (if verdict == .review then "review" else "breaking"))
  [vector "control" true true true false false false,
   vector "parent-absent" false true true false false false,
   vector "unreserved" true false true false false false,
   vector "occupied" true true false false false false,
   vector "name-survives" true true true true false false,
   vector "required" true true true false true false,
   vector "wire-impact" true true true false false true]

def vectors : Vectors := {
  model := "Removal",
  leanFile := some "Severity",
  seed := 0,
  notes := ["Generated CLI pairs for native exact deprecation evidence and explicit notice dates.",
    "The date ordinal is abstracted in Lean; fixtures instantiate it with Gregorian dates."],
  fns := [
    ⟨"removalSeverity, openApiRemovalSeverity, graphqlRemovalSeverity, removalVerdict",
      "vimanam diff --deprecation-notice-days", mandatoryCases ++ generatedNoticeCases⟩,
    ⟨"removalVerdict", "protobuf removal safeguards", protobufGuards⟩
  ]
}

end Vimanam.Oracle.Removal
