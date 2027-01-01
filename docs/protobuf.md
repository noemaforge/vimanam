# Protocol Buffers and gRPC contracts

Vimanam accepts proto2/proto3 `.proto` source and binary `FileDescriptorSet`
inputs (`.pb`, `.bin`, `.binpb`, `.fds`, `.desc`, `.descriptor`, `.protoset`).
Both `.proto` source compilation (via `protox`, including Google well-known
imports and `source_code_info`) and descriptor decoding run in pure Rust with
no external `protoc` or `buf` binary required. Prebuilt descriptors are also
supported; build complete descriptors using:

```sh
protoc -I proto --include_imports --descriptor_set_out=api.pb proto/api.proto
buf build -o api.pb
```

The pinned Rust reflection library currently supports proto2/proto3 only.
**Editions and unknown syntax are explicitly rejected**, including descriptor
inputs, before any output is created. Vimanam does not relabel Editions as proto2
or proto3: resolved edition features would otherwise be lost. Original descriptor
bytes and reflection options retain unknown/custom options and import metadata.
Imported types and services participate in the surface and comparison.

```sh
vimanam proto/api.proto -I proto --detail full --include-schemas
vimanam api.pb --operation 'RPC example.v1.Service.List' --max-tokens 1600
vimanam api.pb --schema example.v1.ListRequest
vimanam api.pb --output-mode skill --detail full --include-schemas -o context/
vimanam diff old.pb new.pb --format json --report
vimanam diff old.proto new.proto -I proto --fail-on-breaking --breaking wire
vimanam diff old/proto/api.proto new/proto/api.proto --old-proto-path old/proto --new-proto-path new/proto
vimanam diff --from-ref v1 --to-ref v2 --spec proto/api.proto -I proto --breaking source --fail-on-breaking
vimanam surface proto/api.proto -I proto
vimanam surface api.pb
```

A shared `-I` list serves both sides of a file-pair diff, so two checkouts of
one tree would resolve both sides' imports from the first root. Repeatable
`--old-proto-path` / `--new-proto-path` give each side its own roots; a side's
list replaces `-I` for that side (a side without one keeps `-I`). They require
`.proto` sources for OLD and NEW and are rejected with `--from-ref`/`--to-ref`
(exit 1, before output is created).

`vimanam surface <FILE>` emits the standalone Contract v2 JSON envelope for one
protobuf input. A `.proto` input hashes its raw source bytes and uses `-I` for
imports (compiled in pure Rust with no `protoc`; `-I` roots are searched before
the entry file's directory, so sibling imports resolve without `-I`). A `.pb`
or descriptor-set input hashes its raw descriptor bytes and ignores `-I`.
`--include-extensions`/`--exclude-extension` are OpenAPI-only and are rejected
with status 1 on protobuf; Markdown-only conversion flags passed after
`surface` are rejected with status 1 before output is created.

Operation IDs are fully qualified RPC names. Markdown uses native `RPC`, input
message and `result` labels; messages show field numbers, JSON names, oneofs,
requiredness and presence. Enum descriptions retain value numbers. When
`source_code_info` is present (always included for `.proto` inputs, and for
descriptors built with `--include_source_info`), leading and trailing `.proto`
comments (detached comments excluded) are surfaced in Markdown and as
`attributes.description` (`string | null`) on v2 JSON entities (services, RPCs,
messages, oneofs, fields, extensions, enums and enum values; `null` on file and
package metadata entities and when `source_code_info` is absent) without
altering neutral entity IDs or default diff facts. With
`--report-descriptions`, comment changes on surviving entities become review
`description_changed` facts (`enum_value_description_changed` on enum values)
when both sides' entity defining files carry `source_code_info` locations;
entities whose defining file lacks source info on either side (for example
`.pb` descriptors built without `--include_source_info`, or the affected files
in a mixed descriptor set) are skipped instead of producing false removals.
The existing
selection, schema-depth, budget and protected split/Skill-tree machinery applies.
Use `--operation-id example.v1.Service.List` as an alternative to `--operation`.
Schemas use their fully qualified names, including nested types.

Git source comparisons require an explicit `--spec` (or paired `--from-spec` and
`--to-spec`) because existing OpenAPI automatic candidate discovery is unchanged.
Committed `.proto` entries at the exact selected commit are validated and
resolved directly from Git blobs in memory. Include roots are
repository-relative and cannot escape it; symlink proto entries are rejected.
Imports cannot read newer worktree files. Standard Google well-known imports
remain available. Descriptor sets at Git refs are decoded directly. Missing
imports fail before output creation.

## Identity and compatibility

Neutral contract v2 is the protobuf JSON format; `--contract 1` is OpenAPI-only
and rejects protobuf input before creating output. Symbol IDs use fully qualified
names. Fields retain their containing message plus field number, so a same-number
rename remains a surviving wire identity. Enum value IDs additionally include the
name to preserve distinct `allow_alias` labels. Native locations always retain
full names and numbers. Entities and facts are sorted; comments, source-info,
file order and declaration order do not alter entity identity or default change
IDs (opt-in `--report-descriptions` facts hash their comment text into their
own new `vc2_` IDs; existing kinds' IDs are unchanged).
Each descriptor file is represented by a `type` entity with `kind: file` and
its file options. File additions/removals are provenance metadata and do not
act as removed/added message APIs. File-option changes are compared once per
file, and file syntax changes are also tracked on the file entity itself (in
addition to messages, enums, and services that carry `syntax`) so empty,
extension-only, and uniquely paired renamed files still report
`FILE_SAME_SYNTAX`; renamed files are paired only when their declared symbols
identify a unique counterpart.

`--breaking wire|source|all` scopes **only** the protobuf failure gate. The full
report always includes every fact. Default `all` fails on any breaking fact;
OpenAPI behavior is unchanged. Source scope includes JSON compatibility impacts.
Changes needing review never trigger exit 3.

A gRPC client calls a path such as `/p.v1.Store/Get`. Removing or renaming
the service or method breaks that call even if the message bytes stay the
same. The wire gate still fails after a deprecation notice period.

For package changes, Vimanam checks the entire old package across files.
Even moving a data-only file out of a package that declares a service trips
the wire gate. For packages without services the change breaks source only.
Ordinary message bytes omit the package name, but `google.protobuf.Any` type
URLs include it. If you use `Any`, keep the default `--breaking all`.

| Evidence | Verdict / dimension | Native rule |
|---|---|---|
| Field type changes | Breaking wire, source, JSON | `FIELD_SAME_TYPE` |
| Field cardinality (`optional`, `required`, `repeated`) changes | Breaking wire and source | `FIELD_SAME_CARDINALITY` |
| Field explicit-presence tracking changes (proto3 `int32` ↔ `optional int32`) | Breaking source | `FIELD_SAME_PRESENCE` |
| Required field added to an existing message | Breaking wire and source | `PROTOBUF_SURFACE_CHANGED` |
| Required field removed | Breaking wire and source even when its number is reserved | `FIELD_REQUIRED_NO_DELETE` |
| Field removed without reserving its number | Breaking wire; removal also breaks source | `FIELD_NO_DELETE_UNLESS_NUMBER_RESERVED`, `FIELD_NO_DELETE` |
| Proto2 group changes to an embedded message | Breaking wire and source because group tags use wire types 3/4 | `FIELD_SAME_GROUP_ENCODING` |
| Enum value removed without reserving number | Breaking wire; removal also breaks source | `ENUM_VALUE_NO_DELETE_UNLESS_NUMBER_RESERVED`, `ENUM_VALUE_NO_DELETE` |
| Existing enum label reassigned to another used number | Breaking wire | `ENUM_VALUE_NUMBER_REUSED` |
| Previously reserved number/name becomes active | Breaking wire and source for number; source/JSON for name | `RESERVED_IDENTITY_REUSED` |
| Existing field's oneof membership changes | Conservatively breaking wire/source | `FIELD_SAME_ONEOF` |
| Field renamed at the same number/type | Breaking source/JSON | `FIELD_SAME_NAME` |
| JSON name changes | Breaking source/JSON | `FIELD_SAME_JSON_NAME` |
| Message, enum or oneof removed or renamed | Breaking source | `MESSAGE_NO_DELETE`, `ENUM_NO_DELETE`, `ONEOF_NO_DELETE` |
| Service or RPC removed or renamed | Breaking wire and source | `SERVICE_NO_DELETE`, `RPC_NO_DELETE` |
| Package removed or changed | Breaking source, also wire if the old package declared a service | `TYPE_NO_DELETE` (package), `FILE_SAME_PACKAGE` |
| File syntax (`proto2` ↔ `proto3`) changes | Breaking wire and source | `FILE_SAME_SYNTAX` |
| RPC request or response message type changes | Breaking wire and source | `RPC_SAME_REQUEST_TYPE`, `RPC_SAME_RESPONSE_TYPE` |
| RPC streaming changes | Breaking wire (gRPC framing), source, JSON | `RPC_SAME_CLIENT_STREAMING`, `RPC_SAME_SERVER_STREAMING` |
| New message, optional/repeated field, enum, enum label, oneof, service, RPC (or required field in a new message) | Non-breaking | `PROTOBUF_SURFACE_CHANGED` |
| Effective defaults, deprecation, inferred pagination, file options, unknown/custom options | Review (`source` for defaults, deprecation, pagination) | `DEPRECATED_CHANGED`, `FILE_OPTIONS_CHANGED`, `RPC_PAGINATION_CHANGED`, `PROTOBUF_SURFACE_CHANGED` |
| Description/comment changes with `--report-descriptions` | Review (`source`) | `DESCRIPTION_CHANGED` (neutral kind `description_changed`, or `enum_value_description_changed` on enum values); per-entity defining-file source-info guard skips entities whose defining file lacks source info on either side (`.pb` without source info and mixed descriptor files skip those entities); RPC `Operation` comment changes increment `operations_changed`, while message/enum/oneof/field/extension/value/service facts do not |

These native names align with [Buf's rule vocabulary](https://buf.build/docs/breaking/rules/)
where applicable; Vimanam does not claim to implement every Buf category/rule.
Field type changes are conservative, including usage-dependent wire-compatible
conversions. [Protobuf's evolution guidance](https://protobuf.dev/programming-guides/proto3/)
explains the distinction between safe and compatible changes. A schema cannot
prove that a same-type, same-number rename changes semantic meaning: Vimanam
reports a source/JSON break instead of inventing a wire verdict. Alias additions
are non-breaking; alias removals break source, but do not delete the wire number
while another label retains it. Numeric reservation bounds handle the full signed
enum range. Effective defaults are compared after reflection resolves them, so
changing the first enum value can change an implicit proto2 default. Explicit
defaults that resolve to the same value remain stable, and non-finite float
defaults retain typed `NaN`/infinity representations in the neutral surface.
Files under `google/protobuf/` (well-known types and `descriptor.proto`) ship
with each compiler, so a descriptor set built by one `protoc` release and sources
compiled by protox differ inside them without any contract change. `diff` drops
findings whose subject is defined only in those bundled files; user extensions
of `google.protobuf.*Options`, applied custom options and fields that reference
well-known types live in user files and stay reported. When neither input has a
file outside `google/protobuf/`, every finding is kept. The neutral surfaces in
JSON output still list bundled entities.
Applied options whose extension or field is declared `retention =
RETENTION_SOURCE` are dropped before comparison: protoc strips them from
descriptor output while protox keeps them, so the surface holds only what
survives into descriptors.
Source-retention option values are therefore never compared, even between two
`.proto` inputs, matching protoc descriptor output. The bundled-file filter
classifies files by the `google/protobuf/` path prefix, so a user file vendored
at that path is treated as bundled.
Package namespace entities are represented as `type` entities with
`kind: package`, allowing file-package facts to reference an entity present in
the compared surface.

An RPC with `page_size` and `page_token` request fields and `next_page_token`
response fields has inferred AIP-158 pagination. Gaining/losing this shape emits
`pagination_changed` with a review verdict: names alone do not prove server behavior.
Vimanam provides no runtime gRPC reflection or clients.

The public library surface is `contract::protobuf::{Document, adapt, diff,
documentation, write_diff}` and is available with
`default-features = false, features = ["protobuf"]`.
`Document::decode` does not invoke external programs and retains original bytes.
`documentation` returns the existing renderer IR; its `RPC` and `result` labels
are protobuf-native and should not be interpreted as HTTP methods/statuses.
