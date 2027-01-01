# Neutral contract and JSON v2

`diff --format json` defaults to contract 2. `--contract 1` selects the unchanged OpenAPI v1 serializer and `vc1_` identity construction; `--contract 2` makes the default explicit. OpenAPI Markdown preserves the legacy tables and adds a separately labeled v2 summary and independent type and pagination facts. Markdown and v1 JSON exit gates use legacy verdicts; v2 JSON uses v2 adapter verdicts. The two summaries are separate because v2 adds independent facts and can classify them differently. The package version is independent of the JSON schema version. These additions preserve `parse_openapi`, `diff::diff`, and `diff::json::to_json`.

The opt-in removal policy uses effective v2 verdicts for both OpenAPI Markdown
and v2 JSON, including their exit gates. [Deprecation-aware removals](deprecation-removal-policy.md)

## Surface

`contract::Contract` holds a source format, title, version and ordered `entities`. Each entity has a category, name, stable ID, parent, service memberships, references, native location and adapter attributes. A flat node forest with explicit edges allows shared and cyclic named types without copies. Operations may belong to several services. Arguments/results belong to operations; fields and enum values belong to their schema root or enclosing field. A reusable type is a root; inline schemas expose member nodes under the argument/result containing them. Native schema attributes retain constraints, defaults, deprecation, composition and `$ref` identity. `references` contains stable named type IDs, including unresolved local targets; the absence of a target is inspectable rather than silently discarded.

Entity IDs are `ve2_` plus SHA-256 of canonical JSON `{v:2, format, kind, coordinate}`. Canonical JSON sorts object keys recursively, leaves arrays ordered, and uses compact serde_json encoding. Coordinates are exact case-sensitive native identities, scoped by their container. OpenAPI uses escaped `/services/NAME`, `/paths/PATH/method`, `/types/NAME`, and child argument/result/property coordinates. HTTP operation identity remains method plus exact path, excluding Swagger `basePath`; changing operationId changes its name, not identity. OpenAPI 2 definitions and OpenAPI 3 components share `/types/NAME`. Parameter coordinates include location and name. Enum coordinates use canonical JSON of the actual value, so null and the string "null" differ. Composition branches use their array index. Descriptions, versions and unrelated declaration order do not enter entity IDs. Opt-in description facts (`--report-descriptions`) reuse existing entity IDs and hash their before/after text in `details` into their own new `vc2_` IDs; existing kinds' `vc2_` IDs are unchanged. A rename of an entity's identity is remove/add unless its adapter explicitly identifies it as a rename or move.

### OpenAPI operation moves

The CLI (Markdown and v2 JSON) pairs OpenAPI operations that moved path; `--exact-paths`, `--format json --contract 1` and the library defaults (`openapi::diff`, `json::openapi`, `diff::diff`) keep exact matching, and `diff_with`/`openapi_with` take `diff::EndpointMatching::Moves`. After exact `(method, path)` matching, leftover removed and added operations of the same method pair by `operationId`, then by path equality after replacing whole `v<digits>` segments (`/api/v1/items` ↔ `/api/v2/items`, not `/v1beta`). A key qualifies only when it is unique across the whole old document and the whole new document (not merely among the leftovers) and both holders are leftovers, so pairing is one-to-one. Ambiguity keeps `operation_removed`/`operation_added`: old `/v1/items` + `/v2/items` against new `/v2/items` + `/v3/items` is an exact `/v2/items` match plus a removal and an addition, never a v1 → v3 move.

A pair emits one `operation_moved` fact (native kind `endpoint_moved`, breaking, since callers of the old path break). Its subject is the operation entity at the **new** coordinate; details hold `old_method`, `old_path`, `matched_by` (`operation_id` or `version_segment`), `old_operation_id`/`new_operation_id` only when they differ, and `from_operation`, the old operation's entity ID. Inner facts compare the pair as one operation and take their subjects and native locations from the side that holds them, as in exact mode: removals (`argument_removed`, `result_removed`, `field_removed`, `enum_value_removed`) use old-side subjects and native locations, which resolve in `old.contract.entities`; additions and changed facts (type, requiredness, constraint, default, deprecation, pagination) use new-side ones, which resolve in `new.contract.entities` and are the identities a later comparison from the new spec reuses. IDs are hashed from these subjects and details as usual, so they are deterministic. `operations_changed` counts the moved operation once; it is neither added nor removed. The surfaces in `old`/`new` stay unaligned.

Changes carry `subject` (an entity ID), a neutral `kind`, `severity`, compatibility `impacts`, `native`, `native_kind`, lossless `details`, and, for a fact reported once at a shared type, `uses` (see below; omitted when empty); an independent named-type `surface_changed` fact may also carry `same_edit_as` (see “Shared and unused types”; omitted when empty), and an accepted fact carries `accepted: true` and `accept_reason` (both omitted when not accepted). A schema change may attribute to the containing schema root; its pointer identifies the member. Native OpenAPI coordinates distinguish declared surface pointers (`resolved:false`) from pointers into normalized operation schemas (`resolved:true`), where a `$ref` met by an inline schema on the other side is expanded in place. The latter are not input-file pointers. GraphQL locations carry schema coordinates; protobuf locations carry fully qualified names and optional numbers. Format-specific information remains in attributes and details rather than contaminating neutral categories.

Change IDs are `vc2_` plus SHA-256 of canonical `{v:2, subject, kind, details}`. Severity, impact dimensions, `uses`, `same_edit_as`, `accepted`, `accept_reason`, generator version, raw-file hashes and native display attribution are excluded. `same_edit_as` is a top-level context field like `uses` and is excluded from the hash, so adding or changing a link never moves a `vc2_` ID; accepted fields are context too and never move `vc1_` or `vc2_` IDs. Details are factual, not prose. Composite pagination evidence is part of the fact. Identity construction is versioned independently from a package release. The original v1 serializer, its record vocabulary and its `vc1_` ID construction remain available and unchanged; because v1 and v2 share one comparison path, an input this support newly compares gains v1 records too, so v1 output for such a document is not byte-identical even though no `vc1_` ID construction changes, no record kind, details key or exit gate moves, and no surviving fact's ID changes (a fact a new rule replaces is a new record with its own ID, or is gone). v1 `JsonChange` gains the same additive `accepted`/`accept_reason` fields and `JsonSummary` gains optional `accepted` (omitted when zero), with no `warnings` array added to its frozen envelope.

## Identity stability policy and external-store citations

`ve2_` entity IDs and `vc2_` change IDs are a supported public interface for suppression lists, audit logs, and external agent-memory stores that cite contract elements and detect drift across versions.

### Exact hashed inputs and exclusions

- **Entity ID (`ve2_<64 hex>`)**: SHA-256 of compact, recursively key-sorted JSON `{"coordinate": <str>, "format": <str>, "kind": <str>, "v": 2}`.
- **Change ID (`vc2_<64 hex>`)**: SHA-256 of compact, recursively key-sorted JSON `{"details": <json>, "kind": <str>, "subject": <str>, "v": 2}`.
- **Guaranteed exclusions**: `severity`, `impacts`, `uses`, `same_edit_as`, `accepted`, `accept_reason`, opt-in metadata such as `extensions` (`diff --include-extensions`), `native` display fields, `native_kind`, `generator.version`, `file_sha256`, `deltas`, `warnings`, `summary.accepted`, prose descriptions/comments/titles (except opt-in description facts, whose `details` hash their before/after text into their own new `vc2_` IDs, and `extension_changed` facts, whose `details` hash the extension values), and declaration order never enter `ve2_` or existing `vc2_` hashes. The deprecated schema `example` is excluded for the same reason; a Reference Object `summary` never enters a fact at all. A **schema-level `examples`** member is the one exception: it is a semantic key, its value is factual data the fact reports, and it therefore does enter the `vc2_` hash of every fact that reports it.

### Release policy for ID changes

- **Patch releases (`x.y.Z`)**: `ve2_` and `vc2_` IDs **never** move silently for unchanged inputs. Severity/verdict rule fixes, new `impacts`, new `uses` entries, and new optional output fields never alter existing IDs. A patch release may correct a defect in how facts are constructed. It then moves or removes only the facts the defect produced, and carries a **Change ID impact** entry and migration note in `CHANGELOG.md`, as a minor release would. `2.7.1` is the first such release (#261, #266): facts `2.7.0` emitted for equivalent `enum`/`const` and `nullable` rewrites are no longer emitted, and differing value sets spelled with different keywords are reported per member at `/enum/<member>`.
- **Minor and major releases (`x.Y.0` / `X.0.0`)**: An ID changes when the source contract's own identity inputs change (for example a renamed coordinate or a different neutral `kind`), or when Vimanam intentionally revises how facts are constructed (as `2.3.0` did for `$ref` component edges in #181 and multi-media-type bodies in #154). Intentional fact-construction changes other than such defect corrections happen **only** in minor or major releases and **always** carry a dedicated **Change ID impact** entry and migration note in `CHANGELOG.md`. Every release includes a standing **Change ID impact** line in `CHANGELOG.md` (`None` when all existing IDs are preserved).
- **CI regression guard**: `tests/golden_contract_ids.rs` pins golden `ve2_` and `vc2_` IDs across OpenAPI (including shared `$ref` components and multiple media types), GraphQL, and Protocol Buffers so unintended ID drift fails CI before release.

### Citation guide for external stores

- **When to cite `ve2_` vs `vc2_`**: Cite an entity ID (`ve2_…`) when a stored note, rule, or memory is *about* a contract element ("this integration depends on `GET /patients`"). Cite a change ID (`vc2_…`) when a stored decision *responds to* a specific diff fact ("accepted breaking change `vc2_…` in release 2.4").
- **Store re-resolvable coordinates alongside the ID**: Persist `{ "id", "format", "coordinate" }` (`vimanam::contract::Citation`, built via `surface.cite(&entity)` or `Contract::cite`) rather than a bare `ve2_` string alone. `contract::cite(&entity)` is the same call for an entity whose coordinate is its own; a field or enum value whose coordinate lives on an ancestor needs the surface, because the free function has no entity map to walk. If a future minor/major release revises coordinate or fact construction, the store can re-resolve `(format, coordinate)` against the new surface and update its stored ID.
- **Treat unresolved subjects as stale, not corrupt**: When an entity is removed or moved in a newer spec, its old `ve2_` ID no longer resolves in `new.contract.entities` (for an OpenAPI path move, `operation_moved` carries `"from_operation": "ve2_…"` in `details`). External stores should mark memories citing an unresolved `ve2_` ID as **stale / needs review** rather than failing with a hard lookup error.

#### Worked example (`GET /patients`)

An OpenAPI operation `GET /patients` has format `"openapi"`, kind `"operation"`, and RFC 6901-escaped coordinate `"/paths/~1patients/get"`. Calling `contract::cite(&entity)` produces:

```json
{
  "id": "ve2_c81e37b7c42c484a1859c09e95bf8cec89a360db6743a691afab818f177c7bc6",
  "format": "openapi",
  "coordinate": "/paths/~1patients/get"
}
```

When a newer spec adds a required query parameter `clinic_id` to `GET /patients` (argument coordinate `"/paths/~1patients/get/arguments/query/clinic_id"`, whose `parent` in `new.contract.entities` is the `GET /patients` operation `ve2_c81e37b7…`), `vimanam diff old.json new.json --format json` emits:

```json
{
  "id": "vc2_3f63798a29b7560de43d27b6ba74645fd80b61d83e795db8076082b6285958f0",
  "subject": "ve2_c77b81a155635b3fa44b243fe6a2ed8046d612cfb6ab4f1ed5a5c55f6ed202ba",
  "kind": "argument_added",
  "severity": "breaking",
  "impacts": ["source"],
  "native": {
    "format": "openapi",
    "method": "GET",
    "path": "/patients",
    "parameter_in": "query",
    "status": null,
    "pointer": "",
    "resolved": false
  },
  "native_kind": "parameter_added",
  "details": {
    "location": "query",
    "name": "clinic_id",
    "required": true
  }
}
```

An external memory store holding the `Citation` for `GET /patients` matches any change whose `subject` (or ancestor `parent` in `new.contract.entities`, or `(native.method, native.path)` under `--omit-surfaces`) targets `GET /patients`, flags the memory for review, and records `vc2_3f63798a…` once reviewed.

### OpenAPI media types

A request body or response with several media types is compared media type by media type, matched by media-type key (type, subtype and parameter names case-insensitive, whitespace around `;` ignored; parameter values and wildcards exact) (#154; see the `diff` module docs, "Media types"; a matched media type is named as the old side writes it). The surface is unchanged: the parser already makes one body argument per request media type (`requestBody` when there is one, `requestBody (TYPE)` when there are several), and a status's result holds its first schema. Facts map as follows:

- A request media type one side lacks is `argument_removed` (subject the old body argument for it, breaking) or `argument_added` (the new one, non-breaking), native kind `request_media_type_removed`/`_added`, details `media_type`. A single media type re-keyed (`application/json` → `application/xml`) is both, on the same subject: the argument is `requestBody` on both sides, since its name carries the media type only when there are several.
- A response media type one side lacks is `result_removed` (breaking) or `result_added` (non-breaking) on the status's result, native kind `response_media_type_removed`/`_added`, details `status` and `media_type`.
- A schema change of one media type keeps its kind and subject rules (the body argument of that media type; the status's result) and adds `media_type` to details. Component facts are unchanged: their `uses` name the body argument or result, so two media types of one response are one use.
- Deprecation facts of a body or response compared per media type name the media type in details; one already reported at the same place without a media type (from the surface's first schema) is not repeated.
- A deprecation under a keyword such as `if` or `$defs` can go unreported when a recursive schema there also changes which component it refers to, so that the recursion ends at different points on the two sides. The changed reference is reported at that position; only the deprecation fact is missing. A deprecation is never breaking, so no exit code depends on it.

When each side has exactly one media type and it is the same key, a side has none, or a side names none (Swagger 2), nothing changes: no `media_type` appears, so every ID of a single-media-type spec is the same as before #154. A body or response that goes from one media type to two is compared per media type from then on, so its schema facts gain `media_type` and new IDs. Pagination inference still reads each 2xx response's first schema. Swagger 2 `consumes`/`produces` are not compared.

### OpenAPI compositions

The members of `allOf`, `anyOf` and `oneOf` are paired before they are compared, and a schema that became one member of a union, or was one, is compared with that member (#281, #283; see [Unions and other compositions](openapi-31.md#unions-and-other-compositions)). For facts and their IDs:

- `pointer` names a member by its index in the new list. A member that only the old side has is named by its index in the old list. When a union was reduced to one of its members, changes inside that member are at the pointer of the schema itself. So a removed and an added member can have the same pointer, and `operation` tells them apart.
- A member without a partner is one fact, with the whole member as `before` or `after`.
- What a verdict depends on beside the pointer and the values is in the hashed details, each only when `true`, so one ID has one verdict for one use. `may_overlap`: the change is in, or is, a member of a `oneOf` that a value may match together with another member, and its verdict depends on that. `null_on_both_sides`: a member that accepts `null` came or went, and the other side may accept `null` as well. `declares_properties`: the `allOf` member that came or went declares properties, or may. `accepts_null`: the union member that came accepts `null`, or may, though it does not write so itself. `feeds_unevaluated`: an `unevaluatedProperties` or `unevaluatedItems` may read what the `allOf` member that came or went evaluates. `asserts_nothing`: that member refers to a schema that accepts everything. `refuses_nothing`: the bound that was added or became stricter refuses nothing that the old side accepted. `tightens_bound`, `loosens_bound`: what became of the limit as a whole, where the values of the changed keyword do not say (#284; see [Bounds](openapi-31.md#bounds)). `siblings_unclear`: a keyword beside a `$ref` around the bound replaces a different one of the referenced schema, or OpenAPI 3.0 may ignore it, so it is not certain what is in force, and the verdict depends on that. They stand in `schema_change` or, for a fact without one, directly in the details.
- A change in a component that some uses reach through a `oneOf` member that may overlap another one, and some do not, is two facts when the verdict depends on it.

An independent type fact has no direction and takes its verdict from the uses, so its ID can have another verdict in another pair of documents. That is not new.

### OpenAPI security requirements

A changed effective `security` requirement is one fact per operation both sides have, moved operations included (#280): kind and native kind `security_changed`, subject the operation, empty native pointer. The effective requirement is the operation's own `security`, else the document's. A changed document-level requirement is therefore a fact on each operation that inherits it, and a changed scheme definition one on each operation that uses it. The rules are in the `severity` rule table and the `diff` module docs.

Details, all hashed:

- `before`, `after`: the requirement as a list of `{scheme: [scopes]}` alternatives. Alternatives, schemes and scopes are sorted, and duplicates and alternatives that ask for more than another one are left out, so the ID does not depend on how the requirement is written. `[]` asks for nothing.
- `schemes`: every scheme either side uses, by name, with `before` and `after` for the sides that use it. The value has only the compared fields (`$ref` when it cannot be resolved, `type`, `in`, `name`, `scheme`, `openIdConnectUrl`, `bearerFormat`, and per flow its URLs), or is `null` when the document does not declare the scheme. A definition that is not understood (an unknown `type` or flow, a missing or non-text field) has all its fields but `description`, `scopes` and `x-*`, since any of them may matter. They keep their JSON types, so that the list `["X-Key"]` as a `name` is not the text of it. Unchanged schemes are listed too.
  - `not_understood`: the sides, `before` and `after`, whose definition is not understood.
  - `renamed_from`: on a scheme of the new requirement, the name it has in the old one.
  - `perhaps_renamed: true`: on schemes of both requirements that may be one: either several schemes with this definition were renamed, merged or split at once, or one was renamed and `other_fields` differ, or one of the names was in use on both sides.
  - `used_by_both: true`: beside `perhaps_renamed` where there is one name on each side, when a requirement of the other document uses this name too, though that document does not declare it.
  - `other_fields`: beside `perhaps_renamed` where there is one name on each side, the fields of this side that are not compared and are not the same on the other one (`description`, `x-*`, the scopes that a flow offers, fields of other types or of later versions, and what stands beside a `$ref`). They are listed by path from the definition, such as `flows/password/scopes`, with `/` and `~` in a name escaped as in a JSON pointer. A list or object is its canonical JSON as text.
- `fail_closed: "requirement_limit"`: a side has more than 512 schemes and scopes and was not compared, so the change is breaking.
- `inherited: true`: only for a webhook, when either requirement is the document's. It caps the verdict at review.

The verdict depends on nothing else, so an accepted `vc2_` ID cannot stand for a worse change later. Whether a scheme was renamed is decided over the whole document, which is why it is written out: the same edit of an operation is breaking where the old scheme still exists.

Details are bounded, because a document-level change repeats them per operation. A name, scope, path or value of more than 200 characters is `START… (N characters, sha256 HEX)`, with its first 200 characters. `before`, `after` and each `other_fields` are `{"count": N, "sha256": HEX}` when their canonical JSON has more than 512 bytes; the hash is of that JSON. `schemes` is the same past 1,024 bytes, with the number of schemes and a hash that covers the names, the definitions on either side, the renames and the possible ones with their other fields and the names in use on both sides, and which definitions are not understood. That hash is an opaque value: it is made of one hash for each side, so that thousands of operations can inherit thousands of schemes.

A `$ref` is followed to anywhere in the document, a scheme's own and one in the place of `flows` or of a flow. One that cannot be followed (another document, no such place, a circle, not an object, or more than 50,000 values behind the references of the document together, counting a value each time it is read or copied, and behind `flows` or a flow also one more for each 100 bytes of text) stays in the definition, and only the reference is compared. When a compared operation uses such a scheme, `warnings` has an `unresolved_security_scheme` with the scheme's pointer, whether or not there is a change. Markdown and stderr have the same text.

`security_changed` is an addition: no other fact changes its ID, and the surface is unchanged. Operations carry no security attribute there, because that would change the entities of every existing document. v1 JSON has the same record, as it has for media types.

## Mapping designed for three adapters

| Surface | OpenAPI (implemented) | GraphQL (implemented) | Protobuf (implemented) |
|---|---|---|---|
| Service | Declared/inferred tag; many-to-many operation membership | Query, Mutation, Subscription root | Fully qualified service |
| Operation | METHOD + exact path | Root schema field coordinate | Fully qualified service RPC |
| Argument | Parameter location/name, synthetic request body | Field argument `Type.field(arg:)` or directive argument `@directive(arg:)` | Request message reference; its members are input fields |
| Result | Response status and first schema | Root return type/reference | Output message/reference |
| Named type | Components/definitions schema | Object, interface, input, enum, union, scalar, or custom directive `@directive` (`attributes.kind = "directive"`) | Message, enum, nested type |
| Field | Property; nested items/composition/additionalProperties member | Object/interface/input field | Field or oneof member |
| Value | Canonical JSON enum member | Enum coordinate | Enum fully qualified name plus native number |
| Reference | `$ref` to a local named type | Named type and list/non-null wrapper attributes | Message/enum FQN, recursive references |
| Native attributes | Full schema grammar, `operation_id`, `summary`, `description`, requiredness | Type kind, `description`, wrappers, interfaces, union members, argument defaults | Syntax, `description`, number, JSON name, oneof, reserved numbers, streaming mode |

GraphQL service and type roots may refer to the same named root type through an edge. Custom scalar/directive semantics remain native. Protobuf field coordinates use containing FQN and field name for source identity; the number is retained separately as wire identity. A field rename at the same number can be recognized by that adapter and produce source change plus wire evidence without misclassifying a safe wire rename. Negative enum numbers fit the signed native number. Oneof membership, reserved ranges and RPC streaming flags fit attributes; imported definitions are named roots with references. Source descriptions (`attributes.description`: string or `null` on adapter-constructed entities, plus OpenAPI `Operation.attributes.summary` and `Schema.description` on OpenAPI `Type`/`Field`/`Result` schemas) are surfaced across all three formats without entering `ve2_`/`vc2_` hashes or default diff facts. Opt-in `--report-descriptions` facts are described below. No HTTP status or parameter location is required for either adapter. Neither parser ships in #124.

| Neutral fact | OpenAPI classification | GraphQL design | Protobuf design |
|---|---|---|---|
| Operation removal | Breaking, including deprecated operations | Breaking | Source breaking |
| Argument added/required/type | Existing request-direction rules | Required with no default or changed input type: breaking; optional: non-breaking | Request fields classified by wire/source rules |
| Field type/required/nullability | Existing directional operation schema rules | Output nullable: breaking; output non-null: non-breaking; input non-null without default: breaking | Wire type compatibility, oneof and proto2/proto3 presence rules |
| Enum value added/removed | Existing directional operation rules | Output addition: review; removal: breaking | New number: non-breaking; number reused: wire breaking; removal: source breaking |
| Default/deprecation | Defaults: existing schema rule; named deprecation: review | Default: review; deprecation: adapter-specific advisory | Native option and generated source impacts |
| Wire identity | Parameter location change: breaking | Native coordinate changes use source identity | Field/enum number reuse, JSON name change, package/streaming changes retain native rule and `wire`/`source`/`wire_json` impacts |

`Adapter::attribute_kind` maps native attribute differences; `Adapter::classify` owns verdict and impact dimensions. `contract::compare` compares adapter-created surfaces and delegates both decisions, with structured absence-versus-null facts. It refuses cross-format comparisons. Adapters can add higher-order facts and correspondence/rename detection. `contract::openapi::diff` is the complete initial adapter: it reuses the mature endpoint differ's schema resolution and directional severity table, and adds independent named-type/service facts and pagination. `OpenApiAdapter` provides conservative classification for the generic surface comparator; use `openapi::diff` for the complete OpenAPI policy.

## Shared and unused types

All named types are present, including unused types. Added types are non-breaking. Removed types are review. Independent type facts (`native_kind` `surface_changed`) compare each type’s own attributes, with nested `$ref`s as edges. A schema edit inherits the strictest directional use verdict for the same component, pointer and before/after values, compared under the schema compatibility projection. If no use matches, it remains review. A match requires the same reference target on both sides. Verdict changes preserve the change ID.

`$ref` targets are compared as edges (#181). An operation's parameters, request body and responses are compared locally: wherever both sides reference a component at the same position, the pair of target names is an edge and the comparison does not descend into it; where only one side references a component and the other is an inline object, that reference is expanded in place, so inline ↔ referenced moves stay use-site facts. Keys beside a `$ref` other than annotations (`description`, `title`, `example`, `deprecated`, `$schema` and `x-*`, the keys canonicalization strips; `default` and `examples` count as semantic) override the target in resolution, so they form an overlay: each is compared at the reference with its effective value (the sibling's, else the target's), and a change in the target under an overlaid top-level key is not listed for a use that reaches the target only through that overlay. `nullable: false` beside a `$ref` to a declared component says nothing in a schema and is left out there, also in a schema under a keyword such as `if` or `$defs`: it neither overrides nor is it reported when it is added or removed. It is compared and reported like any other key in data (an `enum` or `required` member, `const`, `default`, `examples`, an unknown keyword) and beside a `$ref` that names nothing the document declares. Edges under an overlaid key of the next component are likewise not followed; an alias passes its incoming overlay on to its target. Cycles are ordinary graph cycles. Each `(old component, new component)` pair an edge reaches (directly or through other changed components) is compared once, the same way. A shared schema can be both input and output, with opposite nullability or enum verdicts, so a change inside a component is reported once **per usage direction** that reaches it, with the existing directional verdict:

- `native_kind` `component_schema_changed`; `subject` the named type `/types/NAME` (for `field_removed` and `enum_value_removed` the old type, so it resolves in `old.contract`, otherwise the new one); `kind` from the schema pointer (`type_kind_changed` for the root `/type`);
- `details`: `component` (the new name, or the RFC 6901-encoded pointer text such as `/$defs/X` when the changed schema is a local pointer target; `#/$defs/a~1b` and `#/$defs/a/b` stay distinct), `old_component` only when a reference was retargeted to a differently named component, `direction` (`request` for parameters and request bodies, `response` for responses) and `schema_change` (the v1 shape, pointer relative to the component);
- `native`: no method/path, pointer `/types/NAME` plus the schema pointer, `resolved:false`;
- `uses`: entity IDs of every argument and result of that direction whose schema reaches the pair, in report order. They resolve in `new.contract`.

Default description siblings and resolved Reference Object descriptions remain excluded/no-fact; with `--report-descriptions` description sibling changes (including the issue's `$ref` sibling property) and resolved Reference Object descriptions on parameters/request bodies are reported as review facts, while `title`/`example`/`x-*`/`summary` remain ignored.

Edges only join components that their own documents declare, so every subject and every `old_component` resolves (the old type in `old.contract`, the new one in `new.contract`). A reference whose target one side does not declare is compared at the use site against the literal `{"$ref": ...}` resolution leaves there, as in 2.2: deleting an alias still referenced is a use-site change, never a retarget of the alias's target.

`not` reverses every compatibility direction, so a change written under a `not` keyword is review. Component pointers are relative to the component, so the reach carries it instead: a use that reaches a component through a `not` keyword (at the use or in any component on the way, through aliases, overlays and cycles) gets its own fact with `under_not: true` in `details`, which is review; uses reaching it plainly keep their own fact and verdict.

A component reached from both directions therefore yields two facts, and `--fail-on-breaking` fires when either is breaking. The ID hashes the subject, kind and details, never `uses`: a new operation that starts using a component, or a different operation reaching it first, leaves the fact's ID unchanged. Changes inside an operation's own inline schema remain operation-specific facts with argument/result subjects, unchanged pointers and unchanged IDs. A `deprecated` change inside a shared component is reported once, by the named type's independent fact; a `deprecated` beside a `$ref` at the use site is still the use's fact. Every reached pair is also compared once for `deprecated` keywords, which the type facts cannot see across a reference retargeted from `A` to a differently named `B`, or inside a reference expanded in place against an inline schema: one `deprecated_changed` fact per pointer, `native_kind` `schema_deprecation`, subject the new type, details `{component, old_component (only when the names differ), pointer, before, after}`, native pointer `/types/B/...`, and the reaching uses (sorted entity IDs) in `uses`. When the type's own fact already reports the same pointer, before and after, this fact is omitted.

**Retargets.** A reference retargeted to a differently named component is always a change, even when the two components have the same shape: generated clients and typed consumers depend on the name (`Customer` → `Account`). Each reached pair with different names reports, per direction, one review `constraint_changed` fact at pointer `/$ref` whose `schema_change` is `changed` from the old name to the new one, ahead of its structural differences. This holds for an operation's own reference and for one inside a component; the ID comes from the pair and the pointer, so it does not depend on where or how often the retarget occurs.

**Migration from 2.2.** Before 2.3.0 every `$ref` was inlined and a change inside a component was one `request_schema_changed`, `response_schema_changed` or `parameter_schema_changed` fact per affected use and reference path, with an argument/result subject and a pointer into the inlined schema (`resolved:true`). Those facts, and their `vc2_` IDs, are replaced by the per-direction `component_schema_changed` facts above, so suppression lists keyed on them need the new IDs. Facts about operation-local inline schemas, operations, arguments, results, pagination and independent types keep their IDs. Specs without schema `$ref`s produce byte-identical output. `--contract 1` keeps one record per affected use (see `diff::json`), with `component` in details and a component-relative pointer.

Type and use records are intentional separate facts and have distinct IDs. Counts include both. `operations_changed` counts surviving operation coordinates once, including the operations in a fact's `uses`, and excludes independent type and service changes with no reaching uses. `--fail-on-breaking` agrees with the actual v2 `summary.breaking` count.

**Linking type and component facts.** An independent named-type `surface_changed` fact for a value change carries `same_edit_as` iff at least one normal `component_schema_changed` fact was emitted for the same edit. Here “same edit” means the same component, the same schema-relative pointer, and before/after values compatible under the same predicate that selects the type fact's verdict (the existing severity-matching rule); a “normal” component fact has `component.old == component.new`, a non-`$ref` schema pointer, is not deprecation, is not fail-closed (`details.fail_closed` absent), and is not a pointer-target per-use fact. It lists every such component fact ID, sorted ascending and deduplicated, and is omitted when empty. Each listed ID resolves in the same document's `changes` to a `component_schema_changed` fact with the same `subject`, `kind` and `native.pointer`, and whose `details.schema_change.before`/`after` match the type fact's `details.before`/`after` under that compatibility predicate. When one edit reaches a component in several directions (or under `not`), all matching normal component facts are listed. Component facts never carry the field. Two kinds of related edit are explicitly not linked: a 3.1 boolean child keyword (`unevaluatedProperties`, `unevaluatedItems`, `contains`, `propertyNames`, `contentSchema`, `if`/`then`/`else`), where the component fact is at `/types/S/<kw>` while the type fact is at `/types/S/<kw>/not`, and a `$ref` pointer own-edit, where a `component_schema_changed` fact exists at the same pointer but is excluded as not normal. Retarget component facts (`old_component` present), pointer-target per-use facts (subject an argument/result), fail-closed facts (`unparsed_definition_changed`/`expansion_cut`), and type facts with no such component counterpart (`type_added`, `type_removed`, structural `references`, `deprecated_changed`, unmatched unused edits) omit the field. The link is context, excluded from `vc2_` IDs; adding a usage direction can add a component fact ID without moving the type fact's ID. There is no reverse guarantee: a `component_schema_changed` fact need not have a type fact. Counts remain per-fact and are unchanged by `same_edit_as`.

## Description facts (`--report-descriptions`)

Descriptions are annotations by default. `vimanam diff --report-descriptions` (and library `contract::DiffOptions { report_descriptions: true }` via `openapi::diff_with_options`, `json::openapi_with_options`, `protobuf::diff_with_options`, `graphql::diff_with_options`) adds review facts across OpenAPI, Protobuf and GraphQL. Existing public `diff`/`adapt` APIs default the option off and stay unchanged. The flag requires `--contract 2`; `--contract 1` with the flag is rejected with status `1` before input/output for both JSON and Markdown, and v1 output without the flag is unchanged and byte-identical.

- **Kinds**: `description_changed` and `enum_value_description_changed` (enum `value` entities only). Both are always `severity: "review"`, `impacts: ["source"]`, `native_kind` per format below, with no `same_edit_as`. They never affect exit codes (`--fail-on-breaking`, `--breaking wire|source|all`) or removal policy.
- **Details and IDs**: `{"pointer": "<subject-relative pointer>", "before": {"present": bool, "value"?: "<text>"}, "after": {"present": bool, "value"?: "<text>"}}`; absent/null is `{"present": false}`, present `""` is distinct from absent. `enum_value_description_changed` always uses `pointer: "/description"`. `ve2_` entity IDs are unchanged and descriptions never enter them; existing kinds' `vc2_` IDs are unchanged; the new description facts hash their before/after text in `details` into their own new `vc2_` IDs (changing wording changes that fact's ID).
- **OpenAPI subjects/native**: `native_kind: "surface_changed"`, `native.resolved: false`. Service facts use subject `/services/NAME`, details `/description`, native pointer `/services/NAME/description`. Operation facts use the new-side endpoint with details/native pointer `/description`. Argument own description uses details/native `/description` with `parameter_in` set; inline schema descriptions use `/schema/...` (root `/schema/description`), not stripping `/schema`. Result inline schema descriptions are relative to the result schema root (`/description` at root) with `status` set. Component `Type`/`Field`/`Value` facts carry `/types/NAME` prefixes in native pointers (including `Field` and enum `Value`), with all native fields `None`. Operation-local `Field` and `Value` facts use operation-relative native pointers (`/properties/.../description`, `/properties/.../enum/<canonical_json(value)>/description`) with new-side `method`/`path`, `parameter_in: null`, `status: null`, `resolved: false`. Changing a multi-media `requestBody.description` emits one `Argument` fact per surviving synthetic media-type `Argument` (`requestBody (TYPE)`), each with its own subject ID. Operation `summary`, Response Object `description`, `title`, `example`, `x-*`, and descriptions inside `default`/`const`/`example`/`examples` are not description facts (the description inside `default` stays an existing semantic constraint fact).
- **OpenAPI uses** for a named schema, its fields and its enum values are the sorted, distinct IDs of the arguments and results that reach the edit through paired references, including transitive references. Matched request bodies use the new argument ID after a body rename, media type change or operation move. A reference sibling that overrides the edit's top-level schema key hides that edit along the reference path, including through aliases. A change shared by requests and responses carries both sets of IDs in one fact. Each affected operation counts once in `operations_changed`. These IDs are context and do not enter the change ID. Operation-local facts identify their operation through `native`. Services, unused types and other adapters' description facts omit `uses`.
- **OpenAPI enum descriptions** in protoc-gen-openapiv2 output can start with an enum summary separated from the value list by a blank line. The summary can contain Markdown bullets without colons. A summary edit produces one `description_changed` with just the summary text. Each ` - VALUE: text` entry includes subsequent unprefixed lines, preserving line breaks and paragraph breaks within the comment. A value bullet at the start of the description can omit its leading space. CRLF normalizes to LF and one final line ending is ignored.
- **Enum value matching** compares only values present in both schemas. Changing a surviving value's comment, including adding or removing its text, emits `enum_value_description_changed` on the `Value` entity under its `Type`, `Field`, `Argument` or `Result`. For example, the native pointer for a named enum is `/types/NAME/enum/<canonical_json(value)>/description`. Non-string tokens use `canonical_json(value)`. Adding or removing the value itself produces only structural facts for that value.
- **Fallback** compares the entire description on the owning entity if either side lacks a non-empty enum or a valid list. Invalid lists include unknown or repeated names, duplicate or empty tokens, ambiguous prefixes such as `A` and `A:B` matching `A:B: ...`, or blank lines between entries. Non-surface schema keywords (`not`, `patternProperties`, `prefixItems`, `definitions`, `$defs`, `dependentSchemas`, `contains`, `propertyNames`, `contentSchema`, `schema`, `if`/`then`/`else`, `unevaluated*`) stay under the current owning subject with the pointer extended and never synthesize `Field`/`Value` subjects or split per value; `x-*` and unknown extension keys are skipped.
- **Protobuf**: facts reuse existing `Protobuf { full_name, number }` native locations and set `native_kind: "DESCRIPTION_CHANGED"` directly in the dedicated pass, bypassing `ProtobufAdapter::classify` and `native_kind`/`rule` (which would return `[]` impacts and `PROTOBUF_SURFACE_CHANGED`). Only surviving entities whose defining file carries non-empty `source_code_info` locations on both sides are compared (per-entity defining-file guard); `.pb` descriptors without source info and entities in mixed descriptor files lacking source info are skipped, avoiding false removals while files with source info on both sides still compare. Bundled-file filtering still applies. Protobuf `Operation` (RPC) description facts increment `operations_changed` by subject ancestry; message/enum/oneof/field/extension/value/service facts do not.
- **GraphQL**: facts reuse `Graphql { coordinate }` native locations with `native_kind: "DESCRIPTION_CHANGED"`. Root type descriptions are reported once on the root `Type` entity, never also on `Service`. Root `Operation` facts and their `Argument` facts increment `operations_changed`; `Type`/`Field`/`Value` facts (including the root `Type`) and directive/input-field facts do not.
- **Extension facts** (`--include-extensions KEY`, OpenAPI): `extension_changed` reports a named operation extension whose value differs on an operation both sides have, moved operations included. The subject is the new-side operation, `native_kind` is `surface_changed`, the verdict is always review with impact `source`, and `details` is `{"extension": KEY, "pointer": "/KEY", "before": {"present": bool, "value"?: any}, "after": {...}}`, which the fact's own `vc2_` ID hashes. There is one fact per key, and none for keys not named, for added or removed operations, or without the flag. No other fact's ID or verdict changes.
- **Summary/outputs**: every description fact increments `summary.review`; `breaking + non_breaking + review == len(changes)` remains true. `--omit-surfaces` produces identical `changes`, IDs, summary and exit codes; `--accept`/`--strict-accept` accept description facts by exact ID or `path`/`coordinate` narrowing; `--include-extensions` attaches operation metadata to operation-scoped OpenAPI facts only; `--report` deltas are unchanged. In OpenAPI Markdown, description facts appear in the independent-facts table under `### Independent type, pagination, and description facts` and adjusted prose only when present (default bytes unchanged when the flag is off).

## Accept files and gate mapping

`diff --accept FILE` (repeatable; default `.vimanam/accept.toml` from the process current working directory only) matches changes by exact ID. `vc1_` entries are active only for OpenAPI `--format json --contract 1`; `vc2_` entries are active for every other diff output. Entries of the other namespace are silently ignored (not matched, expired-checked, warned, or counted by `--strict-accept`). Optional `path` (`"METHOD path"`, or `"METHOD webhooks/NAME"`) and `coordinate` only narrow an ID match and are ANDed. For v2 OpenAPI, `coordinate` matches only a non-empty `native.pointer` (a relative schema/surface pointer); operation facts with an empty pointer never match it (use `path`). GraphQL coordinates and Protobuf fully qualified names match `coordinate`; v1 records never match it. Accepted facts carry `accepted: true` and `accept_reason`, and `summary.accepted` counts them by effective severity after removal policy. `expires` is inclusive through its UTC date; expired, stale, and scope-mismatched entries warn and do not apply. `--strict-accept` fails with exit 1 after the complete report is written and flushed.

OpenAPI default Markdown keeps the legacy gate basis but excludes a legacy row when every v2 fact mapped to it is accepted. The mapping is built as indices into the final v2 `changes` slice (resolved after moved-operation removal restoration, so refreshed `vc2_` IDs never go stale) for every fact emitted from the row, including fail-closed, retarget and all pointer-target per-use facts. Skipped deprecation-pointer legacy rows map to matching `DeprecatedChanged` facts by normalized pointer, canonical presence envelopes and subject scope (including media type); a skipped row with no corresponding v2 fact is treated as non-gating in default Markdown. v2 JSON and removal-policy Markdown gate on `summary.breaking > summary.accepted.breaking`. This can diverge on `same_edit_as`-linked facts: for a shared-component own edit with component fact `vc2_C` and independent type fact `vc2_T` (`same_edit_as: ["vc2_C"]`), accepting only `vc2_C` clears default Markdown while v2 JSON/removal-policy Markdown still exit 3 on `vc2_T`; accepting only `vc2_T` leaves both gates failing because `vc2_C` remains unaccepted; accept both to clear both outputs.

## Pagination inference

OpenAPI pagination is inferred and always `review`. No schema hint alone receives a breaking pagination verdict. Underlying required-argument/schema facts may independently break. For a surviving operation (exact or moved), compare old/new evidence:

1. At least one query control named exactly `page`, `size`, `pageSize`, `page_size`, `pageToken`, `page_token`, `cursor`, `limit`, or `offset`. `cursor`, `pageToken` and `page_token` are token controls.
2. At least one 2xx response whose first ref-resolved schema is an object with a direct array property and a continuation field, either a direct property or one object level down (`response_metadata/next_cursor`, `links/next`; refs resolved). Names compare case-insensitively ignoring `_`, `-`, `@` and `.`:
   - specific names qualify alone: `nextPageToken`, `nextPage`, `nextCursor`, `nextPageCursor`, `nextToken`, `nextMarker`, `nextLink`, `nextUrl`, `nextPageUrl`, `nextPageLink`, `afterCursor`, `continuationToken`, `continuation`, `LastEvaluatedKey`, `@odata.nextLink` (and their snake/kebab spellings);
   - generic names `cursor`, `next`, `after`, `marker` qualify only as an opaque string (not `date`/`date-time`/`time`) corroborated by a token control or an end flag.
3. End-of-results flags are boolean fields at the same two levels named `has_more`, `has_next`, `has_next_page`, `has_more_results`, `more_results`, `end_of_stream`, `end_of_results`, `is_last`, `is_last_page`, `last_page`, `complete`, `is_complete`, `done`, `drained`, `truncated`, `is_truncated` (any spelling). They are supporting evidence only; a flag without a continuation establishes nothing.
4. Evidence appears, disappears, or changes: request control schema/default/limit, continuation paths, end flags or matching response status. Evidence is sorted; descriptive annotations and control order do not create pagination changes.

Evidence per response is `{status, continuation}` plus `generic_continuation` and `end_flags` only when present. Paths are the property name at the top level and `/`-joined pointer tokens one level down. Details carry `confidence` and `evidence_rule`, computed from the side that has evidence (the new side when both do).

**2.0.0 stability.** When a side satisfies the 2.0.0 rule (a top-level property whose `type` is the string `array`, plus a top-level property named exactly `nextPageToken`, `next_page_token`, `nextPage`, `next_page`, `nextCursor` or `next_cursor`), that side's evidence is exactly the 2.0.0 evidence: only those names, only the responses that rule matched, no `generic_continuation` or `end_flags`, `confidence: inferred` and `evidence_rule: list+request_controls+continuation`. End flags, nested and other names on such a response are ignored. The broader rules and the table below apply to a side only when none of its responses satisfies the 2.0.0 rule.

A pagination fact 2.0.0 produced keeps its details and `vc2_` ID when the 2.0.0 rule matches both sides, or matches one side and the broader rules find no evidence on the other (2.0.0's `null` side stays `null`). When the other side has evidence that only the broader rules see, that evidence replaces 2.0.0's `null`, so the fact and its ID change: `nextPageToken` renamed to `next_token`, or moved to `meta/nextPageToken`, was a removal in 2.0.0 and is now a continuation change. Suppression lists keyed on 2.0.0 `vc2_` IDs can fire again in that case. Facts where neither side matches the 2.0.0 rule are new detections 2.0.0 did not emit.

Rules for a side without 2.0.0 evidence:

| Evidence | `confidence` | `evidence_rule` |
|---|---|---|
| specific name | `inferred` | `list+request_controls+continuation` |
| specific name + end flag | `corroborated` | `…+continuation+end_flag` |
| generic name + token control | `inferred` | `…+generic_continuation+token_control` |
| generic name + end flag | `inferred` | `…+generic_continuation+end_flag` |
| generic name + token control + end flag | `corroborated` | `…+generic_continuation+token_control+end_flag` |

The confidence scale is `declared` (the contract language declares paging, as GraphQL connections do) > `corroborated` > `inferred`; OpenAPI never reaches `declared`. Response headers (`Link`), prose descriptions, isolated controls, continuations nested two levels down and bare arrays do not establish pagination. `before`/`after` show complete evidence, with null meaning no qualifying inference. This deliberately misses unusual conventions instead of making a certainty claim. Protobuf inference requires page_size/page_token input and next_page_token output with repeated result items. Adapters must justify any breaking verdict using explicit semantic evidence.

## JSON and public use

The v2 envelope has `schema_version`, `generator`, `old`, `new`, `summary`, `changes`, optional `deltas`, and optional `warnings` (omitted when empty: each `{code, spec, pointer, message}`; `spec` is `old`/`new` in a diff, `input` in a standalone surface, or `accept` for accept-file warnings; codes are `unresolved_security_scheme`, described [above](#openapi-security-requirements), `unparsed_definition`, a `definitions` entry that is not a valid schema and was compared as written, #188, whose changes have native kind `unparsed_definition_changed` and are Breaking unless the rule table classifies them, `duplicate_graphql_member`, an identical duplicate GraphQL member dropped with a warning, and the accept codes `accept_expired`, `accept_stale`, `accept_scope_mismatch`, whose `pointer` is the accept entry ID (`vc1_`/`vc2_`...), not a JSON pointer or coordinate). `summary` keeps severity totals over all facts and adds optional `accepted: {breaking, non_breaking, review}` (omitted when all zero); `breaking + non_breaking + review == len(changes)` still holds, and the breaking gate is `breaking > accepted.breaking` (including under `--omit-surfaces`, which preserves `changes`, `summary`, `warnings`, and gate exits). The standalone single-spec envelope `JsonSurface` (`vimanam surface`) carries `schema_version`, `generator`, `file_sha256`, `contract` and optional `warnings`. A change at or beneath a one-sided `$ref` the comparison refused to expand (past its expansion budget or chain cap) likewise fails closed, with native kind `expansion_cut`; both carry `fail_closed` in `details`. So does a position outside the schema grammar (`if`, `$defs`, `const`, an `enum` member written the same on both sides, ...) that is too large to expand in place: one change at the position, whose `before` and `after` are the two sides as written, and are equal when only something behind the reference changed. Where a schema is expected (`if`, `$defs`, ...) they leave out annotations; a value (`const`, `default`, an `enum` member) keeps everything, so an edited `description` in it changes the ID. The ID hashes what is written there, so it does not change with what is behind it: accepting it accepts every later change behind the same position, which is a reason to give the entry an `expires` date. Deprecations are looked for separately, within limits of their own. Where that search has to stop as well, a `deprecated` that may have changed behind the position is one `deprecated_changed` review fact there, also with `fail_closed`, instead of one at each expanded path; its `before` and `after` are the two sides as written. It is left out only when the `deprecated` keywords the two sides reach are certain to be the same. In a recursive schema that both sides change in other ways too, a deprecation can still be missed where only one side's expansion has ended; those other changes are reported. Each side contains raw `file_sha256` and the full `contract` surface. Hashes refer to exact parsed bytes. Deltas retain the OpenAPI hygiene/render profile. The v2 schema round-trips through serde; no CLI feature is required.

### Omitting the surfaces (`--omit-surfaces`)

The two `contract` surfaces are most of a v2 document: on large specs, megabytes of unchanged entities around a few kilobytes of `changes`. `diff --format json --omit-surfaces` writes the same document without them:

```json
{
  "schema_version": 2,
  "generator": { "name": "vimanam", "version": "…" },
  "surfaces_omitted": true,
  "old": { "file_sha256": "…" },
  "new": { "file_sha256": "…" },
  "summary": { … },
  "changes": [ … ],
  "deltas": { … }
}
```

- Each side keeps only `file_sha256`. `surfaces_omitted` is always `true` and appears only in this shape, so the default document is byte-identical with or without this feature and a consumer can tell an intentionally surface-free document from a truncated one.
- `schema_version`, `generator`, `summary`, `changes` (every `vc2_` ID, `ve2_` subject, `uses` and `same_edit_as` ID, native location, details) and `deltas` are exactly those of the default run. The summary is still counted over the full surfaces, and `--fail-on-breaking` / `--breaking` exit codes are unchanged.
- The surfaces are still built (the comparison and the `operations_changed` count walk them) but are dropped before serialisation, which is where the time and size go.
- What is no longer resolvable from the document: a `ve2_` ID's entity record — its kind, name, parent chain, attributes and references. Each change's `native` location (OpenAPI method/path/status/pointer, GraphQL schema coordinate, protobuf full name and number) and `native_kind` say where it is without a lookup, and entity IDs are content-derived from `{format, kind, coordinate}`, so a consumer that needs the records can rerun without the flag and join on the same IDs.
- Rejected with exit status 1 before any input is read or output created with Markdown (`--format markdown`, the default) or `--contract 1`: neither carries surfaces.

In the library, `JsonDiff::without_surfaces` turns a document into `JsonDiffWithoutSurfaces` (with `SideDigest` sides), which serialises to this shape and round-trips through serde.

```rust
let old = vimanam::parse_openapi("old.json")?;
let new = vimanam::parse_openapi("new.json")?;
let surface = vimanam::contract::openapi::adapt(&new);
let changes = vimanam::contract::openapi::diff(&old, &new)?;
let json = vimanam::contract::json::openapi(&old, &new, None, "old-hash", "new-hash")?;
let changes_only = json.without_surfaces(); // the --omit-surfaces shape
```

`openapi::parse` and `parse_bytes` return surfaces directly. Generic consumers implement `Adapter` and use `compare` on their own contracts. Neutral model kinds support renames, nullability, enum values, defaults, pagination and wire identity without forcing new parsers to use the HTTP-shaped v1 `Change` model.

### Standalone surface

`vimanam surface <FILE>` emits one spec's Contract v2 surface without comparing it to anything. The public envelope type is `vimanam::contract::json::JsonSurface` (module path only; no crate-root re-export, consistent with `JsonDiff`), ungated and round-tripping through serde. Its fields, in serialization order, are:

- `schema_version`: always `2`.
- `generator`: `{name, version}`, identical to the diff envelope.
- `file_sha256`: raw input bytes for single files (including YAML and `.proto` source), raw descriptor bytes for `.pb`/descriptor sets, and the NUL-separated `relative_path\0text\0` stream in sorted merge order for GraphQL SDL directories.
- `contract`: the adapted surface, identical (same JSON value and canonical serialization) to `.new.contract` of `vimanam diff <FILE> <FILE> --format json` for the same input and flags.
- `warnings`: omitted when empty. Each entry has `code`, `spec` (`"input"`), `pointer`, `message`:
  - OpenAPI `unparsed_definition`: pointer is `/definitions/<name>`, message uses single-input wording; these entries are derived directly from parsed `unparsed_schemas` and are not contract entities.
  - GraphQL `duplicate_graphql_member`: pointer is the warning's owner-member coordinate (`Query.x`, `Query.user.arg`, `@tag.name`, `@tag.FIELD`), not a canonical GraphQL schema coordinate; message is the warning text without the `vimanam: ` prefix.
  - Warnings are also printed to stderr (`vimanam: warning: ...` for OpenAPI, `vimanam: <message>` for GraphQL). In diff JSON both kinds use `old`/`new`, and a GraphQL message starts with that side (`old: ignoring identical duplicate ...`), as on stderr. Diff JSON has the GraphQL warnings since the release after 2.9.0. Protobuf emits no warnings.

Format detection matches `diff` (directory => GraphQL SDL; `.graphql`/`.graphqls` => SDL; introspection bytes containing a `__schema` object sniffed regardless of extension; protobuf extensions; otherwise OpenAPI JSON/YAML with fallback). Flags are `-I`/`--proto-path` for `.proto` imports, `-o`/`--output` (a file path, not a directory; `-o -` is a literal file), OpenAPI-only `--include-extensions` and `--exclude-extension` (exclusion applied before adapting; inclusion attaches extensions to operation entities without changing `ve2_` IDs), `--no-report` as a no-op, and `--contract` accepted only as `2` (`--contract 1` exits 1). Markdown-only conversion flags passed on `surface` (after the subcommand) exit 1 before any output file is created; flags before `surface` and other diff-only flags are clap usage errors (exit 2). Success exits 0 and never 3.

```rust
let bytes = std::fs::read("spec.json")?;
let doc = vimanam::parse_openapi_bytes(&bytes, "json", None)?;
let contract = vimanam::contract::openapi::adapt(&doc);
let surface = vimanam::contract::json::JsonSurface::new(
    contract,
    vimanam::diff::json::sha256_hex(&bytes),
    vec![],
);
```

## Limits

OpenAPI parsing, the cap on expanding a chain of one-sided references and operation comparison limits remain as documented for v1: exact media-type keys (above), exact HTTP path matching (plus the unique move pairing above), composition compared by index, supported OpenAPI schema grammar rather than all JSON Schema. Independent type comparison retains local `$ref` identity and includes default/deprecation facts; descriptions, titles and `x-*` extensions are annotations except for opt-in `--report-descriptions` facts (described above), while schema-level `examples` is semantic (compared and hashed as noted under Exact hashed inputs and exclusions; the deprecated `example` remains an annotation). No automatic rename matching, GraphQL/protobuf parsing or focused multi-format Markdown/Skill rendering was part of #124; the protobuf and GraphQL adapters below add them. Large v2 surfaces add output volume by design; callers needing only changes can select that field after parsing.


## Protobuf adapter

The protobuf adapter now implements this surface for proto2/proto3 and complete
FileDescriptorSets. Fields match on containing message FQN and field number;
enum labels include their names to support aliases. Native locations retain FQN
and number, with adapter-owned wire/source/JSON impacts and scoped failure gates.
See [protobuf contracts](protobuf.md) for parser requirements, explicit Editions
rejection, native rule names, stable identities and committed import handling.

## GraphQL adapter

The GraphQL adapter implements this surface for SDL (single or merged files)
and introspection results. Root fields are operations under their root
service; types, custom directives (`@name`), fields, arguments
(`Type.field(arg:)` and `@name(arg:)`), input fields and enum values use schema
coordinates. List-to-connection transitions (Relay `edges { node }` or a
`nodes` list, with `pageInfo`) are `breaking` pagination facts; connection
control changes are `review`. Identical duplicate-member warnings are
`duplicate_graphql_member` in the standalone `vimanam surface` envelope and in
diff JSON. See [GraphQL contracts](graphql.md).
