# GraphQL contracts

Vimanam reads GraphQL schemas as:

- **SDL**: a `.graphql` or `.graphqls` file, or a directory. Every SDL file
  below a directory (recursively, sorted by path) is merged. Symlinked files
  and directories are followed; a directory reached twice (including symlink
  loops) is read once, and a file reachable through several paths is merged
  once, under its first path in sort order. A dangling `.graphql`/`.graphqls`
  link is an error; `extend schema`, `extend type`, `extend enum`, … may appear
  in any file. Duplicate schema/type definitions, duplicate root operations,
  duplicate members from extensions, extensions of undefined types and
  references to undefined types are errors naming the file. A member
  (field, argument, input field, enum value, interface, union member or
  directive location)
  repeated inside one definition or one extension block is an error when the
  repeat differs in type, arguments (matched by name), default or deprecation;
  identical repeats (GitHub's published schema has some) are dropped, keeping
  the first occurrence and its description, with one stderr warning per member
  giving the count (`diff` labels it `old:`/`new:`). Introspection JSON follows
  the same rule.
- **Introspection JSON**: the result of an introspection query, either
  `{"data": {"__schema": …}}` or `{"__schema": …}`. Top-level conversion treats
  a `.json` input as GraphQL only when it contains a `__schema` object, so
  OpenAPI JSON is unaffected. `diff` and `surface` sniff introspection bytes
  regardless of file extension (matching each other).

Built-in scalars, built-in directives (`@skip`, `@include`, `@deprecated`,
`@specifiedBy`, `@oneOf`), and `__` introspection types are excluded from both
sources, deprecation without a reason uses the specification default
(`No longer supported`), and defaults are printed as canonical GraphQL
literals, so SDL and introspection of the same schema produce the same surface
and no changes. Without a `schema { … }` definition the roots are `Query`,
`Mutation` and `Subscription` when defined (merged with any `extend schema`
declarations). Custom directive definitions (`directive @name(…) on …`) are
compared across both SDL and introspection; applied directives other than
`@deprecated` are not modeled.

Capture introspection with input-value deprecation enabled (graphql-js
`inputValueDeprecation: true`, or `args(includeDeprecated: true)` and
`inputFields(includeDeprecated: true)` in the query). Without it, servers omit
deprecated arguments and input fields, which then compare as removed against
SDL or a fuller capture.

```sh
vimanam schema.graphql --detail full --include-schemas
vimanam schema/ --operation 'QUERY Query.user' --max-tokens 1600
vimanam introspection.json --schema User
vimanam schema.graphql --output-mode skill --detail full --include-schemas -o context/
vimanam diff old.graphql new.graphql --report --fail-on-breaking
vimanam diff old.graphql new.graphql --format json
vimanam diff old.graphql new.graphql --context --max-tokens 2000
vimanam diff --from-ref v1 --to-ref v2 --spec api/schema.graphql
vimanam surface schema.graphql
vimanam surface schema/
vimanam surface introspection.json
```

## Mapping

| GraphQL | Neutral |
|---|---|
| `Query` / `Mutation` / `Subscription` root type | service, plus the root named type |
| Root field `Query.user` | operation (`services` = its root) |
| Object, interface, input, enum, union, scalar | named type (`attributes.kind`, sorted `interfaces`/`members`) |
| Directive `directive @tag(…) on …` | named type (`@tag`, `attributes.kind = "directive"`, `repeatable`, sorted `locations`) |
| Field `User.name`, input field `UserInput.name` | field |
| Argument `Query.user(id:)`, directive argument `@tag(name:)` | argument (parent = its field/operation/directive) |
| Enum value `Role.ADMIN` | value |
| `@deprecated(reason:)` | `deprecated` / `deprecation_reason` attributes; `deprecated_changed` |
| SDL / introspection descriptions | `attributes.description` (`string \| null`) on services, types, directives, operations, fields, arguments, and enum values |

Entity IDs hash the schema coordinate (`ve2_`), so descriptions and declaration
order never change them, and description-only edits emit no diff facts by
default. With `--report-descriptions`, description changes are reported as
review `description_changed` facts (`enum_value_description_changed` on enum
values) on `Type` (including root types and custom directives), `Field`,
`Argument` (field and directive arguments), root `Operation`, and enum `Value`
entities. The root type description is reported once on the root `Type`, never
also on `Service`; root `Operation` and their `Argument` facts increment
`operations_changed`, while `Type`/`Field`/`Value` (including the root `Type`)
and directive/input-field facts do not. Native locations carry the coordinate.
A root type renamed through `schema { query: … }` changes its operation
coordinates and is reported as removal plus addition.

## Rules

Impacts are `source`. Native rule names appear in `native_kind`.

| Change | Severity | Native kind |
|---|---|---|
| Type removed | breaking | `TYPE_REMOVED` |
| Type kind changed | breaking | `TYPE_KIND_CHANGED` |
| Root type removed | breaking | `ROOT_TYPE_REMOVED` |
| Field / root field removed | breaking | `FIELD_REMOVED` |
| Argument removed | breaking | `ARG_REMOVED` |
| Input field removed | breaking | `INPUT_FIELD_REMOVED` |
| Enum value removed | breaking | `ENUM_VALUE_REMOVED` |
| Output field made nullable (any wrapper) | breaking | `FIELD_MADE_NULLABLE` |
| Output field type changed | breaking | `FIELD_TYPE_CHANGED` |
| Argument / input field made non-null without a default | breaking | `ARG_MADE_NON_NULL`, `INPUT_FIELD_MADE_NON_NULL` |
| Argument / input field type changed | breaking | `ARG_TYPE_CHANGED`, `INPUT_FIELD_TYPE_CHANGED` |
| Required argument / input field added | breaking | `ARG_ADDED_REQUIRED`, `INPUT_FIELD_ADDED_REQUIRED` |
| Type removed from a union | breaking | `UNION_MEMBER_REMOVED` |
| Interface removed from an object/interface | breaking | `INTERFACE_REMOVED` |
| Directive, directive location, or `repeatable` removed | breaking | `DIRECTIVE_REMOVED`, `DIRECTIVE_LOCATION_REMOVED`, `DIRECTIVE_REPEATABLE_REMOVED` |
| List field became a connection (`edges` or `nodes`), or back | breaking | `RELAY_CONNECTION_ADOPTED`, `RELAY_CONNECTION_REMOVED` |
| Type, field, root type, directive, or optional argument/input field added | non-breaking | `TYPE_ADDED`, `FIELD_ADDED`, `ROOT_TYPE_ADDED`, `DIRECTIVE_ADDED`, `*_ADDED_OPTIONAL` |
| Directive location or `repeatable` added | non-breaking | `DIRECTIVE_LOCATION_ADDED`, `DIRECTIVE_REPEATABLE_ADDED` |
| Output field made non-null | non-breaking | `FIELD_MADE_NON_NULL` |
| Input made nullable, or non-null with a default | non-breaking | `*_MADE_NULLABLE`, `*_MADE_NON_NULL_WITH_DEFAULT` |
| Interface added | non-breaking | `INTERFACE_ADDED` |
| Enum value added to an input-only enum | non-breaking | `ENUM_VALUE_ADDED` |
| Deprecation added, removed or reason changed | non-breaking | `DEPRECATION_*` |
| Enum value added to an enum used by an output field | review | `ENUM_VALUE_ADDED_TO_OUTPUT` |
| Type added to a union | review | `UNION_MEMBER_ADDED` |
| Default value changed | review | `ARG_DEFAULT_CHANGED`, `INPUT_FIELD_DEFAULT_CHANGED` |
| Relay connection controls changed | review | `RELAY_CONNECTION_CONTROLS_CHANGED` |
| Description changed with `--report-descriptions` | review | `DESCRIPTION_CHANGED` (neutral kind `description_changed`, or `enum_value_description_changed` on enum values) |

Description-only changes are not reported by default. With
`--report-descriptions` they are review facts (`description_changed`;
`enum_value_description_changed` on enum values) with native kind
`DESCRIPTION_CHANGED` and `impacts: ["source"]`; see the mapping section for
subject scope and `operations_changed` rules. A removed type or directive does not
also list its members or arguments; a removed root type also lists its removed
operations. Directive rules apply uniformly to both executable and type-system
directives, and directive arguments follow the standard `ARG_*` rules at
coordinate `@name(arg:)`. Type changes are compared wrapper by wrapper: output
positions may only become stricter, input positions may only become looser.

## Pagination

A field is a connection when its named result type (object or interface) has
`pageInfo` and either `edges` whose type has `node` (Relay) or a list `nodes`
field (the GitHub-style shortcut), and the field accepts `first` and `after`
(forward) or `last` and `before` (backward-only). Evidence records the
connection and item types (the edge's `node`, else the `nodes` element) and the
`first`/`after`/`last`/`before` argument types and defaults; a list result
records `shape: list`. A list field becoming a connection (or the reverse) is a
breaking `pagination_changed` fact (`RELAY_CONNECTION_ADOPTED`/`_REMOVED`)
beside the underlying `field_type_changed` fact. Details name the matched
`connection_fields` (`edges`, `nodes` or `edges+nodes`) and `confidence`:
`declared` for `edges`, and for `nodes` when `pageInfo` has `hasNextPage` and
`endCursor`; otherwise `inferred`. (`connection_fields` is part of the hashed
details, so these `vc2_` IDs differ from pre-release builds that lacked it.) Adding `nodes` beside `edges` is not an
evidence change. A change of connection control types, defaults or presence is
`review`. Non-Relay shapes (`items` + `nextCursor`) and `edges` without
`pageInfo` are not connections. GraphQL has no standard declaration of
page-size limits, so limits are not inferred.

## Output

`diff` Markdown groups facts by verdict, sorted by coordinate; `--report` adds
entity, type, directive and root-field counts. `--format json` is contract v2;
`--contract 1` and `--breaking wire|source` are rejected before output is
created. `--fail-on-breaking` exits 3 when any breaking fact exists.

`vimanam surface <FILE>` emits the standalone Contract v2 JSON envelope for one
GraphQL input: a single SDL file, an SDL directory (hashed as the NUL-separated
`relative_path\0text\0` stream in sorted merge order), or introspection JSON
(sniffed from bytes regardless of extension, matching `diff`). Identical
duplicate members appear in `warnings` as
`{code: "duplicate_graphql_member", spec: "input", pointer: "<owner-member coordinate>", message: ...}`
(for example `pointer: "Query.x"` or `"@tag.FIELD"`; the pointer is the
warning's owner-member coordinate, not a canonical schema coordinate) and on
stderr; conflicting duplicates fail before output is created. `diff --format
json` has the same warnings with `spec` `old` or `new`, and a message that
starts with that side.

`--context` (Markdown only) appends focused context for the new schema's root
fields affected by the changes: a fact on a root field or its arguments, or on
any type reachable from its arguments or result. They are rendered at full
detail with schemas, and `--max-tokens N` lowers detail until the context fits.
Removed root fields have no new-schema context.

Conversion renders root fields as operations with `QUERY`, `MUTATION` or
`SUBSCRIPTION` and the coordinate (`--operation 'QUERY Query.user'` or
`--operation-id Query.user`), an *Arguments* table and a *Result*. Non-root
types are schemas (`--schema User`). With `--detail full --include-schemas`,
the *Request Schema* lists each argument whose type is an input object, enum or
custom scalar (possibly in a list) as its own root, linked to and expanded in
*Schema Definitions* the way an OpenAPI request body is; built-in scalar
arguments appear only in the *Arguments* table. A list-wrapped argument
(`[Input!]`) renders an array row plus an item row, so the list consumes one
`--schema-depth` level before the item type. Budgets, schema depth, split
and Skill trees reuse the shared renderer.

## Git refs

`--from-ref`/`--to-ref` use the committed bytes of a single SDL or
introspection file selected with `--spec` (or `--from-spec`/`--to-spec`);
automatic candidate discovery remains OpenAPI-only. Directory merging is
available for file inputs only.

## Not covered

Federation directives, schema stitching and executable documents (client
operations) are out of scope; client impact is the caller's job, as it is for
OpenAPI.
