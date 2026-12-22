# AGENTS.md

This file provides guidance to Codex (Codex.ai/code) when working with code in this repository.

## What this is

Vimanam is a Rust library and CLI that converts OpenAPI/Swagger JSON specs (both 2.0 and 3.0+) into Markdown documentation, with grouping, filtering, sorting, and detail-level options.

## Commands

```bash
cargo build                          # debug build
cargo build --release                # release build
cargo run -- <spec.json> -o out.md   # run during development
cargo run -- diff old.json new.json  # compare two spec versions
cargo test                           # integration tests in tests/cli/ against tests/fixtures/*.json
cargo test optional_request_body     # run a single test by name substring
cargo fmt && cargo clippy            # format / lint
scripts/compare-baseline.sh          # byte-for-byte output comparison against a baseline binary (see scripts/README.md)
```

CI (`.github/workflows/ci.yml`) runs format, lint, default/core-only tests, release-gate Python tests, action pin validation, and an MSRV 1.96 build on main pushes and PRs. Stable and MSRV builds have separate Rust caches; only main saves caches. Superseded PR runs are cancelled; main runs are retained. Packaging checks run on main and on PRs changing release configuration/manifests. Scheduled CI runs only the dependency audit.

Release (`.github/workflows/release.yml`) requires the exact tagged commit's latest full `ci.yml` push run on main to succeed, including all required jobs; it waits up to ten minutes for queued/running CI and never reruns tests. The tag must match `Cargo.toml`. After the five platform builds and hosting succeed, the reusable `publish-crate.yml` publishes the verified crate with `cargo publish --locked`, alongside Homebrew publication. Crates.io retains prerelease publishing; Homebrew remains stable-only.

Regenerate release CI with `python3 scripts/generate-release.py`, not bare `dist generate`. Native action SHA pins live in `dist-workspace.toml`; the helper preserves the pre-plan CI guard and crates.io prerelease behavior. `python3 scripts/generate-release.py --check` verifies the full output without editing the worktree. Run gate regressions with `python3 -m unittest discover -s scripts -p 'test_*.py'`. See `scripts/README.md`.

Real-world specs for manual testing may live at the repo root: `swagger.json` (small), `openapi.json` and `openapiv2.swagger.json` (~3 MB each). These and the root `*.md` sample outputs (`summary*.md`, `basicoutput.md`, `fulloutput.md`, etc.) are gitignored local artifacts — they won't exist in a fresh clone, and they're not docs to edit.

## Architecture

The executable in `main.rs` handles argument parsing, logging and exit codes; it delegates to the feature-gated `cli::run` adapter with a writer and notice callback. Core library modules never write to stdout/stderr. Pipeline in `cli::run`: CLI args → `config::build_config` → `parser::parse_openapi` → `markdown::generate_markdown` → `report::write_report` (unless `--no-report`). Five paths short-circuit before the pipeline: the `completions <SHELL>` subcommand (`Commands` enum in `config.rs`, rendered with `clap_complete` / `clap_complete_nushell`), the `man [--out-dir DIR]` subcommand (`Commands::Man`, rendered with `clap_mangen`), the `diff <OLD> <NEW>` subcommand (`Commands::Diff(Box<DiffArgs>)`, handled by `cli::run_diff`), `--stats`, which computes `stats::compute` and prints a table instead of Markdown, and `--costs`, which computes `costs::compute` and prints token-cost breakdowns. `cli::run` returns whether breaking changes need exit 3; `main` maps errors to exit 1. `src/lib.rs` deliberately reexports parsing, IR/config models, diff/JSON types, operation/schema validation and Markdown rendering. Default features enable `cli` plus every adapter (`openapi`, `yaml`, `protobuf`, `graphql`, `gitrefs`); `cli` enables `clap`, `clap_complete`, `clap_complete_nushell`, `clap_mangen`, `env_logger`, and all five adapters, and the binary and CLI integration harnesses require it. `cargo test --no-default-features` covers the minimal core library, while `--no-default-features --features openapi` (or `openapi,yaml`, `protobuf`, `graphql`) builds lean adapter subsets and `wasm32-unknown-unknown` targets.

- `src/cli/accept.rs` — CLI-only accept-file support (`--accept`, default `.vimanam/accept.toml` from cwd, `--strict-accept`) parsed with the optional `toml` dependency enabled by `cli`: TOML validation, exact ID matching with vc1_/vc2_ namespace rules, path/coordinate narrowing, UTC expiry, stale/scope warnings, and strict exit handling.
- `src/cli/config.rs` — clap `Cli` struct and `*Arg` value enums, converted into the internal `DocConfig`. Grouping precedence in `build_config`: `--flat` > `--method` > `--group-by` > default (service). `input` is `Option<PathBuf>` marked `required = true` with `subcommand_negates_reqs` on the command, so `vimanam completions bash` needs no FILE while bare `vimanam` still errors; `args_conflicts_with_subcommands` rejects mixing conversion flags with a subcommand.
- `src/cli/diff_inputs.rs` — resolves file-pair or Git-ref diff inputs before output creation. `--spec` anchors a root-relative path at `--to-ref`; omission requires a unique candidate there, followed backward via `gitrefs::Repository::materialize_follow`. Paired `--from-spec`/`--to-spec` materialize literal per-ref paths for undetectable move+rewrite histories. Actual historical paths choose the parser, and the same bytes supply JSON hashes and the existing semantic diff pipeline. No candidate fallback when lineage fails.
- `src/gitrefs/mod.rs` — core Git worktree discovery, candidate sniffing and exact committed bytes. `materialize_follow` uses a backward `git log --follow` fast path only when the requested target is an ancestor, the complete interval has exactly one parent per commit, and the repository is not shallow. Every file-touch event is verified with the full parent-edge `diff-tree -M50% -l0` mapping; unexpected records, breaks or mismatches fall back. Merge/sibling/forward histories use the existing merge-aware traversal, including older shared commits and broken-route provenance. NUL-delimited machine output preserves literal byte paths. `scripts/benchmark-gitrefs.py` and `scripts/README.md` measure release binaries on generated scratch histories.
- `src/models/` — two layers of types, one file each: `spec.rs` holds the serde structs mirroring the OpenAPI spec (`OpenApiSpec`, `Operation`, `Parameter`, ...), `schema.rs` the schema model (`Schema`, `AdditionalProperties`, the 3.1 `type`-array normalisation), and `ir.rs` the spec-version-agnostic intermediate representation (`ApiDocumentation`, `Endpoint`, `Service`, `DocConfig` enums). The IR is what the generator consumes. `mod.rs` re-exports every name the rest of the crate and `lib.rs` use, so `crate::models::X` (and the public `vimanam::Schema`-style paths) are stable regardless of which part holds the item.
- `src/parser.rs` — deserializes the spec and flattens it into the IR. Handles both versions via serde alias (`swagger`/`openapi` field), derives "services" from tags (falling back to per-operation tags, then a default `"API"` service), merges path-level and operation-level parameters, represents an OpenAPI 3.0 `requestBody` as a synthetic `body` parameter, and resolves `$ref`s during extraction. On deserialize failure it re-parses as generic JSON to produce targeted error messages.
- `src/markdown/` — markdown generation, split into submodules behind the `generate_markdown` entry point in `mod.rs` (which also holds the `--max-tokens` budget logic that re-renders at progressively lower detail). `views.rs` has one `generate_*` function per grouping mode plus shared preamble/filter/sort helpers; `endpoint.rs` renders a single endpoint, branching on `DetailLevel`; `schema/` renders schema field tables (`mod.rs` the entry points, `context.rs` `SchemaContext`, `rows.rs` row collection and table writing, `count.rs` the pre-render row/component counts the budgets use, `labels.rs` type labels); `examples.rs` renders example blocks. Writes through a generic `W: Write` (file or stdout).
  - Schema rendering is memoized per document via `schema::SchemaContext`: each body view (the four that render endpoints) creates one context, threads `&mut` it through `write_endpoint` → `write_schema_table`, then calls `render_schema_definitions` to emit the trailing `## Schema Definitions` section. By default a component `$ref` renders as a one-row link (`[Name](#schema-name)`) and is expanded once in that section; `--inline-schemas` flips the context to the old fully-inline expansion (with `ref_stack` cycle detection). Endpoint heading anchors come from `views::endpoint_anchor`, which scopes by service in the service view so a multi-tag operation rendered under several services keeps unique anchors.
- `src/report.rs` — Spec Hygiene Report: `analyze(&ApiDocumentation, &DocConfig) -> HygieneReport` (counts plus lists, data-only so a future TUI can reuse it) and `write_report`. Analyzes the same filtered endpoint set the body rendered (`markdown::visible_endpoints`); service count is services with at least one visible endpoint. `Endpoint.untagged` is set by the parser when the default-service fallback fired, which is the only way to tell an untagged operation from one tagged with the default name.
- `src/diff/` — `diff` subcommand. `mod.rs` holds the change vocabulary (`Severity`, `Change`, `ChangeKind`, `FailClosed`, `Direction`, `SchemaUse`, `UseLocation`, `ComponentRef`, `EndpointMatching`, `MoveRule`), `SpecDiff`, `diff`/`diff_with`/`diff_with_resolver`, and re-exports every moved item so `diff::X` paths are stable. `severity.rs` is the whole breaking/non-breaking/review rule table, doc-commented and unit-tested row by row; `operations.rs` compares endpoints, parameters and their schema uses (and the `v<digits>` move rule); `media.rs` matches media types (#154); `body.rs` and `responses.rs` are the two per-use comparisons; `components.rs` the shared-component edge walk; `unparsed.rs` `definitions` entries that do not deserialise (#188); `deltas.rs` `--report`; `extensions.rs` `--exclude-extension`; `test_support.rs`, `tests.rs`, `shared_pair.rs` and `shared_pair_tests.rs` are `#[cfg(test)]`. The OpenAPI-agnostic JSON value differ (`diff_values`, `ValueChange`, `locate`) lives in `value.rs`; machine-readable `--format json` output lives in `json.rs`. Endpoints match on `(METHOD, path)` (a webhook operation's `path` is its identity string `webhooks/NAME`), parameters on `(name, in)`, responses on status code. Bodies are compared as resolved schemas: `resolve::DocResolver::resolve` inlines every `$ref` (ref-stack cycle guard, depth cap 64, unresolvable refs kept literal; components serialized once per document), and `resolve::PairResolver::schemas_equal` skips resolving and comparing a pair it proves identical (equal roots whose transitive component closure is unchanged); one `PairResolver` is shared by the core differ, the v2 fact passes and pagination (which only resolves the top `PAGINATION_LEVELS` JSON levels). A change under a cross-linked cycle is reported once per path, so a real Stripe release diff is still intractable (#152). `utils::canonicalize_schema_value` sorts `required`/`enum` (and multi-type `type` unions), strips `description`/`title`/`example`/`deprecated`/`$schema`/`x-*` from schema objects (not from property names; schema-level `examples` is semantic and kept) and sorts keys, then the generic `diff_values` yields JSON-pointer `ValueChange`s. OAS2 non-body parameter types are rebuilt from `type`/`format`/`items`/`enum` in `Parameter.extensions`.
- `src/stats.rs` — `--stats` dry-run: one row per visible service, `~TOKENS` = `markdown::estimate_tokens_with` (`chars/4` by default, configurable via `--token-estimator` / `--chars-per-token`) of a real render narrowed to that service, `TOTAL` = one whole-document render (so rows need not sum to the total; multi-tag endpoints count once in TOTAL). Conflicts with `-o` and `--max-tokens`.
- `src/costs.rs` — `--costs` dry-run (#47): per-endpoint slice costs (render narrowed to one endpoint via its `--operation` selector plus service filter), per-schema definition/use/amplification rows, hotspots. TOTAL and use-site counts come from one instrumented whole render: `markdown::render` returns a `ViewRender` whose `schema_uses` are recorded by `SchemaContext` during schema-table rendering (observation only — output bytes unchanged). Amplification is a separate model (uses × `markdown::inline_expansion_tokens`, cycle-guarded), not the linked output's cost. Conflicts with `-o`, `--max-tokens`, `--stats`, split/Skill output and schema selection; `--inline-schemas` is honored.
- `src/selection.rs` — diagnostics for `--operation`/`--operation-id` (the `OperationSelector` in `DocConfig`, applied as one more filter in `views::passes_filters`): `unmatched_selectors` checks every value against the whole spec before rendering (exit 1, with a deterministic edit-distance hint), and `filtered_out_warnings` names the filters (`views::removing_filters`) that removed a selected operation. `--operation` paths match `Endpoint::path` byte for byte — the same string `diff` reports, without Swagger 2 `basePath`. `--include-operation`/`--include-operation-id` (`DocConfig::method_exceptions`) exempt an operation from `--method-filter` only and get the same diagnostics; `validate_exclusions` rejects a selector naming something `--exclude-extension` removed.
- `src/diff/extensions.rs` — `--exclude-extension` for `diff`, `history`, `surface` and conversion. A schema or service used only by excluded operations goes with them; one used by no operation stays (#270). `SchemaGraph` decides what counts as a use, in every reference spelling (discriminator descendants, percent-encoded names, anchors, `$id`): a missed use hides a change to a public type, so extend it there rather than in the resolver. A discriminated hierarchy stays whole when a remaining operation uses any part of it: a kind (`Cat`) and a wrapper around every kind (`PetWithOwner`) extend the base alike, and every attempt to tell them apart hid real changes. It also reads `ApiDocumentation::source` (the parsed text, re-read as raw JSON only when an exclusion removed something), because the typed model drops references it has no field for (multipart `encoding`, header `content`, components with a boolean `required`). Compare two documents with `exclude_extensions_pair`, never two single calls: a type internal on one side and unused on the other must go from both. Conversion filters in place before validation, so every output mode sees the filtered document.
- `src/utils.rs` — `$ref` resolution against `components`/`definitions`, server URL and security-scheme extraction, anchor-id cleaning, response content-type detection.
- `src/resolve/` — the `$ref` machinery `diff` compares with. `refname.rs` is what a reference names (component name or local pointer) and the grammar role of its node; `inspect.rs` the cheap "these two are identical" and "no reference here can move" proofs; `doc.rs` `DocResolver` (one document's components, serialized once each); `pagination.rs` the shallow resolution pagination inference reads; `walk.rs` the walk state and the regions a cut walk closed; `pair.rs` `PairResolver`, `RefEdge` and the reference-edge walk. `mod.rs` holds the depth and expansion-budget constants and re-exports the surface.

Unknown spec fields are preserved via `#[serde(flatten)] extensions` maps on most model structs rather than failing deserialization.

## Gotchas

- `src/markdown/schema_selection.rs` implements standalone `--schema NAME` and `--schema-field NAME#JSON_POINTER` reads, implying full metadata and suppressing endpoint hygiene. Repeatable pointers prune unrelated structural siblings while retaining ancestor metadata; pointers may cross refs and consumed-token recursive refs. Validate before creating any output. Selectors conflict with tree mode and service-oriented stats; exact operation selectors add context only. Explicit selections over `--max-tokens` stay intact with Markdown/stderr overage notices, even budget zero.
- `--schema-depth 0..=24` bounds property/items/composition/additionalProperties/ref edges from original roots, including linked definitions and split/Skill files. `SchemaContext::discover` relaxes minimum root depths transitively before rendering; split queues use minimum depths. Field-selector ancestor paths and leaf metadata survive smaller limits. All truncation has types/requiredness and source retrieval commands (omitted under `--no-retrieval-hints`), never nonexistent fuller-file links. Without selectors, depth requires full detail with schemas. Default output is preserved; depth does not implicitly change full trees.

- `src/markdown/split.rs` renders `--split service|tag|endpoint -o DIR` trees separately from the single-file pipeline. `--overview-max-tokens` affects only `index.md`, with complete navigation retained in `index-all.md` when needed. Detail pages use the requested level and external `SchemaContext` links into shared `schemas/` pages. A hash manifest preflights all output paths, rejects a symlinked output directory or a symlink inside it (ancestors above the output directory may be symlinks, #264, unless the path contains `..`) and edited/unmanaged collisions, and cleans up only unchanged obsolete generated files. No directory-wide deletion. `--split` conflicts with `--max-tokens`, `--stats`, and `--inline-schemas`.

- `--output-mode skill -o DIR` uses `TreeLayout::Skill` over the endpoint split engine, adding YAML-frontmatter `SKILL.md` and service/endpoint/schema directory hubs. `apply_skill_profile` finalizes detail bytes before computing read estimates (`chars/4` by default, configurable via `--token-estimator` / `--chars-per-token`) in hubs, then measures hubs for root navigation (no circular cost annotations). `--overview-max-tokens` limits only `SKILL.md` (default 1600), with complete service navigation in `index.md`. One endpoint file is shared across multi-tag service hubs. Filters/detail flags and manifest protections are reused; skill mode conflicts with `--split`, `--max-tokens`, `--stats` and `--inline-schemas`.

- `--no-retrieval-hints` and `--source-label <LABEL>` (#239) control the `vimanam ...` source-retrieval commands in truncation rows, schema read blocks, and split/Skill notices. They conflict with each other (clap exit 2) and are hidden Markdown-only `surface` flags (rejected exit 1); `--source-label` must be non-empty/non-whitespace, control-free, and not start with `-`, and is single-quote shell-escaped in commands (`|` additionally escaped as `\|` in site-B table cells only). Under `--source-label`, absolute `-I/--proto-path` values are rejected before parsing/output (exit 1, path-free message) so stderr and trees stay checkout-independent. `DocConfig::source_is_proto: Option<bool>` decouples proto `-I` emission from the label (`None` falls back to the emitted token's `.proto` extension for library callers; CLI sets `Some` from the actual input); site-G schema-page commands keep omitting `-I`. `split.rs` must always read the source token from `config.source_path` (falling back to `input` only when `None`), never raw `input`. GraphQL warning and parse/read error labels use `GraphqlLabel::{Path, Prefix, Relative}` (default `Path` keeps byte-identical messages; `Relative` is file name/`input` and relative directory paths). Omission grouping always keys on the full command; `summarize_omissions(omissions, hints)` only drops the printed suffix.

- The hygiene report is appended by default to every conversion, outside the `--max-tokens` budget and separated from the body by exactly one blank line and `---` (`cli::write_output` buffers the body to normalise trailing newlines). Tests asserting on body text usually don't need `--no-report`, but anything asserting `ends_with` or exact output does. `--stats` never emits the report.

- `diff --fail-on-breaking` exits 3 (not 1) when a breaking change exists, after writing the full report; "Needs review" changes never trip it. `diff` compares a body or response media type by media type, matched by `diff::media_key` (#154: RFC 9110 case-insensitive type/subtype/parameter names, values and wildcards exact, old side's spelling; removed media type Breaking, added Non-breaking; `media_type` on the change and `UseLocation`), falling back to the first schema (`markdown::response_schema`, `media_type: None`, byte-identical to 2.2) when each side has the same single media type, a side has none, or a side is Swagger 2 (`consumes`/`produces` are not compared); matches endpoints by exact path string (a path-template rename is remove+add), and its `-o` is its own flag — top-level conversion flags conflict with subcommands.
- `--include-schemas` and `--include-examples` only take effect at `--detail full`. `--inline-schemas` only changes how `--include-schemas` renders, so it does nothing on its own.
- Output determinism is a tested invariant (`output_is_deterministic` in `tests/cli/conversion.rs`): `paths`, `responses`, and `content` use `IndexMap` to preserve spec order. Don't swap them back to `HashMap`.
- The blanket `*.md` ignore in `.gitignore` has explicit exceptions for `README.md`, `AGENTS.md`, `CLAUDE.md`, `tests/fixtures/**`, `scripts/compare-fixtures/**`, and `scripts/README.md` — new tracked markdown or fixtures need an exception too.

## Neutral JSON contracts

`src/contract/` adds the neutral surface, stable `ve2_` entity / `vc2_` change IDs,
format-native coordinates and adapter-owned verdicts. `contract::openapi` adapts
and compares OpenAPI beside unchanged `parse_openapi` / `diff::diff` APIs;
it is a directory module: `mod.rs` the adapter and `parse`/`diff` entry
points, `surface.rs` the `adapt` walk and coordinates, `facts.rs` the aligned
fact pass, `components.rs` shared-component and deprecation facts,
`pointers.rs` presence projections and pointer predicates, `pagination.rs`
the pagination inference, `extensions.rs` `--include-extensions` (metadata plus `extension_changed` facts, #272),
`removal.rs` moved operations' removal sides, `summary.rs` the v2 totals.
`diff --format json` defaults to `--contract 2`; `--contract 1` selects the
unchanged v1 serializer/IDs/verdict. V2 adds independent named-type/service facts
and conservative review-only pagination inference; v2 JSON breaking exits use
v2 summary verdicts. Markdown keeps legacy tables and gating, with a separate v2 summary and independent type and pagination facts. Preserve
explicit v1 fixture expectations. See `docs/neutral-contract-v2.md` for identity,
input/output direction, pagination evidence and future GraphQL/protobuf mappings.


## Protobuf adapter

`src/contract/protobuf.rs` compiles `.proto` sources in pure Rust with `protox`
(including Google well-known imports and `source_code_info`, no external
`protoc` required) and Rust-decodes complete binary FileDescriptorSets.
Proto2/proto3 only: reject Editions/unknown syntax before prost-reflect, which
cannot safely decode their features. Preserve original descriptor bytes and
custom options. Neutral field IDs use message FQN+number; enum label IDs add
names to preserve aliases. Safe same-number renames break source/JSON only;
reserved-identity reuse and type changes supply wire evidence. Enum reserved
bounds use wide integers.

`--breaking` scopes protobuf failure gates only; `--contract 1` rejects protobuf
before output creation. `cli::diff_inputs` resolves committed regular proto
files directly from Git blobs in memory via a custom `protox` `FileResolver`,
using only ref-relative confined import roots. Do not read imports from current
worktree during Git comparisons or extend OpenAPI candidate discovery
implicitly. Renderer IR uses native RPC/result labels; existing budgets/schema
selectors/Skill manifest protection apply. Tests in `tests/protobuf.rs` and
`tests/protobuf_cli.rs` cover pure-Rust source compilation, descriptor parity
(CI installs a pinned checksum-verified `protoc` solely for the `protoc`
descriptor parity test), and Git-ref resolution. See `docs/protobuf.md` and
fixture provenance for limitations and native rules.

## GraphQL adapter

`src/contract/graphql.rs` parses SDL with apollo-parser (multi-file merge,
schema and type extensions applied after all definitions, duplicate/unknown
types rejected)
and introspection JSON into one `Document`; built-in scalars, built-in
directives (`@skip`, `@include`, `@deprecated`, `@specifiedBy`, `@oneOf`), and
`__` types are excluded so both sources compare equal. Custom directive
definitions (`@name`, `@name(arg:)`) are compared across both sources. Defaults
are canonical GraphQL literals. `diff` owns the directional rule table and native rule names;
`adapt` produces the v2 surface (root fields are operations, coordinates like
`Type.field(arg:)`). Relay pagination needs edges/node/pageInfo plus
first/after. Renderer IR uses `QUERY`/`MUTATION`/`SUBSCRIPTION` methods with
coordinate paths and a `result` response. Introspection JSON is sniffed from
bytes (`"__schema"`), so OpenAPI JSON detection is unchanged. `diff --context`
is GraphQL-only. Tests: `tests/graphql.rs`, `tests/graphql_cli.rs`; see
`docs/graphql.md` and fixture provenance.
