# OpenAPI 3.1 and JSON Schema 2020-12

Vimanam reads OpenAPI 3.1 documents as OpenAPI 3.1: a document with no `paths`,
a document whose schemas are `true`/`false`, a `$ref` beside other keywords, a
`#/$defs/...` pointer, and the 2020-12 keywords that carry the constraint
(`const`, `prefixItems`, `patternProperties`, `unevaluatedProperties`,
`dependentRequired`, `if`/`then`/`else`, `contentEncoding`, numeric exclusive
bounds, schema-level `examples`). It renders them, and it compares them.

This document states, construct by construct, what is **required** (by the
OpenAPI Specification 3.1.1 and JSON Schema 2020-12), what is **inferred**
(what a documentation renderer must not lose), and what is **decided** (the
parts no specification dictates: every verdict, every coordinate, every
cross-version rule). The verdict table in [Verdict policy](#verdict-policy) is
the authoritative statement of the compatibility rules; the Lean model in
`formal/VimanamProofs/` encodes the same rows.

```sh
vimanam webhooks.json --detail full --include-schemas   # a webhooks-only document
vimanam spec.json --operation 'POST webhooks/newPet'
vimanam spec.json --schema Pet                          # a component, as before
vimanam diff old.json new.json --fail-on-breaking
vimanam diff old.json new.json --format json            # neutral contract v2
```

## How to read the requirement marks

| Mark | Meaning |
| --- | --- |
| **[N]** | Normative. Quoted from a specification with its section number. A conforming reader must behave this way, or the document is not being read as specified. |
| **[I]** | Inference. Follows from the normative text by reasoning, but the specifications never say it. |
| **[D]** | Decision. The specifications are silent; the choice is Vimanam's, and it is stated here so it can be argued with. |

Two things are worth saying once, plainly:

- **Rendering is never normative.** Neither OAS 3.1.1 nor JSON Schema 2020-12
  says anything about tables, headings, ordering or detail levels. Every
  RENDER statement below is an inference from "a renderer that loses this value
  misdescribes the API", and is marked **[I]**.
- **No verdict is normative.** No specification defines a diff, a breaking
  change, or a compatibility relation between two documents. What validation
  semantics *do* determine is the narrower question of whether a change narrows
  or widens the set of accepted instances. Mapping that to
  Breaking/Non-breaking depends on the direction of data flow, which is
  Vimanam's own model, so every verdict row is **[D]** even when the direction
  it encodes is **[N]**.

## Document shape

**Citation.** [N] OAS 3.1.1 §3.1 *OpenAPI Description*: "An OAD … MUST contain
at least one `paths` field, `components` field, or `webhooks` field."
[N] §4.8.1 *OpenAPI Object* lists `paths` without `REQUIRED`, `webhooks` as
`Map[string, Path Item Object]`, and requires only `openapi` and `info`.
[N] §4.8.8 *Paths Object*: "The Paths Object MAY be empty".

- **PARSE** — `paths` may be absent, empty, or present with only `x-*`
  extensions. `webhooks` may be present without `paths`. `components` alone is
  a legal document. Vimanam also accepts a document with none of the three: the
  MUST in §3.1 constrains the document, not the reader, and the specification
  never tells a reader to reject a non-conforming one.
- **RENDER** — `webhooks` are rendered as operations (see
  [Webhooks](#webhooks)). A document with no operations renders its title,
  version and services; it is not an error. [I]
- **DIFF** — `paths` gaining or losing the key is not a fact. Webhook
  operations participate in endpoint matching exactly as path operations do.

## Webhooks

**Citation.** [N] OAS 3.1.1 §4.8.1: "The incoming webhooks that MAY be received
as part of this API and that the API consumer MAY choose to implement … The key
name is a unique string to refer to each webhook, while the (optionally
referenced) Path Item Object describes a request that may be initiated by the
API provider and the expected responses." [N] §4.8.18 *Callback Object*: "To
describe incoming requests from the API provider independent from another API
call, use the `webhooks` field."

Three consequences follow. The first two are normative:

1. **The key is a name, not a path.** It is not a URL template and is not
   matched against requests. [N]
2. **The request is initiated by the API provider**, and its responses are the
   expected responses to that request. [N]
3. **The responses are sent by the consumer**, because a response answers a
   request. That follows from HTTP, not from OAS text. [I]

### Identity

A webhook operation has no HTTP path, but every identity in Vimanam is
`(METHOD, path)`: endpoint matching, `--operation`, the v1 JSON `endpoint`
record, `--omit-surfaces` joins, split-tree anchors, and the removal policy's
evidence. Rather than introduce a second identity scheme, a webhook operation's
`path` is the **identity string** `webhooks/NAME`, where `NAME` is the webhook
key exactly as written.

This is collision-free by construction. [N] OAS 3.1.1 §4.8.8: "The field name
MUST begin with a forward slash (`/`)" for a path, so no path can equal
`webhooks/NAME`, which does not begin with `/`. Webhook keys are unique within
`webhooks` (§4.8.1), so the identity is injective over paths plus webhooks.
[D] Alternative considered: `path = "/webhooks/" + NAME`, which reads more
naturally but collides with a real path such as `/webhooks/newPet` in a document
that both configures and receives webhooks; a collision would pair a webhook
operation with a path operation and compare a provider-initiated body against a
consumer-supplied one. The `webhooks/` form cannot.

```sh
vimanam diff old.json new.json --format json
vimanam spec.json --operation 'POST webhooks/newPet'
```

- **PARSE** — A webhook's Path Item may carry `parameters`, `servers` and a
  `$ref`. The specification allows all three and explains none of them: a
  webhook has no caller-supplied path or query, and a webhook URL is chosen by
  the consumer, so neither field has an obvious referent. Vimanam reads
  `parameters` as the operation's parameters and `servers` as an alternative
  base URL, and does not invent semantics for either. A webhook Path Item that
  is a Reference Object is resolved like any other Path Item.
- **PARSE — every key is a webhook, including `x-…`.** [N] §4.8.1 defines
  `webhooks` as `Map[string, Path Item Object]`; it is not an Object with a
  Specification Extensions clause, so no key inside it is metadata. §4.8.8
  gives that clause to the Paths Object only ("This object MAY be extended with
  Specification Extensions"), which is why `x-*` under `paths` is not a route
  and `x-newPet` under `webhooks` **is** a webhook named `x-newPet`. A reader
  that applied the Paths Object's extension rule here would drop a legal
  webhook without a warning.
- **RENDER** — A webhook operation renders under its service like a path
  operation, with `POST webhooks/NAME` as its identity line. Tags create
  services exactly as they do for path operations, and an untagged webhook is
  attributed to the default service and counted as untagged in the hygiene
  report. [I]
- **DIFF** — Webhooks are API surface. Adding or removing one, and adding or
  removing an operation inside one, are endpoint facts. A *renamed* webhook is
  a removal plus an addition: a webhook has no path to version-normalise, and
  pairing by `operationId` across surfaces would pair a webhook with a path
  operation and compare a provider-initiated body against a consumer-supplied
  one. Path operations *are* paired (by unique `operationId`, then by whole
  `v<digits>` segments — see [Neutral contract and JSON v2](neutral-contract-v2.md));
  webhook matching is exact, and the surface guard is what keeps it that way. [D]

### Direction

This is the one place where reading a webhook as an ordinary operation is
*unsafe*, and the inversion below is an inference, not a requirement. [I]

| Element | Produced by | Must accept it | Behaves like |
| --- | --- | --- | --- |
| `requestBody`, `parameters` | the API provider | the consumer | a **response** |
| `responses` (status and body) | the consumer | the API provider | a **request** |

Reasoning, explicitly: the body is data the consumer must parse, so widening it
— a new `enum` member, a new optional property, `type` gaining `"null"`, a field
no longer `required` — can break an existing consumer implementation. That is
exactly Vimanam's response rule ("a response widening is Breaking or Review,
never Non-breaking"). Conversely the webhook's responses are what the consumer
sends back, so narrowing what the provider accepts breaks an existing consumer
acknowledgement: request-directional.

Treating webhooks as ordinary operations instead would rate a body widening
Non-breaking (unsafe, because the consumer is the one that breaks) and a
response narrowing Breaking (over-strict). Both would be wrong in opposite
directions, which is why this is a decision and not an omission.

Two corollaries, both visible in output:

- A component reached from a path *response* and from a webhook *body* is one
  record whose `details.direction` is `response` and whose `uses` lists both
  the path response and the webhook body. Direction, not use count, decides how
  many records a component change produces: one per direction reached.
- `--fail-on-breaking` asks "breaking for whom?" For a webhook body it is
  breaking for the consumer implementing the webhook, which is the audience of
  the documentation.

The rows that do not invert are the ones about the operation itself: removing a
webhook stops events a consumer relies on (Breaking), adding one is
Non-breaking, and the same verdicts hold for paths, for the same reason. The
parameter rows split: adding, removing or moving a parameter is about the
operation's surface and does not invert, while the two requiredness rows do
(see [Verdict policy](#verdict-policy)).

## Reference Objects and `$ref` siblings

**Citation.** [N] OAS 3.1.1 §4.8.23 *Reference Object*: `summary` is "A short
summary which by default SHOULD override that of the referenced component",
`description` likewise; "This object cannot be extended with additional
properties, and any properties added SHALL be ignored"; and "Note that this
restriction on additional properties is a difference between Reference Objects
and Schema Objects that contain a `$ref` keyword." [N] §4.8.24: a Schema Object
"is a superset of the JSON Schema Specification Draft 2020-12", and `$ref`
follows JSON Schema. [N] JSCORE §8.2.3.1: "other keywords can appear alongside
of `$ref` in the same schema object."

The two rules are deliberately different:

| Object | Siblings allowed | Effect |
| --- | --- | --- |
| Reference Object (`parameters`, `responses`, `requestBodies`, `pathItems`, `headers`, `links`, `examples`, `callbacks`) | `summary`, `description` only | override the target's; any other sibling is ignored |
| Schema Object holding `$ref` | any keyword | **overlay**: each sibling top-level key replaces the target's; un-overlaid keys are inherited. For a [bound](#bounds) `diff` takes the stricter of the two |

`summary`/`description` on a Reference Object are **new in 3.1**: OAS 3.0.4's
Reference Object has `$ref` alone, so the same bytes mean different things under
the two versions. Vimanam reads the 3.1 meaning whenever a 3.1 document is
given, and never rejects a 3.0 document that carries one.

[N] JSCORE §8.2.3.1 makes sibling keywords apply **in addition to** `$ref` (a
conjunction). [D] Vimanam deliberately approximates that rule with an
**overlay**: resolution lays each sibling top-level key over the target (the
sibling wins) and inherits every key the siblings do not override, matching the
overlay contract in [Neutral contract and JSON v2](neutral-contract-v2.md).
A target change under an overlaid top-level key is therefore not reported for
a use whose sibling overrides it. This is a documented approximation of JSON
Schema's conjunction, not a claim that the two semantics are identical. For a
bound (`minimum`, `maxLength`, `pattern`, ...) `diff` does not approximate: see
"Beside a `$ref`" under [Bounds](#bounds).

- **PARSE** — A Reference Object with an unknown sibling is not an error
  ("SHALL be ignored"). A Schema Object with any sibling beside `$ref` is
  valid. A parser that treats `$ref` as terminal is not reading 3.1.
- **RENDER** — The override wins where the reference is used, and the target's
  text is the fallback. For a schema `$ref` carrying non-annotation siblings,
  both the linked table and `--inline-schemas` render the effective merged
  (overlay) schema at the use site, with the same rows: the sibling `required`,
  `properties`, `enum`, `type` and `description` are shown there. A bare or
  annotation-only `$ref` keeps its one-row link in linked mode (and expands
  under `--inline-schemas`). From 3.1 on, a sibling `type` without `"null"` also
  takes the target's `null` away, so the row does not say `nullable`. [I]
- **DIFF** — Non-annotation siblings of a schema `$ref` are compared, because
  they override the referenced schema's top-level keys: `{"$ref":
  "#/components/schemas/Pet"}` gaining `"required": ["id"]` is a real narrowing,
  reported as the masked key's own change at the reference. Each overlaid
  sibling is compared at the reference with its effective value (the sibling's,
  else the target's); a change in the target under an overlaid top-level key is
  not reported for a use that reaches it only through that overlay. A
  [bound](#bounds) differs from that: the stricter of the sibling and the target
  is compared. `nullable: false` is another exception: beside a schema `$ref` to something the
  document declares, it is read as if it were not written. OpenAPI 3.0 ignores it and
  3.1 does not know the keyword, so it does not forbid the `null` that the target
  accepts; `nullable: true` does override. A `type` beside the `$ref` decides
  `null` too: `[string, "null"]` is read as `string` with `nullable: true`, so
  `type: string` beside a `$ref` to such a component replaces both. `{"$ref": A}`
  that gains `type: string`, or an inline `[string, "null"]` that becomes such a
  reference, no longer accepts `null`: `/nullable` removed, and added the other way
  round. OpenAPI 3.0 does not say whether the `type` counts, so there the side with
  the `$ref` counts as the one that differs: against an inline schema without `null`
  it may accept it. A component that starts or stops accepting `null` is reported for
  such a use too, although in 3.1 nothing changes for it. Outside the schema grammar
  (`if`, `$defs`, ...) the target's `nullable` stays. In data, such as an `enum` member, a
  `const` or a `default`, an object with a `$ref` is a value, and there
  `nullable: false` is compared like any other key.
  Annotation
  siblings (`description`, `title`, `example`, `deprecated`, `x-*`; `$schema`
  is also ignored) are stripped before the walk and produce no fact by default.
  With `--report-descriptions`, description sibling/overlay changes (for example
  the issue's `$ref` sibling property) and resolved Reference Object
  descriptions on parameters/request bodies are reported as review facts;
  `title`, `example`, `x-*`, and `summary` remain ignored. `examples`
  is **not** one of them: it is a semantic sibling, compared at the use exactly
  as `default` is (Review, at `/examples/N` for an array or as written
  otherwise), and it is the overlay key for that member — a target's `examples`
  change is not reported for a use whose sibling overrides them. The deprecated
  `example` remains an annotation. Reference Object `summary`/`description`
  overrides produce no default fact either: they are documentation, not
  contract; with `--report-descriptions` description overrides are reported as
  review facts while `summary` stays ignored. [D]
- A `summary` sibling beside a *schema* `$ref` is not an annotation in
  Vimanam's canonical form, so it survives and is compared as a masked key; its
  verdict is Review because no rule names it. [D]

## `$defs` and JSON Pointer resolution

**Citation.** [N] JSCORE §8.2.4 *Schema Re-Use With `$defs`*: "The `$defs`
keyword reserves a location for schema authors to inline re-usable JSON Schemas
into a more general schema. The keyword does not directly affect the validation
result." [N] §9.2.1: `$ref` values are URI references and `#/…` is a
same-document JSON Pointer fragment. [N] OAS 3.1.1 §4.3.1 *Parsing Documents*:
"This includes a requirement to parse complete documents before deeming a Schema
Object reference to be unresolvable."

- **PARSE** — The requirement is **generic JSON Pointer resolution**, not a
  fixed list of prefixes. `#/$defs/X`, `#/components/schemas/Foo/$defs/Bar`,
  `#/properties/x` and an empty token (`#/$defs//$defs/`) are all legal, and a
  pointer's tokens are decoded (`~1` is `/`, `~0` is `~`). Vimanam resolves
  every local `#/…` reference it is given, by decoding the pointer and
  navigating the document. A reference it cannot resolve stays unresolved; it
  is never silently discarded. A resolved pointer target is keyed by its
  **RFC 6901-encoded pointer text**, leading `/` included: `#/$defs/X` is
  `/$defs/X`, while `#/$defs/a~1b` (the key `a/b`) is `/$defs/a~1b` and
  `#/$defs/a/b` (key `a` then key `b`) is `/$defs/a/b`; the two are distinct
  targets and do not collide. A component is matched first, so only a component
  name that itself starts with `/` (written `~1…` in a reference) can shadow a
  pointer key of the same encoded text. A `/` that is not escaped is a token
  separator, so a component whose name contains a `/` must be referenced as
  `a~1b`; Vimanam reads the unescaped `#/components/schemas/a/b` as the pointer
  `/components/schemas/a/b`, which is what RFC 6901 says it is, and stops
  treating it as the component name `a/b`. [D]
- **RENDER** — A resolved pointer is shown like any other schema reference:
  inline at the use site, with a de-duplicated anchor derived from the whole
  pointer, so `#/$defs/Pet` and `#/components/schemas/Pet` cannot shadow each
  other's heading. A `$defs` target is **not** a declared named type: it is not
  listed in *Schema Definitions* and it is not a `--schema` root by its bare
  name (see [Known limitations](#known-limitations)). [I]
- **DIFF** — A pointer target is compared as a pair, keyed by its RFC 6901
  encoded pointer text, exactly as a declared component is: the reference is an
  edge, so a change inside the target is reported once per reaching use and a
  `$ref` retargeted between two pointer targets is a retarget fact. A change
  inside a pointer target that no use reaches is reported by nothing, because
  no instance can observe it. Renaming a `$defs` member and updating the
  reference is a retarget (Review), not an add plus a remove. [D]
- A pointer target is not an entity in the neutral contract, so it has no
  `ve2_` ID and no `references` edge. Its changes are therefore reported **per
  reaching use**: the fact's subject is the argument or result entity that
  reaches the pointer, `details.component` names the pointer, and `native`
  carries no method or path — `native.pointer` is the pointer key followed by
  the change's own pointer (`/$defs/Pet/properties/id`), which is a pointer into
  the input document, the analogue of `/types/NAME` plus a pointer for a
  component. The fact is located by its subject and by `details.component`, not
  by a coordinate, because there is no coordinate. No fact is ever attributed to
  the pointer itself, because there is no entity there to attribute it to. [D]
- One boundary is deliberate: assertion-equivalence (see
  [Boolean schemas](#boolean-schemas)) is applied to the value **at one
  pointer**, never composed across sibling keywords. `{"type": "string"}` and
  `{"type": "string", "maxLength": 3}` are not merged with anything, and a
  change between two constraints is the keywords it is written as. The one pair
  that is classified rather than diffed is a pair where one side accepts
  nothing (*never*), because that is not a keyword but the absence of every
  accepted instance: `{"type": "string"}` becoming `{"not": {}}` is one
  "became *never*" fact (Breaking in requests), not a `type` removal plus a
  `not` addition. [D]

## Boolean schemas

**Citation.** [N] OAS 3.1.1 §4.8.24: "The empty schema (which allows any
instance to validate) MAY be represented by the boolean value `true` and a
schema which allows no instance to validate MAY be represented by the boolean
value `false`." [N] JSCORE §4.3.2: "`true`: Always passes validation, as if the
empty schema `{}`"; "`false`: Always fails validation, as if the schema
`{ "not": {} }`"; booleans "never produce annotation results". Every applicator
requires its value to be "a valid JSON Schema", and §4.3.2 makes booleans valid
schemas, so a boolean is legal **wherever a schema is**: `properties.*`,
`patternProperties.*`, `items`, `prefixItems[*]`, `allOf`/`oneOf`/`anyOf[*]`,
`not`, `if`/`then`/`else`, `additionalProperties`, `unevaluatedProperties`,
`unevaluatedItems`, `contains`, `propertyNames`, `dependentSchemas.*`,
`$defs.*`, `components.schemas.*`, `Parameter.schema`, `MediaType.schema`, a
response `schema`, and `contentSchema`. There is no schema position where a
boolean is a type error.

- **PARSE** — `true` and `false` deserialise in every position above, including
  as a component root, and round-trip byte-identically (`true` is not rewritten
  as `{}`).
- **RENDER** — A boolean schema has no `type`, no rows and no description. It
  renders as `any` (`true`) or `never` (`false`) rather than as an empty table,
  and a boolean component renders as one row in *Schema Definitions*. [I]
- **RENDER — which positions are reached.** Schema tables are rendered from
  these roots: a component schema (in *Schema Definitions* or `--schema`), the
  request-body schema (the first body media-type schema that has one), and the
  first 2xx response schema (plus GraphQL argument root types for GraphQL
  documents). Within a schema the renderer walks `properties` and
  `patternProperties` values, `items`, `prefixItems` elements,
  `allOf`/`oneOf`/`anyOf` members and `additionalProperties`: a boolean at one
  of those walked positions renders as above. A boolean `additionalProperties`
  renders its own row — `any` with "Additional properties: any" for `true`, or
  `never` with "No additional properties" for `false` — while a schema-valued
  `additionalProperties` is walked only when `--schema-depth` or a field
  selection is active (unchanged from before). `Parameter.schema` and non-first
  media-type schemas are parsed and diffed but are not rendered as schema tables
  (see [Known limitations](#known-limitations)). The remaining schema-valued
  keywords — `not`, `if`/`then`/`else`, `unevaluatedProperties`,
  `unevaluatedItems`, `dependentRequired`, `contains`, `propertyNames`,
  `dependentSchemas`, `$defs` and `contentSchema` — are not walked for rows:
  the renderer shows `not`, `if`/`then`/`else`, `unevaluatedProperties`/
  `unevaluatedItems` and `dependentRequired` as compact details in the schema
  row's Description cell (for example `Conditional: if any, then never, else
  any`, `Must not match never`, `No other items (including through allOf)`),
  and produces no row for `contains`, `propertyNames`, `dependentSchemas`,
  `$defs` or `contentSchema`. They parse, round-trip and are compared. [I]
- **DIFF** — Schemas are compared by what they assert, not by how they are
  spelled. Comparison uses a **canonical form** of each side, computed at a
  schema position and nowhere else: `true` becomes `{}` and `false` becomes
  `{"not": {}}`, so `{"not": true}` and `{"not": {}}` are one value. [N] §4.3.2
  states both equivalences. The recursion follows the comparison walk's own
  grammar, not the JSON tree: it descends exactly where the walk descends (the
  root, `properties`/`patternProperties` values, `items`, `additionalProperties`,
  `not` and the members of `allOf`/`oneOf`/`anyOf`/`prefixItems`), and a boolean
  at a *value* position — `/default`, `/const`, an `enum` member, a `required`
  name, anything under an unknown key — is data and is never rewritten. Each
  rewrite removes one boolean literal and introduces none (`{"not": {}}` holds
  no boolean), so it terminates and `{"not": {"not": {}}}` is already canonical.
  [D]

  The canonical form is a comparison input only, and it is applied at the node
  being compared, never composed: the parsed model, `spec_json`, every rendered
  value and every reported value keep the spelling the document used, at every
  depth, so output stays byte-faithful and a nested fact still reads
  "`/properties/a/items` changed `true` → `false`". [D]

  Two values are therefore one assertion when their canonical forms are equal,
  and at a position the walk canonicalises an assertion-equivalent respelling
  produces **no fact** in either direction — `properties.a: true` → `{}`,
  `false` → `{"not": {}}`, `{"not": {}}` → `{"not": true}`. The no-op is the
  ordinary equality path, not a suppression list, so no later rule can
  reintroduce a spelling dependence. [D]

  A schema-position value falls in one of three assertion classes:

  | Class | Values |
  | --- | --- |
  | *any* | `true`, or an object **none of whose keys asserts**: the keys canonicalisation drops (`description`, `title`, `example`, `deprecated`, `$schema`), plus `default`, `examples`, `readOnly`, `writeOnly`, `format`, `$comment` and `x-*`. The `content*` annotations are deliberately not here — see below |
  | *never* | `false`, or an object whose only asserting key is `not` with an *any* value — `{"not": {}}`, `{"not": true}`, `{"not": {"default": 5}}` |
  | constraint | everything else |

  Any other key counts as asserting, so an unrecognised keyword keeps a value
  out of the two extreme classes: the classification is conservative in the
  direction that reports more, never less. It is also **one level deep**:
  `{"not": {"not": {}}}` and `{"not": false}` accept everything too, but
  recognising that would mean evaluating the schema rather than reading one key,
  so they are constraints, and a change involving one takes its keyword rows —
  unless the other side is *never*, in which case the class row applies and
  reaches the verdict the true classes would give: `{"not": {}}` →
  `{"not": false}` is a widening from *never* to a value that accepts everything
  (still classified as a constraint, because the map reads one key), which is
  Non-breaking in requests, and `{"not": false}` → `{"not": true}` is a
  narrowing to *never* (Breaking), each reported once at the schema position
  that holds the `not` rather than beneath it. The
  Review false positive that [Known limitations](#known-limitations) already
  records stands for `{"not": {"not": {}}}` → `{}`, which takes the `not` row.
  `format` is *any* because Vimanam
  switches no vocabularies and reads no format-assertion vocabulary (see
  [Known limitations](#known-limitations)) — but it is still *compared*, and a
  `/format` edit is Review, because "can this make an instance invalid" and "is
  this prose" are different questions. `default` and `examples` are *any* for
  the same reason: Vimanam reports them and no instance is invalid because of
  them. `contentEncoding`, `contentMediaType` and `contentSchema` are
  annotations too ([§4.8.24.3.1](#contentencoding-contentmediatype)), and the
  class map deliberately leaves them as constraints: their comparison is Review
  anyway, and calling them *any* would let the `additionalProperties`
  written-at-*any* row report `{}` → `{"contentEncoding": "base64"}` as
  Non-breaking instead of Review. Reporting more is the safe direction. [D]

  Class decides exactly one thing: **whether one side accepts nothing**. A
  change that *becomes* or *leaves* *never* cannot be named by a keyword,
  because *never* is not a keyword — it is the absence of any accepted instance,
  and its written form is a `not` that appeared or vanished. Such a pair is
  **one record at that pointer**, a respelling is no record at all, and a pair
  that changes without reaching *never* is the keyword rows:

  | From | To | Request | Response | Reading |
  | --- | --- | --- | --- | --- |
  | *any* | *any*, equal canonical forms | no fact | no fact | a respelling: `true` ↔ `{}`, `{"title": …}` → `{}` (description edits are reported separately under `--report-descriptions`) |
  | *any* | *any*, different canonical forms | the keyword rows | the keyword rows | not a class fact: a reported key is Review at `/default`, `/format`, `/examples/...`, and an added assertion is the keyword's own row |
  | *never* | *never* | no fact | no fact | a respelling |
  | anything else | *never* | Breaking | Review | narrows to nothing |
  | *never* | anything else | Non-breaking | Review | widens from nothing |

  A pair with **neither** side *never* and different canonical forms is compared
  keyword by keyword, at every schema position including `additionalProperties`,
  and takes the keyword's own row: `true` → `{"type": "string"}` is the `type`
  row, `true` → `{"format": "date"}` is Review, `{}` → `{"minLength": 3}` is a
  [bound](#bounds) that was tightened, and
  `{"type": "string"}` → `{}` is the `type` row again — Breaking in requests,
  because removing `type` is. A class verdict is not invented for those pairs:
  the table cannot say *which* keyword narrowed without recursing, and a single
  "narrowing" verdict would have to either override a keyword row that is
  already Breaking — making `{"type": "string"}` → `{}` Non-breaking, a missed
  gate — or duplicate it, reporting one edit twice. That is also why the same
  assertion has the same verdict however it is spelled: `true` → `{"type":
  "string"}` and `{}` → `{"type": "string"}` are both Breaking in requests. [D]

  This is why the class rows are about *never* and not about "any → constraint":
  *never* is the one class whose change has no keyword to point at, and it is
  the one class the keyword rows cannot rate, because the keywords involved are
  the ones that were *not* written. [D]

  `additionalProperties` is the one position whose rows are themselves
  class-shaped (#184). What its rows add is the **one-sided** record: a keyword
  written or dropped, where there is no second side to compare because the
  keyword's absent value *is* *any*. So `absent` → `true`, `absent` → `{}` and
  the two reverses are a move from *any* to *any* rather than a respelling, and
  they are Non-breaking in both columns — the row writing or dropping `true` has
  had since #184 — while the same record at a constraint is Review, the carve-out
  that keyword has also had since #184. The *never* pairs take their own rows
  there too (below). A record with **two sides** is not one of these: it is
  compared keyword by keyword exactly as at every other position, so
  `true` → `{"type": "string"}` and `{}` → `{"type": "string"}` are both the
  `type` row (Breaking in requests), and `true` → `{"format": "date"}` and
  `{}` → `{"default": 5}` are both Review at `/format` and `/default`. **The
  record shape decides which rule applies**, and that is what keeps a class
  verdict from overriding a keyword row. [D]

  Writing or dropping a keyword whose value is *any* is not a class fact of its
  own at any other position: `items: true` → `items: {}` is a respelling and
  produces nothing, while `items` gaining `true` is the `items` row, exactly as
  `items` gaining `{}` is. A boolean component root is rated
  exactly like the same value inlined at a keyword position, with the one
  exception [stated below](#boolean-component-roots). [D]
- The invariant the model carries is **structural**, and it has two halves
  because there are two ways a verdict can go wrong. **Spelling**: the
  comparison walk never sees a boolean at a schema position, because the
  canonical form replaces it before the walk matches anything, so no rule
  downstream can depend on how an assertion was written. **Position**: the
  canonical form and the assertion class are functions of the node the walk is
  at, and the severity reader derives that same node from the record's pointer
  with the same grammar, so a class verdict cannot be applied where the walk
  would not have applied it — `/default`, `/const` and `/enum/<member>` are data
  to both readers, and a boolean there stays an ordinary Review fact with the
  spelling the document wrote. Neither half is a rule a call site has to
  remember: the class map is one function that takes the record, read by both
  the change production and the severity table, and the canonical form is
  applied at the node being compared, never composed, so no payload below it is
  ever rewritten. A verdict that depended on the spelling, or on a position one
  reader invented, would be a false gate. [D]
- The position half rests on one precondition, stated so a future caller cannot
  break it silently: **a rated pointer is relative to the schema root the
  comparison walk started from.** Every pointer the walk emits is built that way
  — a component's facts carry component-relative pointers, and an inlined use's
  facts carry use-site pointers — so the reader's `walk` from the root reaches
  the same node the differ was standing on. The two walk roots that are not
  schema-rooted are deliberate and never rated by this table: an `enum` member
  and a `required` name (where the pointer begins `/enum/…` or `/required/…` and
  the node is not a schema) and the deprecation comparison (which is not a
  severity input). A caller that passed a *native* pointer — a `$defs` target's
  `/$defs/Pet` prefix plus the change pointer — would silently lose every class
  verdict inside it, so the precondition is part of the contract rather than an
  accident of the current call graph. [D]

## Boolean component roots

A `components.schemas` entry may be `true` or `false`, and that is a schema
position like any other, so the rules above apply to it. One change is rated
differently from the same value inlined at `additionalProperties`, and one row
has no inlined analogue because it is about the keyword being written or
dropped. The table shows both beside the rows that agree, so the difference is
exactly what the record shape adds:

| Change | Component root `[]` | Inlined at `additionalProperties` |
| --- | --- | --- |
| `true` → `false` | Breaking (request) | Breaking (request) — the same |
| `false` → `true` | Non-breaking | Review — the keyword's *left never* row |
| `true` → `{"type": "string"}` | Breaking (the `type` row) | Breaking (the `type` row) — the same |
| `true` → `{"format": "date"}` | Review (`/format`) | Review (`/format`) — the same |
| a keyword written or dropped | — (a root always exists) | Non-breaking at *any*, Review at a constraint |

The reason is the `additionalProperties` carve-out: that keyword has had its own
rows since #184, where relaxing it is Review rather than Non-breaking and
constraining it is Review rather than Breaking. Those rows are kept because
relaxing `additionalProperties` is one of the most common edits in real
documents, and turning it into a new Breaking class is exactly the failure mode
#169 records. They are rows for the **one-sided** record — a keyword written or
dropped, where there is no second side to compare and the absent value is *any*
— and for the *never* pairs, which no keyword can name. A record with two sides
takes the keyword rows at this position exactly as at every other one:
`true` → `{"type": "string"}` and `{}` → `{"type": "string"}` are both the `type`
row — Breaking in requests, and in responses, which is what
`{}` → `{"type": "string"}` already is at this keyword — and `true` →
`{"format": "date"}` and `{}` → `{"default": 5}` are
Review at `/format` and `/default`. At every other schema position (`items`,
`not`, `properties.*`, `allOf/0`, `prefixItems/0`, …) a component root and the
same value inlined are rated identically. [D]

## JSON Schema dialects

**Citation.** [N] OAS 3.1.1 §4.8.1: `jsonSchemaDialect` is "The default value for
the `$schema` keyword within Schema Objects contained within this OAS document".
[N] §4.8.24.5: `$schema` "MAY be present in any Schema Object that is a schema
resource root, and if present MUST be used to determine which dialect should be
used"; tooling "MUST support the OAS dialect schema id, and MAY support
additional values"; without the default, "the OAS dialect schema id MUST be used
for these Schema Objects".

- **PARSE** — Both are optional URIs. Vimanam never rejects an unknown dialect
  URI, and never rejects a document for the shape of either field.
- **RENDER** — The dialect in effect is stated in the preamble when
  `jsonSchemaDialect` is present, so a reader is not told that a document uses
  the OAS dialect when it says otherwise. [I]
- **DIFF** — Vimanam reads every Schema Object as the OAS base dialect plus the
  2020-12 general-purpose vocabulary, and does not switch vocabularies per
  resource root. A changed `jsonSchemaDialect` or `$schema` is therefore **not**
  reported, and the meaning of keywords beneath a declared non-OAS dialect is
  not re-interpreted. Reporting it as Review would be defensible; ignoring it is
  chosen because a fact nobody can act on is worse than a documented limit.
  [D] This is a limitation, not a claim: see
  [Known limitations](#known-limitations).

## Document metadata

**Citation.** [N] OAS 3.1.1 §4.8.2 *Info Object*: `summary` is "A short summary
of the API". [N] §4.8.4 *License Object*: `identifier` is "An SPDX license
expression for the API. The `identifier` field is mutually exclusive of the
`url` field"; `name` is the only required field.

- **PARSE** — Both optional. A document with both `identifier` and `url` is
  non-conforming; Vimanam accepts it rather than rejecting it, because nothing
  requires a reader to reject it.
- **RENDER** — `summary` sits beside `title` and `description` in the preamble;
  `identifier` is rendered as a licence expression and is not linkified (an
  SPDX id such as `Apache-2.0` is not a URL). When `identifier` is present it
  wins over `name`/`url`; otherwise the licence line shows the name (and URL in
  parentheses when present). [I]
- **DIFF** — Purely descriptive; no fact. [D]

## Path Item `servers`

**Citation.** [N] OAS 3.1.1 §4.8.9: `servers` is "An alternative `servers` array
to service all operations in this path. If a `servers` array is specified at the
OpenAPI Object level, it will be overridden by this value."

- **PARSE** — Optional, including on a webhook's Path Item. Absent means "inherit
  the root `servers`", whose own default when absent is a Server Object with
  `url: "/"`.
- **RENDER** — Where a path declares its own servers, they are the effective base
  URLs for that path's operations; the operation line shows the first one as
  `**Server:** <url>`. Rendering the root servers instead would be a factual
  error. [I]
- **DIFF** — Not compared, like root `servers`. A changed base URL changes where
  clients send requests, but Vimanam has never compared servers and inventing a
  verdict here would be a new rule with no evidence behind it. [D]

## Security schemes

**Citation.** [N] OAS 3.1.1 §4.8.27: valid `type` values are `apiKey`, `http`,
`mutualTLS`, `oauth2`, `openIdConnect`; `description` applies to any type;
`name`/`in`, `scheme`/`bearerFormat`, `flows` and `openIdConnectUrl` apply only
to their own types.

- **PARSE** — `{"type": "mutualTLS"}` with an optional `description` is a
  complete Security Scheme. No reader may demand `name`, `in`, `scheme` or
  `flows`.
- **RENDER** — With `--include-auth`, a security scheme is listed in the
  Authentication section as its `description` followed by its `type` in
  parentheses; a `mutualTLS` scheme therefore renders as the description
  followed by `(mutualTLS)` (empty description when none is given), without
  empty name/location rows. [I]
- **DIFF** — What each operation requires of its caller is compared, by its
  `security` and the definitions of the schemes that it names (#280). [N] OAS
  3.1.1 §4.8.30: for a type other than `oauth2` and `openIdConnect`, "the array
  MAY contain a list of role names which are required for the execution";
  they are compared like scopes. The rules are in
  [Security requirements](../site/src/content/docs/diff.mdx#security-requirements). [D]
- **PARSE** — An entry of `components.securitySchemes` may be a Reference Object
  to anywhere in the document. One that leads out of it, nowhere or round in a
  circle is kept and has no known type: `(unknown)` with `--include-auth`, and a
  warning in a diff of operations that use it. [D]
- Security schemes are not entities in the neutral contract surface and carry no
  neutral attributes (see [Known limitations](#known-limitations)).

## `type` arrays

**Citation.** [N] JSVAL §6.1.1: "The value of this keyword MUST be either a
string or an array. If it is an array, elements of the array MUST be strings and
MUST be unique … an instance validates successfully if its type matches any of
the types indicated". [N] OAS 3.1.1 §4.4: the seven type names are `null`,
`boolean`, `object`, `array`, `number`, `string`, `integer`; `1` and `1.0` are
equivalent and both integers. **`nullable` does not occur anywhere in OAS
3.1.1**: nullability is `type: [..., "null"]`.

- **PARSE** — String or array of unique strings. Vimanam keeps the members in
  spec order as a `" | "` union and folds a `"null"` member into
  `nullable: true`, so `["string", "null"]` reads exactly as
  `type: string, nullable: true`. A one-member array has exactly the meaning of
  the bare string, and Vimanam's parsed form makes them identical, so
  `type: "string"` → `type: ["string"]` reports nothing.
- **RENDER** — Every member is user-visible (`string | null`). Collapsing the
  union is Vimanam's internal normalisation, not a spec construct; the renderer
  still shows nullability. [I]
- **DIFF** — A changed `type` is compared as a set of types, with `integer`
  counted as part of `number` (#282). A wider set is Non-breaking in requests and
  Breaking in responses, a narrower one the reverse, one that is neither is
  Breaking in both, and the same set written another way (`["integer",
  "number"]` → `"number"`) is Non-breaking in both. A name that is not one of
  the seven JSON Schema types (Swagger 2.0's `file`) is Breaking in both. A
  `type` keyword added or removed as a whole keeps its older rule, Breaking on
  both sides, although an absent `type` accepts every type: `{"type":
  "string"}` → `{}` in a request is a false alarm the rule accepts on purpose.
  Adding `"null"` is **not** a `type`
  change and is never rated by that row: the parser folds the member into
  `nullable: true` (see PARSE), so `type: "string"` → `type: ["string", "null"]`
  is a `nullable` change — Non-breaking in the request column, Breaking in the
  response column, which is what the set rule says of it too. [D]

## `const`

**Citation.** [N] JSVAL §6.1.3: "The value of this keyword MAY be of any type,
including null. Use of this keyword is functionally equivalent to an `enum` with
a single value. An instance validates successfully against this keyword if its
value is equal to the value of the keyword."

- **PARSE** — Any JSON value, `null`, `false`, objects and arrays included. It
  is a keyword, not a type, and is never coerced into `type`.
- **RENDER** — In the schema row's Description cell (no rows): `Always` plus
  the value as JSON in backticks (for example ``Always `"widget"` ``),
  including `false` and `null`, which truthiness easily loses. A `const` beside
  `type` narrows the type; both are shown. [I]
- **DIFF** — Presence and value are compared. `const` added narrows (the schema
  now admits one value); removed widens. `const: a → b` is a removal of `a` and
  an addition of `b`, which is neither a pure narrowing nor a pure widening, so
  the request verdict is Breaking (an old client sending `a` now fails) and the
  response verdict is Review (a client that matched `a` no longer sees it, and
  `b` is a value it may not know). [D]
- `const: X` and `enum: [X]` admit the same instances (§6.1.3's "functionally
  equivalent"), so swapping one for the other is no change (#261). When the two
  sides of a schema object spell their value set with different keywords, or a
  side writes a `const` beside an `enum` (the two narrow each other), the
  keywords are not compared one by one: each side's admitted set is the `enum`
  members, narrowed to the `const` value when both are written, and the sets
  are compared as an `enum`, member by member at `/enum/<member>`, with the
  `enum_element` verdicts. Equal sets report nothing. A pair that uses one and
  the same keyword on both sides keeps that keyword's own row, so
  `const: a → b` is still the `/const` change above. A value that holds a
  `$ref` is compared as written. [D]

## `prefixItems`, and `items` beside it

**Citation.** [N] JSCORE §10.3.1.1: `prefixItems` is "a non-empty array of valid
JSON Schemas"; "Validation succeeds if each element of the instance validates
against the schema at the same position, if any. This keyword does not constrain
the length of the array"; "Omitting this keyword has the same assertion behavior
as an empty array". [N] §10.3.1.2: `items` "applies its subschema to all instance
elements at indexes greater than the length of the `prefixItems` array in the
same schema object … When `prefixItems` is present, the behavior of `items` is
identical to the former `additionalItems` keyword"; "Omitting this keyword has
the same assertion behavior as an empty schema".

There is **no array form of `items` in any OpenAPI version.** [N] OAS 3.0.4:
"items — Value MUST be an object and not an array"; Swagger 2.0's `items` is an
Items Object. Array-form `items` was a draft-4 construct that no OAS version ever
admitted, so there is no tuple migration to preserve, and Vimanam does not accept
an array there.

- **PARSE** — `prefixItems` is an array of schemas (booleans included). `items`
  is one schema (boolean included) in 3.1, 3.0 and 2.0 alike. `prefixItems: []`
  is technically invalid ("MUST be a non-empty array") but its assertion
  behaviour is defined, so it is read rather than rejected.
- **RENDER** — A tuple is rendered positionally as rows (`[0] string`,
  `[1] integer`, `[2+] never` for `items: false`), not as one `items` row, and
  an `items` beside `prefixItems` is labelled as the additional-items schema
  (`[N+]`). Dropping `prefixItems` would render a tuple as an unconstrained
  array, the opposite of the contract. [I]
- **DIFF** — Element positions are schema positions, so a change inside one is
  rated by the keyword it changes, exactly as inside `items`. The `prefixItems`
  keyword itself (gained, lost, or an element gained or lost) is Review, because
  there is no single direction: `[A] → [A, B]` narrows when there is no `items`,
  and widens when `items: false` sets a maximum length. A local rule keyed on the
  pointer would be unsound, and a rule that reads the sibling is a decision
  Vimanam declines to make. [D]
- `items` gained or lost is Review for the same reason: beside `prefixItems` it
  constrains only the tail, so its direction depends on a sibling.
- A change *beneath* `items` is rated normally. `items` applies to the tail
  rather than to every element, but the direction of a change inside its
  subschema does not depend on which elements it reaches, so the existing rules
  are sound there.

## `patternProperties`

**Citation.** [N] JSCORE §10.3.2.2: the value is an object whose property names
are ECMA-262 regular expressions and whose property values are schemas;
"Validation succeeds if, for each instance name that matches any regular
expressions … the child instance for that name successfully validates against
each schema that corresponds to a matching regular expression"; regexes are
unanchored and case-sensitive; "Omitting this keyword has the same assertion
behavior as an empty object".

- **PARSE** — An object of pattern → schema, booleans included. A pattern the
  tool cannot compile is a document it cannot fully evaluate, not an invalid
  document: the specification says property names "SHOULD be a valid regular
  expression".
- **RENDER** — Each pattern renders as a `*` row with its schema and the
  description suffix `matches /<pattern>/`. A renderer that shows only
  `properties` loses every pattern-constrained field. [I]
- **DIFF** — Compared per pattern key with the member-add/remove shape of
  `properties`: a pattern key added is rated as a property added, a pattern key
  removed as a property removed. This is a **convention that points the opposite
  way from validation semantics**: adding a constraint narrows, but a property
  addition is Non-breaking in a request. Vimanam keeps the convention because
  the alternative needs a set-of-patterns grammar and because a changed pattern
  string is neither narrowing nor widening (it is a different language), so the
  convention at least reports all three shapes consistently. [D]

## `unevaluatedProperties` and `unevaluatedItems`

**Citation.** [N] JSCORE §11.3: "The behavior of this keyword depends on the
annotation results of adjacent keywords … from `properties`, `patternProperties`,
and `additionalProperties` … Those three annotations … can also result from any
and all adjacent in-place applicator keywords"; "Omitting this keyword has the
same assertion behavior as an empty schema". [N] §11.2 is the same shape, keyed
on `prefixItems`, `items` and `contains`.

- **PARSE** — Schema or boolean, in any schema object. They are **not**
  interchangeable with `additionalProperties: false` or `items: false`.
- **RENDER** — Rendered in the schema row's Description cell (no rows):
  `No other properties (including through allOf)` / `No other items (including
  through allOf)` for `false`, or `No other properties except <schema>` /
  `No other items except <schema>` for a schema-valued keyword; `true` adds no
  detail. The "including through `allOf`" is the user-visible difference from
  `additionalProperties`. [I]
- **DIFF** — Review, always. No local direction exists: the keyword's meaning is
  a function of annotations produced by *other* keywords in the same object and
  by in-place applicators, and the test suite's "can't see inside cousins" group
  shows the result is sensitive to sibling structure. Adding
  `unevaluatedProperties: false` narrows only relative to the rest of the object,
  and under a `$ref` it does not see the referencing siblings. [D]
- Vimanam never unifies `unevaluated*` with `additionalProperties`/`items` in
  canonical form, and never treats `items: {}` as equal to an absent `items`:
  §10.3.1.2 promises only the same *assertion* behaviour, while `items: {}`
  produces an annotation that `unevaluatedItems` observes and an absent `items`
  produces none. [N] + [D]

## `dependentRequired`

**Citation.** [N] JSVAL §6.5.4: an object whose properties are arrays of unique
strings; "This keyword specifies properties that are required if a specific other
property is present"; "Omitting this keyword has the same behavior as an empty
object".

- **PARSE** — An object of arrays of unique strings.
- **RENDER** — Rendered in the schema row's Description cell (no rows) as
  ``If `bar` then `foo` is required`` (plural `are` for several names), because
  a plain field table cannot show a *conditional* requirement. [I]
- **DIFF** — Review. A direction is locally available (adding a dependency key
  narrows, adding a member to a dependency's array narrows, removing widens), but
  taking it needs a grammar node that says "a map of sets of property names",
  which the pointer grammar does not have, and the observed real-world use is one
  instance in one document. Review keeps the change visible without gating on it.
  [D]
- `dependentSchemas`, the schema-valued sibling, is not modelled: its subschemas
  are compared as written, so a change inside one is Review. [D]

## `if` / `then` / `else`

**Citation.** [N] JSCORE §10.2.2.1: the outcome of `if` "has no direct effect on
the overall validation result. Rather, it controls which of the `then` or `else`
keywords are evaluated"; "If annotations are being collected, they are collected
from this keyword's subschema in the usual way, including when the keyword is
present without either `then` or `else`". [N] §10.2.2.2: `then` "has no effect
when `if` is absent".

- **PARSE** — Three optional schema-valued keywords, booleans included.
  `then`/`else` without `if` are normative no-ops; `if` alone is assertion-free
  but still produces annotations, which can change `unevaluated*`.
- **RENDER** — Rendered in the schema row's Description cell (no rows) as
  `Conditional: if <schema>, then <schema>, else <schema>` (each present part
  only, with a schema named by reference or type label and booleans as
  `any`/`never`). Three independent constraint groups would be misleading. [I]
- **DIFF** — Review, always. Swapping which branch a value takes is neither
  narrowing nor widening in general, and the `then`/`else`-without-`if` no-op is
  not special-cased: it is reported as a Review change, a false positive that
  never gates. [D]

## `not`

**Citation.** [N] JSCORE §10.2.1.4: "An instance is valid against this keyword if
it fails to validate successfully against the schema defined by this keyword."
[N] §4.3.2: `false` behaves "as if the schema `{ "not": {} }`", so `not: {}` is
`false`, `not: true` is `false`, and `not: false` is `true`.

- **PARSE** — Any schema, booleans included.
- **RENDER** — Rendered in the schema row's Description cell (no rows) as
  `Must not match <schema>`; rendering a negation as a positive constraint
  inverts the contract. [I]
- **DIFF** — Everything at or beneath a `not` is Review in both tables, because
  `not` reverses every compatibility direction. `not: false` (a no-op) is
  reported as Review rather than as nothing: a false Review never gates. [D]

## `contentEncoding`, `contentMediaType`

**Citation.** [N] JSVAL §8.2: implementations "MUST NOT automatically decode,
parse, and/or validate the string contents by default"; §8.3 and §8.4 make both
keywords strings, meaningful only on strings. [N] OAS 3.1.1 §4.8.24.3.1: `format`,
`contentMediaType`, `contentEncoding` and `contentSchema` "define constraints on
the data, but are treated as annotations instead of being validated directly."

- **PARSE** — Two optional strings.
- **RENDER** — Rendered in the schema row's Description cell (no rows) as
  `Content: <encoding> of <media>` (or the one present): they are the only way
  to say "this string contains base64-encoded JSON", and dropping them turns an
  opaque blob into an untyped string. [I]
- **DIFF** — Review. No assertion direction exists — the keywords cannot make an
  instance invalid — so a Breaking verdict would be unjustifiable, and a silent
  pass would hide a documented-contract change from a human reader. [D]

## Numeric `exclusiveMinimum`, `exclusiveMaximum`

**Citation.** [N] JSVAL §6.2.5: "The value of `exclusiveMinimum` MUST be a
number, representing an exclusive lower limit … the instance is valid only if it
has a value strictly greater than (not equal to) `exclusiveMinimum`". [N] OAS
3.0.4 and Swagger 2.0 use draft-wright-00, where the keyword is a **boolean**
modifier of `minimum`; only 3.1 makes it a number.

- **PARSE** — A number in 3.1. Vimanam accepts either shape and preserves it as
  written, so a 3.0 document is not rejected and a 3.1 document is not
  misread.
- **RENDER** — `> 1.1` and `< 3.0`. An inclusive `≥` would be a factual error,
  and a renderer that only knows `minimum` shows nothing. [I]
- **DIFF** — Rated by what the limit in force accepts, together with `minimum` or
  `maximum` beside it: see [Bounds](#bounds). [D]
- Cross-version: `minimum: 5` with `exclusiveMinimum: true` and
  `exclusiveMinimum: 5` are the same limit, and no change. [D]

## Schema-level `examples`

**Citation.** [N] JSVAL §9.5: "The value of this keyword MUST be an array. There
are no restrictions placed on the values within the array … It is RECOMMENDED
that these values be valid against the associated schema." [N] OAS 3.1.1
§4.8.24.2: "The `example` field has been deprecated in favor of the JSON Schema
`examples` keyword. Use of `example` is discouraged."

- **PARSE** — Lenient: any JSON shape is accepted and preserved as written, not
  only the array JSVAL §9.5 requires (a literal `null` reads as absent, as for
  every typed key other than `const`). Real-world documents write an object here
  (for example `{"Example 1": {"value": {...}}}`), and rejecting that shape
  would regress real-world documents; the keyword is typed so it leaves
  `extensions`, but its value is kept as `serde_json::Value`. Array members are
  never type-checked against the schema (RECOMMENDED, not MUST).
- **RENDER** — `examples` are shown as JSON in the schema row's Description
  cell (an array or an object alike), and preferred over the deprecated
  `example` when both are present; `const` is likewise rendered there as
  ``Always `X` ``. [I]
- **DIFF** — Compared, as Review: an array member at `/examples/N`; a non-array
  value at its own pointer beneath `/examples` (for example
  `/examples/Example1/value/a`). This is a deliberate change of policy:
  `examples` was an annotation and invisible to `diff`, which meant an example
  rewrite was silent. It is now a semantic key like `default` — the same
  treatment in every walk: canonicalisation keeps it, the comparison reports it,
  a `$ref` sibling overrides the target's for that use, and it is *any* in the
  assertion class because no instance is invalid because of an example. The
  deprecated `example` remains an annotation, so a 3.0 `example` edit is still
  silent; the asymmetry is intentional, because 3.1 tells authors to stop using
  it. [D]
- The change is visible in **both** contracts. `--contract 1` shares the
  comparison path, so a document whose schema-level `examples` changed gains
  `/examples/...` Review records in v1 output as well as v2. No v1 record kind
  is added, no existing `vc1_` ID moves, and the v1 exit gate cannot move,
  because every such fact is Review — Review never trips `--fail-on-breaking`.
  This is the same shape as a `$defs` change, which v1 also reports now that it
  can see it. [D]
- Because the fact carries the member's value in `details`, that value is part of
  the fact's `vc2_` ID: changing an example changes the ID of the fact that
  reports it. The neutral contract's exclusion list says prose, comments, titles
  and *examples* never enter an ID; for a schema-level `examples` member that
  sentence is superseded — the member is data the fact reports, and a fact whose
  ID ignored the value it reports could not be told apart from one about a
  different value. `example`, `description`, `title` and `x-*` stay excluded
  from existing `vc2_` IDs and default canonical facts; opt-in
  `--report-descriptions` description facts carry before/after text in
  `details` and hash their own new `vc2_` IDs. [D]

## Numbers: `1` and `1.0`

**Citation.** [N] JSCORE §4.2.2 *Instance Equality*: numbers are equal when they
"have the same mathematical value"; "mere formatting differences (indentation,
placement of commas, trailing zeros) are insignificant". [N] JSVAL §6.1.2 and
§6.1.3 use that equality for `enum` and `const`.

- **PARSE** — `1` and `1.0` are the same number. Vimanam preserves the spelling
  it was given (so output is byte-faithful) and compares numbers mathematically:
  `enum: [1, 2]` → `enum: [1.0, 2]` is not a change. This is the one place where
  the specification constrains a differ's answer rather than merely its reading,
  and before this support Vimanam reported it as a removal plus an addition.
- **RENDER** — Each value is printed as written. [I]
- **DIFF** — Equal, in **both** contracts. Set members (`enum`, `required`) are
  addressed by the old side's text, so two spellings of one number are one
  member, not two, and a scalar comparison treats them as equal. Before this
  support `enum: [1, 2]` → `[1.0, 2]` was a removed member plus an added one —
  one Breaking and one Non-breaking fact from a non-change, which gated
  `--fail-on-breaking`. Removing a false gate is a **defect fix**, not a new
  rule, so it applies to `--contract 1` as well: v1 and v2 share the comparison
  path, a defect kept in v1 would make the two contracts disagree about one
  input, and the specification constrains the answer (JSCORE §4.2.2) rather than
  leaving it to policy. No surviving `vc1_` ID moves — the removed records were
  spurious and no surviving record's identity changes — no record kind is added, and no
  pinned fixture contains a respelled number on both sides of a comparison. The
  release notes state it as a v1 verdict defect fix. [D]

## Unknown keywords

An unrecognised keyword is not an error: it is an annotation the reader does not
use. Vimanam preserves it, compares it as written (Review), and strips `x-*`
extensions. [N] OAS 3.1.1 §4.8.24 leaves the Schema Object open to vocabularies
Vimanam does not implement; §4.3.2 makes the behaviour of a document that must be
parsed as two object types implementation-defined, and Vimanam treats an
unrecognised key as an extension.

# Verdict policy

Every row below is a decision. "Request" is what a client sends (parameters,
request bodies); "response" is what a client receives. For a webhook the two
columns swap: its `requestBody`, the schema beneath one of its `parameters` and
two of its parameter rows are rated by the **response** column, and its
`responses` by the **request** column (see [Direction](#direction) and the
parameter table under [Structural](#structural)). Review never trips
`--fail-on-breaking`.

## Structural

| Change | Request | Response | Basis |
| --- | --- | --- | --- |
| Operation (path or webhook) added | Non-breaking | Non-breaking | convention: nothing existing breaks |
| Operation removed | Breaking | Breaking | convention: existing integrations break |
| Operation moved to another path | Breaking | Breaking | convention: callers of the old path break |
| Parameter added, `required: true` | Breaking | Breaking | convention |
| Parameter added, optional | Non-breaking | Non-breaking | convention |
| Parameter removed | Breaking | Breaking | convention |
| Parameter became required | Breaking | Breaking | convention |
| Parameter became optional | Non-breaking | Non-breaking | convention |
| Parameter moved to another location | Breaking | Breaking | convention |
| Response status added | Non-breaking | Non-breaking | convention |
| Response status removed | Breaking | Breaking | convention |
| Request media type added | Non-breaking | — | content negotiation |
| Request media type removed | Breaking | — | content negotiation |
| Response media type added | — | Non-breaking | content negotiation |
| Response media type removed | — | Breaking | content negotiation |
| `operationId` gained | Non-breaking | Non-breaking | convention |
| `operationId` changed or removed | Breaking | Breaking | convention |
| `deprecated` changed | Non-breaking | Non-breaking | convention |

The parameter rows are table pins for a path operation. Three of them describe
the operation's surface and hold for a webhook unchanged; the two requiredness
rows follow the direction table instead, because a webhook parameter is a field
the **provider** sends and the consumer must accept:

| Change | Path operation | Webhook | Why the webhook differs |
| --- | --- | --- | --- |
| Parameter added (required or optional) | Breaking if required, else Non-breaking | Non-breaking | the provider starts sending a field the consumer may ignore |
| Parameter removed | Breaking | Breaking | a consumer that read it breaks |
| Parameter became required | Breaking | **Non-breaking** | the provider now always sends it: a narrowing of provider output |
| Parameter became optional | Non-breaking | **Breaking** | the provider may stop sending a field the consumer relied on |
| Parameter moved to another location | Breaking | Breaking | a consumer parsing the old location breaks |

A webhook parameter that became optional is the same change as a `required`
member removed from a response body, and it takes the same verdict for the same
reason: the audience that breaks is the consumer implementing the webhook, not
the provider. The schema *beneath* a webhook parameter is inverted too (next
table).

## Schema keywords

`Loc` is the pointer location the severity table classifies; a keyword not named
in a row falls through to Review.

| Construct / change | Request | Response | `Loc` |
| --- | --- | --- | --- |
| `type` changed to a wider set of types (`integer` is part of `number`) | Non-breaking | Breaking | `type` |
| `type` changed to a narrower set | Breaking | Non-breaking | `type` |
| `type` changed to a set that is neither, or to or from a name that is no type | Breaking | Breaking | `type` |
| `type` changed to the same set, written another way | Non-breaking | Non-breaking | `type` |
| whole `type` keyword added or removed | Breaking | Breaking | `type` |
| `type` array gained `"null"` | Non-breaking | Breaking | `nullable` (the member is folded) |
| `required` member added | Breaking | Non-breaking | `required_element` |
| `required` member removed | Non-breaking | Breaking | `required_element` |
| `enum` member added | Non-breaking | Review | `enum_element` |
| `enum` member removed | Breaking | Non-breaking | `enum_element` |
| whole `enum` keyword added | Breaking | Non-breaking | `enum` |
| whole `enum` keyword removed | Non-breaking | Review | `enum` |
| `nullable` written or dropped at `false` | Non-breaking | Non-breaking | `nullable` |
| `nullable` became `true` | Non-breaking | Breaking | `nullable` |
| `nullable` became `false` | Breaking | Non-breaking | `nullable` |
| property added | Non-breaking | Non-breaking | `property` |
| property removed | Breaking | Breaking | `property` |
| `patternProperties` pattern added | Non-breaking | Non-breaking | `property` |
| `patternProperties` pattern removed | Breaking | Breaking | `property` |
| `additionalProperties` written or dropped at *any* (`true` or `{}` written, or the keyword dropped) | Non-breaking | Non-breaking | `additional_properties` |
| `additionalProperties` became *never* (`false`, `{"not": {}}`) | Breaking | Review | `additional_properties` |
| `additionalProperties` left *never* | Review | Review | `additional_properties` |
| `additionalProperties` written or dropped at a constraint | Review | Review | `additional_properties` |
| `additionalProperties` changed with both sides present and neither *never* | the keyword's own row | the keyword's own row | (keyword) |
| `const` added | Breaking | Non-breaking | `const` |
| `const` removed | Non-breaking | Review | `const` |
| `const` value changed | Breaking | Review | `const` |
| `anyOf` / `oneOf` member added | Non-breaking | Review; Breaking if it accepts `null`, or may, and the old schema did not | `alternative` |
| `anyOf` / `oneOf` member removed | Breaking; Review for a `null` member while the new schema may accept `null` another way | Non-breaking | `alternative` |
| `allOf` member added | Breaking; Review if all it does is declare optional properties | Non-breaking; Review if an `unevaluated*` keyword may read what it evaluates | `conjunct` |
| `allOf` member removed | Non-breaking; Review if it declares properties, or if an `unevaluated*` keyword may read what it evaluates | Breaking | `conjunct` |
| `allOf` member added or removed that constrains nothing, itself or through a `$ref` | Non-breaking | Non-breaking | `conjunct` |
| in or being a `oneOf` member that may overlap another member: a row above or below that is Non-breaking in this column and not in the other | Review | Review | any |
| whole `allOf` / `anyOf` / `oneOf` written or dropped where no member can stand for the schema, or a union that became or was empty | Review | Review | `other` |
| schema position: *any* respelled as *any* with equal canonical forms (`true` ↔ `{}`, `{"description": …}` → `{}`) | no default fact; with `--report-descriptions`, a removed/changed description on paired schema nodes emits opt-in description facts | same | schema position |
| schema position: *never* respelled as *never* (`false` ↔ `{"not": {}}` ↔ `{"not": true}`) | no fact | no fact | schema position |
| schema position: became *never* (from *any* or from a constraint) | Breaking | Review | schema position |
| schema position: left *never* (to *any* or to a constraint) | Non-breaking | Review | schema position |
| schema position: neither side *never*, canonical forms differ | the keyword rows | the keyword rows | (keyword) |
| `prefixItems` gained, lost, or an element gained/lost | Review | Review | `other` |
| element *inside* `prefixItems` | the keyword's own row | the keyword's own row | (element) |
| `items` gained or lost | Review | Review | `other` |
| `dependentRequired` (any change) | Review | Review | `other` |
| `unevaluatedProperties` / `unevaluatedItems` (any change) | Review | Review | `other` |
| `if` / `then` / `else` (any change) | Review | Review | `other` |
| `not`, and anything beneath it | Review | Review | `other` |
| `contentEncoding` / `contentMediaType` | Review | Review | `other` |
| bound tightened, or `pattern` or `uniqueItems` added (see [Bounds](#bounds)) | Breaking | Non-breaking | `other` |
| bound loosened, or `pattern` or `uniqueItems` removed | Non-breaking | Review | `other` |
| `multipleOf` changed so that neither value divides the other | Breaking | Review | `other` |
| `pattern` changed, a bound that refuses nothing the old side accepted, or one whose values cannot be compared | Review | Review | `other` |
| the same limit in other keywords, or one that refuses nothing written or dropped | no fact | no fact | (none) |
| schema-level `examples` member | Review | Review | `other` |
| any change beneath a `not` keyword | Review | Review | any |

Rows that need their reasoning restated:

- **Members of a composition are paired before they are compared (#283).** See
  [Unions and other compositions](#unions-and-other-compositions).
- **`patternProperties` is the one place the convention and validation semantics
  disagree.** Adding a pattern narrows what validates, yet it is rated like a
  property addition. The row is kept for consistency with the member-add/remove
  shape the pointer grammar already gives it; it is a convention, not a
  consequence.
- **A response narrowing is never Breaking** (#169): no change that validation
  semantics call a narrowing is Breaking in the response column. A removed
  property is Breaking by a *separate* convention — clients rely on documented
  fields — not by variance.
- **A response widening is never Non-breaking.** It is Breaking for `type`, a
  removed property, a removed `required` member, a removed `allOf` member, an
  added union member that accepts `null`, and `nullable` becoming `true`;
  it is Review for an added `enum` member, another added union member, a removed
  whole `enum`, `const`, a
  relaxed `additionalProperties`, and a class widening at a schema position
  (*never* → a value that is not *never*). A move between *any* and a
  constraint is the constraint's own rows, so a removed `type` is Breaking here
  too. No widening is silently accepted. Writing or dropping
  `additionalProperties` at *any* is not a widening: the keyword's absent value
  is the same assertion, so that one-sided row is a no-op rated Non-breaking in
  both columns.
- **`type` is compared as a set.** `Severity.retype` in the model; theorems in
  `Alignment.lean` hold the rows to what the two sets accept. Only the changed
  keyword has a direction: written or dropped as a whole it is Breaking on both
  sides. Adding `"null"` is not a `type` change at all (the parser folds it into
  `nullable`), so that row never fires for it.
- **`const` is read with `enum` as one value set (2.7.1, #261).** When the two
  sides spell the set with different keywords, or a side writes both, the sets
  are compared as an `enum` and reported per member; `const: X` ↔ `enum: [X]`
  is no change. The same keyword on both sides keeps its own rows.
  `EnumConst.lean` proves the reading.
- **A boolean schema is rated by its position, not by a keyword.** At a pointer
  whose node is a schema, *any* is assertion-equivalent to an absent schema and
  *never* admits nothing, so the class rows above apply — and they apply to the
  object spellings of the same values, because the comparison canonicalises
  first. At a pointer that is a *value* (`/default`, `/enum/<member>`,
  `/required/<name>`) they do not: a boolean there is data. At
  `/additionalProperties` the keyword's own class-shaped rows apply to the
  record shapes that have no keyword to compare — a keyword written or dropped,
  and the *never* pairs. One of those rows differs from the position row:
  `false → true` is Review there rather than Non-breaking. Leaving the keyword's
  rows alone is deliberate: relaxing `additionalProperties` is one of the most
  common edits in real documents, and turning it into a new Breaking class is
  exactly the failure mode #169 records.
- **The class rows are about *never*, and everything else is a keyword row.**
  `type` stays Breaking in both columns when the whole keyword comes or goes:
  `{"type": "string"}` → `{}` removes `type` and is Breaking in requests, which
  is why a class verdict for "constraint → any" would be a missed gate rather
  than a simplification. "Became *never*" and "left *never*" are the two rows a
  keyword cannot express, so they are the two the class table states — and they
  are stated once, for every spelling: `{}` → `{"not": {}}`,
  `{"not": {"type": "string"}}` → `{"not": {}}` and `{"type": "string"}` →
  `{"not": {}}` are all "became *never*" and all Breaking in requests. Before
  this rule they were Review, Review and Breaking respectively, which is the
  spelling dependence in its purest form.
- **A class verdict rates one record shape.** Two shapes are class facts. The
  first is a `Changed` record with **one side *never***: its two payloads are
  the two sides of one pointer, and no keyword can name the change. The second
  is, at `additionalProperties` only, a keyword **written or dropped**, where
  there is no second side and the absent side is read as *any*. Nothing else is
  a class fact. A `Changed` record with both sides present and neither *never*
  is compared keyword by keyword at every position, including
  `additionalProperties`: `{}` → `{"default": 5}` is Review at `/default`,
  `true` → `{"format": "date"}` is Review at `/format`, `{}` → `{"examples":
  [1]}` is Review at `/examples/0`, and `true` → `{"type": "string"}` is the
  `type` row (Breaking in requests) exactly as `{}` → `{"type": "string"}` is.
  Every other one-sided record takes its keyword's row: `items` gaining `true`
  is the `items` row (Review), exactly as `items` gaining `{}` is, and a
  property whose schema was `true` and is gone is the `property`/`removed` row
  (Breaking). One function decides the shape for both the change production and
  the severity table, so a record cannot be rated as a class pair by one reader
  and as a keyword by the other. A severity table handed a `Changed` record at
  `additionalProperties` directly — the comparison never produces one for a pair
  with two sides and neither *never* — rates it by that keyword's row (Review),
  which is what the keyword fallback would have said for a payload it cannot
  split. [D]
- **A class record reports the values the document wrote.** The canonical form
  is a comparison input, applied at the node being compared and never composed;
  the record's payload is the original value at every depth, so a Breaking class
  fact at a component root reads `true` → `false`, not `{}` → `{"not": {}}`, and
  one at `/properties/a/items` reads `true` → `false` too. That includes a
  schema root that gained or lost its value: `true` → absent reads
  `true` → null, never the substituted object `{}` → null.
- **Which pointers are schema positions.** The class rows apply at the root
  (`[]`), the values of `properties` and `patternProperties`, the members of
  `allOf`/`oneOf`/`anyOf`/`prefixItems`, `items`, `additionalProperties` (which
  keeps its own rows, above) and `not` — and at nothing else. A segment under a
  composition list is an element only if it is an **array index**: a non-empty
  run of decimal digits. So `allOf/0` and `anyOf/0/not` are schema positions
  while `allOf/not` and `allOf/items` are not, because `allOf` holds a list and
  `not` is not one of its elements. `$defs`, `dependentSchemas`, `contains`,
  `propertyNames`, `if`/`then`/`else`, `unevaluatedProperties`,
  `unevaluatedItems` and `contentSchema` hold schemas, but the comparison walk
  does not descend into them, so a change inside one is reported as written and
  rated Review: a `true → false` there is Review rather than Breaking. That is a
  stated limit, not a claim that the value is not a schema; widening the walk is
  a change to the comparison model, not to this table. [D]

## Bounds

When migrating from OpenAPI 3.0 to 3.1, moving a bound out of a two-member
`allOf` and placing it beside a `$ref` can produce a breaking request change.
For example, `allOf: [{$ref: '#/components/schemas/Score'}, {maximum: 100}]`
and `{$ref: '#/components/schemas/Score', maximum: 100}` can accept the same
values. The comparison sees a new root `maximum` and does not prove these
two forms equivalent.

`minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `minLength`,
`maxLength`, `minItems`, `maxItems`, `minProperties`, `maxProperties`,
`uniqueItems`, `multipleOf` and `pattern` say which values are refused. Until 2.9.0
every change of one was Review. Now it is rated by what happens to the accepted
values (#284), with the rows of the table above. [D]

**What is compared is the limit in force.**

- `minimum` and `exclusiveMinimum` of one schema object are one limit, and so are
  `maximum` and `exclusiveMaximum`. `exclusiveMinimum: true` modifies `minimum`, and
  says nothing without one. A number is a limit of its own, and the stricter of the
  two counts.
- Where both sides accept no numbers but integers, the least or greatest integer
  counts: `minimum: 1` is `exclusiveMinimum: 0`, and `multipleOf: 0.5` refuses
  nothing.
- `format: int32` or `int64` on both sides is a limit too. When they differ, the
  wider one counts.
- `minLength: 0`, `minItems: 0`, `minProperties: 0`, `uniqueItems: false`,
  `exclusiveMinimum: false` and the patterns `""`, `.*`, `^.*` and `.*$` refuse
  nothing. `^.*$` refuses a string with a line break.
- Numbers are compared with all the digits written, not as floats. One that does
  not fit in 128 bits once both sides have the same number of decimals, which is
  about 38 digits, makes the change Review. YAML numbers with a fraction are
  rounded to a float when the file is read. Two that differ only beyond that are the
  same, and such a number can differ from the same one in a JSON file.
- A divisor counts as tightened when the old one divides it. A changed `multipleOf`
  is Review where a side has more than 15 significant digits or is above 2^53,
  unless it is an integer that fits in 64 bits.

**What is reported.** One end of a range gives one record as a rule: the keyword
whose own change says what became of the limit. If none does, the record has
`tightens_bound` or `loosens_bound`, as when `minimum: 5` with
`exclusiveMinimum: true` becomes `exclusiveMinimum: 6`. The two ends are separate,
so a range that moved is one tightened and one loosened bound.

**What refuses nothing is not Breaking.** A tightened bound is Review, with
`refuses_nothing`, in both directions, when one of these holds:

- No type that both sides accept is one it is about (`minLength` on an integer).
- Every value of the old side's `enum` or `const` passes it.
- The old side's `format: int32` or `int64` refused as much already:
  `maximum: 2147483647` that came when `int32` became `int64`, or when the `format`
  was dropped. The changed `format` has a Review record of its own. In the opposite
  edit the limit is removed, which is Non-breaking in a request and Review in a
  response.

**Beside a `$ref`** both the sibling and the target's keyword count, and the
stricter one is compared, through a chain of references too. OpenAPI 3.1 says that
both are in force. So `minimum: 10` that became `8` beside a component whose
`minimum` went from 5 to 20 is Breaking for a request, from 10 to 20, and a sibling
that did not change does not hide a target that became stricter. A sibling that is
no stricter than its target says nothing: dropping it is no change, unless one of the
keywords below is replaced.

- A component is compared once, so its record holds for the uses whose siblings
  write neither `type`, `format`, `enum`, `const` nor a keyword of that end. For a
  use with one of the first four, the component's own bounds are compared one by one,
  which can be stricter than the schema in force: `minimum: 1` rewritten as
  `exclusiveMinimum: 0` in an integer component is Breaking for a request that
  writes `type: integer` beside the `$ref`.
- A sibling `type`, `format`, `enum`, `const` or `nullable` that replaces a different
  one of the target, directly or along a chain, leaves open what is in force. A bound
  there is not Non-breaking: it is Review, with `siblings_unclear`, and a bound that is
  written differently is reported as Review also where the comparison finds no change.
  Breaking stays Breaking. This holds for a reference that meets an inline schema, and
  for two references that do not say the same throughout. Beneath such a reference it
  holds for the components it reaches.
  - A sibling that says what the target says, or something the target does not write,
    replaces nothing.
  - Before 3.1 `nullable: true` beside a `$ref` whose target has a `type` and no
    `nullable` replaces nothing either: that is how a nullable reference is written.
    From 3.1 on it does, since the `type` of the target still refuses `null`.
  - A narrower `type` counts as a different one: `integer` beside a target with
    `number`.
  - Before 3.1 a target that changes one of these keywords behind a sibling is
    treated in the same way.
- Before 3.1 the siblings of a `$ref` are to be ignored, though many tools read them.
  Where that would give another verdict, the use sees the component's own record as
  well, and the worse one decides. So a component that goes from `minimum: 5` to `7`
  is Breaking for a request with `minimum: 10` beside the `$ref` in 3.0, and no
  change in 3.1. The record can only add to what is reported for the siblings.
- Two patterns, or two divisors neither of which divides the other, are both in
  force and no keyword says so. The record is about one of them, and the use sees the
  component's own change too. Between an inline schema and a reference it is Review
  for a `pattern`. For a `multipleOf` the one that says more of a change is compared.
- `exclusiveMinimum: true` or `exclusiveMaximum: true` beside a `$ref` may be about the
  target's `minimum` or `maximum`, or about nothing, since it stands in another schema
  object. It is read both ways, so it does not hide what became of the target's limit.
- For a reference that became an inline schema, or was one, there is one record per
  end. Before 3.1 it is about the target's keyword alone where that says more of the
  change: a stricter limit goes before a looser one, and that before none. So a
  response is Review, with `siblings_unclear`, where one of the two readings loosened
  the limit and the other made it stricter. Where the target has no keyword of that end,
  the limit is the sibling's, and what ignoring the sibling would do is not shown unless
  the two readings contradict each other or the sibling says that nothing changed.
- Outside the schema grammar (`if`, `$defs`, `default`, ...) a sibling replaces the
  target's keyword, as any other sibling does. All changes there are Review.
- A target's `enum` or `const` with more than about 250 values is not looked at when
  a bound beside its `$ref` is compared. The bound is then Breaking where it might be
  Review.

Beside a `$ref` that leads to nothing the document declares, keywords are compared
one by one, since nobody knows what the target says.

**What is not seen.** Each limit is rated by itself. A stricter `maximum` is Breaking
also where `multipleOf` or `not` leaves no value that it newly refuses, or in a
schema that accepts nothing. A member of an `allOf` does not know the `type` beside
the `allOf`.

## Unions and other compositions

`allOf`, `anyOf` and `oneOf` hold sets: the order of their members means nothing.
The specification does not say which member of one version a member of another
version corresponds to, so all of this is policy. [D]

**Pairing (#283).** Members are paired in this order, each step among the members
that are left, and in the order they are written:

1. the same schema, but for annotations, the order of keys and of nested members,
   and an `allOf` around a single member;
2. a reference to the same component; then `{"type": "null"}`, written there or
   behind a `$ref`;
3. the same discriminating value, a `const` or an `enum` with one value, of the
   same property (or of the member itself), when one member of each list has it;
   then the same `title`, on the same condition;
4. by position among what is left. `{"type": "null"}` is left out of this step: it
   is paired with another one or with nothing.

A pair is compared keyword by keyword. A member without a partner is one change,
unless it repeats a member of the other side in `anyOf` or `allOf`, where a
duplicate changes nothing. Reordering reports nothing. `prefixItems` is a tuple and
keeps comparing by position.

**A schema and a member of a union (#281).** When one side is a union and the other
is not, the plain side is compared with one member and the other members were
added or removed. The member is the one that step 1, 2 or 3 finds; else the first
that accepts the same types, else the first with a type in common, else the first
that is not `null`. A union with one member is therefore that member, and so is an
`allOf` with one member. Beside the union only `nullable`, `discriminator` and
keywords that assert nothing may be written; those are compared on their own.
With any other keyword beside it (`type`, `properties`, `maxLength`, ...) the two
are compared keyword by keyword, and the union that appeared or went is Review.
The same holds for `anyOf` that became `oneOf`, for a schema without constraints
that became a union, and for a component that a `$ref` with constraining siblings
uses.

**`null`.** An added member lets `null` into a response however it says so: with
`type`, `nullable: true`, `const: null` or a `null` in `enum`, in a union or an
`allOf` of its own, behind any number of `$ref`s, or because it says nothing about
types (`{}`, `true`, `{"minLength": 1}`). Every part of an `allOf` must accept it,
and so must the schema around the union: beside `type: object` no member lets it
in. Where that is not known (a `$ref` to nothing, `if`, a constraint beside a
`$ref`, more than 6 references or nested unions), the member counts as accepting
`null`. A change whose member does not write `null` itself says `accepts_null: true`.
`null` that the old schema certainly accepted is not new: Review. `{"type": "null"}`
is paired with a `$ref` to it.

**Pointers.** A change names a member by its index in the **new** list. A member
that only the old side has is named by its index in the **old** list. When a union
was reduced to one of its members, changes inside that member are at the pointer of
the schema itself, since the new side has no union there. So one report can have
two changes at `/anyOf/1`, one that says `removed` and one that does not.

**`oneOf`.** A value that matches two members is refused, so a member that accepts
more can make the union accept less. A member is taken to overlap another one
unless it can be shown not to: the two accept different types (`integer` and
`number` overlap, a missing `type` is every type), are written out as different
values (`enum`, `const`), or are objects, and every member that accepts objects
requires one property and gives it different values. That is read through `$ref`,
`allOf` and nested unions. A row that is Non-breaking in one column only is Review for a member that may overlap, and
the change says `may_overlap: true` in its details, so that no change ID stands for
two verdicts. `discriminator` is not evidence: it names a property, and what tells
the members apart are the values they give it.

**Limits.** Past 6 references or nested unions, 256 values of an `enum`, 64 values
of one property, 32 such properties of one schema or 2^18 written values in one
list, a member is taken to overlap every other one. An `enum` that is too long is
not read, and what a component writes out is worked out once, however many members
and properties refer to it. Pairing takes time about linear in the size of the two
lists.

**`allOf` and properties.** Two rows keep an older convention where it disagrees
with validation. A member that only declares optional properties narrows a
request, but adding an optional property is Non-breaking elsewhere: it is Review.
Dropping a member widens a request, but removing a property is Breaking
elsewhere: it is Review when the member declares any, or may: in `if`, `then`,
`else` or `dependentSchemas`, or by a keyword Vimanam does not know. Those changes
say `declares_properties: true`.

**`allOf` and `unevaluated*`.** `unevaluatedProperties` and `unevaluatedItems` leave
alone what the members of an `allOf` evaluate ([N] JSCORE §11), so with a member
less they can refuse a request that was valid, and with one more a response can
return more. Both are Review, and the change says `feeds_unevaluated: true`, when
the member evaluates properties or items (`properties`, `patternProperties`,
`additionalProperties`, `prefixItems`, `items`, `contains`, in any in-place
applicator, or by a keyword Vimanam does not know) and either document writes the
keyword that reads them. The keyword is looked for in the whole document, not only
beside the `allOf`: any schema that refers to this one may hold it. [D]

`formal/VimanamProofs/RefDiffAlign.lean` is the model of the pairing, and
`Alignment.lean` has the theorems about the verdicts. `RefDiffAlignProofs.lean` proves
that two members told apart share no value, given that what is read from each one
is an upper bound of what it accepts. That last step is tested, not proved.

## Components, references and fail-closed

| Change | Request | Response | Basis |
| --- | --- | --- | --- |
| change inside a shared component, reached by requests | the request row for the pointer | — | #181 |
| change inside a shared component, reached by responses | — | the response row for the pointer | #181 |
| change inside a component reached only through `not` | Review | Review | `not` reverses direction |
| reference retargeted to a differently named component | Review | Review | generated clients depend on names |
| non-annotation sibling of a `$ref` changed | the masked key's row | the masked key's row | the sibling narrows the target |
| annotation sibling of a `$ref` changed | no default fact; with `--report-descriptions`, description changes are review facts (`title`/`example`/`x-*` remain ignored) | same | documentation |
| Reference Object `summary` / `description` changed | no default fact; with `--report-descriptions`, description changes are review facts (`summary` remains ignored) | same | documentation |
| change inside a `$defs` or other local pointer target | as for a component | as for a component | compared as a pair |
| change the comparison could not see (unparseable `definitions` entry, a one-sided reference refused past the expansion budget or chain cap, a value under `if`, `$defs`, `const`, ... too large to expand, or whose references end at different places) | Breaking | Breaking | fails closed: Review becomes Breaking |

A component reached from both directions yields two records, one per direction,
and `--fail-on-breaking` fires when either is breaking. Uses in the *same*
direction share one record: a component reached by a path response and by a
webhook body yields one record whose `details.direction` is `response` and whose
`uses` lists both, because the record is per `(component, change, direction,
under-not)`, not per use.

# Identity and coordinates

**Entity IDs.** OpenAPI operation coordinates are `/paths/PATH/method` for a path
operation and `/webhooks/NAME/method` for a webhook, with each token RFC 6901
escaped. A `ve2_` ID hashes `{v, format, kind, coordinate}`, so a webhook
operation is a new entity with a new ID and no existing ID moves. A pointer
target is not an entity, so it has no ID (see [Known
limitations](#known-limitations)).

One constructor builds every operation-rooted coordinate, from the identity
string alone: a `path` that begins with `webhooks/` yields
`/webhooks/{escape(NAME)}/…` and every other `path` yields `/paths/{escape(PATH)}/…`.
The identity string is therefore the only input that decides the surface, and
`cite(&entity).coordinate` — the re-resolution key an external store persists —
returns a coordinate that names the entity it was given, for webhooks too. [D]

**Change IDs.** A `vc2_` ID hashes `{v, subject, kind, details}`. Severity is
excluded, so **a verdict change never moves an ID**: `const` facts that exist
today keep their IDs and gain new severities. `same_edit_as` is a top-level
context field like `uses` and is likewise excluded from the `vc2_` hash, so the
link field moves no existing ID. A change of neutral `kind` or of
`details` *does* move an ID, so a fact whose `kind` follows the pointer's
location (for example a `type` change inside `prefixItems`, which moves from
`constraint_changed` to `type_kind_changed`) is an intentional fact-construction
change and is listed in `CHANGELOG.md` as a Change ID impact. The same applies to
an assertion-class fact: a `not` that appeared or vanished is reported once at
the schema position that holds it, so that fact's `kind` and `details` — and
therefore its ID — change. Two further intentional moves are listed there too:
a `$ref` under `prefixItems` is now a component edge, so a change in its target
is one component-pair fact (v2 `component_schema_changed` at `/type`, v1 with
`component` and a component-relative pointer) rather than an inline use-site
fact at `/prefixItems/0/...`; and at `additionalProperties`, two-sided object
pairs take the keyword rows instead of one fact at `/additionalProperties`
(`true` → `{"type": "string"}` is a Breaking `field_type_changed` fact at
`/additionalProperties/type`; `true` → `{"default": 5}` and `true` →
`{"format": "date"}` move to `/additionalProperties/default` and
`/additionalProperties/format`; `true` ↔ `{}` removes the former fact). The
matching independent type `surface_changed` facts move with them. Suppression
lists keyed on the old `/additionalProperties` or `/prefixItems/...` IDs need
the new IDs. `CHANGELOG.md` records the full Change ID impact and migration
note.

**Native locations.** A fact's `native` carries `method` and `path`; for a
webhook, `path` is the identity string `webhooks/NAME`. The identity string is
the discriminator between the two surfaces, so no `native` field is added and
the bytes of every existing fact are unchanged.

**Contract v1 is frozen.** `--contract 1` keeps its record vocabulary, its
`vc1_` IDs and its exit gates. Webhook operations are reported by v1 using the
existing record kinds (`endpoint_added`, `request_schema_changed`, …) and the
identity string in `endpoint.path`; v1 gains **no** webhook entity, no webhook
coordinate and no new details key. A document with no webhooks **and none of the
four inputs below** produced byte-identical v1 output before and after this
support. No `vc1_` ID is constructed differently, and no surviving fact's ID
changes.

**What the freeze does and does not promise.** It freezes identity and
vocabulary, not the set of inputs v1 can see. When this support makes a
previously invisible change visible, v1 reports it too, because v1 and v2 share
one comparison path and two contracts that disagree about one input would be
worse than either. Four such changes exist, and each is listed here so none of
them is silent. **A count is not an identity**: the freeze covers kinds, details
keys, `vc1_` IDs and exit gates, not `summary` numbers or the length of
`changes`, which are counts of the records v1 produced and move whenever a
record is added or removed.

| Change | v1 effect | Can it move the v1 gate? |
| --- | --- | --- |
| schema-level `examples` becomes semantic | new `/examples/...` **Review** records for documents that have them (array members at `/examples/N`, other shapes beneath `/examples`) | no — Review never trips `--fail-on-breaking` |
| a boolean schema in a schema position | a class record is emitted where one opaque `Changed` record was, and a respelling that canonicalises to the same value (`true` ↔ `{}`) is no record at all; a component root `true` → `false` is Breaking in requests, `false` → `true` is Non-breaking | yes, and that is the point: the class rows are what make a boolean schema's verdict meaningful, and `true` did not parse at all before |
| the assertion-class rows, for the **object** spellings too | "became *never*" (`{}` → `{"not": {}}`, `{"not": {"type": "string"}}` → `{"not": {}}`, `absent` → `{"not": {}}`) is one Breaking fact in requests instead of one or two Review facts; "left *never*" (`{"not": {}}` → `{"type": "string"}`) is Review instead of one Breaking plus one Review; at `additionalProperties`, `true` → `{"type": "string"}` is Breaking instead of Review, `{}` written or dropped is Non-breaking instead of Review (writing or dropping `true` was already Non-breaking), and `true` ↔ `{}` produces no record instead of one Review; a class fact is reported at the schema position that holds the value, so `{"not": {}}` → `{"not": false}` moves from `/properties/a/not` to `/properties/a`, and `true` → `{"default": 5}` / `true` → `{"format": "date"}` move from `/additionalProperties` to `/additionalProperties/default` and `/additionalProperties/format` | yes, in both directions — each is the class row replacing a verdict that depended on how the same assertion was spelled, which is the defect this rule exists to remove |
| `1` vs `1.0` (`enum`, `const`, a scalar) | the spurious removed/added pair (`enum`) or `Changed` record (`const`, a scalar) disappears | yes — a false Breaking stops gating; this is a defect fix, not a new rule |

Apart from the `changes` array and the `summary` counts (`review` grows with
every added Review record; `breaking` and `non_breaking` shrink with the
spurious number pair), every other v1 byte is unchanged: no record kind is
added, no details key is added, and no `vc1_` ID of a surviving fact moves — a
fact the class rows replace is a new record with its own ID, or is gone. The
new `tests/fixtures/openapi31_*.json` fixtures do exercise schema-level
`examples`, `$defs`, `not`, `const`, `patternProperties` and `prefixItems`, but
they are new inputs with no pre-existing pinned v1 records. No fixture that
predates this support contains those keys, and none contains a numeric `enum`
or `const` member, so no pre-existing pinned v1 record moves — which is why the
pinned `vc1_8efeff46…` is asserted unedited rather than updated. The class rows
do reach documents that have none of those keys, through `additionalProperties`'
object spellings; that is the third row above, and it is the only one of the
four that a 2.x document can hit without using a 3.1-only keyword.

**Later fixes to the shared comparison reach v1 too.** The value-set and
nullability rules of 2.7.1 (#261, #266), the type sets, pairing and unions of
#281, #282 and #283, and the bounds of #284 change which records exist and how they are rated, in both
contracts. A record that still says the same thing at the same pointer keeps its
`vc1_` ID, as `CHANGELOG.md` states for each release.

**Version-specific coordinates are not created.** There is one coordinate space
per format; a document's `openapi` value never enters an ID, so re-releasing a
3.0 document as 3.1 does not renumber anything.

# Cross-version comparison (3.0 ↔ 3.1)

No specification defines how to compare a 3.0 document with a 3.1 one, so every
rule here is policy. Vimanam compares the documents **as written** and does not
translate one version into the other. Five consequences, stated so that silence
is not read as a guarantee:

| 3.0 spelling | 3.1 spelling | Vimanam's reading |
| --- | --- | --- |
| `exclusiveMinimum: true` + `minimum: 5` | `exclusiveMinimum: 5` | **unified**: the limits in force are compared, so the two spellings are equal (see [Bounds](#bounds)). |
| `nullable: true` | `type: ["T", "null"]` | **unified**: the parser folds a `"null"` member into `nullable: true`, so the two spellings compare equal and the `nullable` rows apply. This is the one translation Vimanam performs, and it is why nullability verdicts are stable across versions. |
| `nullable: true` + `allOf: [T]` | `anyOf: [T, {"type": "null"}]` | the `nullable` keyword is **not** reported when both sides of the schema object positively admit `null` (#266): a side does when it writes `nullable: true`, or when it writes an `anyOf` with a branch that is exactly `{"type": "null"}` and no keyword beside it that could still reject `null` (`type`, `enum`, `const`, `allOf`, `oneOf`, `not`, `$ref`, `if`). The rewrite of `allOf: [T]` to `anyOf: [T, null]` is not reported either: both are `T` (see [Unions and other compositions](#unions-and-other-compositions)). A `oneOf` branch is as good a witness when no other branch can admit `null`, and a weaker one otherwise, because `oneOf` rejects `null` when another branch admits it too: then, when only one side has the branch and nothing else beside the `oneOf` could reject `null`, the `nullable` keyword is not rated either way and the branch that came or went is the Review verdict, with `null_on_both_sides: true` in its details. Otherwise the `nullable` rows apply as before. Both rules, and the `enum`/`const` one, describe the object in force: at the root of a component reached through a `$ref` with sibling keywords, a sibling `enum` or `const` voids the `enum`/`const` rule for that use, and a sibling that decides or can reject `null` (`nullable`, `anyOf`, `type`, `enum`, `const`, `allOf`, `oneOf`, `not`, `if`) voids the nullable rules; that use then sees the component's own `enum`, `const` or `nullable` compared keyword by keyword. This follows the reading Vimanam's `nullable` rows have always used (`nullable: true` makes the schema nullable). OAS 3.0.3 is stricter: `nullable` only adds `null` to a `type` in the same Schema Object, so the 3.0 wrapper admits `null` only if `T` does; under that reading the migration can be a widening, which is not reported. `formal/VimanamProofs/NullBranch.lean` proves both statements. |
| `example: X` | `examples: [X]` | `example` is an annotation and `examples` is compared, so the two spellings are *not* equal: a 3.0 `example` edit is silent while a 3.1 `examples` edit is Review. |
| `$ref` is terminal | `$ref` is an applicator | siblings beside a `$ref` are always honoured, but for `nullable: false` (see [Reference Objects and `$ref` siblings](#reference-objects-and-ref-siblings)), so a 3.0 document carrying an invalid sibling is read with 3.1 semantics. This is leniency, not conformance. |

`items` being required for arrays in 3.0 and optional in 3.1 has no comparison
effect: an absent `items` is an absent key on that side either way.

Alternative considered and rejected: refusing to compare documents whose
`openapi` major/minor differ. It is safe but useless — most migrations are
exactly the comparison users want — and it would hide the five rows above
instead of documenting them.

# Neutral contract representation

| Construct | Entities | Facts | Native |
| --- | --- | --- | --- |
| webhook operation | `operation` at `/webhooks/NAME/method` | `operation_added`/`_removed`, then the ordinary argument/result/component facts | `method`, `path = webhooks/NAME` |
| webhook body / responses | body argument, status results as usual | schema facts in the inverted direction (`details.direction`) | as usual |
| boolean schema | none of its own; a boolean component is a named `type` whose `attributes` is `true`/`false` | `constraint_changed` (or the location's kind) | pointer of the position |
| `$defs` / local pointer target | none: the fact's subject is the argument or result that reaches the pointer | the pointer's own change kind, with `details.component` naming the pointer and `details.direction`, one fact per reaching use | the pointer key plus the change pointer (`/$defs/Pet/properties/id`), no method or path |
| `const` | none | `constraint_changed` | `/const` |
| `prefixItems` | none | `constraint_changed` at `/prefixItems…`; element facts take the element keyword's kind | `/prefixItems/N/…` |
| schema `examples` | none | `constraint_changed` at `/examples/...` (array members at `/examples/N`; other shapes at their own pointer beneath `/examples`) | `/examples/...` |
| `info.summary`, `info.license.identifier`, `jsonSchemaDialect`, `PathItem.servers`, `mutualTLS` | none — no metadata entities or attributes are created | none | — |

These metadata constructs are parsed and rendered in Markdown (`info.summary`,
`info.license.identifier` and `jsonSchemaDialect` in the preamble;
`PathItem.servers` on the operation; `mutualTLS` in the Authentication section
with `--include-auth`), but the OpenAPI contract surface creates only
Service/Operation/Argument/Result/Type/Field/Value entities, so they appear on
no entity and produce no diff fact. Security schemes are not entities either;
`diff` compares them where an operation uses them.

`attributes` remains the full serialized schema, so a construct Vimanam does not
model is still present there and still inspectable; what it does not get is a
`kind` of its own.

Pointer-target per-use facts are not linked by `same_edit_as`; only the parent
named-type fact can link to its same-name `component_schema_changed` fact.
Boolean child keywords (`unevaluatedProperties`, `unevaluatedItems`, `contains`,
`propertyNames`, `contentSchema`, `if`/`then`/`else`) canonicalized to `/kw/not`
and `$ref` pointer own-edits are also not linked.

# Known limitations

Stated so that silence is not read as a guarantee.

- **`$schema` and `jsonSchemaDialect` do not switch vocabularies.** Every Schema
  Object is read as the OAS base dialect plus the 2020-12 general-purpose
  vocabulary. A resource root declaring draft-4, and therefore a boolean
  `exclusiveMinimum`, is read as 3.1. Changes to either field are not reported.
- **External references are not fetched.** `Pet.json` and
  `definitions.yaml#/Pet` are preserved as written and compared as written.
- **`$id`-based base-URI rebasing is not implemented.** A `#/…` fragment inside
  a resource with an `$id` is resolved against the document root, not against
  that resource. JSCORE §9.2.1 explicitly permits this partial support, and
  authors "SHOULD NOT rely on such URIs".
- **`$dynamicRef` / `$dynamicAnchor` are not resolved.** Resolution depends on
  the dynamic scope at evaluation time, which a static documentation or diff tool
  cannot know. OAS 3.1 §4.8.24.4.2 says implementations "MAY support" them.
- **A pointer target is not a named type.** `#/$defs/X` renders inline at its use
  and is compared as a pair, but it is not listed in *Schema Definitions*, has no
  `ve2_` ID, is not a `references` edge and is not selectable as
  `--schema X` under its bare name. Promote it to a named type only if a
  document's own identity for it is needed.
- **The comparison walk does not descend into every schema position.** `$defs`,
  `dependentSchemas`, `contains`, `propertyNames`, `if`/`then`/`else`,
  `unevaluatedProperties`, `unevaluatedItems` and
  `contentSchema` hold schemas, but a change inside one is compared as written
  at its own pointer and rated Review rather than by the keyword it changes — so
  a boolean schema there takes the Review verdict, not the class rows, and is
  never canonicalised. Annotation edits inside them are still stripped before
  comparison and produce no fact by default (under `--report-descriptions`, a
  description edit inside them is reported as a review `description_changed`
  fact; `title`/`example`/`x-*` remain no-ops). The renderer renders several of these keywords
  as Description-cell details (not rows), and component-level canonicalisation
  reaches these keys; the walks are not the same walk, and this document says
  which is which rather than implying they agree.
- **`callbacks` are not modelled.** §4.8.18 *Callback Object* describes
  provider-initiated requests nested inside an operation, and this support
  covers the top-level `webhooks` map only. A `callbacks` entry is preserved in
  the serialized model and produces no entity, no rendered section and no diff
  fact; a change inside one is invisible.
- **A component whose name starts with `/` could shadow a pointer key.** Pointer
  targets are keyed by their RFC 6901-encoded pointer text including the leading
  `/` (`/$defs/X`; `#/$defs/a~1b` and `#/$defs/a/b` are distinct keys) and
  components are looked up first, so only a component named `/…` (written
  `~1…` in a reference) can be confused with a pointer of the same encoded text.
  Documented rather than prevented; every other component name is disjoint from
  every pointer key.
- **`minContains`, `maxContains` and `additionalItems` are not modelled.** They
  constrain a count or a legacy tail rather than holding a schema, so they have
  no rule of their own: they are preserved and compared as written (Review). In
  2020-12 `additionalItems` has no effect at all; Vimanam does not reject it.
- **`then`/`else` without `if` is a normative no-op that is reported as Review**,
  and `not: false` likewise. Both are false positives that never gate.
- **An array-form `items` is rejected**, because no OpenAPI version admits it.
- **A `$ref` key inside a Responses Object still aborts the document.** The
  construct is out of spec (a Responses Object maps status to Response), so it is
  not part of this support; the failure is explicit rather than silent.
- **Contract v1 has no webhook surface.** `--contract 1` reports webhook
  operations with its existing kinds and the identity string; it has no webhook
  entities, coordinates or vocabulary.
- **A renamed webhook is a removal plus an addition.** Path operations are paired
  by unique `operationId`, then by whole `v<digits>` segments; webhook matching
  is exact, because a webhook name has no path to normalise and a cross-surface
  `operationId` pair would compare a provider-initiated body against a
  consumer-supplied one.
- **The renderer does not walk every schema position.** Schema-table roots are
  the request-body schema (the first body media-type schema that has one) and
  the first 2xx response schema, plus component schemas in *Schema Definitions*
  / `--schema` and GraphQL argument root types. `Parameter.schema` and non-first
  media-type schemas are parsed and diffed but are never rendered as schema
  tables. Within a walked schema the renderer descends through `properties` and
  `patternProperties` values, `items`, `prefixItems` elements,
  `allOf`/`oneOf`/`anyOf` members and `additionalProperties` (a boolean
  `additionalProperties` renders a row; a schema-valued one is walked only when
  `--schema-depth` or a field selection is active). It renders `not`,
  `if`/`then`/`else`, `unevaluatedProperties`/`unevaluatedItems`,
  `dependentRequired`, `const`, content annotations, numeric exclusive bounds
  and schema-level `examples` as compact details in the Description cell, but
  produces no rows and does not recurse into `contains`, `propertyNames`,
  `dependentSchemas`, `$defs` or `contentSchema`. Those keywords parse,
  round-trip and are compared. See [Boolean schemas](#boolean-schemas).
- **`patternProperties` verdicts follow the property convention**, which is the
  opposite direction from validation semantics for a pattern added.
- **`patternProperties` creates no neutral `Field` entities.** The OpenAPI
  contract surface synthesizes `Field` entities only for `properties` (and
  descends through `items`, composition and object-valued
  `additionalProperties`); pattern entries stay in the owning schema's
  `attributes` and facts still report `/patternProperties/PATTERN/...` pointers.
  `prefixItems` tuple positions likewise create no `Field` entities; they appear
  in `attributes` and in facts.
- **Rendering is a product choice throughout.** No specification requires any of
  it, and a different renderer that shows the same document differently is not
  wrong.
- **Metadata constructs do not appear in the neutral contract surface.** The
  OpenAPI contract surface creates only Service/Operation/Argument/Result/Type/
  Field/Value entities. `info.summary`, `info.license.identifier`,
  `jsonSchemaDialect`, `PathItem.servers` and `mutualTLS` are parsed and
  rendered in Markdown (preamble, operation server line, Authentication section
  with `--include-auth`), but they create no entities or attributes and produce
  no diff facts. Security schemes are not entities either; `diff` compares them
  where an operation uses them (`security_changed`).
- **The parsed model gained public fields.** This is a **breaking change for
  library users** shipping in a minor release; the impact and migration note are
  stated in `CHANGELOG.md`. The new public surface, none of it
  `#[non_exhaustive]`, is:
  - `Schema` gained `k31: Schema31Field`, a boxed `Schema31` holding the 15
    typed fields — `const_value`, `prefix_items`, `pattern_properties`,
    `dependent_required`, `not`, `if_schema`, `then_schema`, `else_schema`,
    `unevaluated_properties`, `unevaluated_items`, `content_encoding`,
    `content_media_type`, `examples`, `exclusive_minimum`,
    `exclusive_maximum` — plus `bool_schema`. Read the typed keywords through
    `Schema::k31()` (or `Schema31` directly), mutate them through
    `Schema::k31_mut()`/`Schema::k31_or_insert()`, and inspect the wrapper
    with `Schema31Field::{as_ref, as_mut, get_or_insert, is_empty}`.
  - `Endpoint` gained `surface` and `servers`; `ApiDocumentation` gained
    `pointer_targets`, `summary`, `license` and `json_schema_dialect`;
    `Parameter` and `Response` gained `summary`.
  - `EndpointRef` (in `src/report.rs`, re-exported as `diff::EndpointRef` and
    used by `Change.endpoint` and `SchemaUse.endpoint`) gained `surface`.
  - New public types `Schema31`, `Schema31Field`, `License` and
    `OperationSurface` are re-exported from the crate root, and
    `Endpoint::webhook_name` is a new public method.
  Downstream code that builds any of these structs as literals or matches all
  their fields without `..` must be updated; exhaustive matches on
  `OperationSurface` must cover `Path` and `Webhook`. The alternative — a new
  `enum Schema` — would break the same users harder (every `&Schema` field
  access), so the fields are the smaller break, not the absence of one.
- **Typed keywords are parsed as declared shapes, with `examples` deliberately
  lenient.** `const`, `prefixItems`, `patternProperties`, `dependentRequired`,
  `not`, `if`/`then`/`else`, `unevaluatedProperties`/`unevaluatedItems`,
  `contentEncoding`/`contentMediaType`, schema-level `examples` and the numeric
  exclusive bounds are now typed fields rather than extension entries, so they
  are rendered and compared. Their declared Rust shapes are validated on parse
  (`not` must be a schema, `prefixItems` an array of schemas,
  `patternProperties` a map of schemas, `dependentRequired` a map of string
  arrays, `contentEncoding`/`contentMediaType` strings, `unevaluated*` a boolean
  or schema; a malformed shape such as `not: 5` is rejected). Two keywords stay
  permissive: `const` accepts any JSON value, and schema-level `examples` is
  kept as any JSON value so real-world documents that write an object there
  (rather than the array JSVAL §9.5 requires) still parse, render and compare
  as written. Exclusive bounds accept either the 3.1 numeric form or the
  2.0/3.0 boolean form and preserve it as written.

# Specifications

- OpenAPI Specification v3.1.1 — <https://spec.openapis.org/oas/v3.1.1.html>
- OpenAPI Specification v3.0.4 — for the `exclusiveMinimum`, `nullable` and
  Reference Object contrasts.
- Swagger Specification 2.0 — for the same contrasts.
- JSON Schema 2020-12 Core — <https://json-schema.org/draft/2020-12/json-schema-core.html>
- JSON Schema 2020-12 Validation — <https://json-schema.org/draft/2020-12/json-schema-validation.html>
- JSON-Schema-Test-Suite, tag `23.2.0`, `tests/draft2020-12/` — the behavioural
  pins quoted per construct above.

See also [Neutral contract and JSON v2](neutral-contract-v2.md) for the entity,
fact and ID model this support feeds, and `formal/README.md` for the rule tables
these verdicts are modelled and proved in.
