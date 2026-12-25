# Labelled diff accuracy: selection rule and labelling rubric

This file was committed before any pair in the corpus was compared with any
tool. Later corrections are listed in "Changes after scoring" at the end, with a
reason each.

**Who made the labels:** AI agents. No person labelled or checked the entries in
`labels/`. Treat them as a careful, evidence-backed first pass, not as expert
consensus.

## Which version pairs are in

The rule decides by name and position. No diff output was consulted.

- **S1, named pairs.** Every real pair that issue #171 names with exact versions.
- **S2, histories already scripted here.** From the Stripe, octokit GraphQL and
  OpenTelemetry series in `benchmark-diff-accuracy*.py`: the first pair, the last
  pair, and for OpenTelemetry the fourth of eight. Stripe contributes only the
  pair S1 names and the last pair, so that it can't dominate.
- **S3, added projects.** Enough well-known public projects to give each format
  at least three. For each: the two newest minor `.0` releases on 2026-12-26 (the
  *feature pair*), and the newest patch release against the one before it, or
  against its `.0` (the *maintenance pair*).
- **S4, major versions.** Protobuf and GraphQL contracts rarely break inside a
  major version, so the newest crossing of a major version is added for one or
  more projects where the project has one.
- **Exclusions.** A pair is dropped, and the drop recorded in `corpus.json` with
  its reason, only when (a) a source isn't publicly readable or isn't pinned,
  (b) it is a made-up demonstration contract, (c) both sides are byte-identical,
  so there is nothing to compare, or (d) the raw structural comparison lists more
  than 400 changes, which is more than could be labelled with care.

## The question each label answers

*Could a consumer that used the old contract correctly stop compiling, fail on
the wire, or get materially different data or behaviour after the provider moves
to the new contract, without the consumer changing anything?*

A consumer here is code outside the provider's control. It ignores response
fields it doesn't know ([Zalando #108](https://opensource.zalando.com/restful-api-guidelines/#108))
and sends only what the old document allows.

| Label | Meaning |
|---|---|
| `breaking` | Yes, for any consumer that uses the changed element as documented. |
| `needs-review` | It depends on how the consumer was written or generated, or on server behaviour that neither document settles. |
| `non-breaking` | No conforming consumer is affected. |
| `out-of-scope` | Not a change to the contract, or not something a comparison of two contract files can show. Never scored. |

Each entry records what was looked at: the coordinate, a short reason, and a
link when a changelog or upstream source decided it. Three policies apply across
formats.

- **Evidence beats the document.** If the project's changelog or source shows
  that the service didn't change and only its description was corrected, the
  label is what happens to consumers (usually `non-breaking`), and the entry is
  tagged `spec-correction`. If they show a change of behaviour that the schema
  edit hides, the entry is tagged `behaviour-change`. Both kinds also carry
  `face_value`, the label the two documents alone would earn. Results are given
  both ways, because no tool that reads only the documents can tell.
- **Announced instability doesn't excuse a break.** A removed preview or alpha
  element is `breaking`, tagged `unstable`.
- **One cause, one real change.** A tool may report one edit in several records.
  Every record gets a label. Recall counts causes.

The labeller doesn't see any tool's severity.

## OpenAPI and Swagger

Sources: [Zalando's compatibility rules](https://opensource.zalando.com/restful-api-guidelines/#compatibility)
(on-the-wire, split by input and output),
[AIP-180](https://google.aip.dev/180), JSON Schema validation semantics, and
RFC 9110. These documents mostly feed hand-written or loosely generated HTTP
clients, so an edit that changes only names inside regenerated code is
`needs-review`, not `breaking`.

| Change | Request (consumer sends) | Response (consumer reads) |
|---|---|---|
| Operation, or its path or method, removed | `breaking` | `breaking` |
| Operation added | `non-breaking` | `non-breaking` |
| Property or parameter removed | `breaking`: what it asked for is no longer honoured | `breaking`, optional or not |
| Property or parameter added | `breaking` if required, else `non-breaking` | `non-breaking` |
| Optional → required | `breaking` | `non-breaking` |
| Required → optional | `non-breaking` | `breaking` |
| Not nullable → nullable | `non-breaking` | `breaking` |
| Nullable → not nullable | `breaking` | `non-breaking` |
| Type changed, new set of values wider (`integer` → `number`) | `non-breaking` | `breaking` |
| Type changed, new set narrower | `breaking` | `non-breaking` |
| Type changed, sets overlap or are disjoint | `breaking` | `breaking` |
| Enum value removed | `breaking` | `non-breaking` |
| Enum value added | `non-breaking` | `needs-review`: AIP-180 permits it with caution, Zalando forbids it |
| Free value → enum, or enum → free value | as removal / addition | as removal / addition |
| `oneOf`/`anyOf` branch added / removed | as an enum value | as an enum value |
| Bound, length or pattern tightened | `breaking` when values a consumer could plausibly send are now refused, `non-breaking` when only unrepresentable values are | `non-breaking` |
| Bound, length or pattern loosened | `non-breaking` | `needs-review` (AIP-180 on string lengths) |
| `format` added, removed or changed | `needs-review`, `non-breaking` if only wider | `needs-review` |
| Default changed from one value to another | `breaking` (AIP-180: default values must not change) | `non-breaking` |
| Default added or removed | `needs-review`; `non-breaking` when the text or notes show it was already so | `non-breaking` |
| `additionalProperties` → `false` | `breaking` | `non-breaking` |
| Media type removed / added | `breaking` / `non-breaking` | `breaking` / `non-breaking` |
| Success status removed / added | | `breaking` / `needs-review` |
| Error status removed / added | | `needs-review` / `non-breaking` (RFC 9110 §15: treat an unknown code as x00) |
| Documented response header removed | | `breaking` |
| Authentication newly required / no longer required | `breaking` / `non-breaking` | |
| Server or base path removed | `breaking` | |

- `operationId`, tag or component name changed with the same shape:
  `needs-review`. Nothing changes on the wire; generated names do.
- Inline schema extracted to a component, or the reverse, with the same shape:
  `non-breaking`. An inline schema has no name in the contract.
- Two spellings of one set of values (`enum: [v]` and `const: v`, `nullable: true`
  and `type: [.., "null"]`): `non-breaking`.
- A component that no operation reaches: `non-breaking`.
- Deprecation: `non-breaking`. Descriptions, examples, titles and `x-*`
  extensions: `out-of-scope`.
- A change inside a shared component is labelled once per direction that reaches
  it. A fact about the type as a whole takes the strictest of those directions.
- Webhook payloads are read by the consumer, so they follow the response column.

## Protocol Buffers

Sources: [Updating a message type](https://protobuf.dev/programming-guides/proto3/#updating),
[ProtoJSON wire safety](https://protobuf.dev/programming-guides/json/#json-wire-safety)
and [AIP-180](https://google.aip.dev/180), which asks for source, wire and
semantic compatibility. Consumers of a `.proto` compile it, so a certain
compile error in generated code is `breaking` here. Each `breaking` entry lists its impacts: `wire` (binary), `json`, `source`.

| Change | Label | Impacts |
|---|---|---|
| Field, enum value, message, enum, service or method removed | `breaking` | source; wire for a method or service. The binary form of a removed field stays parseable |
| Field, enum value, message or method added; new field in an existing `oneof` | `non-breaking` | |
| Field or enum value renamed, same number | `breaking` | source, json |
| Field number changed | `breaking` | wire (and json unaffected) |
| Field type changed, incompatible encoding | `breaking` | wire, json, source |
| Field type changed, compatible encoding | `breaking` | source, and json where the JSON form differs |
| Singular ↔ repeated, `map` ↔ not | `breaking` | source, json, wire where parsing differs |
| Existing field moved into or out of a `oneof` | `breaking` (AIP-180) | source; wire if the `oneof` already existed |
| Explicit presence added or removed | `breaking` | source |
| Method request or response type, or streaming, changed | `breaking` | wire, source |
| Package renamed, message moved to another package | `breaking` | source, wire for services and `Any` |
| File removed or renamed | `breaking` | source |
| Language option changed (`go_package`, `java_package`) | `needs-review`: only that language's consumers | |
| `reserved` added / removed | `non-breaking` / `needs-review` | |
| Deprecation, comments | `non-breaking`, `out-of-scope` | |
| Validation or behaviour option changed | as the matching OpenAPI request row | |

## GraphQL

Source: the validation rules of the
[GraphQL specification](https://spec.graphql.org/September2025/#sec-Validation).
A change is `breaking` when an operation that was valid stops being valid, or
returns a value its types ruled out.

| Change | Label |
|---|---|
| Type, field, argument, input field, directive or directive argument removed | `breaking` |
| Interface implementation or union member removed | `breaking` |
| Enum value removed | `breaking` if the enum is used in an input, else `needs-review`: a client may name it only in its own code |
| Type, field, optional argument or optional input field added | `non-breaking` |
| Required argument or input field added, or one made required | `breaking` |
| Output type changed: non-null added / removed | `non-breaking` / `breaking` |
| Input type changed: non-null added / removed | `breaking` / `non-breaking` |
| Any other type change | `breaking` |
| Enum value or union member added, interface implementation added | `needs-review` when a client can read it, else `non-breaking` |
| Argument or input default changed from one value to another | `breaking` (AIP-180, as above) |
| Default added or removed, type otherwise unchanged | `needs-review` |
| Type kind changed | `breaking` |
| Deprecation, descriptions | `non-breaking`, `out-of-scope` |

## Rule-based labels

A group of changes with one rule and one cause may be labelled together. The
entry names the rule (`R...`, listed in the labels file with its wording), and a
sample is checked one by one. The results report how many labels were made this
way and how many of those were checked individually.

## From changes to change IDs

Vimanam's v2 JSON often describes one edit in several records: one for the use,
one for the named type, one for each side of a rename. The `ids` map in each
labels file ties every `vc2_` ID to the changes that the record is about. The
match uses names and pointers only (`match.py`), and the tie was made and
committed with severities hidden. A record takes the strictest label of the
changes it covers.

Some records have no change of their own to point to. They get a fixed label from
the `derived` rules (`D1` to `D7`) in `labels/rules.json`. These were written
before the first score.

## Changes after scoring

Labels changed after the first score, with the reason for each:

1. **Saleor 3.22.0 to 3.23.0, eight entries, `breaking` to `non-breaking`:**
   `AppExtension.mountName`, `.targetName` and `.settings`, the same three on
   `AppManifestExtension`, and `AppExtensionFilterInput.mountName` and
   `.targetName`. All eight are *additions*. They were labelled together with the
   three fields they replace, and carried the reason "Removed with `mount`,
   `target` and `options`", which is false for them: the raw schemas show them
   only on the new side. The rubric makes an added field or optional input field
   `non-breaking`. The first score showed them as eight misses, for Vimanam and
   for graphql-inspector alike. After that, every entry whose label is unusual
   for its kind of edit was read again in all pairs, whether or not a tool
   disagreed. No other error turned up.

The rubric itself has one clarification from after the first score: a directive
applied to a schema element, such as `@doc` or Saleor's `@webhookEventsInfo`, is
`out-of-scope`, like a description. The raw comparison never listed these. They
came up because graphql-inspector 8 reports them. No label changed.
