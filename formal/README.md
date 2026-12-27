# Formal models of the `diff` rules

A small Lean 4 development. It models the OpenAPI rule table behind
`vimanam diff` (below) and the protobuf rules (see "The protobuf rules").
The OpenAPI model covers the rule table behind `vimanam diff`
(`diff::severity` in `src/diff/severity.rs`) and proves its direction guarantees:
what a change to a request or response schema does to existing clients. The
rule table is where Vimanam's costliest `diff` bugs were (#169: 62 Breaking
findings on a real OpenAI diff, 4 of them real), and it is small and
table-shaped, so it is the first thing worth modelling.

Lean only: no Mathlib, no Lake dependencies, toolchain pinned in
`lean-toolchain`. `lake build --wfail` must pass with no `sorry`, and every
theorem must rest on Lean's standard axioms alone.

```bash
cd formal
lake build --wfail                     # the proofs
lake exe oracle                        # regenerate oracle/*.json
../scripts/formal/check-axiom-audit.sh # every theorem audited, standard axioms only
../scripts/formal/check-oracle.sh      # committed vectors match the models
```

```bash
cargo test --lib formal_oracle         # replay the vectors through the Rust
python3 -I scripts/formal/check-model-drift.py
```

## Layout

| Path | What it is |
| --- | --- |
| `VimanamProofs/Severity.lean` | The table encoding only: `severity`, the request and response schema tables, `became`, and the pointer grammar (`Node`, `locate`, `under_not`). Re-reading the Rust touches this file. |
| `VimanamProofs/Direction.lean` | The specification (`effect`, `noop`) and the direction theorems over `Severity.lean`. Reads no Rust of its own. |
| `VimanamProofs/Alignment.lean` | Where the direction of a changed `type` and of a member of `anyOf`, `oneOf` or `allOf` comes from (#281, #282, #283), and what the evidence beside a change (`Evidence`) does to a verdict. Reads no Rust of its own. |
| `VimanamProofs/Bounds.lean` | What a changed bound (`minimum`, `maxLength`, `multipleOf`, `pattern`, ...) does to the values accepted, which keywords report it, and the theorems about both (#284). The Rust is `src/diff/bounds.rs`. |
| `VimanamProofs/EnumReport.lean` | What `diff_values` reports for an `enum` keyword, and the direction theorems for the verdicts it then gets. |
| `VimanamProofs/EnumConst.lean` | `enum` and `const` of one schema object as the value set they admit together (#261): the two comparison modes, and the theorems that a respelling is silent and no real change is hidden. |
| `VimanamProofs/NullBranch.lean` | When the `nullable` keyword is skipped because both sides positively admit `null` (#266), proved sound whatever the other keywords decide, with the first, unsound version of the rule as a finding. |
| `VimanamProofs/Security.lean` | The comparison of two effective `security` requirements (`src/diff/security.rs`, `src/diff/security/`, #280), proved against what lets a caller in. |
| `VimanamProofs/History.lean` | The pre-#175 tables and reporting, and the findings they violate. Reads no current Rust. |
| `VimanamProofs/Protobuf.lean` | The protobuf rules (`src/contract/protobuf.rs`): the rule table, the composite diff on a fragment of protobuf, and the `--breaking` gate. Re-reading the Rust touches this file. |
| `VimanamProofs/ProtobufCompat.lean` | The specification (wire and source hazards) and the theorems over `Protobuf.lean`. Reads no Rust of its own. |
| `VimanamProofs/RefDiff.lean` | The `$ref`-aware schema diff reference model (#181). Imports the parts below and defines nothing; its module doc is the specification. See "Reference semantics of `$ref` diffs". |
| `VimanamProofs/RefDiffJson.lean` | The model's JSON value `J`, its compact rendering, and the JSON Pointer token codec. |
| `VimanamProofs/RefDiffSchema.lean` | `schemaNorm`/`parsesAsSchema` (`models::Schema` as the Rust reads it, #188; the 3.1 typed fields and a boolean schema, #167) and `canon` (`canonicalize_schema_value`). |
| `VimanamProofs/RefDiffRefs.lean` | `refKey?` (a component name, or an RFC 6901-encoded local pointer) and `pointerSegments?`, `Side`, `side` (components and the pointer targets a document references, #167), and `merge`. |
| `VimanamProofs/RefDiffInline.lean` | Inlining outside the schema grammar within a limit: `Side.inline`, `Side.inlineWithin`, `certified` and the decision for one position, `settle`. |
| `VimanamProofs/RefDiffInlineProofs.lean`, `VimanamProofs/RefDiffInlineWalk.lean` | The theorems over it and over how the walk carries it out: the limits lose no change, no change found below them is altered, and the work is bounded. Read no Rust of their own. |
| `VimanamProofs/RefDiffAlign.lean` | How the members of a composition are paired, when a schema is compared with one member of a union, and which members of a `oneOf` overlap no other (#281, #283). |
| `VimanamProofs/RefDiffAlignProofs.lean` | The theorems over the pairing. Reads no Rust of its own. |
| `VimanamProofs/RefDiffBounds.lean` | The bounds of two schema objects as the walk reads them: numbers, types, formats, and what an overlay or an open `$ref` leaves of the comparison (#284). |
| `VimanamProofs/RefDiffOverlay.lean` | When a keyword beside a `$ref` replaces a different one of its target, so that it is not certain what is in force, and which bounds are then reported although the comparison says nothing of them (#284). The Rust is `src/resolve/overlay.rs`. |
| `VimanamProofs/RefDiffWalk.lean` | `Ch`, `Hop`, `Out` and the three-rule comparison walk `go`, with `plain`, `setCmp`, `expand` and `suppress`. |
| `VimanamProofs/RefDiffUses.lean` | Endpoint matching over the Paths Object and the Webhooks Object (#167), parameter pairing, bodies, responses, the direction inversion a webhook needs, and media-type matching (#154). |
| `VimanamProofs/RefDiffViews.lean` | `Rec` and its verdict, the grouped and per-path views, the removal overlay, and `pointer_matches_inline` (the `$ref` pointer analogue of `component_matches_inline`, which is why it imports `Direction.lean`). |
| `VimanamProofs/RefDiffGuards.lean` | Every `#guard` of the reference model, one block per topic. |
| `VimanamProofs/Audit.lean` | `#print axioms` for every theorem. |
| `OracleExport/` | `lake exe oracle`: writes `oracle/*.json` from the model definitions (`Severity.json`, `Security.json`, `Protobuf.json`, `Removal.json`). `lake exe refdiff`: evaluates `RefDiff.lean` on spec pairs. |
| `refdiff/cases/`, `refdiff/expected/` | Fixed spec pairs for the `$ref` model (#182's review-round repros `r1`–`r3`, #185's `r4`–`r5`, including 62- to 66-hop alias chains around the 64-hop cap) and the model's pinned grouped output on them. |
| `refdiff/allowlist.json` | The known disagreements `refdiff-harness.py --ci` accepts. |
| `refdiff/negative/` | Cases and record corruptions (`checks.json`) that `--ci` must reject, run by `scripts/formal/check-refdiff-negative.sh`. |
| `oracle/` | The committed oracle vectors. |
| `models.toml` | Which Rust each model reads, with a fingerprint of it. |

## How the models are written

The definitions are the Rust, rule for rule and in the Rust's match order:
`requestRule` is the `match` of `request_schema_severity`, `Node.child` is
`Node::child`, and so on. Each model file opens with a header that says which
Rust it covers, how values are abstracted, and its boundary: what it does not
cover, so that silence is not read as a guarantee.

The guarantees are stated against a specification that does not come from
the table. `effect l k` says, from JSON Schema semantics alone, whether a
change of kind `k` at location `l` narrows or widens the set of instances the
schema admits: a `required` member added narrows; an `enum` member added
widens; a whole `enum` keyword added narrows (an absent `enum` admits every
value); `nullable` (default `false`) and `additionalProperties` (default
`true`) move with their effective value. A `type` that changed has the direction of its two
sets of types, a member of a composition that came or went the one its
keyword gives it, and a bound the one its move has (`Kind.rebounded`; `Bounds.lean`
says which move that is). Properties have no direction there. A table theorem then says, for example, that every change
`effect` calls a narrowing is Breaking on the request side.

`effect` gives a direction to those changes only. Every other change has
none. The tables rate a whole `type` keyword that came or went and property
additions/removals by convention (a `patternProperties` entry counts as a
property), and so an `allOf` member that declares properties; everything
else falls through to Review (`Location::Other`, `_ => Review`), even where
JSON Schema would call it a narrowing or a widening. For example:
a `pattern` that became another one, `format`, `readOnly`, `writeOnly`, `prefixItems`, `contains`, `propertyNames`,
`dependentRequired`, `if`/`then`/`else`, `unevaluated*`,
`additionalProperties` between a boolean and a schema, `items` shape, a whole
`allOf`/`oneOf`/`anyOf` that came or went where no member stands for the schema,
and `default`. A `const` has rows of its own, which `EnumConst.lean` justifies.
The parser normalises a 3.1 `type` array before comparison: `type: ["string"]` folds to
`"string"` and reports nothing, while adding `"null"` folds to
`nullable: true`, which the `nullable` rows (and `effect`) rate Non-breaking
for a request and Breaking for a response. So "every narrowing" in a theorem
below means every narrowing `effect` recognises; the others are left to a
human as Review.

Every theorem states a property of named Rust behaviour, and its doc comment
says which in one sentence. Lemmas that only serve proofs (`forall_of_check`,
`locateGo_append`, ...) are used by a proof. The finite tables are proved by
`decide` over every location and change kind (`forall_of_check`), then lifted
to pointers through `locate` and `under_not`; nothing uses `native_decide`.

## What is proved

**493 theorems, and they are not one kind of guarantee.** A reader deciding
whether the model covers their concern needs to know which is which, so the
count is always split:

| Kind | Count | What it is |
| --- | --- | --- |
| Specification theorems | 195 | A property stated from *outside* the code: the direction guarantees over `effect` and `boolSchemaEffect` (requests are contravariant, responses covariant, no narrowing silently accepted), `EnumReport`'s reporting of an `enum` keyword, the protobuf wire and source hazards, the removal overlay, the pointer analogue of `component_matches_inline`, what a security requirement lets in (`Security.lean`), what a set of types and a composition accept (`Alignment.lean`), what a bound accepts and that a report says so (`Bounds.lean`), that the pairing of members compares none twice and that members told apart share no value (`RefDiffAlignProofs.lean`), and the inlining limit of the `$ref` model (sound, exact below the limit, bounded) and what it leaves out of a schema and of data. These can be false, and that is the point: they are written from JSON Schema or protobuf semantics, not from the table. |
| Table pins | 35 | A `decide`-proved restatement of a row of a rule table: `removal_breaking_addition_not`, `parameter_schema_is_request`, `parameter_required_like_schema_required`, `operation_id`, the four media-type rows and their swap, `named_type_issue204`, `doc_rows`, `security_rows`, `name_rows`, `nullable_reference`, nine rows for types and members in `Alignment.lean`, and in `Bounds.lean` four rows and `bound_keywords`. A pin fails when the row moves, which is worth having, but it cannot disagree with the table, because it *is* the table. |
| Findings | 11 | `History.lean`: statements about a superseded table that the current one violates (#169, #175, #184), and the two in `NullBranch.lean` (#266: `migration_was_breaking`, and `firstRule_unsound`, the rule as first written for that fix). They are the evidence that the guarantees above are not vacuous. |
| Proof lemmas | 252 | The machinery: membership over the finite tables (`forall_of_check`, `forall_of_check_at`), the pointer-grammar append lemmas, the class-table facts the direction theorems split on, the protobuf fragment's well-formedness, the choice behind `assignable`, and the induction behind the inlining certificate. |
| **Total** | **493** | |

`Direction.lean`, over the table in `Severity.lean` (`diff::severity`, `request_schema_severity`,
`response_schema_severity`, `locate`, `under_not`, `schema_position`):

| Theorem | Rust behaviour |
| --- | --- |
| `request_narrowing_breaking` | Requests are contravariant: every change `effect` calls a narrowing of what a client may send is Breaking, unless under `not`. |
| `request_widening_not_breaking` | No change `effect` calls a widening of what a client may send is Breaking. |
| `response_widening_not_nonBreaking` | Responses are covariant: no change `effect` calls a widening of what a server may return is Non-breaking (it is Breaking or Review). |
| `response_narrowing_not_breaking` | No change `effect` calls a narrowing of what a server may return is Breaking (the #169 rule). |
| `effect_swap` | Swapping old and new flips every change's direction (the specification is symmetric). |
| `request_swap` | A Breaking request change with a direction, or a property removal, is Non-breaking with old and new swapped; `type` and `additionalProperties` are the exceptions. |
| `response_swap` | A Breaking response change with a direction, or a property removal, is Non-breaking swapped. |
| `not_is_review` | Every change at or beneath a `not` keyword is Review in both tables. |
| `property_named_like_a_keyword` | A property called `type`, `enum`, `not`, `required`, ... is classified as a property, and does not count as `not` (the #45 review bug). |
| `enum_keyword_added` | A whole `enum` keyword appearing: request Breaking, response Non-breaking. |
| `request_boolSchema_narrowing_breaking`, `request_boolSchema_widening_not_breaking` | The assertion-class rows are contravariant too: a schema position that starts accepting nothing is Breaking, and one that stops accepting nothing is never Breaking, whatever the spelling. |
| `response_boolSchema_narrowing_not_breaking`, `response_boolSchema_widening_not_nonBreaking` | A response class change is never Breaking and never silently Non-breaking (#169 at the class layer). |
| `boolSchema_class_pair_is_the_only_rated_one` | The record shape decides which rule applies: a `changed` record with both sides present and neither `never` is never a class pair (the keyword rows decide it at every position), and a one-sided record is a class pair only at `additionalProperties`. |
| `additionalProperties_class_rows` | The five `additionalProperties` rows of `docs/openapi-31.md`: became *never* Breaking/Review, left *never* Review in both columns, a one-sided record at *any* Non-breaking in both, at a constraint Review, and a two-sided pair not a class pair. |
| `webhook_body_is_response`, `webhook_response_is_request` | A webhook's body and parameter schemas are rated by the response table and its responses by the request table (#167). |
| `webhook_parameter_requiredness` | A webhook parameter's requiredness rows invert: newly required is Non-breaking, newly optional Breaking, and removing one or moving its location stay Breaking. |
| `webhook_structural_rows_unchanged` | Every structural row that is not one of those two is the same on both surfaces, media types included. |
| `enum_keyword_removed` | A whole `enum` keyword disappearing: request Non-breaking, response Review. |
| `request_review_only_when_undirected` | Every (location, change) pair with a direction has a Breaking or Non-breaking request verdict, except relaxing `additionalProperties` (Review). |
| `response_review_only_when_undirected` | The response table falls through to Review only under `not`, without a direction, on a widening, or on `additionalProperties` (no row). |
| `parameter_schema_is_request` | Table pin: parameter schemas use the request table. |
| `parameter_required_like_schema_required` | A parameter's `required` flag is rated like a `required` schema member. |
| `removal_breaking_addition_not` | Table pin: removing or moving an endpoint, removing a parameter or response code, or moving a parameter is Breaking; adding an endpoint, response code or optional parameter is Non-breaking. |
| `operation_id` | Table pin: only gaining an `operationId` is Non-breaking. |
| `media_type_removal_breaking_addition_not` | Removing a request or response media type (#154) is Breaking, adding one is Non-breaking: never Review, so the gate always decides it. |
| `request_media_type_like_enum_member` | A request media type is rated like a request `enum` member: the server accepts a set, and narrowing it breaks senders. |
| `response_media_type_like_property` | A response media type is rated like a response property: a client negotiates it with `Accept` and relies on it. |
| `response_media_type_not_like_enum_member` | The deliberate asymmetry: unlike a response `enum` member (#169), a removed response media type is Breaking. |
| `media_type_swap` | Swapping old and new turns each media-type verdict into its opposite, in both directions. |
| `component_follows_direction` | `ComponentSchemaChanged` (#181) with a plain reach uses the table of its direction, so every theorem above holds for component changes too. |
| `named_type_issue204` | An unused named type remains Review; an exactly matched response use inherits Non-breaking, and mixed use verdicts use the strictest. |
| `component_negated_review` | `ComponentSchemaChanged` reached through `not` (`negated`) is Review. |
| `failClosed_never_review`, `failClosed_plain`, `failClosed_keeps_classified` | A change that fails closed (`diff::FailClosed`: inside a `definitions` entry that does not deserialise, #188, or at or beneath a one-sided `$ref` refused past the expansion budget or chain cap, #187) is never Review (`failClosed` makes Review Breaking); without the flag nothing changes, and a Breaking or Non-breaking verdict always stands. |
| `component_matches_inline` | Reporting a component change once gives each occurrence's verdict: for a `$ref` in schema position at `pre` (not under `not`), the change at component pointer `p ≠ []` gets the verdict the inlined change at `pre ++ p` gets. |
| `component_negated_matches_inline` | A reach through `not` agrees with inlining: the inlined change under `not` is Review, as the `negated` component change is. |
| `pointer_matches_inline` | The same for a local JSON Pointer (#167): a `$ref` in schema position at `pre`, not under `not`, is compared as a pointer **pair**, and the verdict that pair's record gets is the verdict the same change inlined at `pre ++ p` gets. Stated over the pair, so the owner is the pointer key and not the component containing it. |
| `retarget_matches_inline` | A retarget record is Review, and its inlined form at a schema position is Review too: a `$ref` pointed at another component changes a reference, which no keyword names. |
| `request_noop_breaking`, `request_noop_breaking_witness` | Finding (open), see below. |
| `response_noop_breaking`, `response_noop_breaking_witness` | Finding (open), see below. |

`EnumReport.lean` (`diff_values` on an `enum` keyword, then `severity`):

| Theorem | Rust behaviour |
| --- | --- |
| `response_widening_flagged` | Whenever the new `enum` admits a value the old one did not, some reported response change is not Non-breaking, including deleting the whole keyword. |
| `request_narrowing_breaking` | Whenever the old `enum` admitted a value the new one does not, some reported request change is Breaking, including introducing the keyword. |
| `request_widening_not_breaking` | When the new `enum` admits everything the old one did, no reported request change is Breaking. |
| `member_added`, `member_removed` | The verdicts of one member added or removed, at any member. |

`EnumConst.lean` (`diff_values` on `enum` and `const` together, #261). `admits`
is the meaning of the two keywords and mentions neither comparison mode:

| Theorem | Rust behaviour |
| --- | --- |
| `sets_silent_iff` | When the sides use different keywords, or a side writes both, nothing is reported exactly when the two sides admit the same values. |
| `request_narrowing_breaking` | In either mode, a value the old keywords admitted and the new ones refuse yields a Breaking request record. |
| `response_widening_flagged` | In either mode, a value only the new keywords admit yields a response record that is not Non-breaking. |
| `sets_request_widening_not_breaking`, `sets_response_narrowing_nonBreaking` | In value-set mode a pure request widening is never Breaking and a pure response narrowing is Non-breaking throughout. |
| `enum_to_const_silent`, `const_to_enum_silent`, `redundant_const_silent` | The three #261 reports. |

`NullBranch.lean` (`diff_values` on the `nullable` keyword, #266). `u` is what
the unmodelled keywords decide about `null`, quantified over:

| Theorem | Rust behaviour |
| --- | --- |
| `skip_sound` | When both sides positively admit `null`, both admit it whatever the other keywords decide, so the skipped record said nothing. |
| `alone_is_positive` | A `null` branch that is known to be the only one of its `oneOf` that accepts `null` makes the side accept it, like one of an `anyOf`. |
| `weak_skip_is_reported` | When the keyword is skipped on the strength of a one-sided `oneOf` branch that may not be the only one to accept `null`, something at the `oneOf` is reported in both directions. |
| `null_change_reported` | If `null` could be admitted on one side and refused on the other, the keyword keeps its own row or the pair carries that Review record. |
| `dropped_nullable_still_breaking` | `nullable: true` dropped with no `null` branch on the new side is still reported. |
| `strict_difference_is_visible` | Under the OpenAPI 3.0.3 reading (`nullable` only lifts a `type` in the same object) a skipped pair that differs about `null` differs in which other keywords it writes, so their rows report it. |
| `migration_silent`, `migration_back_silent`, `oneOf_migration_review` | The 3.0 ↔ 3.1 wrapper migration reports no `nullable` change; spelled with `oneOf`, it is left to review. |

The nullable model assumes, and says so, that its list of keywords that can
reject `null` is complete and that `nullable: true` admits `null` whatever its
siblings say. Both models describe one schema object as it is in force; at the
root of a component reached through a `$ref` with sibling keywords that object
is the overlay, and the Rust turns a rule off there when the overlay writes a
keyword it reads
(`RespelledRule::voided_by`; harness cases `r12-overlay-*`).

Both models are replayed through the Rust (`EnumConst.report`: 576 pairs;
`NullBranch.report`: 6,275 pairs, in `oracle/Severity.json`).

`Security.lean`, over `src/diff/security.rs` and the definitions and requirements
in `src/diff/security/` (#280). `Satisfies c r` says that
the caller `c`, a list of credentials with scopes, meets some alternative of the
requirement `r`; it does not refer to the comparison. A credential is one for a
scheme, and the name says which: `LetsInOld` and `LetsInNew` read both
requirements in the names of the old document, where `origin` gives a new name
the old one of the same scheme.

| Theorem | Rust behaviour |
| --- | --- |
| `origin_justified` | `origin` changes a name only for a rename: each document declares its own name and neither declares nor uses the other one, the definitions are complete and the same in every field, compared or not, and no third name fits. |
| `other_name_refused` | A name that either document declares beside the other one is another scheme, whatever its definition. |
| `used_name_not_renamed` | A name that any requirement of the other document uses, declared there or not, is not renamed for certain. |
| `fareSides_accepted_iff`, `fareSides_back_accepted_iff` | The comparison accepts exactly when every caller that satisfies the one requirement satisfies the other. |
| `unclear_iff`, `unclear_length` | An alternative counts as perhaps met exactly when each scheme that it asks for can have one of its own among those that the caller sends, so one credential never stands for two. |
| `path_nonBreaking_sound` | A Non-breaking security change leaves every old caller in. |
| `path_breaking_witness` | A Breaking one turns some old caller away. |
| `unreported_iff` | Nothing is reported exactly when both requirements let the same callers in. |
| `webhook_nonBreaking_sound`, `webhook_inherited_not_breaking` | For a webhook the provider is the caller, so old and new are swapped, and a requirement inherited from the document is never Breaking. |
| `drop_absorbed_old`, `drop_absorbed_new` | An alternative that asks for more than another one can be dropped before comparing. |
| `fareSides_eq` | Comparing scheme by scheme gives the same answer as comparing with every combination of flows written out, which is what the other theorems are about. |
| `satisfies_expand` | Writing an OAuth 2.0 scheme out per flow keeps its meaning. |

A Review verdict (another token URL, a scheme one side does not define, several
schemes renamed at once, or one whose other fields changed too or whose name was
in use on both sides) makes no
claim: `Satisfies` does not let such a caller in, and the documents do not say.

`Alignment.lean`, about the rows of `Severity.lean` for sets of types and members of
a composition (#281, #282, #283). A member is any predicate over any type of
values, so these say what the rows rest on, not what the Rust finds in a schema:

| Theorem | Rust behaviour |
| --- | --- |
| `retype_lossless`, `retype_gainless` | What a changed `type` carries is exact: no loss when every value the old names accept is accepted now, no gain when none is new. |
| `request_retype`, `response_retype` | A changed `type` is Non-breaking for a request exactly when nothing it accepted is refused now, for a response exactly when nothing new is accepted, and Breaking otherwise. |
| `members_reordered` | The order of the members of `anyOf`, `allOf` and `oneOf` means nothing. |
| `single_member` | A composition of one member is that member. |
| `repeated_member`, `oneOf_repeated_refuses` | A repeated member adds nothing to `anyOf` and `allOf`, and makes `oneOf` refuse everything it accepts. |
| `anyOf_add_widens`, `anyOf_add_only_member`, `allOf_add_narrows`, `allOf_add_any` | One more member of an `anyOf` accepts no less, and what it accepts more the member accepts; one more member of an `allOf` accepts no more. |
| `oneOf_add_widens`, `oneOf_member_widens` | The same for `oneOf` when the member overlaps no other. |
| `oneOf_add_may_narrow`, `oneOf_member_may_narrow` | And not otherwise, with a witness. |
| `overlap_not_nonBreaking` | Where members may overlap and that matters, no verdict is Non-breaking. |
| `overlap_never_milder` | Overlap never turns Breaking into something milder. |
| `overlap_recorded_when_it_matters` | Where the Rust leaves `may_overlap` out of the record the verdict is the same with it. |
| `unclear_not_nonBreaking`, `unclear_recorded_when_it_matters` | The same two for `siblings_unclear`: a bound beside a `$ref` where it is not certain what is in force. |
| `requestRule_narrows_evidence`, `responseRule_widens_evidence` | No evidence makes a narrowing Non-breaking for a request, or a widening for a response, but that a member of an `allOf` accepts everything after all. |
| `null_member_added`, `null_member_removed`, `member_removed` | A `null` that is newly returned, or may no longer be sent, is Breaking, unless the other side accepts it too (Review). |
| `null_accepting_member_added` | It is Breaking however the added member comes to accept `null` (`acceptsNull`). |
| `unevaluated_member`, `unevaluated_removed_may_narrow` | A member of an `allOf` that an `unevaluated*` keyword may read is never Non-breaking to remove from a request or to add to a response; the witness is why. |
| `asserting_nothing` | A member of an `allOf` that refers to a schema that accepts everything is rated like one that says so itself. |

`Bounds.lean`, about the limits that `src/diff/bounds.rs` compares (#284). An instance
is a number, or the length or size of one:

| Theorem | Rust behaviour |
| --- | --- |
| `tightened_rows`, `loosened_rows`, `both_rows`, `unclear_rows` | The four rows of a bound. |
| `threshold_spec` | The threshold read from `minimum` and `exclusiveMinimum`, in either spelling, accepts what the two keywords accept together. |
| `atInteger_spec`, `clamp_spec` | Rounding to integers changes nothing for an integer, and the limit of a `format` nothing for an instance that the format accepts. |
| `relate_same_iff`, `relate_tightened_iff`, `relate_loosened_iff` | Two thresholds are the same exactly when they accept the same instances, and one is tightened or loosened exactly when instances were lost and none came, or the reverse. |
| `multiple_spec`, `multipleAtInteger_spec` | A `multipleOf` loses nothing exactly when it divides the old one, and among integers the reduced divisor accepts the same ones. |
| `numeric_report_says_whole`, `multiple_report_says_whole` | An end that was tightened or loosened as a whole is reported, and every record of it says that. |
| `nothing_is_review` | A bound that refuses nothing is Review in both directions, and any other record keeps its move. |
| `old_format_spec` | A limit that is no stricter than the old side's own together with its integer `format` refuses nothing that the old side accepted. |
| `strictest_spec` | What is chosen of the keywords beside a `$ref` and those of its target accepts what all of them accept. |
| `chosen_all` | Where the Rust says that what it chose is all there is (`is_all`), the instances it accepts are those that the siblings and the target accept. |
| `bound_keywords` | The severity table and the ends name the same keywords. |

`RefDiffOverlay.lean` has `replaces_self` (a sibling that says what its target says
replaces nothing) and `nullable_reference` (nor does the nullable reference of OpenAPI
3.0). That the four other keywords are read rightly is only replayed by the harness.

Not proved: that a `pattern` or a count is read like a number (the oracle replays
both), and anything about two different limits together, such as a `maximum` that a
`multipleOf` makes pointless.

`RefDiffAlignProofs.lean`, over the pairing of `RefDiffAlign.lean`:

| Theorem | Rust behaviour |
| --- | --- |
| `pairs_matching` | No member is compared twice. |
| `equal_first` | The first pairs are of equal members, and come before every other rule. |
| `left_over` | Two members left without a partner are neither equal nor the same `$ref`, and one of them is `{"type": "null"}`. |
| `isolated_sound`, `isolated_apart` | A `oneOf` member that the overlap test finds to be alone (`isolated`) leaves no room for a value that another member leaves room for. So, when every shape is an upper bound of what its member accepts, it is `Apart` from the others, which is what `oneOf_add_widens` and `oneOf_member_widens` suppose. **That `Side.shape` is such an upper bound is not proved**: the models do not define what a schema accepts. The harness holds the shapes to the Rust, and `align.rs` tests them row by row. |

## Findings

* `NullBranch.firstRule_unsound` (#266): the rule as first written for this fix
  looked only for a `{"type": "null"}` branch. A sibling `type: string` still
  rejects `null`, so the rule dropped a real narrowing; the rule now requires
  that no keyword that could reject `null` is written beside the branch.
* `NullBranch.migration_was_breaking` (#266): 2.7.0 reported the wrapper
  migration as `nullable: true` removed, Breaking for a request.

Against earlier tables (`History.lean`), each the guarantee above that the
old Rust violates:

* `pre175_response_narrowing_breaking` (#169): the table at `bd051f8^` rated
  a response `enum` member removal, a narrowing, Breaking. Violates
  `response_narrowing_not_breaking`.
* `round1_enum_deletion_silent` (#175, review round 1): with the #169 fix
  alone, deleting a whole response `enum` was reported member by member, each
  now Non-breaking, while the response had widened to any value. Violates
  `EnumReport.response_widening_flagged`.
* `pre175_enum_introduction_silent`: before #175, introducing an `enum` on a
  request, a narrowing, was reported as member additions, each Non-breaking.
  Violates `EnumReport.request_narrowing_breaking`.

* `pre184_request_noop_breaking`, `pre184_response_noop_breaking` (#184):
  until the fix, `became` read a removed boolean as flipping and an added one
  as a change, ignoring the keyword's default. So the request table rated
  writing `nullable: false` (already the default) and dropping
  `additionalProperties: true` (absent already means `true`) Breaking, and
  the response table dropping `nullable: false`, though none changes what the
  schema admits. Among the no-ops `noop` recognises these were the only ones;
  `pre184_witnesses` shows each. Violates `noop_never_breaking`.
  `fix184_request_only_noops` and `fix184_response_only_noops` show the fix
  changed the verdict of no-ops and of nothing else.

### No-ops (#184)

| Theorem | Guarantee |
|---|---|
| `requestRule_noop`, `responseRule_noop` | Writing or dropping `nullable` or `additionalProperties` at its default (`noop`) is Non-breaking in each table's rule. |
| `request_noop_nonBreaking`, `response_noop_nonBreaking` | The same for the whole table, at any pointer whose grammar puts the keyword there, unless under `not` (Review). |
| `noop_never_breaking` | No such no-op is Breaking, under `not` or not, in either table. |
| `issue184_repros`, `issue184_component_repros` | The three repros of #184 (request `nullable: false` added, request `additionalProperties: true` removed, response `nullable: false` removed) are Non-breaking, inline and through a shared component. |

Other no-ops are outside `noop` because the parser normalises them before
comparison: `type: "string"` to `type: ["string"]` folds to the same schema
and produces no fact at all, and adding `"null"` to a 3.1 `type` array folds
to `nullable: true`, which is rated by the `nullable` rows (Non-breaking for
a request, Breaking for a response), not by the `type` row.

### Assertion classes (#167)

A schema-position value asserts something, and its **assertion class** says
whether that something is everything (*any*: `true`, `{}`, `{"default": 5}`),
nothing (*never*: `false`, `{"not": {}}`, `{"not": true}`) or a constraint. The
class is what the table can observe of a value at a schema position, and `Val`
carries it (`anySchema`, `neverSchema`), because `.other` alone could not tell
`{}` from `{"type": "string"}` and the rule was inexpressible.

Two things follow, and the model states both. The comparison **canonicalises**
at a schema position (`true` is `{}`, `false` is `{"not": {}}`), so a respelling
produces no fact at all — that is the ordinary equality case, not a suppression
list. And the class rows rate the one change no keyword can name, a value that
becomes or leaves *never*; `boolSchemaEffect` is that specification, and the
record shape decides whether it applies (see
`boolSchema_class_pair_is_the_only_rated_one`). `schemaPosition` is the single
position predicate both halves of the model use, index rule included, and the
oracle pins it (`schemaPosition` on every `locate` vector).

### Respelled keywords (#261, #266, #284)

More equivalences read several keywords of one schema object together, which no
keyword row can do. They live in the walk (`RefDiffWalk.lean`: `respelled`,
`admittedValues`, `admitsNull`; the Rust is `value::Respelled`), and the
harness cases `formal/refdiff/cases/r12-*` pin them in both directions:

- **`enum` and `const`.** When the two sides spell their value set with
  different keywords, or a side writes a `const` beside an `enum`, each side's
  admitted set is its `enum` members narrowed to its `const`, and the two sets
  are compared as an `enum` (records at `/enum/<member>`, rated by the
  `enum_element` rows). `enum: [v]` ↔ `const: v` is therefore no fact. One and
  the same keyword on both sides keeps its own row, and a value holding a
  reference is compared as written.
- **`nullable` and a `null` branch.** When both sides positively admit `null`
  (`nullable: true`, or an `anyOf` branch that is exactly `{"type": "null"}`
  with no keyword beside it that could reject `null`: `type`, `enum`, `const`,
  `allOf`, `oneOf`, `not`, `$ref`, `if`, `$dynamicRef`, `$recursiveRef`), the
  `nullable` keyword is not walked. The composition keywords are compared
  member by member, so an `allOf: [X]` beside it rewritten as `anyOf: [X, null]`
  is no change at all. A `oneOf` branch is a weaker
  witness, because `oneOf` rejects `null` when another branch admits it too. When
  the branch is known to overlap no other one, it counts like one of an `anyOf`.
  When it is not, and only one side writes the `oneOf` (and nothing else there
  could reject `null`), the keyword is not walked either, and the record at the
  `oneOf` or at its `null` member is the Review verdict for it.
- **Members (#281, #283).** `anyOf`, `oneOf` and `allOf` are rewritten before the
  walk (`RefDiffAlign.lean`): the members are paired, and a list is an object
  whose keys say where a member stands on each side (`Member.key`). A schema that
  faces a union without anything beside it that constrains is compared with the
  member that fits best, as `anyOf` or `oneOf` with that member alone. The harness
  cases `formal/refdiff/cases/r18-*` pin these in both directions, and the
  negative checks `u281` and `u283` that a wrong pointer, verdict or missing
  `may_overlap` is caught.
- **Bounds (#284).** Each end is compared as a whole, and which of its keywords are
  reported comes from `boundRecords` (`RefDiffBounds.lean`). The harness cases
  `formal/refdiff/cases/r22-bounds-*` pin it inline, through references and overlays,
  and for Swagger 2 parameters. Beside a `$ref` that is followed, `inForce` picks the
  strictest of the siblings, the target's keywords and both merged, and `boundPair`
  says whether the use sees the component's own record as well (`r23-bounds-beside-*`,
  in 3.0 and 3.1). Where a `$ref` that is not followed leaves open whether a keyword is in
  force (`leavesOpen`), the keywords are rated one by one. `isUnclear` and `areUnclear`
  (`RefDiffOverlay.lean`) say where a sibling replaces something else of its target, and
  `r25-siblings-unclear-*` pin that in both directions.
- **`null` beside a `$ref` (#284).** A sibling `type` without `null` takes the target's
  `nullable` away (`excludesNull`, in `resolvedKey`, `laidUnder` and the case of two
  references in `go`). The cases `r24-null-beside-*` pin it in 3.0 and 3.1.
- **Overlays.** At the root of a component, a use that reaches it through a
  `$ref` with a sibling keyword a rule reads sees the root keywords compared
  one by one for that rule (`walkPlain`, `voidsSets`, `voidsNull`;
  `Components::finish` keeps both reports of `enum`, `const` and `nullable`
  and `Seen` says which uses get which; bounds likewise, `voidsBounds`). A sibling `enum` or `const` voids the
  value-set rule; a sibling that can reject or decide `null` voids the
  nullability rule.

`EnumConst.lean` and `NullBranch.lean` prove the two rules against the meaning
of the keywords (see the theorem tables above); the walk transcribes them.
Those two decide which records exist, not how a record is rated: `Severity.lean`
has no row for them. For members it has rows of its own (`alternative` and
`conjunct`), which read what the walk found out about a member
(`Evidence`); `Alignment.lean` has the theorems about them. `EnumReport.lean`'s
boundary (no `const` on either side) is where the first rule never applies.

A webhook (#167) is an operation whose identity is `webhooks/NAME` and whose
direction is inverted: `severityOn .webhook` swaps the three schema tables and
inverts the two parameter requiredness rows, and `severityOn .path` is the old
table arm for arm. `webhook_structural_rows_unchanged` says the rest does not
move.

## What the model does not cover

* How `diff_values` produces changes, beyond one `enum` keyword at the root
  (`EnumReport.lean`); `$ref` resolution, canonicalisation and the
  suppression of the companion `required` removal in `value_changes`.
* JSON pointer escaping (`~0`, `~1`): the severity table's pointers are
  their decoded tokens (the `$ref` model's pointer keys are RFC 6901-encoded,
  see "Inputs" above).
* Values: at a data position the table sees `true`, `false`, `null` and
  anything else (`Val.other`); at a schema position it also sees the value's
  **assertion class** (`Assertion`: *any*, *never* or a constraint), carried
  by `Val.anySchema`/`Val.neverSchema`/`Val.other`, while `Val.tru`/`Val.fls`
  keep their class too (`Val.assertion`). A `type` change carries what its two sets of names have
  that the other lacks (`Kind.retyped`); a whole `type` keyword that came or went
  has no direction in `effect` and is rated Breaking by convention. The parser
  normalises a 3.1 `type` array before comparison (`["string"]` is
  `"string"` and reports nothing; adding `"null"` folds to `nullable: true`,
  Non-breaking for a request and Breaking for a response).
* Response status codes: removing one is rated Breaking by convention
  (clients rely on documented statuses), which the model records but does not
  justify by variance.
* Media types (#154): the add/remove rows are justified by content
  negotiation, not by variance, and are table pins. Adding a response media
  type is Non-breaking on the assumption that a server keeps answering an
  `Accept` it answered before with the same type; a client that sends
  `Accept: */*` (or none) to a server that then prefers the new type is not
  modelled. Which media types match (`mediaKey`, the single-media and
  Swagger 2 fallbacks) is RefDiff's `perMedia`, checked against the Rust by
  the harness rather than proved.
* Shared components (#181): how `diff::components` and
  `resolve::PairResolver::localize` find components, their uses, directions
  and `negated` reaches. The model takes a `ComponentSchemaChanged` as given.
  `component_matches_inline` and `pointer_matches_inline` carry three
  hypotheses, each a fact about the model rather than a convenience.
  `schemaPosition pre`: the assertion-class rows (#167) are gated by the
  position predicate, so a `$ref` at a non-schema position (`allOf/not`) has
  its pair-relative pointers rated by rows the inlined position does not have.
  `underNot pre = false`: `under_not` is pointer-local, so it composes across
  the hop. `p ≠ []`: the component's (or pointer target's) root is the
  exception, because the response root rule fires there when the schema becomes
  `null` but not at the inlined position, and `locate []` is `other` while the
  inlined position can be a keyword location. A boolean component root (#167)
  makes the second a real case, and the difference it leaves is narrow:
  `docs/openapi-31.md`, "Boolean component roots", gives the table, in which
  `true → false`, `true → {"type": "string"}` and `true → {"format": "date"}`
  agree at both positions, `false → true` (*left never*) is Review at
  `additionalProperties` rather than Non-breaking, and a keyword written or
  dropped has no component-root analogue, because a root always exists. The
  reason is #184's carve-out for the *one-sided* record
  (`additionalProperties` written or dropped, whose absent value is *any*): a
  record with **two** sides takes the keyword rows at every position, which is
  what `boolSchema_class_pair_is_the_only_rated_one` proves.
  `response_swap` keeps its `p ≠ []` hypothesis (it is about
  `response_schema_severity`, whichever change kind calls it).
* Endpoint matching and moves, the GraphQL rule table
  (`src/contract/graphql.rs`), the v2 JSON verdicts, and rendering. The
  protobuf rules have their own model (see "The protobuf rules").

## Keeping the models in step with the Rust

`models.toml` lists, for each model file except `Audit.lean`, `History.lean` and
those that only hold theorems over another one, the Rust items it reads (`src/diff/severity.rs#severity`, ...) and
`read_digest`, a SHA-256 over those items with comments, `#[cfg(test)]` code
and whitespace normalised away.
One entry per `.lean` file, recursively: a model in a subdirectory needs an
entry too, because the manifest check and the axiom audit both scan
`VimanamProofs/` recursively. A part that only imports the others
(`RefDiff.lean`) or only holds `#guard`s over them (`RefDiffGuards.lean`) is
not exempt: it has an entry with `rust = []`, whose digest is the digest of
no refs.
`scripts/formal/check-model-drift.py` recomputes it; the `model-drift`
workflow runs it on every change to `src/diff/`, `src/resolve/`,
`src/utils.rs`, `src/models/`, `src/markdown/schema/`, `src/parser.rs`, the
OpenAPI adapter (`src/contract/openapi/`) and the protobuf adapter
(`src/contract/protobuf.rs`, `src/contract/mod.rs`, `src/cli/config.rs`,
`src/cli/mod.rs`, `src/cli/removal_policy.rs`), `formal/` or
`scripts/formal/`
and annotates the changed Rust with a warning when a model
has drifted, one annotation per changed file. The warning names only the refs
that changed since the state the digest was taken at: `read_against` when it
is that state, otherwise the newest of the last 100 commits touching the
model's files that is (this survives a squash merge, whose commit has the
bumped tree; CI checks out full history for it). When neither is found it
lists every ref and says why. `--bump` sets `read_against` to the merge-base
with `origin/main` when that has the bumped refs (it survives a squash
merge), else to `HEAD` when that does (commit the Rust first), else removes
it and says so. To clear a warning, re-read the model against the Rust, update
it if the change matters, and run

```bash
python3 -I scripts/formal/check-model-drift.py --bump Severity
```

A bump is a claim that the model was re-read; editing the Lean alone does not
clear drift. A model file with no entry, or a ref that no longer resolves,
fails the check.

`RefDiff.lean` also lists the edge diff and its v1 JSON records
(`resolve.rs#PairResolver`, `diff/components.rs`, ...), which it does not
transcribe: when those drift, re-run `scripts/formal/refdiff-harness.py`
against the new binary (see "Reference semantics of `$ref` diffs") before
bumping.

## Differential oracle

The drift check says the Rust changed; it does not say whether the two still
agree. The model definitions compute, so the oracle uses them as the
reference: `lake exe oracle` evaluates them over fixed and generated inputs
(SplitMix64, one fixed seed) and writes inputs and outputs to
`oracle/Severity.json`. `src/diff/formal_oracle.rs`, part of the default
`cargo test`, rebuilds each input as Rust values, calls the real
`diff::severity` (through `RequestSchemaChanged`, `ParameterSchemaChanged`,
`ResponseSchemaChanged` and every structural `ChangeKind`), `locate`,
`under_not` and `diff_values`, and fails with the function, case index and
input of every mismatch. Nothing in the comparison restates the table in
Rust. The test also fails when a file in `oracle/` has no replay, and when a
`ChangeKind` variant is rated by no case. One `variants!` macro invocation
declares both `ALL_VARIANTS` and `variant`, an exhaustive match with no
wildcard, so a name cannot be paired with the wrong arm: a new variant does
not compile until it is in the invocation, and the test then fails until some
case rates it. A name listed twice is an unreachable pattern, which
`clippy -D warnings` (CI) rejects. If
`formal/oracle/` is absent (a packaged crate that excludes `formal/`), the
test skips with a message, except under `CI`, where it fails.

Covered: every fixed pointer (keyword lookalikes, `not` at several depths)
with every change kind in both tables, every pair of small sets of type names,
members of a composition with the combinations of evidence that its rows read
together, random pointers over a keyword
vocabulary, every structural change, `ComponentSchemaChanged` in both
directions, negated and plain (the component root with every change kind,
then random pairs), every pair of a small family of `enum` keywords, and pairs of
schema objects with bounds (`diff::bounds::Bounds`).
`oracle/Security.json` replays `Security.verdict` the same way, but on whole
documents: each case is two sides with schemes, a document-level and an
operation-level `security`, many with one definition under several names and some with an extension that differs, parsed and compared by `diff::diff` as a path
operation and as a webhook. The `lean` workflow regenerates the vectors and fails when
the committed ones are stale; commit regenerated vectors with the model
change that moved them.

## CI

`.github/workflows/lean.yml` runs when `formal/`, `scripts/formal/`, `src/`
or `Cargo.*` changes: it installs the pinned Lean release (checked by SHA-256), builds
with `--wfail`, rejects `sorry` and `admit`, runs the axiom audit
(`scripts/formal/check-axiom-audit.sh`: every theorem has a `#print axioms`
line, every answer names only `propext`, `Quot.sound`, `Classical.choice`),
and checks the oracle vectors and that `refdiff/expected/` is the
reference model's current output on `refdiff/cases/`
(`scripts/formal/check-refdiff.sh`). It then builds the Rust (release) and
runs `refdiff-harness.py --ci` on the fixed cases and seeds 1 to 60, then
`scripts/formal/check-refdiff-negative.sh`, so it also runs on changes to
`src/` and `Cargo.*`. Actions are pinned to commit SHAs.

## Re-reading after a rule change

When the drift check flags `Severity.lean`: re-read the flagged items, update
`Severity.lean` (and `Change`/`severity` for a new `ChangeKind` variant: the
oracle test's `variants!` list will not compile until the variant is there),
extend the exporter and the replay, regenerate the vectors, and bump the
digest. `Direction.lean` changes only when a guarantee changes. #182
(`ComponentSchemaChanged`) was re-read this way.

## Reference semantics of `$ref` diffs

`VimanamProofs/RefDiff.lean` is the specification of what `diff` reports for
schemas that use `$ref`, which #181 decides in outline only ("compare `$ref`
targets as edges"). It is an executable reference model used as an oracle,
not a proof development: the definitions are `partial`, the sanity checks are
`#guard`s, and proofs are deferred until the design settles. This section is
the same specification in prose.

### Inputs

* **Components** are, in either OpenAPI version, every `components.schemas`
  entry, then every top-level `definitions` entry whose name is not taken
  (`parser::extract_schemas`), then — keyed by RFC 6901-encoded pointer text —
  every local pointer target the document references
  (`parser::collect_pointer_targets`, #167). A `definitions` entry that
  `models::Schema` cannot deserialise is a component all the same, kept
  exactly as written, with none of the deserialisation's normalisation
  (#188, which dropped it, so changes inside it went unreported).
  `parsesAsSchema` decides this: a **boolean is a schema** (`true` is the
  empty schema and `false` accepts nothing, JSON Schema 2020-12 §4.3.2, so
  both are legal wherever a schema is, a component root included — #167), and
  an object is one unless one of its typed keys holds the wrong JSON type,
  where the check recurses through the typed schema keys (`properties`/
  `patternProperties` values, `items`, `not`, `if`/`then`/`else`,
  `allOf`/`oneOf`/`anyOf`/`prefixItems` members, and an object
  `additionalProperties`/`unevaluatedProperties`/`unevaluatedItems`), as
  serde does: `dependentRequired` is an object of string arrays, `const`,
  `examples`, `exclusiveMinimum` and `exclusiveMaximum` accept any JSON value
  (with `examples` lenient because real documents write an object, B-1), and
  a malformed value under any other key (`$defs`, `dependentSchemas`,
  `contains`, `x-*`, `default`, ...) is an extension and parses. Changes inside such an entry are compared as for any
  other component and **fail closed** (`Severity.failClosed`): one the rule
  table leaves to review is Breaking, while Breaking and Non-breaking
  verdicts stand, so `--fail-on-breaking` trips on any change there. That
  holds for a pair with such a side and for a one-sided expansion of one
  against an inline schema (everything at and beneath it in that walk,
  `Out.closed`); the retarget record of a pair is not inside the entry and
  stays Review. The
  diff report, stderr and the v2 JSON `warnings` name the entry.

  A `$ref` names its target as `resolve::reference_name` does (`refKey?` in
  the model). `#/components/schemas/NAME` and `#/definitions/NAME` are the
  component name `NAME` when the remainder is **one** token, decoded (`~1` is
  `/`, `~0` is `~`); the two spellings are the same name everywhere below.
  Every other same-document `#/…` reference is a local **pointer**, keyed by
  its RFC 6901-encoded text with the leading `/` (`#/$defs/X` is `/$defs/X`,
  `#/components/schemas/A/$defs/B` is `/components/schemas/A/$defs/B`), which
  no component name containing no `/` can equal; components are looked up
  first, so only a name that itself contains a `/` shadows a pointer. The
  encoded key keeps distinct pointers distinct: `#/$defs/a~1b` (the key
  `a/b`) is `/$defs/a~1b`, while the nested `#/$defs/a/b` is `/$defs/a/b`
  (#167 B-8). A
  pointer is a component when it resolves against the document and
  deserialises as a schema; one that does not resolve, or whose target is not
  a schema, is not retained, so its reference is a plain object compared as
  written (rule 3). Any other `$ref` (an external one) is a plain object too.
  An unescaped `/` is a token separator, so `#/components/schemas/a/b` is the
  pointer to the key `b` under the key `a`, and `a~1b` is the only spelling of
  a component named `a/b` (#167 drops the older leniency that read the
  unescaped form as that name). The model resolves a pointer against the
  document as written; the Rust resolves it against `spec_json`, its
  serialisation, and `schemaNorm` then normalises the target either way.
* **Uses** are the schema positions of an endpoint present in both
  documents (matched on `METHOD path`; a webhook's identity is
  `webhooks/NAME`, see "Webhooks (#167)"), as `diff/mod.rs` collects them:
  * each non-body parameter, matched on `(name, in)` over path-level then
    operation-level parameters (the operation's wins), then a parameter
    that moved to another location under the same name, when the name is
    unambiguous (a location change: the use is named by the new location).
    Its schema is `schema` when both sides have one, else, per side,
    `schema` or the inline `type`/`format`/`items`/`enum` keys (in either
    OpenAPI version), else nothing;
  * the request body, when both sides have one, and each response status
    present on both sides, **per media type** (#154, `perMedia`): a body's
    media types are its declared `in: body` parameters (no media type) then
    one per `requestBody.content` key; a response's are its `schema` (no
    media type), else one per `content` key; each in spec order, the first
    per key winning. When both sides name their media types, neither side
    is empty, and they are not the same single key, every key both sides
    declare (matched by `mediaKey`: type, subtype and parameter names
    ASCII case-insensitively and without `OWS` around `;`, RFC 9110 §8.3.1;
    parameter values and wildcards exactly) is a use of its own, named as
    the old side writes it (`METHOD path body media:TYPE`,
    `... response:STATUS media:TYPE`), and every key one side lacks is a
    `MediaRec` rated by `Severity.lean`'s media-type rows (removed:
    Breaking; added: Non-breaking). Otherwise the body or response is one
    use as before #154: the first body, or the response's `schema`, else
    its first media type that has one. A schema may be absent (a media type
    without `schema`), which compares as `null`: a schema added there is
    one Review change at the use.

  Parameters and request bodies are the **request** direction, responses
  the **response** direction — except for a webhook, where the two swap (see
  "Webhooks (#167)").
* Every schema at a typed position is read as `models::Schema` reads it
  (a component; a parameter, media-type or response `schema`; recursively
  `properties`/`patternProperties` values, `items`, `allOf`/`oneOf`/`anyOf`/
  `prefixItems` members, `not`, `if`/`then`/`else`, and an object
  `additionalProperties`/`unevaluatedProperties`/`unevaluatedItems`): an
  OpenAPI 3.1 `type` array becomes a `"a | b"` union string, deduplicated in
  order, and a `"null"` member of a union becomes `nullable: true`
  (`["string", "null"]` reads exactly as `type: string, nullable: true`; a
  lone `["null"]` stays); a typed key whose value is `null` is absent, except
  `const`, whose present `null` is a value (`deserialize_present_value`).
  Untyped keys (`$defs`, `dependentSchemas`, `contains`, `propertyNames`,
  `contentSchema`, `default`, ...) are kept as written. A boolean is left as
  written: `true` and `false` are schemas (#167) and `schemaNorm` rewrites
  only objects.
* Then it is **canonicalised** as `canonicalize_schema_value` does:
  annotations (`description`, `title`, `example`, `deprecated`, `$schema`,
  `x-*`) are removed from schema objects; schema-level `examples` is semantic and is
  kept (#167). Canonicalisation recurses through the schema maps
  (`properties`, `patternProperties`, `definitions`, `$defs`,
  `dependentSchemas`), single-schema keywords (`items`,
  `additionalProperties`, `not`, `unevaluatedProperties`,
  `unevaluatedItems`, `if`/`then`/`else`, `contains`, `propertyNames`,
  `contentSchema`) and schema lists (`allOf`/`oneOf`/`anyOf`,
  `prefixItems`); other keywords such as `dependentRequired` are left
  untouched. The members of `anyOf`, `oneOf` and `allOf` are paired before that. `type` arrays and union strings are sets, and
  `required`/`enum` are compared as sets. Annotation siblings of a `$ref`
  therefore vanish before anything below: they never mask.

### Webhooks (#167)

A webhook is an operation of the Webhooks Object (OAS 3.1.1 §4.8.1: a request
"that may be initiated by the API provider and the expected responses"), and
it is API surface like a path operation — adding or removing one, and adding
or removing an operation inside one, are endpoint facts. What changes is
identity and direction.

**Identity.** Every identity in the model is `(METHOD, path)`, so a webhook's
`path` is the identity string `webhooks/NAME`, `NAME` exactly as written. This
cannot collide with a path: §4.8.8 requires a path field name to start with
`/`. `endpoints` therefore reads `paths` (filtering `x-` keys, because that
object has a Specification Extensions clause) and then `webhooks` (filtering
**nothing**: §4.8.1 defines it as a `Map[string, Path Item Object]`, so a key
`x-newPet` is a webhook named `x-newPet`, not metadata), each in spec order.
Matching is unchanged — exact `(METHOD, path)` — and because the two surfaces
cannot share an identity, a webhook is never paired with a path operation.
A renamed webhook is therefore a removal plus an addition, never a move.

**Direction.** A webhook's `requestBody` and `parameters` are written by the
API provider and must be accepted by the consumer, so they behave as a
**response**; its `responses` are sent by the consumer, so they behave as a
**request**. That is an inference from HTTP, not from OAS text, and it is the
one place where reading a webhook as an ordinary operation is unsafe: a body
widening there breaks the consumer, and a response narrowing does not. The
model carries the inversion in `Use.dir` (`endpointUses` picks
`bodyDir`/`respDir` from `Endpoint.surface`), so every verdict follows from
the direction's table in `Severity.lean` — including a webhook parameter's
schema, which is rated by the response table, and therefore its two
requiredness rows invert with it:

| Change | Path operation | Webhook |
| --- | --- | --- |
| `required` member added | Breaking (request) | Non-breaking (response) |
| `required` member removed | Non-breaking (request) | Breaking (response) |
| property added | Non-breaking (request) | Non-breaking (response) |
| `enum` member added | Non-breaking (request) | Review (response) |

The rows that do *not* invert are the ones about the operation itself:
removing a webhook is Breaking and adding one is Non-breaking, exactly as for
a path. The media-type rows need no surface either: the four rows are
identical in both columns (added Non-breaking, removed Breaking), so a webhook
body's media types keep their verdicts and only the direction they are
reported under changes — which is why `MediaRec` has no `surface` field.

One record per direction, not per use: a component reached by a path response
and by a webhook body is one grouped record whose `dir` is `response` and
whose uses list both, because both are response-directional.

A webhook's Path Item may carry `parameters`, `servers` and a `$ref`; the
model reads `parameters` as the operation's parameters (path-level then
operation-level, as everywhere) and ignores `servers`, which it does not
compare for paths either.

### The comparison walk

Two schemas are compared as `diff_values` compares them (objects key by key,
`required`/`enum` as sets reported per member, a `properties` map or
`required` set missing on one side compared as empty, a missing `enum`
reported whole, `anyOf`, `oneOf` and `allOf` member by member as paired, other
arrays by index, scalars by equality; a `required`
member removed together with its property is not reported, within one
comparison), with three rules at a schema position holding a `$ref`. In all of
them a `nullable: false` beside the `$ref` of a declared component is read as if it
were not written (`Side.idle`, `siblings`; `resolve::is_idle`): OpenAPI 3.0 ignores
what is beside a `$ref`, 3.1 does not know the keyword, and laid over the target it
would hide that the target accepts `null` (cases `r20-nullable-false-*`). `true`
compared with such a reference is compared with it as read, not expanded.

Outside the grammar it depends on how a value is read (`Reading`, `doc::Reading`).
In a schema, such as the value of `if`, an entry of `$defs` or the target of a
reference there, the keyword is left out, also where inlining stops at a recursion
(`inline_asRead`). Everything else is data: an `enum` member, a `const`, a
`default`, a keyword the model does not know. There it is a key like any other and
overrides the target (`readAs_data`), so a change of it is a change of the value
(cases `r21-nullable-false-in-data*`). Members of a composition are paired by the
same reading (`Side.sorted`, `r21-nullable-false-in-paired-members`). Beside a
reference to nothing declared it counts everywhere
(`r21-nullable-false-not-followed`).

1. **Hop.** Both sides reference a declared component, `X` (old) and `Y`
   (new). The `$ref` keys are not compared. The *mask* is the set of keys a
   sibling sets on either side. Each masked key is compared here, as the
   effective value on each side: the sibling if that side has one, else the
   value resolution gives the target at that key (siblings win, as
   resolution merges them): the target's own key, else, while the target
   is an alias `{"$ref": Z, ...}` of a declared component, `Z`'s, hop by hop,
   stopping (no value) at a cycle, an undeclared target or after 64 hops, as
   `DocResolver::resolved_key` does.
   Every other key is the pair `(X, Y)`'s business: the hop leads to the
   state `(X, Y, mask, neg)`, where `neg` says the hop is under a `not`.
2. **One-sided expansion.** One side references a declared component and
   the other side is an inline object (including an undeclared `$ref`
   object): the reference is replaced by its target with its siblings merged
   over it (siblings win; a `true` target leaves the siblings without `$ref`,
   and a `false` target stays `false`, #167 B-4; a target that is no schema, such
   as a `definitions` entry `"s"`, stands for itself, `laidUnder`), and the walk continues at
   the same position. Two sides can keep
   expanding against each other's inline content forever; the walk is a
   function of the value pair it compares, so where a pair produced by an
   expansion recurs deeper on the chain the rest is periodic and nothing more
   is reported, and where it recurs at the same position (an alias loop such
   as `X = {"$ref": X, "type": "array"}`) its value is the fixpoint: the
   merged siblings without `$ref`. Two limits apply (`spent`, the Rust's
   `LocalWalk::spend`): once 64 one-sided expansions are on the chain
   (`maxResolveDepth`), and once the walk has used its `walkBudget` (4,096 of
   them, `expansionBudget`, less what it inlined, see "The inlining limit"),
   a one-sided reference is compared as written
   (rule 3), which reports its `$ref` added or removed there, and every
   change at and beneath it **fails closed** (`closeAt`, `failClosed`):
   Review becomes Breaking, so a change hidden behind the cut cannot pass
   `--fail-on-breaking` (`r9-budget-edge-4094/4095`: one expansion under
   the budget the real change is seen, at it the cut `$ref` record is
   Breaking). The chain cut bounds each chain; only the
   budget bounds the walk, since two reference cycles of lengths `a` and
   `b` facing each other branch until the pair recurs about `a·b` levels
   down (exponential work without it, #195 review). The budget is spent in
   walk order, so the walk has one: objects key by key in key order
   (`byKey`; the Rust sorts shared keys too), arrays by index, depth first.
   The largest walk measured on real specs makes 2 expansions; Stripe with
   every response inlined three levels deep, 300. The Rust
   (`PairResolver::expanded`) keys the cut the same way, on the value pair
   and its path; before #187 it cut on a component *name* already expanded
   on that side, comparing a literal `$ref` with the other side's
   expansion.
3. **As written.** Anything else (a reference facing a non-object or
   nothing, two undeclared references, a value present on one side only) is
   compared as written. A subtree present on one side only is one
   addition or removal; its contents are not expanded.

A "schema position" is one of the grammar `diff_values` walks (`Node` in
`Severity.lean`): the root, `properties`/`patternProperties` values,
`allOf`/`oneOf`/`anyOf`/`prefixItems` members, `items`,
`additionalProperties` and `not`.

**Outside the grammar (#186).** Where the walk leaves the grammar
(`Node.opaq` or `Node.set`: `default`, `const`, `enum` and `required`
members, `if`/`then`/`else`, tuple `items`, `$defs`,
`dependentSchemas`, `propertyNames`, `contains`, unknown keywords, ...), a
`$ref` is not a schema use the table can rate: some of these are values
(`default`, `const`, set members), and the rest are applicators whose effect
is not "the value must match" in the direction the table assumes. So no hop
is made there. Each side is **inlined** in full (`Side.inline`, `DocResolver::inline`): every
reference to a declared component is replaced by the component as
deserialised (not canonicalised) with its siblings merged over it,
recursively, until its component is already on the chain or 64 are ("Where
inlining stops" and "The inlining limit" below), and the two are compared as
plain JSON at the current owner (`rawCmp`). At an outside-grammar keyword that
`canonicalize_schema` reaches — the schema maps `$defs`/`definitions`/
`dependentSchemas` and the single-schema keys `if`/`then`/`else`,
`contains`, `propertyNames`, `contentSchema`, `unevaluatedProperties`,
`unevaluatedItems` — the inlined result is canonicalised
(`canonKeyword`); other keys (`default`, `const`, `dependentRequired`, ...)
are not walked by canonicalisation. `locate` rates every such change
Review; a position past the inlining limit fails closed.
This is what diffing before #182 reported (Review at `/default/type`,
`/if/type`, `/$defs/d/not/type`; `prefixItems` became a grammar list in
#167, so `r4-ref-prefixItems` is now a hop), and the
`refdiff/cases/r4-ref-default`, `r4-ref-if`, `r4-ref-defs` and
`r6-ref-const` cases pin it.

A `required`/`enum` set directly under a schema (`Node.set`) is the one place
the table rates members, so it is handled apart (`setCmp`,
`PairResolver::set_members`):

* a member written the same on both sides that holds a reference is inlined
  per side and compared *inside* the member, at `/enum/<member>/...`, which
  `locate` rates Review (the component changed, not the set; a deleted target
  is likewise Review there, the inlined side against the literal `$ref`);
* a member only the old side writes is paired with the first unpaired member
  only the new side writes (both taken in the order of their JSON text with
  sorted keys, so neither side's written order matters) when either holds a
  reference and both inline to equal JSON values: a reference retargeted to
  an identical component, a member inlined or a member extracted into a
  component. Equality is of values, not schemas: nothing is stripped or
  sorted, so a `description`, `x-*` key or nested set order that differs
  makes it a replacement. That is one change of the member at
  `/enum/<old member>`, which neither table has a row for (Review), never a
  member removed plus one added (neither main nor the resolver before #182
  failed CI on such a refactor);
* every other member is added or removed whole, rated by the set rules as
  before, including a reference retargeted to a differently shaped
  component.

A member is addressed by its JSON text as the old side writes it, so when
two members are equal but written with different key order, the pointer
follows the old side (deterministic for a given pair of inputs). Before #182 the inlined members were compared as set members,
so a component change behind an `enum` member was a member removed plus one
added (Breaking for a request); that read the reference as part of the value
and the value as changed. Whether such a member should instead be the
literal object `{"$ref": ...}` (JSON Schema's reading, which would report
nothing) is open; Review keeps the change visible without gating on it.
`r6-ref-enum` and the `r6-enum-*` cases pin it. A component reached this way and also
through the grammar gets its own records there, with the table's verdict.
`prefixItems` is a real JSON Schema 2020-12 subschema list and part of the
walk's grammar (#167): a `$ref` at `prefixItems/0` is a hop, and a change
inside an element takes the keyword's own row; the list itself and a whole
element added or removed locate as `other`, so they are Review.

### Owners, states and reach

A change found by a walk belongs to its **owner**: the use site for the walk
from a use's root, or the pair `(X, Y)` for the walk that compares the two
targets from their roots. Each pair is compared once, whatever reaches it.

A state `(X, Y, mask, neg)` *sees* the pair's changes whose relative pointer
does not start with a masked key (overlay masking: under a masked key the
value comes from the sibling, and was compared at the hop), and reaches the
states of the hops the pair's walk found at positions it sees. A hop at the
pair's root (an alias, `X = {"$ref": Z, ...}`) inherits the mask; `neg`
accumulates. A use reaches the states of its own hops and everything
reachable from them; the set of states is finite, so cycles need no cut.

### Output

The **grouped view** is, for each use `u` and each state `s` it reaches:

* every change of the use's own walk: `(u, use site, pointer, change)`;
* every change of `s`'s pair that `s` sees: `(u, (X, Y), relative pointer,
  change, neg)`;
* if `X ≠ Y`, one retarget fact `(u, (X, Y), "", retargeted X → Y, neg)`,
  even when the two components are structurally identical.

Grouping these by everything but `u` gives #181's output: each change once
per (owner, pointer, change, direction, `neg`), with the uses that reach it.
A component change whose top-level key is masked on every path from a use is
not listed for that use.

**Verdicts**: a retarget is Review; a change reached under `not` (`neg`) is
Review, as `under_not` makes it for an inline schema; otherwise the
direction's table from `Severity.lean` (`requestSeverity` or
`responseSeverity`) on the owner-relative pointer.

The **per-path view** is the same walk unfolded per use with absolute
pointers, cutting where a state recurs on its own path: what fully inlining
both sides and diffing by JSON pointer reports, which is main's semantics
without main's artifacts (main cuts cycles by ref spelling, separately on
each side, compares the two literal `$ref` objects at a cut, and stops after
64 hops). Regrouping the per-path view by owner gives the grouped view,
except for retarget facts and for a `required` member whose property is
removed by a different owner (the per-path view suppresses it over the
whole tree, the grouped view within one owner's comparison).

### Running it against the Rust

```bash
cd formal && lake exe refdiff OLD.json NEW.json      # model output for one pair
scripts/formal/check-refdiff.sh                      # pinned output on refdiff/cases is current
cargo build --release                                # main: #182's edge diff
python3 -I scripts/formal/refdiff-harness.py --rust target/release/vimanam --seeds 300 --out DIR
```

The harness generates spec pairs (cycles, siblings over references,
retargets, aliases, one-sided components, mixed spellings, references under
`not`, OpenAPI 3.1 `type` arrays, references outside the schema grammar,
`definitions` entries that do not deserialise; both directions of each), adds
`refdiff/cases/`, and compares, as multisets:

* the grouped view with `--rust`'s `diff --format json --contract 1` records
  (one per use and change, with `component`/`old_component`), record by
  record: `(use, owner, owner-relative pointer, change, verdict)`;
* optionally, the per-path view with `--per-path`'s v1 records, from a
  binary built before #182 (aa6b1ab), which diffed every path in full:
  `(use, absolute pointer, change, verdict)`, leaving out records at or
  beneath a cut (one the model's unfolding made, or one the old resolver
  made on either side: the same `$ref` string already on the chain, or 64
  hops), where the two deliberately differ.

Objects and arrays in changes compare only as "an object"/"an array" (how
far a side was expanded is not observable through the table) and `$ref`
strings compare by component name. Each disagreement is classified
(`verdict`, `verdict-under-not`, `retarget-fact-missing`, `attribution-*`,
`under-not-flag-{extra,missing}-in-rust`, `extra-in-rust-*`,
`missing-in-rust-*`), and
one pair per class is shrunk by delta debugging into `DIR/repro/`. The report
is `DIR/report.md`.

`--ci` (the `lean` workflow runs it on the fixed cases and seeds 1 to 60
against a release build) skips shrinking and fails on a Rust error or
timeout and on any disagreement `refdiff/allowlist.json` does not cover. The
allowlist holds the known limits, and is empty since #187. Its last rule,
Q1, covered a Review record at a `$ref` key from a content-free alias loop
(`C = {"$ref": C}`, possibly with siblings, facing an undeclared reference
or inline schema), where the model took the fixpoint and the Rust compared
the literal `$ref`; the Rust now takes the fixpoint too. The harness still
supports a rule with `requires: alias-loop`, whose
alias-loop condition is enforced, not assumed: the record's use must reach,
on either side, a component in an alias loop or leading into one, named by
the record's `ref:` values (or its counterpart's at the same use, owner and
pointer), or by its owner pair when that component is a pure alias (a
`$ref` and nothing else; a change in an alias's other siblings is real);
and, on one side, the node at the record's owner-relative pointer without
`/$ref` (in the use schema, or the owner's component) must be an object
whose `$ref` names an alias-loop component. What this cannot tell apart: a
record invented at a pointer that already holds an unchanged reference to a
reachable loop. Such a record is Review, so it never changes exit 3.
`scripts/formal/check-refdiff-negative.sh`, which the `lean` workflow runs
after `--ci`, wraps the binary with `refdiff-mutate.py` to drop, rename,
inject (optionally under another owner) or re-rate records on the cases in
`refdiff/negative/` as `checks.json` lists, and fails unless `--ci` rejects
every one through the allowlist (each case first passes with the unmodified
binary). While the Q1 rule existed, each of its tightenings (use reach of a
loop named by a value, use reach of a pure-alias owner, the structural
check) had a check that failed when that tightening alone was reverted
(`q1e`, `q1b` with `OWNER`, `q1d` respectively); they now guard against the
rule coming back loose. `n187a` drops the Breaking record beneath the old
name cut and injects the literal `$ref removed` record the cut produced;
`n188` drops a change inside an unparseable `definitions` entry; `n187b`
and `n187c` drop the visible `$ref` record past the budget and the chain
cap; `n187d` re-rates the cut record at the budget boundary Review (which
would let a hidden Breaking change exit 0); `n188b` and `n188c` re-rate a
fail-closed record Review, owned by a pair and by a use. Use reach follows every reference
in the exported schemas. The model exports them canonicalised, so no
annotation (an `x-*` or `example` holding a `$ref`, even beside a `$ref`) is
left to skip; the harness asserts that instead of skipping silently, which
matters only if the export ever carries raw schemas. The `g*` cases put
components outside the grammar (#186): dropping or re-rating a record there,
or a grammar record of a component also inlined there, must fail.

**Where inlining stops.** A reference to a component that is being expanded
already is not replaced, since its content is compared further up. A keyword
that a sibling overrode there was compared nowhere. So the reference
is left only if everything overridden there is overridden here too (`stops`,
`hides`), and is otherwise expanded once more
(`r17-inline-limit-overridden-cycle`). A target that is itself a reference hands
its siblings on, so all of them count as overriding
(`r17-inline-limit-overridden-alias`). What stands beside a reference that is
left is compared nowhere else, so references in there are still replaced
(`r17-inline-limit-stopped-sibling`).

Each side stops on its own, so two references left at the same position can stand
for different places: `T, U, T, ...` and `T, T, T, ...` both end at the second `T`
they meet, and can come out equal although they are not. So when the two
sides are equal once inlined, `samePlaces` asks whether each reference that was
left had its target opened at the same position on both sides, with the same
keywords added by siblings. If not, or if it was opened nowhere and only the 64
targets being expanded stopped it, being equal says nothing and the position is
cut (`r17-inline-limit-other-place`, `-other-place-member`,
`-other-place-pointer`, `-other-place-added`, `-other-place-comma`,
`-past-the-chain`; `-same-place` is the pair that has to stay silent). A set member
written differently on the two sides is then no rewritten one
(`-other-place-rewritten`). That this finds every such pair is tested
against an exact comparison of the unfolded schemas on random recursive specs, not
proved: the theorems below are about `Side.inline`, which has stopped already.

**The inlining limit.** Stopping at a component already on the chain ends the
inlining but does not bound it: components that all reference each other have
exponentially many simple paths between them, and a dozen of them did not fit in
memory. `settle` decides each position outside the grammar, in this order:

1. No reference on either side: compared as written.
2. `certified`: the two sides are equal as written, and every target they reach
   is equal as far as it is read there, as a schema (without annotations) or as
   data. They are then equal inlined, however large that is, and nothing is
   compared.
3. Nothing left of the walk's budget, a side whose targets weigh more than
   `inlineLimit` (16,384), or two sides that are equal but not `samePlaces`: cut.
   The position is one change that fails closed.
4. Otherwise both sides are inlined and compared.

These theorems hold for any documents, values and keyword, and for any remaining
budget:

| Theorem | What it says |
| --- | --- |
| `settle_sound` | "The same" is said only of values that are equal once inlined, and a comparison is made on exactly what unbounded inlining gives. |
| `opaquePair_faithful` | The walk has three outcomes and no fourth: equal, compared faithfully, or reported as a change that fails closed. |
| `rawCmp_silent` | The comparison says nothing about equal values, so skipping them loses nothing. |
| `certified_sound` | The certificate is never wrong. The search that proposes it is not trusted: `Stable` checks the result. |
| `settle_fits`, `inlineWithin_eq` | With budget left and both sides within the limit, the result is that of unbounded inlining, and a position is cut only if the two are equal and not `samePlaces`: a change that is found is never replaced by a cut. |
| `inline_asRead` | In a schema, a reference with `nullable: false` beside it is inlined as the one without it. |
| `readAs_data` | In data nothing is left out, and everything beside a reference overrides its target. |
| `settleOne_sound` | The same for a set member that only one side writes, inlined on its own. |
| `inlineWithin_bounded`, `settle_built`, `settle_used`, `settleAll_bounded` | What is built, and what is counted, is bounded by the limits and not by the documents: for one value, one position, and any sequence of positions and set members that share a budget. |

The walk itself (`go`) is a `partial def`. That it settles its positions through
`opaquePair` and `setCmp`, one after another with what is left, is read off its
definition and tested by the harness, not proved.

The Rust has limits the model does not: a whole diff stops inlining after
`DIFF_INLINE_LIMIT`, or when its report holds `DIFF_KEPT_LIMIT` of what inlined
comparisons found. A walk then decides as one with no budget left does, which
`settle_sound` covers. A schema pair whose inlined changes many uses reach is
compared again that way.

Known limits of inlining outside the grammar:

* A position that is cut is a change even when nothing in it differs in a way
  the comparison would report: only a certificate rules a change out, and it
  looks at whole targets (`r17-inline-limit-if`, `-sets`, `-stable`). The same goes
  for two recursive schemas that are equal but reach a component at different
  positions, or that hold more than 64 references in a row and differ anywhere:
  what is behind the 64th is not looked at.
* The budget is shared by everything in one walk: each one-sided expansion takes
  `inlinedPerExpansion` (64) of it, and inlining what it adds, counted exactly.
  Which positions are compared before it runs out follows the order of the walk:
  keys in key order, a `const` first, set members in the order of their text
  (`r17-inline-limit-total`, `-many-consts`, `-set-budget-order`). A pair of
  references counts as an expansion too where one side took a keyword from its
  target further up, since two overlays can hand each other back for ever
  (`r17-inline-limit-overlay-cycle`), and a one-sided reference counts whatever
  it meets (`-never-spends`). Chains of more than 64 of these are cut.
* A set member too large to inline is paired with no rewritten member: it is
  removed and the new one added.
* A cut is Breaking wherever the tables ask for a review. The rows outside the
  grammar that read only the new value keep their verdict: `nullable` becoming
  `true` in a request or `false` in a response is no break.
* `stops` knows nothing of annotations. In a value read as data (`default`), a
  change to a `description` of a recursive component is therefore not seen when a
  sibling overrides it at the top, or when the component was opened as a schema
  (`if`), where annotations are dropped, and refers to itself in its own data.
  The latter goes for the order of its `required`, `enum` and `type` too, which
  counts only in data. (The Rust's search for changed `deprecated` keywords,
  which is not modelled, does count an overridden `deprecated`.)
* Two references left in place are compared as written, so where a recursive
  reference gets another name for the same schema, that is a change (Review) if a
  sibling above overrides a keyword of the component.
* Annotations beside a reference written at the position itself are dropped
  before it is replaced, so one to a component that is `true` is `true`, where
  2.8.0 compared `{}`. Behind another component, and in a value read as data, an
  annotated reference to a boolean is still an object.
* Members of an `enum` inside an inlined value are indexed in the order of their
  JSON text, which the Rust writes in its own key order: for a member with
  several keys the model may give another index.

Known limits of one-sided expansion (#187):

* A no-op that needs more than 64 one-sided expansions on one chain, or
  more than 4,096 in one walk, to line up (a recursive component unrolled
  differently on each side, deep enough) is compared as written past the
  limit and fails closed: a Breaking `$ref` record, so it exits 3
  (`r9-cap`, `r9-budget-over`). Below the limits it reports nothing
  (`r9-budget-under`). The model has the same limits, so the harness agrees.
* The budget is per walk. Uses that compare the same (old, new) schema pair
  share one walk (#196: a request and its response, each media type, every
  endpoint sharing a body), so the work is bounded per distinct pair, not per
  use; each use still gets its own records, as before. A spec whose uses
  each compare a different pair that spends the budget still costs one
  budget per pair. A document-wide budget would bound that too, but it would
  cut uses that compare cheaply once others had spent it, failing them closed
  by their position in the document.
* An unparseable entry reached outside the schema grammar (under `default`,
  `if`, ...) is inlined and Review there, as every change outside the
  grammar is; and the v2 named-type surface lists valid schemas only, so it
  reports the entry's type as removed or added (Review) when only one side
  parses.

Known limits of inlining (each matches the resolver before #182):

* Set members are compared as written, so two members that inline to the
  same value do not collapse into one: `enum: [{"k": "v"}, {"$ref": A}]` to
  `enum: [{"$ref": B}]`, with `A = B = {"k": "v"}`, pairs one old member with
  the new one and reports the other removed (Breaking in a request; the
  resolver before #182 compared inlined members and reported nothing). A
  follow-up could compare the sets of inlined values first.
* Inlining leaves a cycle at a component already on the chain, by name, so two
  identical self-recursive components inline to different literal cut
  points (`{"$ref": A}` against `{"$ref": B}`) and a member retargeted from
  one to the other is a replacement, not a rewrite.
* Canonicalisation reaches the 3.1 schema-carrying keywords too
  (`if`/`then`/`else`, `contains`, `propertyNames`, `contentSchema`,
  `unevaluatedProperties`/`unevaluatedItems`, `dependentSchemas`,
  `prefixItems`), so an annotation or ordering edit inside a component
  inlined there is dropped or sorted like one inline. `dependentRequired`
  and unknown value-carrying keywords are not walked by canonicalisation,
  so an edit there is a Review record.
* A reference retargeted outside the grammar (`if: {$ref: P}` to
  `if: {$ref: Q}`) gets no `/$ref` retarget fact; the inlined contents are
  compared, so differently shaped targets give Review records and
  identically shaped ones give none.
* Under `$defs`/`definitions` the reached schemas are canonicalised
  (annotations dropped, `required`/`enum` sorted, as `canonicalize_schema`
  does) but compared by index, not as sets; `canon` sorts them too, so a
  reordering is no change on either side (`r6-defs-*`).

A `required`/`enum` member is addressed by its compact JSON text, so an
inlined object member is written in each side's own key order; the harness
re-renders such tokens with sorted keys before comparing.

Media types (#154): two media types of one response are two uses in the
same (response) direction, so a component change reached through both is
one grouped record per use, as for any two uses; the expansion budget,
the chain cap and fail-closed regions are per use (each media type is its
own walk: `r11-media-budget`, `r11-media-bad-def-*`). The harness compares
the model's `media` records with the Rust's `*_media_type_added`/`_removed`
v1 records (owner `media` in the report), and the generator's `rmt` stream
(30% of OpenAPI 3 seeds) gives bodies and responses extra media types,
drops, adds, re-keys (`application/json; charset=utf-8`), respells
(another case, whitespace around `;`: the same media type), reorders and
mutates them. `refdiff/cases/r11-*` and `r12-*` (respellings, parameters,
two spellings on one side) pin the semantics, including the
fallbacks (`r11-media-empty-resp`, `r11-media-oas2-to-3-req`, the latter
also pinning spec order: a sorted reading would pick another response
schema).

Before #187 the harness also named a `known-rust-bug-#187` class: records
beneath a one-sided expansion the Rust cut by component name (88 records in
4 pairs over seeds 1–1800). The Rust now cuts on the value pair, as the
model does, and the class is gone; `refdiff/cases/r8-{unroll,unroll-deep,
hidden,cut}-*` pin the issue's repros (a recursive component unrolled
inline once is no change; a change beneath the old cut is reported, and
fails the gate where the cut's own records were not Breaking), and
`r8-bad-def*` pin #188's.

### Not covered

`$ref`s to `components/parameters`, `requestBodies` and `responses`,
external references, non-object component targets beyond "compare as
written", endpoint moves (v1 output never pairs them), and every structural
change (endpoints, parameters, status codes) except media types (#154).
A pointer target is compared only when it resolves and deserialises as a
schema; anything else stays a literal reference. A webhook is modelled as an
operation with an inverted direction (#167), but its Path Item `servers` and
a webhook *rename* are not: moves are never paired, so a renamed webhook is a
removal plus an addition, as for any structural change.
Key order: `lake exe refdiff` reads documents in spec order (its own
reader, `Lean.Json`'s grammar without sorting keys), as `serde_json` with
`preserve_order` does. Swagger 2 `consumes`/`produces` are not modelled
(nor compared by the Rust). Numbers: `Lean.Json` parses a number and renders
it again (`JsonNumber.toString`), so `1`, `1.0` and `1e0` are one number, and
so are `100` and `1e2`. That is JSON Schema 2020-12 §4.2.2's mathematical
equality, and `numEq` (`RefDiffJson.lean`) is where the model states it instead
of inheriting it from the decoder. The Rust (`values_equal`) compares all the digits
as well; `r16-number-respelling` pins that `1` is `1.0`. Two differences are left. A
YAML number with a fraction is rounded to a float when the Rust reads it, and the
model reads JSON only. And the bounds of the Rust have limits that the model does not
have, past which a change is Review: 128 bits, and 15 digits for a `multipleOf` that
is no integer (`Bounds.lean`). Inputs the Rust rejects (`type` not a string or array
of strings, ...) are not specified.

## The protobuf rules

`VimanamProofs/Protobuf.lean` models the protobuf adapter of `vimanam diff`
(`src/contract/protobuf.rs`) in two layers, rule for rule in the Rust's
match order:

* **The rule table**, total over its finite inputs: `attribute_kind` and
  `structural_kind` (which neutral kind an attribute or structural change
  gets), `classify` (severity and impacts, from the kind, the pointer and
  whether the subject's `cardinality` is `"required"`), `rule` and the
  native-kind overrides of `diff` (`native_kind`), and `breaking_gate`, the
  `--breaking wire|source|all` test `cli::run_diff` applies to each fact.
  Pointers are abstracted to the classes the Rust's string comparisons tell
  apart (`Ptr.ofString`).
* **The composite diff**: the whole of `protobuf::diff` on a fragment of
  protobuf, one proto2 file declaring at most one message `M` (scalar
  `optional`/`required`/`repeated` fields, one oneof, deprecation, reserved
  ranges and names) and at most one enum `E` (labels at signed 32-bit
  numbers, aliases, inclusive reserved ranges and names) on each side. This
  covers the neutral comparison's facts for the fragment and every composite
  fact `diff` adds: `FIELD_NO_DELETE_UNLESS_NUMBER_RESERVED`,
  `FIELD_REQUIRED_NO_DELETE`, `ENUM_VALUE_NO_DELETE_UNLESS_NUMBER_RESERVED`,
  `ENUM_VALUE_NUMBER_REUSED`, `RESERVED_IDENTITY_REUSED`, and the downgrade
  of a required field added with a new message. The output is the set of
  facts (subject, native rule, severity, impacts).

`VimanamProofs/ProtobufCompat.lean` states the guarantees against a
specification written from protobuf's encoding and the policy in
`docs/protobuf.md`, not from the rules: a **wire hazard** endangers binary
peers (a field number keeps a field whose type, label or oneof membership
changes; a number is vacated without being reserved; a required field is
removed or added to an existing message; a reserved number is reused; an
enum label present on both sides moves to another number that the old enum
used, so an old peer decodes it as a different label), a **source
hazard** breaks source or JSON (a message, enum or oneof removed; a field
name gone, renamed at its number or moved; a field's shape changed; an enum
label gone; a reserved name reused; a required field added). The hazards
restate the policy rows of the docs in terms of numbers and shapes; they are
not encoding semantics derived independently, so the theorems protect those
rows against regressions in the rules rather than justify the rows. A label
moved to a fresh number is a value removed plus a value added, a wire hazard
only when its old number is vacated without being reserved, as for a field.

| Theorem | Rust behaviour |
| --- | --- |
| `wire_gate_iff_hazard` | On a surviving message, `--breaking wire` fails if and only if the evolution is a wire hazard. |
| `no_wire_of_kept_shapes` | Renames and deprecations at a number, removals of optional fields whose number the new message reserves, and optional additions at numbers the old one did not reserve, never fail `--breaking wire`. |
| `enum_wire_gate_iff_hazard`, `fragment_wire_gate_iff_hazard` | On a surviving enum (and across the whole fragment), `--breaking wire` fails if and only if the evolution is a wire hazard. |
| `enum_vacated_fails_wire`, `enum_reserved_reuse_fails_wire`, `issue190_repros` | A vacated unreserved enum number, a reused reserved one, and a moved label reusing an occupied number (#190) fail `--breaking wire`. |
| `source_hazard_fails_source`, `source_hazard_msg` | Every source hazard fails `--breaking source`. |
| `fails_all_iff`, `diff_ok` | Every Breaking fact names a wire or source impact, so `--breaking all` fails exactly when `wire` or `source` does. |
| `doc_rows` | Pins of the docs' rule-table rows the fragment reaches. |
| `enumReserved_inclusive` | The enum reserved-range test is inclusive at both ends (the Rust widens to 64 bits before adding one). |
| `classify_breaking_gated`, `classify_not_breaking_no_wire` | Over every `classify` input: a Breaking verdict names a wire or source impact; Review and Non-breaking verdicts carry no wire impact, and Non-breaking none at all. |
| `attribute_wire_evidence` | Exactly the documented wire rules (`type`, `oneof`, `group`, streaming, `cardinality`, `input`, `output`, `syntax`) supply wire evidence, each Breaking under its dedicated native rule (never `PROTOBUF_SURFACE_CHANGED`), while `presence` (`FIELD_SAME_PRESENCE`) breaks source only and `syntax` (`FILE_SAME_SYNTAX`) breaks wire and source (#192). |
| `rename_source_only`, `structural_only_name` | A same-number rename and a JSON name change are Breaking in source/JSON only (`FIELD_SAME_NAME`, `FIELD_SAME_JSON_NAME`); no other structural difference is a fact. |
| `type_change_wire`, `streaming_breaks_wire` | Every field type change, and every streaming change, is Breaking on the wire, in source and in JSON. |
| `additions`, `removals_source`, `deprecation_default_review` | Additions are Non-breaking except a required field; removals are Breaking in source only; deprecation and default changes are Review. |
| `gate_breaking_only`, `gate_scope_le_all`, `gate_outside_scope`, `gate_all_of_gated` | Only Breaking facts fail a gate, `all` fails whenever `wire` or `source` does, and no gate fails on a fact outside its scope. |

### Findings

#190 (fixed): `ENUM_VALUE_NUMBER_REUSED` used to fire only for a value entity
that was gone *and* whose number then held a label that had another number, so
a label moved onto a number another label kept (with its old number reserved
or aliased) missed `--breaking wire`. Running `valueNumberReusedFacts` on
every old value of a surviving enum upgrades the enum wire gate to an exact
equivalence (`enum_wire_gate_iff_hazard`, `fragment_wire_gate_iff_hazard`),
pinned by `issue190_repros`. A label moved to a fresh number with its old
number reserved (`A = 1; B = 2` to `reserved 1; A = 3; B = 2`) remains a
removal with reservation plus an addition, source-only, as for a field.

#192 (fixed): `presence` changes (proto3 `int32 a` ↔ `optional int32 a`) are
rated Breaking in source only under `FIELD_SAME_PRESENCE`, and `syntax`
changes (`proto2` ↔ `proto3`) are rated Breaking on the wire and in source
under `FILE_SAME_SYNTAX`, both certified by `attribute_wire_evidence` and
documented in `docs/protobuf.md`.

### The oracle

`lake exe oracle` writes `oracle/Protobuf.json`: the rule table
exhaustively (every neutral kind with every listed pointer string, including
lookalikes such as `/defaults` and `/file_options`, every `cardinality`
attribute and removed type's `kind`; every scope, severity and impact list),
then 625 fragment pairs (fixed ones for each docs row the fragment reaches,
the #190 repros, a label moved to a fresh number, and the 32-bit reserved bounds, then generated ones, about
half by editing the old side one to three times). For each pair it records
the model's fact set, the gate under each scope, and the specification's
hazards; the exporter refuses invalid documents and any disagreement between
`wireHazard` and `fails .wire`.

`src/contract/protobuf/formal_oracle.rs` (part of the default `cargo test`)
rebuilds each pair as a `FileDescriptorSet` (`prost_types`, no compiler),
runs the real `protobuf::diff` and `breaking_gate`, and compares the fact
sets and the gates. It also asserts that every wire hazard fails `--breaking
wire` and every source hazard `--breaking source`. A `variants!` invocation lists every neutral
`ChangeKind` (an exhaustive match, so a new variant does not compile until
listed) and the test fails unless the oracle classifies each one.

### Not covered

Services and RPCs beyond the rule table (pagination inference, input/output
and streaming facts in context), messages and enums as field types, groups,
maps, extensions, nested types, more than one message, enum or oneof,
proto3 (presence and syntax changes), options other than `deprecated` and
`allow_alias`, explicit `json_name`s and defaults, file and package changes
and renamed files, the bundled-file filter (`google/protobuf/`), Editions
(rejected before diffing), how descriptors are compiled or decoded, and the
Markdown and JSON rendering. The CLI wiring (`cli::run_diff` mapping
`--breaking` through `BreakingArg::scope` to `breaking_gate`) is covered by
`tests/protobuf_cli.rs`, not by the oracle.

## Deprecation removal overlay (#211)

The [policy design](../docs/deprecation-removal-policy.md) limits Review to
supported removals with exact old-side deprecation evidence and a full
explicit notice interval. The tables in `Severity.lean` preserve default
verdicts and leave all OpenAPI schema changes to the request, response and
reference rules. `Direction.lean` proves no downgrade without old evidence
or with an unknown or premature date, and proves that reversing a removal
leaves the addition verdict alone. `RefDiff.lean` preserves its original
verdicts through the overlay, including negated and fail-closed uses.
`Protobuf.lean` proves the unchanged wire gate and preserved impact list.

`lake exe oracle` additionally writes `oracle/Removal.json`. The CLI
harness in `scripts/formal/check-removal-policy.py` builds real input
pairs and checks the expected verdict and exit status without changing IDs,
impacts or other records. It flips each checked verdict in isolation and
verifies the harness rejects it. The policy's Rust unit replay also isolates
each Protobuf safety predicate, including combinations a valid descriptor
cannot encode. The Lean calendar is abstracted to day ordinals. The CLI
harness instantiates those ordinals with Gregorian date strings.

## Next candidates

Each is a property the current tests check by fuzzing only.

* `$ref` resolver equality (#180). `resolve::PairResolver::schemas_equal`
  skips resolving a pair it proves identical (equal roots whose transitive
  component closure is unchanged). Property: whenever it answers "equal",
  `DocResolver::resolve` of the two sides, then `canonicalize_schema_value`,
  gives equal values, so skipping the pair never hides a change. Needs a
  model of component maps, the ref-stack cycle guard and the depth cap of 64.
* Edge-diff completeness (#181), now stated executably in `RefDiff.lean`
  (see "Reference semantics of `$ref` diffs"). With refs diffed as edges, a
  change inside a shared component is reported once per (component pair,
  pointer, usage direction). `component_matches_inline` already shows each
  such report gets every occurrence's inlined verdict. Property to prove:
  regrouping the per-path view by owner gives the grouped view (with the two
  exceptions stated there), in the same direction (and `negated` exactly
  when the reach passes through `not`), and a change's verdict in the
  grouped view equals its per-path verdict; so the set of Breaking verdicts,
  and exit code 3, are unchanged. Needs total (non-`partial`) definitions
  and a model of `diff::components`' reachability walk.
