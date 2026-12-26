# Labelled diff accuracy: selection rule and labelling rubric

The labels were committed before the program that scores them first ran, except for two
pairs, five entries and ten changed labels that came later. "Changes after scoring" at the
end lists them, with a reason each. Being early doesn't make the labels blind. Verdicts for 17 of the 33 pairs, every S1 and S2 pair below, were
already public: Vimanam's or another tool's, in the comment on [issue
#171](https://github.com/noemaforge/vimanam/issues/171) and in this repository's earlier
benchmark results. The comment also gives counts and notes on what the right label is.
The labeller had read both. `corpus.json` marks those pairs with
`verdicts_published_before`, and the results give their scores apart from the rest.

**Who made the labels:** AI agents. No person labelled or checked the entries in
`labels/`. Treat them as a careful, evidence-backed first pass, not as expert consensus.

## Which version pairs are in

The rule decides by name and position. No diff output was consulted.

- **S1, named pairs.** Every real pair that issue #171 names with exact versions.
- **S2, histories already scripted here.** From the Stripe, octokit GraphQL and
  OpenTelemetry series in `benchmark-diff-accuracy*.py`: the first pair, the last pair,
  and for OpenTelemetry the fourth of eight. Stripe contributes only the pairs S1 names
  and the last pair, so that it can't dominate.
- **S3, added projects.** Enough well-known public projects to give each format at least
  three. For each: the two newest minor `.0` releases on 2026-12-26 (the *feature
  pair*), and the newest patch release against the one before it, or against its `.0`
  (the *maintenance pair*). When the feature pair has more than 400 raw changes, the
  feature pair before it stands in, or another published rendering of the same versions.
  "Newest" means the highest version among the project's tags, without pre-releases.
  `s3_projects` in `corpus.json` names both pairs of every project, and a test checks that
  each is included or excluded with a reason.
- **S4, major versions.** Protobuf and GraphQL contracts rarely break inside a major
  version, so the newest crossing of a major version is added for one or more projects
  where the project has one.
- **Exclusions.** A pair is dropped, and the drop recorded in `corpus.json` with its
  reason, only when (a) a source isn't publicly readable or isn't pinned, (b) it is a
  made-up demonstration contract, (c) both sides are byte-identical, so there is nothing
  to compare, or (d) the raw structural comparison lists more than 400 changes, which is
  more than could be labelled with care.

## The question each label answers

*Could a consumer that used the old contract correctly stop compiling, fail on the wire,
or get materially different data or behaviour after the provider moves to the new
contract, without the consumer changing anything?*

A consumer here is code outside the provider's control. It ignores response fields it
doesn't know ([Zalando
#108](https://opensource.zalando.com/restful-api-guidelines/#108)) and sends only what
the old document allows.

| Label | Meaning |
|---|---|
| `breaking` | Yes, for any consumer that uses the changed element as documented. |
| `needs-review` | It depends on how the consumer was written or generated, or on server behaviour that neither document settles. |
| `non-breaking` | No conforming consumer is affected. |
| `out-of-scope` | Not a change to the contract, or not something a comparison of two contract files can show. Never scored. |

Each entry records what was looked at: the coordinate, a short reason, and a link when a
changelog or upstream source decided it. Three policies apply across formats.

- **Evidence beats the document.** If the project's changelog or source shows that the
  service didn't change and only its description was corrected, the label is what
  happens to consumers (usually `non-breaking`), and the entry is tagged
  `spec-correction`. If they show a change of behaviour that the schema edit hides, the
  entry is tagged `behaviour-change`. Both kinds also carry `face_value`, the label the
  two documents alone would earn. Results are given both ways, because no tool that
  reads only the documents can tell.
- **Announced instability doesn't excuse a break.** A removed preview or alpha element
  is `breaking`, tagged `unstable`.
- **One changed place, one real change.** A tool may report one edit in several records.
  Every record gets a label, and the edit counts once. Recall counts changed places: one
  coordinate, in one direction. A single decision upstream can change several places,
  such as a property removed from four responses, and then counts several times.

The labeller doesn't look at a tool's severity while labelling a change.

## OpenAPI and Swagger

Sources: [Zalando's compatibility
rules](https://opensource.zalando.com/restful-api-guidelines/#compatibility)
(on-the-wire, split by input and output), [AIP-180](https://google.aip.dev/180), JSON
Schema validation semantics, and RFC 9110. These documents mostly feed hand-written or
loosely generated HTTP clients, so an edit that changes only names inside regenerated
code is `needs-review`, not `breaking`.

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

- `operationId`, tag or component name changed with the same shape: `needs-review`.
  Nothing changes on the wire; generated names do.
- A pattern or minimum length that newly refuses an empty or blank string is a tightened
  bound that a consumer could plausibly hit, when the old server accepted such a string.
  It is `breaking`. Three Airflow entries rest on this: the names in `PoolBody`,
  `VariableBody` and `CreateAssetEventsBody`. Someone who thinks nobody sends a blank
  name would call them `non-breaking`.
- A newly documented error status is `non-breaking` only when no request that worked
  before is now refused. If the source shows that one is, the entry is `breaking` and
  tagged `behaviour-change`.
- Inline schema extracted to a component, or the reverse, with the same shape:
  `non-breaking`. An inline schema has no name in the contract.
- Two spellings of one set of values (`enum: [v]` and `const: v`, `nullable: true` and
  `type: [.., "null"]`): `non-breaking`.
- A component that no operation reaches: `non-breaking`.
- Deprecation: `non-breaking`. Descriptions, examples, titles and `x-*` extensions:
  `out-of-scope`.
- A change inside a shared component is labelled once per direction that reaches it. A
  fact about the type as a whole takes the strictest of those directions.
- Webhook payloads are read by the consumer, so they follow the response column.

## Protocol Buffers

Sources: [Updating a message
type](https://protobuf.dev/programming-guides/proto3/#updating), [ProtoJSON wire
safety](https://protobuf.dev/programming-guides/json/#json-wire-safety) and
[AIP-180](https://google.aip.dev/180), which asks for source, wire and semantic
compatibility. Consumers of a `.proto` compile it, so a certain compile error in
generated code is `breaking` here. Each `breaking` entry lists its impacts: `wire`
(binary), `json`, `source`.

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

Source: the validation rules of the [GraphQL
specification](https://spec.graphql.org/September2025/#sec-Validation). A change is
`breaking` when an operation that was valid stops being valid, returns a value its types
ruled out, or gets another named type for the same field, because typed clients generate
code from that name. The last part covers one custom scalar replaced by another. The
operation stays valid and the value may be the same, so this is the weakest reason for
`breaking` in this table. Four labels rest on it, all `JSON` to `JSONObject` in Linear
103.0.0 to 104.0.0. The results page says what leaving them out does.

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

A group of changes with one rule and one cause may be labelled together. The entry names
the rule (`R...`, listed in the labels file with its wording), and a sample is checked
one by one. The results report how many labels were made this way and how many of those
were checked individually.

Every `breaking` label made by a rule has been checked. For the 41 Memos operations
(`R16`), the routes of both versions were read from the source: 0.21.0 served all of
them, and 0.22.0 serves none. For the 25 Saleor elements (`R18`), both schemas and the changelog were read.

### Added error statuses

All 73 added error statuses in the OpenAPI pairs have been checked against the source of
both versions, because rule `R6` had let a real break through (see "Changes after
scoring").

| Pair | Checked | Result |
|---|---|---|
| Airflow 3.3.0 to 3.4.0 | 61 | 60 `non-breaking`, 1 `breaking`: `POST /api/v2/connections/test <400` |
| Airflow 3.4.0 to 3.4.1 | 1 | `non-breaking` |
| Gitea 1.23.8 to 1.24.0 | 5 | `non-breaking`: only with a new setting that is off by default |
| Gitea 1.27.2 to 1.27.3 | 2 | both `breaking`: `PUT` and `DELETE /repos/{owner}/{repo}/teams/{team} <403` |
| Memos 0.21.0 to 0.22.0 | 4 | `non-breaking` |

Each `non-breaking` entry says in `note` when the server sends the status.

## From changes to change IDs

Vimanam's v2 JSON often describes one edit in several records: one for the use, one for
the named type, one for each side of a rename. The `ids` map in each labels file ties
every `vc2_` ID to the changes that the record is about. The match uses names and
pointers only (`match.py`), and the tie was made and committed with severities hidden. A
record takes the strictest label of the changes it covers.

Some records have no change of their own to point to. They get a fixed label from the
`derived` rules (`D1` to `D7`) in `labels/rules.json`. These were written before the
first score.

## Changes after scoring

The first score was of the labels in commit `dda5d06`, and it wasn't committed. Everything
below came later, so the tools' verdicts were known. The first commit with results,
`b83b53a`, already has label correction 1 and the first fix under "Matching and scoring".
No change was made because of what it does to a score.

### Labels

1. **Saleor 3.22.0 to 3.23.0, eight entries, `breaking` to `non-breaking`:**
   `AppExtension.mountName`, `.targetName` and `.settings`, the same three on
   `AppManifestExtension`, and `AppExtensionFilterInput.mountName` and `.targetName`.
   All eight are *additions*. They were labelled together with the three fields they
   replace, and carried the reason "Removed with `mount`, `target` and `options`", which
   is false for them: the raw schemas show them only on the new side. The rubric makes
   an added field or optional input field `non-breaking`. The first score showed them as
   eight misses, for Vimanam and for graphql-inspector alike. After that, every entry
   whose label is unusual for its kind of edit was read again in all pairs, whether or
   not a tool disagreed. No other error turned up.
2. **Airflow 3.3.0 to 3.4.0, `POST /api/v2/connections/test <400`, `non-breaking` to
   `breaking`** (`face_value` stays `non-breaking`, tagged `behaviour-change`). It was
   labelled by rule `R6` and never checked. In 3.3.0 the handler added the stored
   password to a test that named another host or port, and the test ran. In 3.4.0 it
   answers 400 unless the request brings its own password. The release notes say so:
   "Skip stored credentials when a connection test overrides host or port (#70010)". The
   follow-up in 3.4.1 on the same endpoint was already labelled this way. A second AI
   agent that labelled a sample without seeing the labels found this.
3. **Airflow 3.3.0 to 3.4.0, `MaterializeAssetBody`, two entries:** filed as a component
   that no operation uses, under rule `R3`. A request body uses it. The coordinate and
   the rule (`R2`) are corrected. The label, `non-breaking`, is the same.
4. **Five new entries** that the raw comparison had missed: the two values added to
   `DagWarningType` as Airflow sends it (`needs-review`, rule `R5`), and the encoding of
   three new properties in Stripe `a402765..0aaf9a6` (`non-breaking`).
5. **Memos, `GET /o/get/GetImage`, `breaking` to `non-breaking`** (`face_value`
   `breaking`, tagged `spec-correction`). It was first labelled by rule `R16`, then with a
   reason of its own that already said the document had misspelled the path. The policy
   "Evidence beats the document" then decides it, as for Airflow's logout. 0.21.0 at
   `58ae321` registers the image proxy as `/o/get/image` only
   ([`http_getter.go`](https://github.com/usememos/memos/blob/58ae3217ffcb2a9404c41e684aabee31c93bd779/server/route/api/v1/http_getter.go)),
   so nobody who followed the document ever got an image. The real path is gone from
   0.22.0 too, but no document named it. The routes of all 42 removed operations were
   compared with the document: this is the only one that 0.21.0 didn't serve.
6. **Two new pairs**, Stripe `6a1ea0a..fbd0091` and Gitea 1.27.2 to 1.27.3, with one and
   six entries. `corpus.json` says why under `corrections_after_scoring`. They were
   labelled before any tool was run on them here. The issue comment had already said
   what Vimanam and oasdiff make of the Stripe pair.

### Pairs and the raw comparison

1. **Linear's maintenance pair**, `@linear/sdk@93.0.0` to `93.0.1`, is now recorded as
   excluded. The first version of `corpus.json` said that the project had none. Its two
   schemas are byte-identical. The tags of every project of rule S3 were then read by a
   script that works out both pairs. No other was missing.
2. **Two errors in `compare.py`.** A `$ref` that became one member of a longer `allOf` was
   listed as its type changed and every property removed. And when two files extended the
   same Protobuf message, only one of the files was compared. No pair in the corpus has
   either, so the list of changes is the same as before.

### Rubric

- A directive applied to a schema element, such as `@doc` or Saleor's
  `@webhookEventsInfo`, is `out-of-scope`, like a description. The raw comparison never
  listed these. They came up because graphql-inspector 8 reports them. No label changed.
- The notes on blank strings, on error statuses that refuse requests which worked, and
  on one custom scalar replacing another write down choices the labels had already made.
  Only label 2 above changed.
- "Recall counts causes" was wrong. It counts changed places, and always did.

### Matching and scoring

1. **A map field renamed (Protobuf).** buf reports only that the generated type
   `SecretsEntry` is gone. The first version of `match.py` counted that for the field
   that holds the map, whether or not anything had happened to the field. It now counts
   only when the field was renamed or removed. buf's `FILE` category went from 55 of 64
   to 52 of 64 in recall, and from 55 of 56 to 52 of 52 in precision. The change came
   with the first published results and wasn't recorded then.
2. **A renamed package (Protobuf).** CSI 0.3.0 to 1.0.0 renames the package `csi.v0` to
   `csi.v1`. Neither Vimanam nor buf compares the old package with the new one. They
   report that every old element is gone. `match.py` used to translate the names for
   Vimanam, and so credited it with finding each renamed, renumbered and retyped field.
   For buf it did so only in part. The same rule now holds for every tool:
   - A record that says only that an old element is gone counts for the package change
     when the new package still has that element. For a field that means the same name
     in the same message, or the same number with the same type. For an enum value it
     means the same name or the same number.
   - When the new package doesn't have it, the record counts for the edit that took it
     away: a removal, or another field that took the number. The entry type of a map
     field is named after the field, so it counts for the rename of that field.
   - A record that names the edit itself counts for that edit.
   - Records about new elements follow the same rule the other way round.

   Vimanam's Protobuf recall went from 64 of 64 to 57 of 64. buf stayed at 52 of 64.
   Results are also given without this pair, as `protobuf_same_package`.
3. **A statement about a whole request body (OpenAPI).** oasdiff can say that a body
   lost a member of its `anyOf`, or that it can't be `null` any more. `match.py` counted
   that for every property that the new entries of label 3 list, which would have added two
   false alarms for oasdiff. It now counts for the body only. Two records moved, both on
   Airflow's `POST /api/v2/assets/{asset_id}/materialize`: `request-body-any-of-removed`
   and `request-body-became-not-nullable`. No other match changed.
4. **New figures.** Precision with `needs-review` counted as an error, recall for each
   kind of edit, what the "Needs review" section holds, scores without the four custom
   scalar labels, and scores apart for pairs with and without published verdicts.
5. **Checked labels.** The number of rule-made labels that were checked one by one counted
   a label that no rule made. It is 314, not 315.
