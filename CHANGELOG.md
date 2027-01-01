# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Every release notes its **Change ID impact** (`None` when all existing `ve2_`
and `vc2_` IDs are preserved; otherwise listing any minor/major fact-construction
changes and migration steps, see `docs/neutral-contract-v2.md`).

## [Unreleased]

**Change ID impact:** all `ve2_` IDs are preserved, and so is the ID of every
change that is still reported at the same place with the same values, also where
its severity is new. The `vc1_` and `vc2_` IDs of these changes are gone or
different (#281, #282, #283, #284):

- Changes at or in a member of `anyOf`, `oneOf` or `allOf` that is now compared
  with another member than the one at its position, or with none. The new
  changes name the member by its index in the new spec, or in the old one when
  only that has it.
- Changes of a schema that became one member of a union or was one, and of a
  schema and an `allOf` around it: the added or removed keywords and the whole
  added or removed `anyOf`, `oneOf` or `allOf`.
- Changes whose severity depends on something that is now part of the change:
  `may_overlap` (in a `oneOf` member that may overlap another one, or that member
  itself), `null_on_both_sides` and `accepts_null` (a member of a union that came or
  went and accepts `null`), and `declares_properties`, `feeds_unevaluated` and
  `asserts_nothing` (an `allOf` member that came or went). They have a new ID also at
  the same place.
- Changes at a `$ref` with `nullable: false` beside it, where the reference is a
  schema and names one the document declares: the keyword counts as not written.
  Adding or removing it is no longer a change, and a change to or from
  `nullable: true` there has the value of the referenced schema on the other side.
- An empty `anyOf` or `oneOf` that gained members, or one that lost them all: one
  change of the whole union, where there was one per member.
- Changes of a bound (`minimum`, `maxLength`, `pattern`, ...) that do not move the
  limit in force are gone, as are those of the keywords beside the one that says
  what became of it. A change has a new ID where its severity depends on something
  that is now part of it: `refuses_nothing`, `tightens_bound`, `loosens_bound`,
  `siblings_unclear` (beside a `$ref`), or `may_overlap` in a `oneOf`.
- Changes of a bound beside a `$ref`: the values are those of the stricter of the two
  bounds, and one that is no stricter than the referenced schema's is not reported.
- Changes of a bound of a Swagger 2 parameter outside the body: v2 JSON reports them
  only as `parameter_schema_changed`, and no longer as `surface_changed`. Those
  beside the parameter's `type` have such a record for the first time, in v1 JSON
  too.
- Changed descriptions of such members (`--report-descriptions`): the members are
  paired in the same way.

**Migration:** regenerate accept files and suppression lists for these changes.
`--accept` reports entries that no longer match, and `--strict-accept` fails on
them. An accepted ID that stays may have another severity now.

### Added

- `vimanam diff --format sarif|github|junit` writes the comparison for CI
  systems: SARIF 2.1.0 for code scanning, GitHub Actions annotations, and JUnit
  XML for GitLab and Jenkins. All three work for OpenAPI, Protobuf and GraphQL,
  from files or Git refs, and use the v2 verdicts and `vc2_` IDs. Each change ID
  is reported once, however many operations it affects. Accepted changes are
  suppressed SARIF results, skipped test cases and notices. Exit codes and
  Markdown output are unchanged. The findings name the spec file and
  the place in it, not a source line. See the CI guide. (#210)
- Container image `ghcr.io/noemaforge/vimanam` for `linux/amd64` and
  `linux/arm64`, starting with this release. It holds the released binary, Git
  and CA certificates, and runs as a non-root user. It is signed with cosign and
  has an SBOM and SLSA provenance. The docs have GitLab, Jenkins and Buildkite
  examples and explain verification and mirroring. (#206)
- A benchmark page on the precision and recall of breaking verdicts, measured on
  33 real version pairs with labelled changes, with a recommendation on
  `--fail-on-breaking` for each format. A CI gate fails on any verdict that
  differs from the committed ones. AI agents made the labels, and tool verdicts
  for 17 of the pairs were already public then. (#171)

### Changed

- Protobuf `--breaking wire --fail-on-breaking` now exits 3 when a service
  or RPC disappears or changes name, or when a package that declared a service
  changes name or disappears. Deprecated RPC removals stay breaking after the
  notice period. Packages without services still break source only. Existing
  entity and change IDs are unchanged by this rule (#285).

- Library API break, for code that builds these values itself: `Endpoint` has a
  new public field `security`, and `ApiDocumentation` has `security` and
  `security_definitions`, of the new types `SecurityRequirement` and
  `SecurityDefinition` (with `SchemeReference`, `UnresolvedReference` and
  `UnresolvedReason`). Both `security` fields are an
  `Option<Arc<[SecurityRequirement]>>`, which operations with the same list
  share. `SpecDiff` has a new field `unresolved_security_schemes`,
  and both `ChangeKind` enums have a new variant, `SecurityChanged`. (#280)
- Library API break: `diff::ValueChange` has a new public field `evidence`, of the
  new type `diff::Evidence`. `ValueChange::new` builds one without evidence.
  (#283)
- Library API break: `contract::Change::details` is a `contract::Details`, which
  reads like the `serde_json::Value` that it was and shares it when it is cloned.
  Building one needs `.into()`. `diff::json::JsonDetails` holds its map in an
  `Arc`. The JSON is the same. (#280)

### Security

- `diff --from-ref` and `history` no longer run a command that the repository's
  own `.git/config` names in `core.fsmonitor`, or in `gpg.program` with
  `log.showSignature`. A clone does not copy such settings, and Git refuses a
  repository that another user owns, so this matters for one from an unpacked
  archive, or where that check is off. A partial clone still fetches missing
  objects as its config says; set `GIT_NO_LAZY_FETCH=1` (Git 2.45 or later) to
  prevent that. (#206)

### Fixed

- `vimanam diff` and `history` no longer call an OpenAPI schema change breaking when
  it only widens a request or narrows a response by one of these. Some builds
  that failed under `--fail-on-breaking` now pass. The rules hold in every
  format, `--contract 1` included, and through `$ref`.
  - A changed `type` is compared as a set of types, with `integer` as part of
    `number`. `integer` to `number` in a request and `number` to `integer` in a
    response are Non-breaking. The opposite directions and unrelated types stay
    Breaking, and so does a whole `type` keyword that is added or removed.
    `format` is still reported on its own. (#282)
  - The members of `anyOf`, `oneOf` and `allOf` are paired before they are
    compared: equal ones, then the same `$ref`, then the same constant property
    or title, then by position. Reordering them reports nothing. A member without
    a partner is one change. In `anyOf` and `oneOf`, an added one is Non-breaking in
    a request and needs review in a response, and a removed one is Breaking in a
    request and Non-breaking in a response. In `allOf`, an added one is Breaking in a
    request and Non-breaking in a response, and a removed one the reverse. An
    `allOf` member that declares properties needs review where that rule and the
    one for single properties disagree, and so does one whose properties or items
    an `unevaluatedProperties` or `unevaluatedItems` may read. One that accepts
    everything, itself or through a `$ref`, is Non-breaking either way. (#283)
  - A schema that became one member of a union, or was one, is compared with that
    member, and the other members were added or removed. So `T` to `anyOf: [T,
    {"type": "null"}]`, which FastAPI writes for every optional field, is
    Non-breaking in a request, and a union with one member is that member. `null`
    that is newly returned, or no longer accepted, stays Breaking. A member lets
    `null` in however it says so: through a `$ref`, `const`, `enum`, a union of its
    own, or by not restricting types at all. (#281)
  - `oneOf` refuses a value that matches two members. What is Non-breaking in only
    one direction needs review in a member that may overlap another one. **Such
    changes were Non-breaking until now**, for example an added `enum` value in a
    request.
- `vimanam diff` and `history` rate a changed bound by what happens to the accepted
  values: `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, the minimum and
  maximum of lengths, items and properties, `uniqueItems`, `multipleOf` and `pattern`.
  Every such change used to need review. In a request a stricter or added bound is
  Breaking, so **`--fail-on-breaking` can fail where 2.9.0 passed**, and a looser or
  removed one is Non-breaking. In a response a stricter one is Non-breaking, and a
  looser one still needs review, as does a `pattern` that became another one. The
  rules hold in every format, `--contract 1` included, and through `$ref`. List an
  intended change in the accept file. (#284)
  - The limit in force is compared. `minimum: 5` with `exclusiveMinimum: true` and
    `exclusiveMinimum: 5` are the same, and so are `minimum: 1` and
    `exclusiveMinimum: 0` for integers. A limit that refuses nothing, such as
    `minLength: 0`, or `maximum: 2147483647` where both versions have
    `format: int32`, is as good as none. Such edits are no longer reported.
  - A new bound needs review when it is about a type that the schema does not accept,
    when every value of the old `enum` or `const` passes it, or when the old
    `format: int32` or `int64` refused as much already.
  - Beside a `$ref`, the stricter of the bound written there and the one of the
    referenced schema is compared. A bound that became stricter in the referenced
    schema was hidden when the same keyword stood beside the `$ref`: v1 JSON and
    Markdown did not report it for that use.
  - Where a `type`, `format`, `enum`, `const` or `nullable` beside a `$ref` replaces a
    different one of the referenced schema, a changed bound that is not Breaking still
    needs review, since what is in force is not certain. `{"$ref": A, "nullable": true}`
    in OpenAPI 3.0 does not count as that, unless `A` says `nullable: false`.
  - Bounds beside the `type` of a Swagger 2 parameter outside the body are compared
    in every format. Markdown and v1 JSON left them out, and v2 JSON reported eight of the
    keywords, always for review.
- Numbers in JSON specs are compared with all their digits. Two that the same
  floating-point number stands for, such as `18446744073709551620` and
  `18446744073709551617`, or `1.0000000000000001` and `1`, counted as equal, and a
  change from one to the other was not reported. (#284)
- `nullable: true` with a one-member `allOf`, rewritten as `anyOf` or `oneOf` with a
  `null` member, is no change when the other member is known not to accept `null`,
  and for `anyOf` in any case. The rewrite used to need review. (#281)
- `{"$ref": ..., "nullable": false}` is compared as the same reference without
  `nullable: false`, which forbids nothing beside a `$ref` in OpenAPI 3.0 or 3.1. It
  hid `null` that the referenced schema accepts: when that schema changed, and when
  an inline schema became such a reference or was one. A response that can newly be
  `null` is Breaking, so **`--fail-on-breaking` can fail where 2.9.0 passed**. In
  data (an `enum` member, a `const`, `default` or `examples`, or a keyword Vimanam
  does not know), and beside a `$ref` to nothing the document declares, the keyword
  is still compared and reported like any other. (#283)
- A `type` beside a `$ref` decides `null` as well. `{"$ref": A}` that gains
  `type: string`, where `A` is a nullable string, and an inline nullable string that
  becomes that reference, refuse `null` now: Breaking for a request, where nothing was
  reported, so **`--fail-on-breaking` can fail where 2.9.0 passed**. The opposite edits
  are Breaking for a response. In the Markdown of an OpenAPI 3.1 document such a
  reference is no longer shown as nullable. (#284)
- A `$ref` with anything beside it, a `description` or another keyword, to a
  `definitions` entry that is no schema, such as `"s"`, is Breaking when an inline
  schema replaces it, as a bare one is. 2.9.0 gave only the warning when the
  inline schema said no more than what stood beside the reference, as when
  `{"$ref": "#/definitions/B", "type": "string"}` becomes `{"type": "string"}`,
  so **`--fail-on-breaking` can fail where 2.9.0 passed**. (#283)
- `vimanam diff --format json` (contract v2) now lists GraphQL duplicate members
  in `warnings`, as `duplicate_graphql_member` with `spec` `old` or `new`. They
  were printed to stderr only, although the contract documents the code. Output
  for schemas without duplicate members is unchanged, and so are stderr, change
  IDs and exit codes. (#210)
- `vimanam diff` and `history` report changes to what an OpenAPI or Swagger 2
  operation requires of its caller. Until now a spec could start to require
  authentication and the report said nothing. A caller that no longer gets in is
  Breaking: authentication newly required, an alternative removed, a scheme or
  scope added, an API key that moves from a header to the query. Requiring less
  is Non-breaking, and a changed token or OpenID URL needs review. Two schemes with
  one definition, such as a user's and an administrator's bearer token, are two
  credentials. Reordering a requirement is not a change, and neither is renaming
  a scheme when nothing else explains the new name and its definition stays the
  same in every field. If only a field such as `description` or
  `x-amazon-apigateway-authtype` differs, or a requirement already used the new
  name, the rename needs review. A scheme behind a `$ref` that cannot be
  followed, such as one to another file, is a warning in the report, on stderr
  and in v2 JSON (`unresolved_security_scheme`). **`--fail-on-breaking` can
  therefore fail where 2.9.0 passed.** The change is one new `security_changed`
  record per operation in every format, v1 JSON included. No existing ID
  changes, and specs without such a change give the same output. (#280)
- An OpenAPI 3 document with a `$ref` or an incomplete definition in
  `components.securitySchemes` is read, where it used to be rejected as a whole.
  (#280)
- `--include-auth` shows the `components.securitySchemes` entry of an OpenAPI 3
  document that declares a name there and in a leftover `securityDefinitions`.
  It showed the Swagger 2 entry. (#280)
- A line break written as `\r` in a parameter, header or scheme name no longer
  splits a row of the Markdown diff, and a backtick in a name no longer ends its
  code span. (#280)

## [2.9.0] - 2026-12-22

**Change ID impact:** existing `ve2_` and `vc2_` IDs are preserved, except in
these cases, all described under Fixed:

- A position outside the schema grammar (`if`, `$defs`, `const`, ...) that is now
  too large to expand: its changes are replaced by one change at it, with an ID
  of its own. That can also happen where 2.8.0 found no difference, since only
  an exact match behind it rules a change out.
- An `enum` or `required` member written differently on the two sides that is that
  large, or that expands to the same text without being the same: it is removed and
  added, where 2.8.0 reported that only its spelling changed.
- A `$ref` that only one side writes, or two with overriding siblings nested in
  others, when what the schema expanded before them used up the limit they share
  or more than 64 are nested: they are compared as written.
- A change in a recursive schema that used to be hidden. It now appears, and
  changes beside it may name a deeper place. Where a sibling overrides part of
  such a schema, giving the recursive `$ref` another name is a change too.
- A recursive schema that expands to the same text on both sides, but by another
  route, or a chain of more than 64 references with any edit in it: one change,
  even if the two are equal after all.
- A deprecation of a second parameter that used to be left out, and one in a
  recursive schema that was left out or wrong.
- A `$ref` with a description to a component that is `true`, written directly at
  such a position.

**Migration:** the first five cases can be breaking where 2.8.0 asked for a
review or reported nothing, so `--fail-on-breaking` can fail on specs that passed
before. Regenerate accept files and suppression lists keyed on findings at or
beneath such positions, and give an accepted one an `expires` date: its ID does
not change with what is behind it.

### Changed

- Runs with `--exclude-extension` are faster and use less memory, with the same
  output. In 2.8.0, leaving out the types that only excluded operations use
  made such runs slower than in 2.7.1. A filtered `diff` of a large spec now
  retires 31% fewer CPU instructions than in 2.8.0 and peaks at 161 MiB instead
  of 240 MiB; conversion retires 38% fewer, `surface` 17% and `history` 9%.
  Filtered `diff` and `history` still retire about 10% more than in 2.7.1. All
  four now find a document's references in one pass, without building its JSON a
  second time. `surface` and plain `diff` also filter it without copying it
  first, as conversion already did.
- `history` no longer keeps a second copy of every OpenAPI version it reads, with
  or without a filter.
- The macOS release binaries are built on a self-hosted Apple silicon runner, the
  Intel ones by cross-compiling. The oldest macOS they run on is unchanged.

### Fixed

- `diff` no longer runs out of memory on schemas that reference each other in
  many ways. A `$ref` under `if`, `$defs`, `const`, an `enum` member or another
  position that the rule tables do not read is expanded in place, and about a
  dozen schemas in such a tangle have more expansions than fit in memory. A
  position that needs more than 16,384 JSON values on one side, or that comes
  after a schema or the whole diff has used up its limit, is now reported as one
  change that fails closed (`not compared`), so `--fail-on-breaking` trips. An
  `enum` or `required` member that only one side writes is reported as added or
  removed instead. Where nothing a position reaches has changed, nothing is
  reported, as before. The algorithm is modelled in Lean, with proofs that a
  position is compared exactly, skipped only when both sides expand to the same,
  or reported, and that what is inlined is bounded (`formal/README.md`).
- `diff` no longer crashes on two references whose overriding siblings lead back
  to each other, which made it recurse without end.
- `diff` no longer misses these changes under `if`, `$defs` or a similar position:
  - in a recursive schema, one in a keyword that a sibling of the outermost
    `$ref` overrides. It is not overridden further down, and is now compared
    there;
  - one behind another `$ref` in a sibling of the reference where the recursion
    ends;
  - one that expanding cannot show, because both sides end at the same `$ref` but
    not at the same point of the recursion, or because it is behind more than 64
    references in a row. Such a position is reported as `not compared`, also when
    nothing behind it changed after all.
- `diff --format json` names every parameter that a schema deprecation under `if`,
  `$defs` or a similar position reaches. When two parameters in the same location
  (two query parameters, say) had one at the same place, only the first was named.
- `diff --format json` no longer misses a schema deprecation under such a position
  in a recursive schema when a sibling of the outermost `$ref` sets `deprecated`
  itself, and no longer reports one, or names a wrong value, only because the
  recursion ends earlier on one side. One can still go unreported when the schema
  also changes which component it refers to (`docs/neutral-contract-v2.md`).
- A `$ref` with a description to a component that is `true`, written directly
  under `if`, in `$defs` or at a similar position, is compared as `true` and no
  longer as an empty schema.

## [2.8.0] - 2026-12-22

**Change ID impact:** existing `ve2_` and `vc2_` IDs are preserved. With
`--exclude-extension`, facts about types and tags that only excluded operations
use are no longer reported (#270). When an operation becomes excluded, or stops
being excluded, between the two specs, the types and tags only it uses are now
reported as removed or added along with it, under IDs that did not appear
before. `--include-extensions` adds `extension_changed` facts with IDs of their
own (#272). Three kinds of spec now yield complete operations (see Fixed), so
entities and facts that were missing appear: a shared parameter, request body,
response or path item that is itself a `$ref`, one whose name is percent-encoded
in the `$ref`, and a path item with fields beside its `$ref`. A parameter once
recorded without a name gets its own IDs.

### Added

- Conversion accepts `--exclude-extension KEY=VALUE` (OpenAPI only), as `diff`,
  `history` and `surface` do (#240). It applies to every output mode, including
  `--stats`, `--costs`, `--split` and Skill trees, and generated retrieval
  commands that render operations repeat it. A filter that matches no operation
  is reported on stderr.
- `--include-operation "METHOD PATH"` and `--include-operation-id ID` keep an
  operation that `--method-filter` would leave out (#240), for example every
  `GET` plus one `POST`. The other filters still apply to it.
- `diff --format json` and `history` with `--include-extensions KEY` report an
  `extension_changed` review fact, with before and after values, when a named
  extension's value changed on an existing operation (#272). Before, without
  `--exclude-extension`, an endpoint going from internal to public was reported
  only if something else on it changed too. It never fails `--fail-on-breaking`.
- Library: `diff::exclude_extensions_pair` filters two documents together, and
  the `#[non_exhaustive]` `contract::ChangeKind` has a new variant,
  `ExtensionChanged`, which `contract::openapi::diff_with_extensions` and
  `contract::json::openapi_with_extensions` now emit for the named keys.

### Library API breaks

- `DocConfig` gained `method_exceptions: Option<OperationSelector>` and
  `applied_extension_exclusions: Vec<String>` (new fields on a
  non-`#[non_exhaustive]` struct). Set them to `None` and `Vec::new()` in struct
  literals to keep the previous behaviour.
- `ApiDocumentation` gained `source: SourceText`, the text it was parsed from,
  which `diff::exclude_extensions` searches for references. Set it to
  `SourceText::default()` in struct literals.
- `Cli` gained `include_operations`, `include_operation_ids` and
  `exclude_extensions` (listed even though `cli` is `#[doc(hidden)]`).

### Changed

- `--exclude-extension` also drops a tag declared at the top level when only
  excluded operations use it. Declared tags no operation uses stay. An untagged
  operation does not keep the tag: it moves to the first one that is left.

### Fixed

- `--exclude-extension` in `diff`, `history` and `surface` also takes out the
  component types that only excluded operations use (#270). An internal endpoint
  used to announce itself through a `type_added` fact for its schemas. A type
  that a remaining operation uses, or that no operation uses, is still compared.
  A hierarchy with a `discriminator` stays whole when a remaining operation uses
  any part of it.
- `history --refs tags` resolves all tags with two `git` calls instead of
  starting a process for each tag in the repository (#271).
- A parameter, request body, response or path item under `components` that is
  itself a `$ref` to another one is followed to the end. Only the first
  reference was, so the operation lost its request body, showed a parameter
  without a name or a response without a type, and a path item was left out.
- Operations, parameters and servers written beside the `$ref` of a path item
  are kept, as OpenAPI allows. They were ignored, so `diff` could not report
  their removal. When both sides declare the same field, the one nearest the
  path wins.
- A `$ref` to a parameter, request body, response or path item whose name is
  percent-encoded (`#/parameters/filter%5Bname%5D`) resolves. The parameter,
  body, response or path was left out or empty.

## [2.7.1] - 2026-12-17

**Change ID impact:** existing `ve2_` IDs are preserved. The facts the first two
fixes below remove or replace no longer exist under their old `vc1_`/`vc2_`
IDs; every other fact keeps its ID. This is a patch release that moves IDs:
the facts were themselves the defect, introduced in 2.7.0. The release policy
in `docs/neutral-contract-v2.md` now says when a patch release may do that.
Regenerate suppression lists and accept files keyed on findings at `/enum`,
`/const` or `/nullable`.

### Fixed

- `diff` no longer reports a change, in either direction, when a schema swaps
  `enum: [v]` for `const: v` or writes a `const` beside an `enum` that already
  admits only that value (#261). 2.7.0 rated the request side of these
  Breaking. When the two sides use different keywords, or a side writes both,
  the admitted value sets are compared as an `enum` and a real difference is
  reported per member at `/enum/<member>`; a pair that uses the same single
  keyword on both sides keeps that keyword's own facts.
- `diff` no longer reports a `nullable` change when `nullable: true` moves into
  a `{"type": "null"}` branch of `anyOf`, the OpenAPI 3.0 → 3.1 rewrite of a
  nullable `allOf` wrapper (#266). The request side was rated Breaking. The
  composition rewrite is still reported for review. The rule applies only when
  no keyword beside the `anyOf` could still reject `null`; with one, the
  `nullable` change is reported as before. Moved into a `oneOf` branch that
  only one side writes, the `nullable` change is not rated (whether `null` is
  admitted depends on the other branches) and the `oneOf` rewrite is the
  finding to review. At the root of a component, a use that reaches it through
  a `$ref` with a sibling keyword that decides or can reject `null` sees the
  `nullable` keyword compared as before; likewise a sibling `enum` or `const`
  turns the `enum`/`const` rule above off for that use.
- `--split` and `--output-mode skill` no longer refuse an output directory below a
  symlinked directory, such as `/tmp` or `/var` on macOS (#264). A symlinked
  output directory, a symlink inside the tree Vimanam manages, and any
  symlinked ancestor of a path that contains `..` are still refused.

### Added

- Formal models `EnumConst.lean` and `NullBranch.lean` prove the two rules
  above against the meaning of the keywords, and 3,744 vectors generated from
  them are replayed through the Rust in `cargo test`.

## [2.7.0] - 2026-12-16

**Change ID impact:** Existing `ve2_` entity IDs are preserved, and existing
facts outside the intentional fact-construction changes below keep their IDs
(**Change ID impact: None** for them). Opt-in `--report-descriptions` adds new
`description_changed` and `enum_value_description_changed` review facts whose
`vc2_` IDs hash their before/after text in `details` (changing wording changes
that new fact's ID); default output without the flag and all existing
`ve2_`/`vc1_`/`vc2_` IDs are unchanged, and v1 output stays frozen. The
following fact-construction changes
move `vc2_` IDs (and the corresponding `vc1_` IDs where a v1 record is replaced
or removed) for the affected facts; suppression lists keyed on the old IDs need
the new ones:
- `prefixItems` element facts take the element keyword's kind (for example
  `argument_type_changed` inline, or `field_type_changed`/`type_kind_changed`
  for component and type facts, instead of `constraint_changed`), so their
  `vc2_` IDs change;
- a `$ref` under `prefixItems` is now a component edge: a change in its target
  is one component-pair fact (v2 `component_schema_changed` at `/type` with
  subject `/types/NAME`; v1 one record carrying `component` and a
  component-relative pointer) instead of an inline use-site fact at
  `/prefixItems/0/...` (old v2 `request_schema_changed`, Review; old v1
  `request_schema_changed` at `/prefixItems/0/type`, Review), changing kind,
  subject, pointer, details and severity;
- assertion-class facts: a pair whose written form is a `not` that appeared or
  vanished is reported once at the schema position that holds it (was beneath
  it), so that fact's `kind`, `details` and `vc2_` ID change;
- `additionalProperties` two-sided object pairs take the keyword rows instead of
  one fact at `/additionalProperties`:
  - `true` → `{"type":"string"}` moved from one Review `constraint_changed`
    fact at `/additionalProperties` to a Breaking `field_type_changed` fact at
    `/additionalProperties/type` (v1 record pointer
    `/additionalProperties/type`);
  - `true` → `{"default":5}` moved to `/additionalProperties/default`
    (`default_changed`); `true` → `{"format":"date"}` moved to
    `/additionalProperties/format` (`constraint_changed`);
  - `true` ↔ `{}` removes the former Review fact at `/additionalProperties` (no
    fact is emitted);
  - the matching independent type `surface_changed` facts move with these
    changes; their `details` record the boolean the document wrote
    (`true`/`false`), while the comparison uses the canonical assertion form so
    a `true` ↔ `{}` respelling produces no fact.
  `{}` written or dropped at `additionalProperties` is now Non-breaking (was
  Review; its fact ID is unchanged); writing or dropping `true` was already
  Non-breaking.

Separately, `same_edit_as` (#241) is a new optional top-level context field on
`contract::Change`, excluded from the `vc2_` hash; adding it moves no existing
`vc2_` or `vc1_` ID (**Change ID impact: None** for that change).

The standalone `vimanam surface` command reuses existing `ve2_` entity IDs and
changes no `vc2_` IDs (**Change ID impact: None** for that change).

This retrieval-hint change does not touch the neutral contract (**Change ID impact: none for this change**).

Accept files (#209) add `accepted`/`accept_reason` context fields to v1 and v2
change records and `accepted` counts to summaries, all excluded from `vc1_`
and `vc2_` hashes and omitted when absent; default output bytes and all pinned
IDs are unchanged (**Change ID impact: None** for that change).

### Added

- **Opt-in description change facts** (`diff --report-descriptions`, #247):
  OpenAPI, Protobuf and GraphQL descriptions/comments are reported as review
  `description_changed` and `enum_value_description_changed` facts with
  `before`/`after` text, without affecting exit codes or default output bytes.
  OpenAPI splits protoc-gen-openapiv2 ` - VALUE: text` enum descriptions per
  surviving enum value (with strict fallback to a whole-description fact), walks
  non-surface JSON Schema keywords under the owning subject, and reports
  operation-local fields/values and multi-media `requestBody` descriptions with
  exact native locations. Protobuf compares comments on surviving entities only
  when their defining file has `source_code_info` locations on both sides (so
  `.pb` without source info and mixed descriptor sets skip those entities) and
  filters bundled files; GraphQL covers types, fields, arguments, root
  operations and enum values with root-type deduplication. `--report-descriptions`
  requires `--contract 2` (rejected before input/output for JSON and Markdown);
  `--omit-surfaces`, `--accept`, `--report`, `--include-extensions`,
  `--deprecation-notice-days`, and Git-ref inputs work unchanged. OpenAPI
  Markdown lists the facts under an adjusted independent-facts heading only when
  the flag is on. No Library API breaks: additions are
  `contract::DiffOptions`, `contract::ChangeKind::{DescriptionChanged,
  EnumValueDescriptionChanged}`, `openapi::diff_with_options`,
  `json::openapi_with_options`, `protobuf::diff_with_options`, and
  `graphql::diff_with_options`; existing APIs default the option off and are
  unchanged.
- **Standalone Contract v2 JSON surface** `vimanam surface <FILE>` (#238): a
  deterministic single-spec envelope (`schema_version`, `generator`,
  `file_sha256`, `contract`, optional `warnings`) for OpenAPI 2.0/3.x JSON/YAML,
  Protobuf `.proto`/descriptor sets (pure Rust, `-I` honored), GraphQL SDL
  files/directories and introspection JSON. `contract` matches `.new.contract`
  of `vimanam diff FILE FILE --format json` for the same input and flags;
  supports `-o`, `--include-extensions` and `--exclude-extension` (OpenAPI
  only); rejects Markdown-only conversion flags passed on `surface` with status
  1 before creating output (flags placed before the `surface` subcommand remain
  clap usage errors, exit 2); rejects `--contract 1` with status 1; accepts `--no-report` as a
  no-op; warnings cover OpenAPI `unparsed_definition` and GraphQL
  `duplicate_graphql_member` with `spec: "input"` and are also printed to
  stderr.
- **Library addition**: `contract::json::JsonSurface` and `JsonSurface::new`
  (ungated; existing `adapt`/`diff` APIs unchanged and no library API breaks
  from these additions).
- **Redistributable retrieval hints** (#239): `--no-retrieval-hints` omits
  `vimanam ...` source-retrieval commands from depth-truncation rows, schema
  read blocks, and `--split` / `--output-mode skill` notices while keeping
  schema tables, links, structural truncation notices, hub navigation, and the
  output manifest; `--source-label <LABEL>` substitutes a fixed shell-escaped
  label for the input path in every generated retrieval command so committed
  output is identical across checkout directories. Under `--source-label`,
  absolute `-I`/`--proto-path` values are rejected (exit 1 before output) with a
  path-free message; relative `-I` stays as typed. The flags conflict, GraphQL
  duplicate-member warning and parse/read error labels follow the
  label/no-hints display rules, and Skill hub read estimates reflect the
  finalized bytes after suppression.
- **Accept known breaking changes** (`diff --accept FILE`, `--strict-accept`,
  #209): exact-ID matching from a TOML accept file (repeatable; default
  `.vimanam/accept.toml` from the process cwd only when no `--accept` is given)
  across OpenAPI (v1 and v2, Markdown and JSON), Protobuf, and GraphQL. `vc1_`
  entries apply only to OpenAPI `--format json --contract 1`; `vc2_` entries
  apply to all other outputs, and the other namespace is silently ignored.
  Optional `path`/`coordinate` narrow only; `expires` is an inclusive UTC date;
  expired, stale, and scope-mismatched entries warn and do not apply; strict
  mode exits 1 after writing/flushing the full report. Accepted changes stay
  visible in JSON (`accepted`, `accept_reason`, `summary.accepted`) and
  Markdown (`(accepted)` markers and `## Accepted changes (N)`), are excluded
  from `--fail-on-breaking`, and do not change IDs. Default OpenAPI Markdown
  keeps its legacy gate; a skipped deprecation-pointer row with no corresponding
  v2 fact does not gate. The optional `toml`
  dependency is enabled only by the `cli` feature; `--evaluation-date` is now
  allowed standalone for accept expiry without enabling removal policy.

### Library API breaks

This release breaks the Rust library API in a minor version; the CLI and
existing `ve2_` IDs are unaffected (see the Change ID impact above for the
intentional fact-construction ID moves). Code that builds these types as struct
literals or matches all their fields without `..` must be updated; code that
only reads fields or matches with `..` is unaffected. The
`contract::json::JsonSurface` addition and its constructor are additive and
introduce no library API break. The opt-in description additions —
`contract::DiffOptions`, the new `#[non_exhaustive]` `contract::ChangeKind`
variants `DescriptionChanged`/`EnumValueDescriptionChanged`,
`openapi::diff_with_options`, `json::openapi_with_options`,
`protobuf::diff_with_options`, and `graphql::diff_with_options` — are also
additive: existing APIs keep their signatures and default the option off, so
there are no Library API breaks for #247.

- `Schema` gained `k31: Schema31Field`, a boxed `Schema31` holding the 15
  typed fields — `const_value`, `prefix_items`, `pattern_properties`,
  `dependent_required`, `not`, `if_schema`, `then_schema`, `else_schema`,
  `unevaluated_properties`, `unevaluated_items`, `content_encoding`,
  `content_media_type`, `examples`, `exclusive_minimum`, `exclusive_maximum`
  — plus `bool_schema`. Read the typed keywords through `Schema::k31()` (or
  `Schema31` directly), mutate them through `Schema::k31_mut()` or
  `Schema::k31_or_insert()`, and inspect the wrapper with
  `Schema31Field::{as_ref, as_mut, get_or_insert, is_empty}`. The struct is
  not `#[non_exhaustive]`; update literals and exhaustive patterns (or use
  `..Schema::default()`).
- `Endpoint` gained `surface` and `servers`; `ApiDocumentation` gained
  `pointer_targets`, `summary`, `license` and `json_schema_dialect`;
  `Parameter` and `Response` gained `summary`. Update literals and exhaustive
  patterns for those types.
- `EndpointRef` (re-exported as `diff::EndpointRef` and used by
  `Change.endpoint` and `SchemaUse.endpoint`) gained `surface`; update its
  literals and patterns.
- New public types `Schema31`, `Schema31Field`, `License` (`name`,
  `identifier`, `url`) and `OperationSurface` (`Path`, `Webhook`) are
  re-exported from the crate root, and `Endpoint::webhook_name` is a new
  public method. Exhaustive matches on `OperationSurface` must cover both
  variants.
- `contract::Change` gained `same_edit_as: Vec<String>`, empty and omitted from
  JSON for every fact without a link (the OpenAPI independent named-type facts
  linked to component facts). Code that builds `Change` struct literals or
  matches all its fields without `..` must set or include it. Like `uses`, it
  is excluded from `change_id` and does not alter any existing `vc2_` ID.
- `DocConfig` gained `retrieval_hints: bool` and `source_is_proto: Option<bool>`
  (new fields on a non-`#[non_exhaustive]` struct; `source_path` now holds the
  `--source-label` value when given; `source_is_proto: None` preserves legacy
  extension-based `-I` detection, while `Some(bool)` overrides it). Split trees
  now honor `DocConfig::source_path` for their source token (previously
  ignored) while `source_is_proto: None` keeps the old input-path extension
  test for `-I`. `Cli` also gained public fields `no_retrieval_hints` and
  `source_label` (listed even though `cli` is `#[doc(hidden)]`) — #239.
- `contract::Change` gained `accepted: bool` and
  `accept_reason: Option<String>` (both context, excluded from `change_id`,
  omitted from JSON when false/absent). Update literals and exhaustive matches
  — #209.
- `contract::json::Summary` gained `accepted: AcceptedSummary` (new public type
  `diff::json::AcceptedSummary` with `breaking`, `non_breaking`, `review` and
  `is_zero`; `Summary::has_breaking` is additive and now gates on
  `breaking > accepted.breaking`; `JsonDiff::has_breaking` and
  `JsonDiffWithoutSurfaces::has_breaking` follow it). Update `Summary` literals
  — #209.
- `diff::json::JsonChange` gained `accepted` and `accept_reason`;
  `diff::json::JsonSummary` gained `accepted`; `JsonDiff::has_breaking` is a new
  additive method. Update literals and exhaustive matches — #209.

### Changed

- **Description changes are opt-in** (#247): descriptions and comments remain
  excluded from default `ve2_`/`vc2_` IDs and diff facts (operation `summary`,
  `title`, `example`, `x-*` stay ignored even with the flag), while
  `--report-descriptions` adds review `description_changed` /
  `enum_value_description_changed` facts. OpenAPI Markdown keeps its existing
  independent-facts heading and prose unless description facts are present, and
  v1 JSON/Markdown with `--contract 1` are unchanged without the flag.
- **Linked OpenAPI type facts** (#241): an independent named-type
  `surface_changed` fact for the same own-schema edit carries `same_edit_as`
  with the sorted, deduplicated IDs of the normal `component_schema_changed`
  fact(s) for that edit (same component, same schema-relative pointer,
  compatible before/after). Retarget (`old_component`), pointer-target per-use,
  fail-closed, deprecation, structural, 3.1 boolean-child-keyword
  pointer-mismatch and `$ref` pointer own-edit facts are never linked. Summary
  totals remain per-fact and unchanged; no existing `vc2_`/`ve2_` ID moves.
- **YAML booleans**: a quoted `"true"`/`"false"` is a string under YAML 1.2
  and is now rejected in typed boolean fields (`deprecated`, `nullable`, …)
  instead of being coerced (serde-saphyr 3.0).
- **OpenAPI 3.1 and JSON Schema 2020-12** (#167): parses, renders and compares
  `webhooks`, boolean schemas, local JSON Pointer targets (`$defs`), `const`,
  `prefixItems`, `patternProperties`, `dependentRequired`, `not`,
  `if`/`then`/`else`, `unevaluatedProperties`/`unevaluatedItems`, content
  annotations, numeric `exclusiveMinimum`/`exclusiveMaximum` and schema-level
  `examples` (lenient: any JSON shape is accepted and preserved, except a literal `null` which reads as absent; arrays compared at `/examples/N` and other shapes beneath `/examples`). Also parses and
  renders the 3.1 metadata additions — `info.summary`,
  `info.license.identifier`, `jsonSchemaDialect`, `PathItem.servers` and
  `mutualTLS` security schemes (rendered as `description (mutualTLS)` with
  `--include-auth`) — and honours Reference Object `summary`/`description`
  overrides. These metadata constructs are rendered in Markdown only; they are
  not neutral-contract entities or attributes and produce no diff facts.

- **Parse and render performance:** the spec is serialized to JSON only when a
  reference outside schemas or a local pointer target needs it, extraction
  moves path items, schemas and examples instead of cloning them, a `$ref`
  with sibling keywords is merged without a JSON round trip, schema tables are
  written in one buffer, stdout is buffered, GraphQL introspection JSON is
  parsed once, and each side of a Protobuf diff is adapted once. Output is
  byte-identical; large OpenAPI and GraphQL conversions are faster than 2.6.0
  (see `scripts/README.md`, "v2.7.0 benchmarks").
- **Binary exit:** `vimanam` no longer frees the parsed document before
  exiting (`cli::run_final`); the library entry point `cli::run` is unchanged.

### Fixed

- **v1 verdict defect fix:** a number respelling (`1` vs `1.0`) is no longer
  reported as remove+add in either contract; `enum: [1, 2]` → `[1.0, 2]` and
  `default: 1` → `1.0` report nothing.
- **Assertion-class facts:** a schema pair that becomes or leaves *never* is
  reported once at the schema position that holds it, with the request/response
  class row, instead of depending on how the assertion was spelled.
- **`additionalProperties` object spellings:** `{}` written or dropped is
  Non-breaking instead of Review, `true` → `{"type":"string"}` takes the
  Breaking `type` row, and `true` ↔ `{}` emits no fact (see the Change ID
  impact above for the ID moves).

- **Conversion slowdown since 2.6.0:** a linked `$ref` row rebuilt the whole
  referenced schema to read its description, once per table row. It now reads
  the description directly; output is unchanged.
- **Protobuf diff on large schemas:** the RPC pagination check scanned every
  entity, hashing an ID per field, for every RPC. It now uses an index built
  once per side (seconds to a fraction of a second on a schema with about a
  thousand RPCs).
- **Protobuf v2 JSON surface is reproducible:** an option value holding a
  protobuf `map` (for example an OpenAPI `extensions` option) serialized its
  keys in a different order on every run. Map keys are now sorted. No fact or
  ID changes; only the key order of such option values in the surface.

## [2.6.0] - 2026-12-12

**Change ID impact:** Existing fact IDs are preserved. Corrected comparisons can remove false-positive facts or reveal facts that were previously missing.

### Added

- **Opt-in deprecation removal policy** (#211). `vimanam diff --deprecation-notice-days DAYS`
  uses explicit old-snapshot and evaluation dates to rate supported, previously
  deprecated removals Needs review after the notice period. OpenAPI, GraphQL and
  Protobuf use their native deprecation markers. Protobuf wire hazards retain
  their breaking verdicts. Default verdicts and change IDs are unchanged.
  [Removal policy](docs/deprecation-removal-policy.md)

### Changed

- **OpenAPI Markdown diff** (#203) now includes a separately labeled v2 summary and independent named-type and pagination findings. Default Markdown and v1 JSON gates continue to use legacy verdicts; opt-in deprecation policy uses v2 verdicts for Markdown.
- **OpenAPI named-type verdicts** (#204) inherit the strictest matching directional use verdict. Unmatched independent type edits remain Needs review. Verdicts do not affect change IDs.
- **OpenAPI diff performance** (#236, #237) computes Markdown and `--omit-surfaces` v2 findings without constructing full contract surfaces, restricts pagination `$ref` resolution to shallow schema metadata, skips serializing unchanged schemas, and buffers Markdown `stdout` writes.

### Fixed

- **OpenAPI Paths Objects** (#232) accept and ignore `x-*` vendor extensions instead of treating them as paths.
- **Protobuf syntax** (#222) compares an omitted syntax declaration as proto2, avoiding false syntax changes while retaining original values in the surface.

## [2.5.0] - 2026-12-07

**Change ID impact:** None — existing `ve2_` entity IDs and `vc2_` change IDs
are unchanged across OpenAPI, GraphQL, and Protocol Buffers.

### Added

- **Always-on `attributes.description` on v2 JSON entities** (#220). Neutral
  contract v2 entities now always carry `attributes.description`
  (`string | null`) across Protocol Buffers (`source_code_info` leading and
  trailing comments, detached comments excluded; `null` on `file`/`package`
  entities and descriptors without `source_code_info`), GraphQL (SDL and
  introspection descriptions), and OpenAPI (`Service`, `Operation` alongside
  `summary`, and `Argument` including `requestBody`, while leaving OpenAPI
  schema `Type`, `Field`, and `Result` serialization unchanged). Descriptions
  and operation `summary` values are excluded from `ve2_`/`vc2_` hashing and
  diff facts.
- **GitHub build-provenance attestations for release archives** (#221). The
  release workflow now generates SLSA build-provenance attestations for every
  release archive via SHA-pinned `actions/attest`, documented alongside
  `gh attestation verify` and SHA-256 checksum verification in installation
  docs.

### Fixed

- **Protobuf: catch moved enum labels reusing an occupied number on the wire**
  (#190). `ENUM_VALUE_NUMBER_REUSED` now catches moved enum labels reusing an
  occupied number even when the old number is reserved or shared by an alias,
  and scopes label lookup to the same parent enum (fixing C++-scoped cross-enum
  false positives). Upgraded the Lean Protobuf model to full wire-gate `iff`
  equivalence (`enum_wire_gate_iff_hazard`, `fragment_wire_gate_iff_hazard`)
  with zero open gaps.
- **Protobuf: rate `/presence` as source-only and emit dedicated presence and
  syntax rules** (#192). Protobuf `/presence` changes are now rated `Breaking`
  with `source`-only impact under `FIELD_SAME_PRESENCE` instead of
  wire-breaking under `PROTOBUF_SURFACE_CHANGED`, and `/syntax` changes
  (including empty, extension-only, and uniquely paired renamed files) emit
  `FILE_SAME_SYNTAX` (`Breaking`, `wire` + `source`), certified in
  `ProtobufCompat.lean` and synced across `docs/protobuf.md` and the docs site.

## [2.4.0] - 2026-12-05

**Change ID impact:** None — existing `ve2_` entity IDs and `vc2_` change IDs
are unchanged across OpenAPI, GraphQL, and Protocol Buffers.

### Library API breaks

This release breaks the Rust library API in a minor version; the CLI and
existing `ve2_`/`vc2_` IDs are unaffected.

- `default-features = false` now disables optional format and transport
  adapters (`openapi`, `yaml`, `protobuf`, `graphql`, `gitrefs`) so library
  and `wasm32-unknown-unknown` embedders pull only the adapters they need
  (#214). Add the required features explicitly (for example
  `default-features = false, features = ["openapi", "yaml"]`); `default` and
  `cli` still enable every adapter.
- New fields on non-`#[non_exhaustive]` public structs (code building these
  types as struct literals or matching all fields without `..` must update):
  `Endpoint::extensions`, `contract::Entity::extensions`,
  `contract::Change::extensions`, and `ApiDocumentation::declared_services`
  (#215); `DocConfig::token_estimator` (#165); and
  `contract::graphql::Document::directives` (#201).

### Behavior changes

- **GraphQL: custom directive definitions are parsed, validated, and compared
  in `diff`** (#201). Custom `directive @name(...) repeatable on ...`
  definitions from SDL and introspection JSON now appear on the neutral v2
  surface as `@name` (`kind: "type"`, `attributes.kind = "directive"`) and
  `@name(arg:)` (`kind: "argument"`), and `contract::graphql::DirectiveDef`
  is exposed on `Document::directives` (built-in directives `@skip`,
  `@include`, `@deprecated`, `@specifiedBy`, and `@oneOf` are excluded so SDL
  and introspection still compare equal). Removing a directive, dropping a
  location or `repeatable`, or making a breaking directive-argument edit now
  fails `vimanam diff --fail-on-breaking` with exit `3` (previously `0`),
  `diff --report` adds a `Directives` count row, and duplicate custom
  directives, conflicting duplicate directive arguments, unknown directive
  argument types, or malformed introspection directive metadata now fail
  parsing (exit `1`). Existing `ve2_` and `vc2_` IDs are unchanged.

### Added

- **Per-format Cargo features and `wasm32-unknown-unknown` library support**
  (#214). Split `openapi`, `yaml` (`dep:serde-saphyr`), `protobuf`
  (`dep:prost`, `dep:prost-types`, `dep:prost-reflect`, `dep:protox`),
  `graphql` (`dep:apollo-parser`), and `gitrefs` into opt-in Cargo features
  while keeping `default` and `cli` 100% backwards-compatible. Library
  embedders targeting `wasm32-unknown-unknown` can compile OpenAPI JSON
  parsing, schema walking, `$ref` resolution, diffing, and Markdown rendering
  with `--no-default-features --features openapi` (and optional `yaml`) with
  zero CLI or unrelated adapter dependencies. CI now verifies `wasm32`
  compilation and dependency-graph isolation on every push and PR.
- **OpenAPI vendor-extension filtering and v2 JSON metadata passthrough in
  `diff`** (#215). Operation-level extensions are preserved deterministically
  on `Endpoint::extensions` and top-level declared tags on
  `ApiDocumentation::declared_services`.
  - `--exclude-extension KEY=VALUE` (repeatable, OpenAPI-only) excludes
    matching operations before diffing across Markdown, v1 JSON, and v2 JSON,
    rebuilding post-filter service ordering and untagged defaults so flipping
    `x-internal: true` ↔ `false` surfaces cleanly as `operation_added` /
    `operation_removed` without leaking excluded internal tags or shifting
    untagged public operations. Library helper: `diff::ExtensionFilter` and
    `diff::exclude_extensions`.
  - `--include-extensions KEY[,...]` (OpenAPI v2 JSON, including
    `--omit-surfaces`) attaches selected `x-*` extension values to operation
    entities and before/after maps on `Change` records without altering
    `ve2_`/`vc2_` IDs, severities, or default schema canonicalization. Library
    helpers: `contract::openapi::adapt_with_extensions`,
    `diff_with_extensions`, and `contract::json::openapi_with_extensions`.
- **Model-aware token estimation presets** (#165). Added
  `--token-estimator <default|claude>` (with `o200k` alias for `default`) and
  `--chars-per-token <FLOAT>` (`>= 0.01`) across conversion budgets
  (`--max-tokens`, `--overview-max-tokens`), `--stats`, `--costs`, `--split`,
  `--output-mode skill`, and GraphQL `diff --context --max-tokens`. Default
  `chars / 4` output stays 100% byte-identical; `--token-estimator claude`
  uses exact integer arithmetic `(chars * 5).div_ceil(12)` (`chars / 2.4`)
  calibrated against measured Claude API token counts. Added library types
  `TokenEstimator` and `markdown::estimate_tokens_with`, and hardened
  `--costs` inline totals with saturating multiplication.
- **Documented `ve2_`/`vc2_` ID stability contract, citation helpers, and
  golden ID tests** (#205). Documented exact identity hash inputs, deliberate
  exclusions, patch/minor/major release stability guarantees, and an
  external-store citation guide in `docs/neutral-contract-v2.md` and the docs
  site; added `contract::Citation`, `contract::cite`, `Contract::cite`, and
  `Contract::citations`; established the standing **Change ID impact**
  changelog convention; and pinned cross-format golden `ve2_`/`vc2_` IDs in CI
  (`tests/golden_contract_ids.rs`).

### Fixed

- **Protobuf: support colon-less message-list custom option syntax for
  `google.protobuf.Value` (`grpc-gateway` `openapiv2` extensions)** (#213).
  Pure-Rust `.proto` compilation now normalizes `protoc`-valid message-list
  custom options omitting `:` before `[` (`field [ { ... } ]` and
  `field [ < ... > ]`) inside parsed `UninterpretedOption::aggregate_value`
  strings across local, byte, and Git-ref compilation while preserving
  `source_code_info` spans, comments, string literals, and `protoc`'s
  rejection of colon-less scalar lists. Also preserves `file:line:col:` and
  `Error::source` details when `protox` rejects invalid or stale custom option
  definitions.

### Documentation & Maintenance

- Published `2.3.0` standalone, comparison, and real-history breaking-change
  accuracy benchmarks on the docs site (#202).
- Updated library installation snippets to use `cargo add` instead of pinned
  versions (#208).
- Updated `clap` to `4.6.10` (#212).
- Re-anchored `formal/models.toml` `read_against` digests for `RefDiff` and
  `Protobuf` to the merged `main` commit.

## [2.3.0] - 2026-11-27

### Library API breaks

This release breaks the Rust library API in a minor version; the CLI is
unaffected. Code that only calls functions and reads fields is unaffected, as
is code that matches with `..`. Code that builds these types as struct
literals, or lists their fields in a pattern without `..`, must be updated.
Details are in the entries below.

- `contract::Change` has a new `uses` field (#181).
- `diff::ChangeKind::ParameterSchemaChanged`, `RequestSchemaChanged` and
  `ResponseSchemaChanged` have a new `fail_closed` field (#187, #188);
  `RequestSchemaChanged` and `ResponseSchemaChanged` also have a new
  `media_type` field (#154).
- `ApiDocumentation` (`unparsed_schemas`), `Parameter` (`media_type`),
  `diff::SpecDiff` (`unparsed_definitions`) and `contract::json::JsonDiff`
  (`warnings`) each have a new field (#154, #188).
- `diff::ChangeKind` and `diff::json::JsonChangeKind` have new variants
  (`ComponentSchemaChanged`, and four media-type variants); both enums are
  `#[non_exhaustive]`.
- `diff::SpecDiff::endpoints_changed` now counts every use of a changed
  shared component (#181).

### Behavior changes

- **Protobuf: changing an RPC between unary and streaming is wire-breaking**
  (#153). `RPC_SAME_CLIENT_STREAMING` and `RPC_SAME_SERVER_STREAMING` now
  carry the `wire` impact as well as `source` and `wire_json`, because the
  gRPC framing changes. `diff --breaking wire --fail-on-breaking` now exits 3
  on them, matching buf's `WIRE` category. Impacts are not hashed, so `vc2_`
  IDs are unchanged.
- **GraphQL: a member repeated inside one SDL definition is checked** (#163).
  This covers fields, arguments (including on fields added by `extend`),
  input fields, enum values, interfaces and union members, in SDL and in
  introspection JSON.
  - A repeat with a different type, arguments, default or deprecation is
    now an error, for example `Duplicate GraphQL field Query.x in a.graphql
    with a conflicting definition`.
  - An identical repeat (only the description may differ) keeps the first
    occurrence and prints one stderr warning per member. `diff` labels each
    warning `old:` or `new:`. GitHub's published schema has such repeats and
    still loads.
  - A member already on the type is still an error in an `extend` block,
    even when identical.
  - New library constructors `contract::graphql::Document::{read,
    from_bytes, from_sdl, from_introspection}_reporting` return the
    warnings instead of printing them.
- **Body tables label their root row and drop the synthetic prefix** (#156).
  An operation's request and response schema tables now start with a
  `(request body)` / `(response body)` row and list fields by their real
  paths: `input_file_id`, `[].id` and `allOf[1].id` instead of
  `request.input_file_id`, `response[].id` and `response.allOf[1].id`.
  Root-level `additionalProperties` (`*`) and composition rows follow the
  same rule, and protobuf RPC message tables get the same labels. Named roots
  (Schema Definitions, `--schema`, split schema pages, GraphQL argument
  roots) keep their name prefix.
- **Large selected slices are bounded at `--schema-depth 2` by default**
  (#160). Without `--schema-depth`, a selected slice (`--schema`,
  `--schema-field`, or `--operation`/`--operation-id` at `--detail full
  --include-schemas`) whose roots reach more than 200 component schemas
  renders at `--schema-depth 2`, with a stderr notice. Stripe `--schema
  customer` output becomes about 90 times smaller, and GitHub GraphQL
  `Mutation.createIssue` about 270 times smaller. Whole documents and
  split/Skill trees are not bounded this way, and an explicit
  `--schema-depth` is used as given. Retrieval hints include the active
  depth.
- **Omission notices on stderr are grouped** (#161). Omitted nested
  expansions are summarised once per retrieval command, listing the fields,
  instead of one line per field. Stripe `PostPaymentIntents
  --schema-depth 2` goes from 399 stderr lines to 4. The notes in the
  Markdown tables are unchanged.
- **`--inline-schemas` renders are bounded at 2,000,000 schema rows**
  (#177). Whole-document `--detail full --include-schemas --inline-schemas`
  renders now finish on densely cyclic specs. Inline expansion re-expands
  every acyclic path through the component graph at each use site, so such
  specs grew exponentially and never finished. Without `--schema-depth`,
  vimanam now counts the inline rows first (without rendering) and, past
  2,000,000 rows, bounds expansion at `--schema-depth 2` with a stderr notice
  and a blockquote under the title. The count follows the view, so the
  default service view counts a multi-tag operation once per tag. This also
  covers `--max-tokens`, `--stats`, `--costs` and selected slices. The budget
  counts rows, not bytes: with short descriptions it is a few hundred MB of
  Markdown, and long descriptions scale that up. A 40-component adversarial
  spec that wrote 1.35 GB in 30 s without finishing now renders in about
  25 ms. Every render under the budget (all fixtures; the GitHub REST,
  protobuf-generated and petstore specs) is byte-identical.
  - **Changed output:** inline renders above the budget that used to finish,
    slowly (hundreds of MB), are now bounded as well. Pass `--schema-depth N`
    to choose a deeper bound.
  - **`--costs`:** its inline model expands every used schema separately (in
    linked mode too). It now measures at most 10,000 rows of each schema's
    expansion, at any `--schema-depth`, and marks a cut figure
    `inline-bounded`. INLINE/USE, INLINE TOTAL and AMPLIF. are then lower
    bounds, shown as `at least` in the hotspots. A dense 1,000-schema graph
    now reports in seconds.
  - **API:** no public library API change. The touched `--costs`/`--stats`
    types are crate-private, and `generate_markdown` applies the same bound.
- **`diff` compares `$ref` targets as edges** (#181). Each `(old component,
  new component)` pair is compared once, and a change inside a shared
  component is reported once per usage direction (request: parameters and
  request bodies; response: responses), with every operation schema that
  reaches it listed, instead of once per operation and reference path.
  Changes in an operation's own inline schemas keep their coordinates,
  pointers and IDs, and specs without schema `$ref`s produce byte-identical
  output. Every consecutive Stripe `spec3.json` release pair of the last 16
  commits now diffs in under 2 s in every output mode (all timed out before),
  and OpenAI `a01e367..373f26a` still reports the same 4 breaking findings.
  - **Verdicts.** Each direction keeps its own rule table, so a component
    shared by a request and a response yields two records, and
    `--fail-on-breaking` exits 3 when either is breaking. `not` subtrees stay
    Review and a whole `enum` keyword is still classified by direction.
  - **`not`.** A component reached through a `not` keyword (directly, via
    aliases, or inside another component) is reported for those uses as a
    separate Review record with `under_not: true` in JSON details, like any
    change under `not`; plain uses of the same component keep their verdict.
  - **Retargets.** A reference retargeted to a differently named component
    is a Review change at `/$ref` (old name → new name) even when the two
    have the same shape, followed by their structural differences; before,
    a same-shaped retarget reported nothing at an operation's root.
  - **Overlays.** Keys beside a `$ref` other than annotations (`default`
    included) are compared at the reference with their effective values, and
    a target change under such a key is not listed for that use, matching
    how resolution lets the sibling win. Changes in the target outside them
    are reported at the component, no longer at the use.
  - **Markdown.** A component change is one `Component schema changed` row
    (for example `` component `Widget` `` / `response /properties/pricing
    added (3 operations)`), and a new `## Affected operations` section lists
    each changed component's uses once.
  - **Contract v2 (`vc2_` IDs move for ref-reached changes).** A
    ref-reached change is one fact per direction with `native_kind`
    `component_schema_changed`: subject the named type (`/types/NAME`; the old
    type for a removal), `details` `component` (plus `old_component` for a
    retargeted reference), `direction` and `schema_change` with a pointer
    relative to the component, native pointer `/types/NAME/...` with
    `resolved: false`, and a new `uses` array of the reaching argument/result
    entity IDs. `uses` is context and not hashed, so the ID depends only on
    the component, direction and schema change, never on which operation
    reaches it first. These facts replace the per-use
    `request_schema_changed`/`response_schema_changed`/
    `parameter_schema_changed` facts whose IDs hashed an argument or result
    subject and a resolved pointer; suppression lists keyed on those IDs
    need the new IDs. A deprecation inside a shared component is now only the
    named type's own (unchanged) fact, not also one per use; a deprecation
    that only the component comparison sees (across a reference retargeted
    from `A` to `B`, or inside a reference expanded against an inline
    schema) is one `schema_deprecation` fact at the new type, with
    `old_component` when the names differ and the reaching uses. A reference to a
    component its document does not declare is compared at the use site, as
    before.
    `summary.operations_changed` counts the operations in `uses`.
  - **Contract v1 (`--contract 1`).** v1 adopts the component comparison but
    keeps its one-record-per-affected-endpoint shape: one record per use (the
    use's usual kind), with `component` (and `old_component`) in `details`
    and a component-relative `pointer`. Records that a change reached
    through several reference paths of one use collapse into one, so `vc1_`
    IDs of ref-reached records change. v1 severity counts now count records,
    so they can exceed the Markdown summary's.
  - **Library.** `diff::ChangeKind::ComponentSchemaChanged` (with
    `ComponentRef`, `Direction`, `SchemaUse`, `UseLocation`) is new;
    `SpecDiff::endpoints_changed` counts every use of a changed component; the
    neutral `contract::Change` has a new `uses` field (empty and omitted from
    JSON for every other fact), so code building `Change` literals must set
    it.
  - A value that exists on one side only (an added property, say) keeps
    nested `$ref`s as written instead of inlining them.

### Added

- `diff --format json --omit-surfaces` (#159) writes contract v2 without the
  full `old.contract`/`new.contract` entity graphs, marked
  `"surfaces_omitted": true`. `summary`, `changes` (every ID, native location
  and detail), `--report` deltas and the `--fail-on-breaking` exit code are
  the same as in the default output. On a 2.9 MB spec with two changes the
  output drops from 24 MB to 1.8 KB. The surfaces are still built, so peak
  memory is unchanged. The flag requires `--format json` and `--contract 2`,
  and exits 1 otherwise. Library: `contract::json::JsonDiff::without_surfaces`
  returns the new `JsonDiffWithoutSurfaces`. Default output is unchanged.
- `diff --old-proto-path DIR` and `--new-proto-path DIR` (#162), repeatable,
  resolve each side's `.proto` imports against its own roots. Before, the
  shared `-I` list served both sides, so a change inside an imported file
  could be read from the wrong checkout and go unreported. A side's own list
  replaces `-I` for that side, and imports never cross sides. The flags exit
  1 with `--from-ref`/`--to-ref` or when an input is not a `.proto` source.
- Lean models of the `diff` rules, checked in CI. `formal/` holds Lean 4
  models of the OpenAPI severity rule table, an executable reference model
  of `$ref`-aware schema diffs, and the Protobuf rule table and `--breaking`
  gate. Differential oracles replay the models' cases in `cargo test`, a
  generated-pair harness compares the reference model with the Rust, and a
  drift check warns in CI when modelled Rust changes before the model is
  re-read. Several fixes in this release (#184, #186, #187, #188) were
  specified in the models first. See `formal/README.md` for what is modelled
  and the known limits.

### Changed

- `diff` resolves fewer schemas and builds each contract surface once
  (#152). Two schemas whose roots are equal and whose `$ref` closures
  reach no changed component are no longer resolved and compared; each
  component is converted once per document; v2 builds each contract surface
  once (before: four to seven times); and JSON output is buffered. OpenAI
  `a01e367..373f26a` v2 JSON goes from 2.5 s to 0.5 s, and Stripe's
  published benchmark pair, which timed out, now takes under 0.2 s in
  Markdown. Output is byte-identical.
- `diff` walks each (old, new) schema pair once, however many uses compare
  it (#196). Before, every use (each endpoint's request body and responses,
  and since #154 each media type) made its own walk with its own expansion
  budget, so on adversarial recursive specs the cost grew with the number
  of uses. A request and its response with the same schema, each media type
  of one body, and every endpoint sharing a body now share one walk; each use
  still gets its own records. The per-record work is cheaper too: pointer
  segments are decoded without allocating, Markdown classifies each change
  once, finding the fail-closed region over a change is linear in its
  pointer (it was quadratic), and v2 change IDs hash the canonical JSON as
  it is written. The v2 deprecation pass deduplicates each fact against
  the facts at its place instead of scanning every change reported so far,
  which was quadratic on cut walks: with `deprecated` added inside such a
  spec, `--format json` took 108 s and now takes 7.4 s (5.5 s without the
  deprecations). On #196's shape (9 and 10 mutually recursive components
  used by N endpoints), Markdown takes 1.1 s / 1.4 s / 5.2 s at N = 1 / 5 /
  20 (was 5.2 s / 26.3 s / 105 s) and `--format json` 0.9 s / 3.6 s /
  15.4 s (was 3.6 s / 18.6 s / 77 s); with three media types per body,
  N = 5 takes 3.8 s (was 77.5 s). Output is byte-identical. Memory still
  grows with the number of uses: their records are all reported. Uses that
  each compare a different pair still cost one budget per pair, and the
  memo keeps one extra copy of each compared pair's records for the whole
  diff. On the adversarial spec with five endpoints each comparing a
  different cut pair, peak memory is 381 MB instead of 288 MB (Markdown),
  839 MB instead of 763 MB (v1 JSON) and 1,094 MB instead of 1,027 MB (v2
  JSON); with the five sharing one pair it is unchanged. Real specs
  measured (Stripe, OpenAI, an Endor Swagger 2 to OpenAPI 3 pair) use the
  same memory as before.
- Git-ref `diff` reads committed blobs through one long-lived
  `git cat-file --batch` child per repository session instead of one
  `git show` per blob, and caches resolved refs, tree listings and rename
  edges per commit (#164). On opentelemetry-proto (`40cb2e5..d31f7ac`,
  `trace_service.proto` and 3 imports) Git subprocesses drop from 39 to 10
  and the median wall time from 896 ms to 248 ms; the generated 200-proto
  repository drops from 40 to 11 subprocesses and 948 ms to 269 ms.
  Rename tracking diffs history edges in chunks through one
  `git diff-tree --stdin` per 256 edges instead of one `diff-tree` per edge:
  a 400-commit merge-fallback history drops from 418 subprocesses to 12
  (14.4 s to 0.46 s). Output and error messages are unchanged: blob bytes
  are raw (no textconv or filters), and any batch failure falls back to the
  original per-blob `git show` or per-edge `diff-tree`.

### Fixed

- `diff` no longer rates writing or dropping a keyword at its default value
  as Breaking (#184). Adding `nullable: false` to a request, removing
  `additionalProperties: true` from a request, or removing `nullable: false`
  from a response each reported Breaking and exited 3 under
  `--fail-on-breaking`. These are now Non-breaking in both directions,
  inline and through shared components; under `not` they stay Review.
- `diff` again rates a `$ref` outside the schema grammar as before #182
  (#186). A reference under `default`, `const`, `if`/`then`/`else`,
  `prefixItems`, `$defs`, `dependentSchemas`, `propertyNames`, `contains` or
  an unknown keyword was treated as a schema edge, so a change behind it was
  rated by the root's rules: a response `default: {$ref: P}` whose `P` changed
  type was Breaking (exit 3). Such references are now inlined and compared in
  place, as Review at their own pointer (`/default/type`).
  - An `enum` or `required` member holding a `$ref` is matched as written,
    so an added or removed member keeps its set verdict. A member written
    the same on both sides is compared inside the member, as Review. A
    member rewritten without changing what it resolves to (retargeted to an
    identical component, inlined, or extracted) is paired with its
    counterpart as one Review change, not a removal plus an addition, which
    was Breaking in a request.
- Protobuf `diff` between a `.pb` and a `.proto` no longer reports the
  compilers' bundled `google/protobuf/*.proto` differences (#155). A
  descriptor set built by protoc 36.2 against the same `.proto` compiled by
  protox reported 94 spurious changes (Editions `FeatureSet`, `EDITION_*`
  values, new option fields). Findings whose subject is defined only in the
  bundled files are dropped. User `extend google.protobuf.*Options`
  definitions, applied custom option values and user fields of well-known
  types are still reported, and inputs made only of bundled files keep every
  finding. The v2 `old`/`new` surfaces still list the bundled entities.
- GraphQL `--include-schemas` links and expands argument input types
  (#170). The `#### Request Schema` section said *No request schema
  available*. Now each argument whose type names an input object, enum or
  custom scalar (also inside lists) is a root of that table, labelled by the
  argument name and linked to `## Schema Definitions`. `--schema-depth`
  counts from the argument type, `--inline-schemas` expands it in place, and
  split and Skill pages link the same schemas.
- `diff` compares every media type of a request body or response (#154).
  Before, only the first one was compared, so a removed second media type,
  or a breaking change in its schema, passed `--fail-on-breaking`. Media
  types match as RFC 9110 compares them: type, subtype and parameter names
  case-insensitively and without whitespace around `;` (so
  `Application/JSON` is a respelling and reports nothing), parameter values
  and wildcards exactly (so `application/json` to
  `application/json; charset=utf-8`, or `*/*` to `application/json`, is a
  removal plus an addition), and a matched media type is named as the old
  spec writes it: each
  media type both sides declare is compared as its own schema use, and one
  side lacking a media type is a new change kind. Removing a request media
  type (clients sending it fail) or a response media type (clients
  negotiating it with `Accept` fail) is Breaking; adding one is
  Non-breaking.
  - **Unchanged output.** When each side has exactly one media type and it
    is the same one (respellings included), a side has none (a response gains or loses its whole
    body), or a side is Swagger 2 (no media type per body or response;
    `consumes`/`produces` are still not compared), the body or response is
    compared by its first schema as before. On every consecutive Stripe
    release pair of the last 16 commits, the Endor OpenAPI 3 and Swagger 2
    specs (including 2 → 3) and every fixture pair, Markdown, v1 and v2
    output is byte-identical.
  - **Markdown.** New rows `Request media type removed`/`added` and
    `Response media type removed`/`added`; a schema row of a body or
    response compared per media type names it (`` 200 `application/xml`
    /properties/id/type ... ``), and `## Affected operations` lists each
    media-type use (`` response 200 `text/event-stream` ``).
  - **v1 JSON (`vc1_` IDs).** New kinds `request_media_type_added`,
    `request_media_type_removed`, `response_media_type_added` and
    `response_media_type_removed` (details `media_type`, plus `status`).
    A schema record of a body or response compared per media type has
    `media_type` in its details, so its ID differs from a single-media
    record's, and a component change reached through two media types is two
    records. On OpenAI `a01e367..373f26a`, two component records of
    `POST /completions` 200 become four (`application/json` and
    `text/event-stream`); nothing else changes.
  - **v2 JSON (`vc2_` IDs).** Surfaces are unchanged. A request media type
    is `argument_removed`/`argument_added` on its body argument, a response
    media type `result_removed`/`result_added` on the status's result, with
    `media_type` in details (native kinds as in v1; a single request media
    type re-keyed puts both facts on the same `requestBody` argument); a schema fact of one
    media type adds `media_type`. Component facts keep their IDs (two media
    types of one response are one use). Inline `deprecated` changes in a
    later media type are now reported (they were omitted).
  - **Library API break (#154).** `diff::ChangeKind::RequestSchemaChanged`
    and `ResponseSchemaChanged` (released) and `diff::UseLocation::RequestBody`
    and `Response` (new in this release) gained a `media_type:
    Option<String>` field, and `models::Parameter` (released) a
    `media_type: Option<String>` field (`#[serde(skip)]`, set on the
    parser's synthetic OpenAPI 3 body parameters), which breaks struct
    literals and field patterns without `..` of each. `ChangeKind` has four
    new variants (`RequestMediaTypeAdded`, `RequestMediaTypeRemoved`,
    `ResponseMediaTypeAdded`, `ResponseMediaTypeRemoved`; the enum is
    `#[non_exhaustive]`), as does `diff::json::JsonChangeKind`. The CLI is
    unaffected.
- `diff` no longer stops expanding a recursive component by its name when
  only one side writes it as a `$ref` (#187). Expansion now stops where the
  compared pair of old and new values recurs, as the Lean reference model
  specifies. Before, the walk compared a literal `$ref` with the other side's
  inline schema, which caused two problems:
  - changes beneath that point were hidden, so a Breaking change could pass
    `--fail-on-breaking`;
  - a recursive component unrolled inline (no change at all) reported a
    Breaking `/type` added and exited 3. On Stripe, inlining every response
    `$ref` two or three levels deep gave 45 and 754 false Breaking records;
    it now gives none.

  A pure alias loop (`C = {"$ref": C}`) facing an inline schema now compares
  as its siblings without `$ref`, instead of reporting a `$ref` removed.
  The work is bounded: past 64 one-sided expansions on one chain, or 4,096
  in one schema comparison, the reference is compared as written and fails
  closed: the `$ref` record there, and any change the rule table leaves to
  review beneath it, is Breaking (v1 details `fail_closed: "expansion_cut"`,
  v2 native kind `expansion_cut`), so a change hidden behind the cut still
  trips `--fail-on-breaking`. Two
  reference cycles facing each other no longer grow exponentially: 9 and 10
  components take 0.8 s.
- `diff` compares a `definitions` entry that is not a valid schema instead
  of dropping it (#188). Before, a change inside such an entry (one with
  `"required": "a"`, say) printed "No changes." and exited 0. The entry is
  now compared as written and fails closed: a change inside it that the
  rule table leaves to review is Breaking, whether the entry is compared
  with its counterpart or expanded against an inline schema (v1 details
  `fail_closed: "unparsed_definition"`, v2 native kind
  `unparsed_definition_changed`; Markdown rows say "fails closed");
  Breaking and Non-breaking verdicts stand.
  The report opens with a `> **Warning:**` line naming the entry by JSON
  pointer, the same goes to stderr, and v2 JSON has a new `warnings` array
  (omitted when empty). Markdown rendering still leaves the entry out.
  **Library API break (#187, #188).** The enum variants
  `diff::ChangeKind::ParameterSchemaChanged`,
  `diff::ChangeKind::RequestSchemaChanged` and
  `diff::ChangeKind::ResponseSchemaChanged` (released in earlier versions)
  gained a `fail_closed: Option<diff::FailClosed>` field. Downstream code
  that builds one of them as a struct literal must set it, and a pattern
  that lists their fields without `..` must add it or `..`. The CLI is
  unaffected. Also new: `diff::ChangeKind::ComponentSchemaChanged` (itself
  new in this release) has the same `fail_closed` field; the structs
  `ApiDocumentation` (field `unparsed_schemas`), `diff::SpecDiff` (field
  `unparsed_definitions`) and `contract::json::JsonDiff` (field
  `warnings`) gained a field each, which breaks struct literals of them;
  and the new types are `UnparsedSchema`, `diff::UnparsedDefinition`,
  `diff::FailClosed` and `contract::json::JsonWarning`.
- `diff` no longer rates removing a member from a **response** `enum` as
  breaking (#169): a server that stops returning a value cannot break a
  client, so the row is now non-breaking. Request-side enum removal stays
  breaking, so a narrowed enum on a component shared by a request and a
  response is still caught. The change is intentional in every output:
  Markdown, v2 JSON (`enum_value_removed` on a result) and `--contract 1`
  verdicts.
- `diff` reports an `enum` keyword present on only one side as one `/enum`
  change instead of per-member additions or removals, because a missing
  `enum` allows every value. Dropping a response `enum` is Review (the
  response widens); dropping a request `enum` is non-breaking (previously a
  false breaking); adding an `enum` where none existed is breaking on a
  request and non-breaking on a response. In v2/v1 JSON the change has
  target `other` at the `/enum` pointer. With both fixes, the OpenAI
  `a01e367..373f26a` diff drops from 62 breaking findings to 4, all genuine.
- `diff` rates any schema change at or beneath a `not` keyword as Review.
  `not` reverses every compatibility direction, so the ordinary request and
  response rules misclassified those changes.
- OpenAPI 3.1 `type` arrays keep `"null"` (#166): `["string", "null"]` now
  reads as `string` with `nullable: true`, so it renders `string | null` and
  `diff` classifies `"string"` ↔ `["string", "null"]` exactly like OAS 3.0
  `nullable` (breaking when a response gains null or a request loses it). A
  lone `["null"]` renders as `null`, duplicate members collapse, and
  reordered union members (`["string", "integer"]` vs
  `["integer", "string"]`) no longer produce a false `type` change.

## [2.2.0] - 2026-11-24

### Added

- Pure-Rust `.proto` source compilation via `protox` (#126): `.proto` files,
  Google well-known imports, `source_code_info`, and Git-ref `.proto` diffs no
  longer require an external `protoc` binary on `PATH`. Committed Git-ref
  `.proto` snapshots are resolved directly from Git blobs in memory (preserving
  import-root confinement, symlink/regular-file checks, and canonical shadow
  detection). Protobuf Editions remain explicitly rejected before output
  creation.
- `.proto` source comments surfaced in rendered Markdown documentation (#126):
  leading and trailing comments from `source_code_info` appear on services,
  RPCs, messages, scalar/repeated/singular-message/enum/`map` fields (alongside
  `Field #N` metadata across linked, `--inline-schemas`, `--split`, and
  `--output-mode skill` views), enums, and enum values, while neutral
  `ve2_`/`vc2_` IDs and diff facts remain comment-invariant.
- GraphQL `extend schema`, schema descriptions, repeatable directives, and
  `@oneOf` input objects (#125), powered by `apollo-parser`.
- CLI usability and packaging additions (#41, #33, #31):
  - `vimanam completions nushell` alongside bash, zsh, fish, elvish, and
    powershell.
  - `vimanam man [--out-dir DIR]` to emit roff manual pages (`vimanam(1)` on
    stdout, or `vimanam` and every subcommand page into `DIR`).
  - `clap::ValueHint` file/directory annotations on path flags and terminal-width
    `wrap_help`.

### Changed

- Replaced unmaintained `graphql-parser` with `apollo-parser` (#125), tightening
  GraphQL SDL and `canonical_literal` validation (rejecting braceless/empty
  `schema` blocks, conflicting `extend schema` overrides against implicit
  roots, malformed object fields / directive arguments, and duplicate
  input-object field or directive argument names) while preserving `ve2_`/`vc2_`
  identities and SDL/introspection parity.
- Replaced `serde_norway` (and its `unsafe-libyaml-norway` backend) with
  pure-Rust, unsafe-free `serde-saphyr` (#4, #78): enforces YAML 1.2 Core
  booleans (keeping `NO`/`yes`/`on`/`off`, leading-zero, and underscored
  scalars as strings in untyped JSON values), expands `<<:` merge keys, rejects
  duplicate mapping keys, and applies anti-DoS parsing budgets sized for
  multi-MB OpenAPI specs.
- Moved `tempfile` to `[dev-dependencies]` now that runtime Protobuf
  compilation no longer creates temporary directories.

### Security

- Updated `Cargo.lock` dependencies, resolving `RUSTSEC-2026-0486`
  (`rustix` `1.1.5` -> `1.1.6`) (#77).

## [2.1.0] - 2026-11-04

### Added

- GraphQL schema inputs (#125, #133; merged after the 2.0.0 tag, which
  cannot read GraphQL): SDL files or merged SDL directories and introspection
  JSON, mapped onto the neutral model with schema-coordinate
  identities. Directional breaking rules for removals, nullability, required
  arguments/input fields, type changes, union members, interfaces and type
  kinds; review for output enum additions and defaults; Relay connection
  pagination facts. Markdown report, neutral v2 JSON, `--fail-on-breaking`,
  `diff --context [--max-tokens N]` focused context, Git refs and native
  Markdown/Skill output. Public SpaceX Land schema fixtures at two versions.
  Backward-only (`last`/`before`) Relay connections are detected, and
  symlinked SDL files and directories are followed (loop-safe, each file
  merged once).
- OpenAPI `diff` pairs an operation moved to a new path (#137): after exact
  method+path matching, leftover operations of one method pair by an
  `operationId`, then by path equality ignoring whole `v<digits>` segments
  (`/v1/items` ↔ `/v2/items`), each key unique across the whole old and new
  spec; ambiguous keys stay removed plus added. A pair is a breaking
  `operation_moved` fact (Markdown "Endpoint moved") followed by the
  operation's inner changes, including `pagination_changed`, attributed to the
  new path; in v2 JSON, removal facts keep their old-side subjects and native
  locations. `diff --exact-paths` restores exact matching. `--contract 1`
  JSON is unchanged, and the library defaults (`diff::diff`,
  `contract::openapi::diff`, `contract::json::openapi`) stay exact; the new
  `diff_with`/`openapi_with` functions take `diff::EndpointMatching::Moves`.
- README table of input formats by release (#136).

### Changed

- `vimanam diff` Markdown and v2 JSON output (the defaults) change for specs
  where an operation moved path (#137): what 2.0.0 reported as an "Endpoint
  removed" plus an "Endpoint added" (`operation_removed` + `operation_added`)
  is now one breaking "Endpoint moved" (`operation_moved`) plus the inner
  changes, with different `vc2_` IDs and summary counts. Pass `--exact-paths`
  for the 2.0.0 output; `--format json --contract 1` is byte-identical.
- OpenAPI pagination inference (#138) matches continuation names
  case-insensitively ignoring `_`, `-`, `@` and `.`, with more specific names
  (`continuationToken`, `nextLink`, `@odata.nextLink`, `after_cursor`,
  `LastEvaluatedKey`, `next_url`, ...), continuations one object level down
  (`response_metadata.next_cursor`, `links.next`), and generic names (`cursor`,
  `next`, `after`) only when a token control or an end-of-results flag
  (`has_more`, `end_of_stream`, `is_last`, `drained`, ...) corroborates them.
  Details record the matched paths, `evidence_rule`, and a `corroborated`
  confidence when an end flag adds to sufficient evidence. On a side the
  2.0.0 rule (a top-level array plus one of its six top-level names) matches,
  the evidence, confidence and rule are exactly 2.0.0's and extra end flags or
  names are ignored. A pagination fact 2.0.0 emitted therefore keeps its
  details and `vc2_` ID when the 2.0.0 rule matches both sides, or one side
  while the broader rules find nothing on the other. It changes when the other
  side has evidence only the broader rules see: renaming `nextPageToken` to
  `next_token`, or moving it under `meta`, was a removal (`after: null`) in
  2.0.0 and is now a fact with the new side's evidence and a new `vc2_` ID, so
  a suppression list keyed on 2.0.0 IDs can fire again for such an operation.
  Otherwise the new rules only add detections 2.0.0 missed.
- GraphQL connections with `nodes` and `pageInfo` (no `edges`) are recognised
  as pagination (#139), with the same native kinds. Details name the matched
  `connection_fields` (`edges`, `nodes`, `edges+nodes`); a `nodes` connection
  is `declared` when `pageInfo` has `hasNextPage` and `endCursor`, else
  `inferred`. Because every GraphQL `pagination_changed` fact (Relay `edges`
  ones included) now carries `connection_fields`, its `vc2_` ID differs from
  builds of unreleased `main` after #133; no release contained GraphQL.

### Fixed

- `--group-by method` no longer drops non-HTTP operations: protobuf `RPC` and
  GraphQL root-field sections follow the HTTP methods, sorted by label.
  OpenAPI output is unchanged. (Merged with #133 after the 2.0.0 tag.)
- The changelog no longer lists GraphQL under 2.0.0 (#136).
- `vimanam diff --format json` (contract v2) is byte-deterministic:
  schema keywords and Swagger 2 parameter keywords kept in the models'
  `extensions` maps serialized in random `HashMap` order, so entity attributes
  and pagination details of the same inputs could differ in key order between
  runs. They are now sorted. `ve2_`/`vc2_` IDs were already stable (they hash
  canonical JSON); Markdown and `--contract 1` output are unchanged.

## [2.0.0] - 2026-10-14

GraphQL support (#125, #133) is not part of this release: it merged after the
`v2.0.0` tag and is listed under [Unreleased].

### Breaking

- `vimanam diff --format json` now emits JSON contract v2 by default, for
  OpenAPI inputs too. Scripts that parse the v1 envelope must pass
  `--contract 1`, which keeps the v1 shape, change IDs and verdicts. The
  library's v1 entry points (`diff::diff`, `diff::json::to_json`) are
  unchanged.

### Added

- Protocol Buffers/gRPC source and descriptor-set inputs (#126), with imported
  proto2/proto3 symbols, native field/enum identities, source/wire compatibility
  verdicts, scoped `--breaking` gates, neutral v2 JSON, Markdown/report and
  focused budget/Skill output. Source input requires protoc; Editions are
  explicitly rejected by the current descriptor adapter. Git imports use
  committed snapshots. Real public gRPC health release fixtures cover parity.

- Format-neutral contract and change model (#124), with an OpenAPI adapter,
  adapter-owned compatibility verdicts, stable entity/change IDs, native
  locations, and JSON contract v2. Includes independent named-type facts,
  operation service membership changes, and conservative pagination inference.

### Changed

- `vimanam diff --format json` now defaults to contract v2, including OpenAPI
  inputs. Select `--contract 1` for the legacy v1 envelope, change IDs, and
  verdicts. Existing OpenAPI library entry points and Markdown output remain
  available. GraphQL parsing is a separate follow-up.

### Fixed

- Neutral contract v2 classifies `deprecated` on single-schema keywords,
  attributes request-body schema changes to the first body argument, and
  sorts pagination continuation names so declaration order is not a change.

## [1.7.0] - 2026-10-07

### Added

- `vimanam diff --from-ref OLD --to-ref NEW` (#113) compares committed specs
  through the existing Markdown/JSON, deltas and breaking-change pipeline.
  Unique-candidate discovery at the newer ref and `--spec PATH` follow rename
  history; paired `--from-spec`/`--to-spec` paths bypass filename matching for
  moves combined with rewrites. Git input errors leave output files untouched.
- Core `gitrefs::Repository` API (#112) discovers Git worktrees, lists committed
  JSON/YAML OpenAPI candidates, and materializes exact spec bytes at arbitrary
  refs. Explicitly anchored rename tracking supports ancestor and sibling-branch
  comparisons, reporting missing or ambiguous lineage rather than guessing.
  Uses Git on PATH without new dependencies, checkout changes or CLI flags.

### Changed

- Backward Git-ref comparisons over complete linear history use a file-focused
  `git log --follow` fast path (#121), verifying file changes against the same
  parent-edge rename rules. Merge, sibling-branch, forward and shallow histories
  retain the merge-aware traversal. See `scripts/README.md` for reproducible
  wall-time and Git subprocess measurements on generated scratch repositories.

## [1.6.0] - 2026-10-07

### Added

- Rust library target (#117): parse OpenAPI files or bytes, inspect the normalized
  `ApiDocumentation` model, compute typed contract diffs and deltas, and render
  focused operation/schema context with the existing detail and token-budget options.
- JSON contract types support both `Serialize` and owned `Deserialize`, including
  the distinction between missing values and explicit JSON null. Stable change IDs
  and JSON `schema_version` remain unchanged. Growing change-kind, schema-target,
  and schema-operation enums are non-exhaustive for downstream consumers.
- Default `cli` feature contains command-line dependencies and the binary. Consumers
  can use `vimanam = { version = "1.6", default-features = false }` without `clap`,
  `clap_complete`, or `env_logger`. Rendering accepts a writer and optional notice
  callback; library code writes nothing directly to stdout or stderr.

### Changed

- The CLI delegates to the library. Generated Markdown, JSON contract data, and
  exit codes are preserved; JSON generator metadata reports the new package version.

## [1.5.0] - 2026-10-02

### Added

- `--costs`: a token-cost dry run (#47, #104). Prints per-endpoint slice costs with
  their share of a whole-document TOTAL, per-schema definition costs and
  use-site counts, a clearly-labeled inline-expansion model with an
  amplification ratio (cycle-guarded), and hotspot rankings. Estimates use the
  existing characters/4 heuristic over rendered output; rows overlap through
  the document frame and shared schemas, and the report says so. Honors the
  configured detail level, filters and schema mode (`--inline-schemas`
  included); conflicts with `-o`, `--max-tokens`, split/Skill output,
  `--stats` and schema selection.

## [1.4.2] - 2026-09-30

### Changed

- Internal layout only. The diff implementation lives in `src/diff/`, CLI tests
  live in `tests/cli/`, and schema composition rendering uses one shared loop.
  Generated output matches v1.4.1 byte for byte (#103).

## [1.4.1] - 2026-09-30

### Changed

- Refresh transitive crates in `Cargo.lock` to the latest versions compatible
  with Rust 1.96. Direct dependency requirements are unchanged, and generated
  Markdown is unchanged. This is the baseline for later refactors that must
  keep byte-for-byte output parity.

## [1.4.0] - 2026-09-30

### Added

- `--split service|tag|endpoint -o DIR` writes linked pages: a compact `index.md`,
  complete guidance in `api.md`, and shared `schemas/` pages. `--overview-max-tokens`
  budgets only the index; when entries do not fit, `index-all.md` keeps full
  navigation. Detail pages stay at the requested level. A manifest removes only
  unchanged generated files and refuses to overwrite edited or unmanaged paths (#67).
- `--output-mode skill -o DIR` writes an agent-navigable tree: `SKILL.md` with
  YAML frontmatter, service and schema hubs, and one shared endpoint file per
  operation. Hub entries show an approximate characters/4 read cost for that
  file alone. `--overview-max-tokens` limits only `SKILL.md` (default 1600);
  complete service navigation stays in `index.md` (#68).
- `--schema NAME` and `--schema-field NAME#JSON_POINTER` (both repeatable) read
  a named schema or a subtree with its ancestors, types, requiredness,
  descriptions, and enums. Pointers cross `$ref`s. Invalid selectors fail
  before any output file is created. These reads always use full schema
  metadata and omit the hygiene report (#101).
- `--schema-depth N` (0 through 24) bounds property, array, composition,
  additional-properties, and `$ref` expansion from the original roots, including
  deferred definitions and split/Skill pages. At the limit, rows keep their
  type and metadata, say what was omitted, and give a retrieval command. Links
  point only at schemas that were actually written. Explicit field selections
  stay intact under `--max-tokens`, including budget zero, with an over-budget
  notice instead of a lower-detail fallback (#101).

## [1.3.0] - 2026-09-26

### Added

- `--operation "<METHOD> <PATH>"` and `--operation-id <ID>` (both repeatable)
  render exactly the selected operations: the path must equal the spec's path
  template byte for byte (method case-insensitive, Swagger 2 `basePath`
  excluded), so `diff --format json` endpoints can be passed straight back. The
  selection is the union of both flags, ANDed with the other filters; a value
  matching no operation in the spec exits 1 (with a "did you mean" hint when one
  is close), one removed by another filter warns on stderr, and the service and
  summary views omit services the selection leaves empty (#99).

## [1.2.0] - 2026-09-26

### Added

- `vimanam diff --format json`: a machine-readable diff document (pretty-printed,
  trailing newline) with per-spec `file_sha256` over the raw input bytes, a
  one-to-one `kind`/`details` contract for every change, `target`/`member`
  classification and `before`/`after` presence encoding for schema changes, and
  a stable, content-derived `vc1_` change ID per record so CI tools and coding
  agents can track changes across runs (#98).

## [1.1.0] - 2026-09-17

### Added

- `--toc` flag as the explicit opposite of `--no-toc`; when both are given, the
  later one wins.
- A "no effect" warning when `--required-only` is combined with `--detail basic`
  or `--detail summary`, matching the existing `--include-schemas`/`--include-examples`
  warnings.
- `vimanam completions <SHELL>` subcommand printing bash/zsh/fish/PowerShell/Elvish
  completion scripts to stdout (#41).
- A spec hygiene report, appended after the documentation and separated by a
  horizontal rule, that counts and lists operations missing a description,
  `operationId` or documented responses, deprecated and untagged operations,
  duplicate `operationId`s, and parameters without a description. It covers the
  same endpoints the documentation does (filters narrow it too). On by default;
  `--no-report` disables it (#44).
- `--stats` dry run: prints a plain-text table of visible endpoint counts and
  estimated token sizes (chars/4) per service, plus a whole-document TOTAL,
  instead of Markdown, honouring `--detail`, grouping and filter flags. Sizes
  slices before choosing `--service-filter`/`--detail`/`--max-tokens`. Conflicts
  with `-o` and `--max-tokens`; the hygiene report is never included (#42).
- `vimanam diff <OLD> <NEW>` subcommand comparing two versions of a spec.
  Endpoints are matched by method and path, parameters by name and location,
  responses by status code; request and response bodies are compared as fully
  resolved schemas, so a change behind a shared `$ref` is reported on every
  endpoint that references it. Each change is classified as breaking,
  non-breaking or needing review; `--fail-on-breaking` exits 3 when a breaking
  change is found, `--report` appends hygiene-count and token-estimate deltas,
  and `-o` writes the report to a file (#45).

### Changed

- Output now ends with the spec hygiene report unless `--no-report` is given.
  The report is not counted against `--max-tokens`, so pass `--no-report` when
  the whole output must fit the budget (for example when feeding it to an LLM).

### Fixed

- Swagger 2.0 `schemes` is now respected when building the server URL from
  `host`/`basePath`; previously plain-HTTP specs were rendered with an assumed
  `https://` prefix.

## [1.0.1] - 2026-07-07

### Changed

- `Response` model now has a dedicated `$ref` field instead of relying on
  flattened extensions, for consistency with other ref-bearing types.
- MSRV documentation updated from 1.85 to 1.96 (actual MSRV as of 1.0.0).

This version was tagged and published as a GitHub release, but its crates.io
publish failed, so 1.0.1 never appeared on crates.io. Its code changes were
already on `main`; only the version bump was missing.

## [1.0.0] - 2026-06-30

### Added

- YAML input support: specs can now be supplied as `.yaml`/`.yml` in addition to
  `.json`, for both OpenAPI 3.x and Swagger 2.0. Format is detected by extension
  (case-insensitive) and falls back to the other parser for misnamed or
  extension-less files. YAML and JSON inputs produce byte-identical output (#4).

### Changed

- Adopted the Rust 2024 edition and raised the MSRV to 1.96.
- Replaced the deprecated `serde_yaml` dependency with the maintained `serde_norway`
  fork, which better handles YAML 1.1 quoting footguns (the "Norway problem").

### Security

- All GitHub Actions across CI and the dist release workflow are now pinned to full commit
  SHAs, and a `pin-check` CI job enforces it. dist does not SHA-pin its generated workflow, so
  `release.yml` is hand-pinned after generation; re-running `dist generate` reverts the pins
  (the `pin-check` job catches it).

## [0.6.0] - 2026-06-26

### Added

- Release automation via [`dist`](https://github.com/axodotdev/cargo-dist). Each `v*`
  tag now also publishes shell + PowerShell install scripts and a Homebrew formula
  (`brew install noemaforge/tap/vimanam`), and `cargo binstall vimanam` works against
  the released binaries — alongside the existing crates.io publish and prebuilt
  archives (#32, #25, #26).
- `aarch64-unknown-linux-gnu` (ARM64 Linux) release binaries.

### Changed

- Release archives are now `.tar.xz` named `vimanam-<target-triple>` (dist's
  convention) and additionally bundle `CHANGELOG.md`; previously `.tar.gz` named
  `vimanam-<version>-<target-triple>`. Checksums (`.sha256`) and a combined
  `sha256.sum` are still published.
- crates.io publishing moved from the old hand-rolled release workflow to a dedicated
  `publish-crate.yml`, since `dist` does not publish to crates.io.

## [0.5.1] - 2026-06-24

### Fixed

- Parameters given as a `$ref` (`#/components/parameters/...`) are now resolved
  during parsing; previously such specs failed to parse entirely because the
  bare `$ref` parameter carries no `name`/`in` (#48)
- Path items given as a `$ref` (`#/components/pathItems/...`) now contribute
  their operations instead of being silently dropped; an unresolvable path-item
  reference is logged and skipped (#50)
- OpenAPI 3.1 `type` arrays (e.g. `["string", "null"]`) now parse instead of
  failing; multiple non-null members render as a pipe-separated union such as
  `string | integer` (#51)
- Operations missing a `responses` object no longer abort the entire parse (#56)
- An operation-level parameter now overrides a path-level one of the same
  `(name, in)` instead of both rendering as duplicate rows (#54)
- Operations tagged with a value not in the declared `tags` list now get their
  own service section instead of being silently reassigned to the first service;
  service extraction is also `$ref`-aware so tags inside referenced path items
  are seen (#60)

### Changed

- Release artifacts are now compressed archives instead of bare binaries:
  `.tar.gz` for Linux/macOS and `.zip` for Windows, named
  `vimanam-<version>-<target-triple>` (cargo-binstall-friendly) and bundling the
  binary, `README.md`, and `LICENSE`. Each archive ships with a matching
  `.sha256` checksum, which downstream package managers need to verify
  downloads (#24)

## [0.5.0] - 2026-06-22

### Added

- `--include-examples` is now implemented: at `--detail full` it renders request
  and response examples as fenced JSON blocks, pulling from media-type `example`
  and `examples` and resolving `$ref`s into `components/examples`. It previously
  printed only a placeholder (#6)
- `--group-by path` groups endpoints by path, emitting one section per path with
  its methods listed underneath, in spec order (#8)
- `--max-tokens <N>` fits output to a token budget: it renders at the requested
  `--detail` level and, if the estimated token count (a chars/4 heuristic) is
  over budget, steps the detail level down (full → standard → basic → summary)
  until it fits, reporting any reduction on stderr (#7)

### Changed

- The `examples` maps on media types and `components.examples` switched from
  `HashMap` to `IndexMap`, so rendered examples preserve spec order and keep the
  output-determinism guarantee

### Fixed

- `--required-only` now also drops parameters whose `required` is unspecified,
  not only those explicitly marked `required: false`
- A `requestBody` given as a `$ref` (`#/components/requestBodies/...`) is now
  resolved during parsing; previously such specs failed to parse entirely
  because the referenced body carries no inline `content`

### Internal

- The ~1200-line `markdown.rs` was split into a `markdown/` module (`views`,
  `endpoint`, `schema`, `examples`) behind the unchanged `generate_markdown`
  entry point, and shared preamble, endpoint-filter, HTTP-method-list, and
  JSON-pointer helpers were de-duplicated. No behavior change.
- `Example` and `MediaType` gained `#[serde(flatten)]` extension maps, so
  unknown vendor (`x-*`) fields are preserved rather than dropped, matching the
  other model structs.

## [0.4.0] - 2026-06-16

### Fixed

- Fatal errors are now printed to stderr regardless of the `RUST_LOG` setting,
  instead of being silently swallowed when logging was not enabled (#14)
- `--method-filter` is now case-insensitive; methods are stored uppercase, so a
  lowercase value such as `--method-filter get` previously matched nothing and
  silently produced empty output (#13)
- `--service-filter` is now case-insensitive, for the same reason (#19)
- `clean_for_id` now collapses runs of 3+ consecutive separators into a single
  dash, so anchor IDs derived from inputs like `a///b` are clean (#15)
- The `## Authentication` section is now emitted in spec order and is
  deterministic across runs; `security_schemes` switched from `HashMap` to
  `IndexMap`, and `serde_json`'s `preserve_order` feature keeps OpenAPI 2.0
  `securityDefinitions` in declaration order rather than alphabetical (#16)
- The table of contents and body sections now share one endpoint ordering in
  every view, so TOC anchor links always point to the corresponding section in
  document order (#18)

### Changed

- Schema composition variant indices (`allOf`/`oneOf`/`anyOf`) are now 0-based
  (`allOf[0]`, `allOf[1]`, ...) to match JSON Pointer/jq conventions (#21)

### Performance

- `$ref` resolution no longer re-serializes the entire spec on every reference;
  the spec is serialized to JSON once per parse, making `$ref`-heavy large specs
  significantly faster (#17)

### Internal

- `--group-by` is no longer wrapped in a misleading `Option` (it always has a
  clap default), removing an unreachable fallback branch (#20)

## [0.3.0] - 2026-06-15

### Added

- Schema expansion at `--detail full --include-schemas` (#5): the `Schema` model
  now captures `title`, `description`, `format`, `properties`, `items`,
  `required`, `allOf`/`oneOf`/`anyOf`, `enum`, `nullable`, and
  `additionalProperties`, and request/response schemas are rendered as nested
  field tables instead of a one-line type or reference name. `$ref`s are
  resolved against `components.schemas` (OpenAPI 3) and `definitions`
  (OpenAPI 2), with cycle detection and a depth guard so self-referential
  schemas terminate cleanly

### Changed

- `--detail full --include-schemas` output format: request/response schemas now
  render as `| Field | Type | Required | Description |` tables instead of the
  previous single-line `// Schema type:` / `// Reference:` comment

## [0.2.2] - 2026-06-11

### Added

- `--version` / `-V` flag reporting the crate version (#3)
- crates.io publishing: registry metadata (keywords, categories) and an
  automated `cargo publish` job on release tags (#10)
- This changelog; release notes are now generated from it

## [0.2.1] - 2026-06-11

### Fixed

- Optional request bodies (no `required: true`) are now documented; they were
  previously dropped from the parameter table entirely, and the Required
  column now reflects the spec instead of always saying Yes
- Output is deterministic: `paths`, `responses`, and `content` preserve spec
  order via `IndexMap`, so identical inputs produce byte-identical Markdown

### Added

- Integration test suite (14 tests) with OpenAPI 2.0 and 3.0 fixtures,
  including determinism and request-body regression tests
- Working `--flat` grouping (previously a placeholder)
- CI workflow: fmt, clippy, and tests on stable, plus an MSRV (1.85) build
- README section on preparing API context for LLMs
- Doc comments across modules

### Changed

- Dependencies updated (clap 4.6, env_logger 0.11, indexmap 2.14, and others);
  `rust-version = "1.85"` declared
- Release workflow modernized: SHA-pinned actions, `dtolnay/rust-toolchain`,
  and `gh` CLI instead of deprecated/archived actions

### Removed

- Unimplemented flags: `--format`, `--template`, `--group-by path|tag`
- Unused dependencies `thiserror` and `path-clean`

## [0.2.0] - 2025-03-18

### Added

- OpenAPI 3.0 support (#1): `openapi` version field, `servers`, `components`,
  `requestBody`, and security schemes

## [0.1.1] - 2025-03-07

### Added

- macOS ARM64 release binaries

## [0.1.0] - 2025-03-07

### Added

- Initial release: OpenAPI 2.0 (Swagger) JSON to Markdown with grouping,
  filtering, sorting, and detail levels

[Unreleased]: https://github.com/noemaforge/vimanam/compare/v2.9.0...HEAD
[2.9.0]: https://github.com/noemaforge/vimanam/compare/v2.8.0...v2.9.0
[2.8.0]: https://github.com/noemaforge/vimanam/compare/v2.7.1...v2.8.0
[2.7.1]: https://github.com/noemaforge/vimanam/compare/v2.7.0...v2.7.1
[2.7.0]: https://github.com/noemaforge/vimanam/compare/v2.6.0...v2.7.0
[2.6.0]: https://github.com/noemaforge/vimanam/compare/v2.5.0...v2.6.0
[2.5.0]: https://github.com/noemaforge/vimanam/compare/v2.4.0...v2.5.0
[2.4.0]: https://github.com/noemaforge/vimanam/compare/v2.3.0...v2.4.0
[2.3.0]: https://github.com/noemaforge/vimanam/compare/v2.2.0...v2.3.0
[2.2.0]: https://github.com/noemaforge/vimanam/compare/v2.1.0...v2.2.0
[2.1.0]: https://github.com/noemaforge/vimanam/compare/v2.0.0...v2.1.0
[2.0.0]: https://github.com/noemaforge/vimanam/compare/v1.7.0...v2.0.0
[1.7.0]: https://github.com/noemaforge/vimanam/compare/v1.6.0...v1.7.0
[1.6.0]: https://github.com/noemaforge/vimanam/compare/v1.5.0...v1.6.0
[1.5.0]: https://github.com/noemaforge/vimanam/compare/v1.4.2...v1.5.0
[1.4.2]: https://github.com/noemaforge/vimanam/compare/v1.4.1...v1.4.2
[1.4.1]: https://github.com/noemaforge/vimanam/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/noemaforge/vimanam/compare/v1.3.0...v1.4.0
[1.3.0]: https://github.com/noemaforge/vimanam/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/noemaforge/vimanam/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/noemaforge/vimanam/compare/v1.0.1...v1.1.0
[1.0.1]: https://github.com/noemaforge/vimanam/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/noemaforge/vimanam/compare/v0.6.0...v1.0.0
[0.6.0]: https://github.com/noemaforge/vimanam/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/noemaforge/vimanam/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/noemaforge/vimanam/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/noemaforge/vimanam/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/noemaforge/vimanam/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/noemaforge/vimanam/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/noemaforge/vimanam/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/noemaforge/vimanam/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/noemaforge/vimanam/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/noemaforge/vimanam/releases/tag/v0.1.0
