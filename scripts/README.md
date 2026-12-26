# scripts

## Release workflow maintenance

Use cargo-dist 0.32.0 and Python 3.11+ to regenerate the release workflow:

```bash
python3 scripts/generate-release.py
python3 scripts/generate-release.py --check
python3 -m unittest discover -s scripts -p 'test_*.py'
```

`generate-release.py` generates from the current tracked and unignored files in
an isolated temporary snapshot, so `--check` never edits the worktree. Action
SHA pins come from `[dist.github-action-commits]` in `dist-workspace.toml`.
Update those pins before regenerating when Dependabot changes release actions.
Do not use bare `dist generate`: it omits these customizations.

- The plan job calls `require-green-ci.py` **before any dist commands**, with
  read access to Actions. It resolves the checked-out commit and requires the
  latest full `ci.yml` push run on `main` for that exact SHA to succeed. It checks
  the stable test, MSRV build, and dependency audit jobs in the latest attempt,
  rejecting missing/skipped jobs, failed/cancelled runs, PRs and scheduled audits.
  Queued/running or not-yet-visible CI is polled for up to ten minutes; API
  errors block the release. The tag must be `v` plus the package version.
  A failed plan blocks both builds and publishing. A parallel custom plan job
  is insufficient: cargo-dist's host job allows skipped build jobs.
- The reusable crates.io publisher runs after successful builds and hosting,
  including prereleases, while the Homebrew tap remains stable-only. Cargo's
  packaged-source verification build is retained; release never runs tests.
- The container image job has a condition of its own. A prerelease skips the
  Homebrew job, and GitHub skips later jobs that have an implicit condition
  after any skipped job (actions/runner#2205).

CI checks the generated output and packaging plan on main and on PRs changing
manifests, workflow files or release scripts. Ordinary source-only PRs skip that
step. Gate regression tests always run and use mocked read-only GitHub API
responses, without publishing or sleeping.

### Container image

`.github/workflows/container-image.yml` runs after everything else in a release
and publishes `ghcr.io/noemaforge/vimanam`:

1. `release` and `build` download the Linux archives from the GitHub Release,
   check their checksums and provenance, and build one image per architecture
   (`container/build.sh`). `container/smoke-test.sh` tests each on its own
   architecture. These jobs cannot write to the registry.
2. `assemble` combines the two tested archives (`container/image.py merge`).
3. `publish` pushes the result by digest, then signs and attests the digest. It
   requires the cosign signature, and the provenance on GitHub and in the
   registry (`container/signatures.sh`), and only then moves the tags.
4. `release-notes` adds the digest and the verification commands to the release
   notes, between two HTML comments, so repeating it replaces them.

A pull request that changes these files runs steps 1 and 2 on the latest release.

If a job fails, the rest of the release is already complete. Use "Re-run failed
jobs" on the release run. A version tag is set after signing and never replaced:
a repeat goes on with the published image and makes only what is missing. To
restore a signature or provenance that was lost later, re-run the "Publish, sign
and tag" job of that release, which GitHub allows for 30 days. If a repeat built
another image, it signs the published one only when a signature or provenance
from this workflow and tag still exists for it. A repeat runs the workflow as it was at the tag; to fix the workflow itself, make
a new release.

**Once, after the first image is published:** GitHub creates packages as
private. An organization owner has to open the
[package settings](https://github.com/orgs/noemaforge/packages/container/vimanam/settings),
choose "Change visibility" and make it public. This cannot be undone. If "Public"
is not offered, allow public packages under the organization's Packages settings
first. The `publish` job warns until the image can be pulled without signing in.
The package is linked to this repository by its first publish from the workflow;
do not push to that name by hand before then.

Dependabot updates the digests in `docker/Dockerfile` (base image) and
`docker/Dockerfile.tools` (BuildKit and the SBOM scanner).

## `benchmark-gitrefs.py`

Measures the Git history engine through two release CLI binaries on generated
scratch repositories. Requires Python 3 and Git; the counting wrapper uses a
POSIX shell. No private specs or external repositories are used. The benchmark
creates committed JSON specs with 400 unrelated edits, a 20-step detectable
rename chain followed by a major later rewrite, and a merge requiring the
existing merge-aware fallback. Setup uses `git fast-import` outside the timers.

Build the pre-optimization baseline from the merged #113 tree, then the current
release binary. Keep the baseline binary outside the shared Cargo target directory:

```bash
git worktree add --detach /tmp/vimanam-gitrefs-before 190e3198d367abc25b6b66ad1e3af6a872e98cb5
cargo build --release --locked --manifest-path /tmp/vimanam-gitrefs-before/Cargo.toml
cp /tmp/vimanam-gitrefs-before/target/release/vimanam /tmp/vimanam-gitrefs-baseline
git worktree remove /tmp/vimanam-gitrefs-before
cargo build --release --locked
python3 scripts/benchmark-gitrefs.py /tmp/vimanam-gitrefs-baseline target/release/vimanam \
  --commits 400 --renames 20 --runs 5 --output /tmp/vimanam-gitrefs-results.json
```

Each scenario warms up each binary once, then records five whole-CLI wall times
with `time.perf_counter` and counts Git invocations through a PATH wrapper.
Timings include fixed CLI discovery/parsing/rendering costs and the wrapper's
overhead; these are end-to-end measurements, not isolated Git CPU timings.
Logging is disabled. The script rejects inconsistent subprocess counts and
compares parsed JSON between every run and binary, excluding only
`generator.version` for the package bump. It records every timed sample,
platform, Git version, binary versions and binary SHA256 hashes in JSON.
Adjust `--commits`, `--renames` and `--runs` to repeat at another scale.

The fast path covers backward ancestor comparisons whose complete interval is
linear and whose repository is not shallow. It uses
[`git log --follow`](https://git-scm.com/docs/git-log#Documentation/git-log.txt---follow)
to locate file-touch commits, then verifies each one using the engine's existing
full parent-edge rename rules. This retains the same 50% Git rename heuristic;
a move combined with a major rewrite in one commit can remain undetectable.
Once paths are identified, semantic API comparisons have no similarity threshold.
Forward and sibling comparisons, merges, shallow repositories, unexpected log
records and mapping mismatches keep the existing traversal. Merge fallback adds
two probe calls; neither merge traversal nor the older-common-commit search is
cached or optimized by this change. Small histories or specs edited in nearly
every commit may see little benefit or additional probe overhead.

The checked-in `benchmark-gitrefs-results.json` records the 2026-10-07 run on
macOS 26.7.1 ARM64 with Apple Git 2.54.0. The 1.6.0 baseline was built from
#113's reviewed head `de780d9fe86f83d1bcd61bb2ac0ecaaa75760ade`, whose tree
matches merged commit `190e3198d367abc25b6b66ad1e3af6a872e98cb5`. Both binaries
used `cargo build --release` and Rust 1.96.1; the candidate reports 1.7.0.

| Generated history | Baseline median | Optimized median | Git subprocesses before → after | Median speedup |
|---|---:|---:|---:|---:|
| 400 unrelated commits | 16.139s | 0.609s | 413 → 15 | 26.52× |
| 400 commits, 20 renames, later rewrite | 16.820s | 1.391s | 414 → 36 | 12.09× |
| 400 unrelated commits plus merge | 15.661s | 16.679s | 416 → 418 | 0.94× |

These counts include five fixed calls outside `materialize_follow`: two for
repository discovery and three for materializing the newer spec. The method's
counts are therefore 408 → 10, 409 → 31 and 411 → 413, respectively.
The merge scenario showed no measured benefit (6.5% slower here), with two
additional probes. Timings vary by machine and load; the raw file retains the
sample ranges, and these measurements are not a promise for other repositories.

## `benchmark-diff-refs.py`

The timing check for `vimanam diff` on large `$ref` graphs (#152, #181). It uses only the standard library, needs Git, and uses the same `--corpus` layout as `benchmark-public.py` (`openai-repo/`, `stripe-openapi/`). It extracts pinned OpenAI and Stripe revisions and runs each pair serially in Markdown, v1 JSON and v2 JSON: the OpenAI pair, a Stripe self-diff, the published Stripe benchmark pair, and the 15 consecutive release pairs of the last 16 `openapi/spec3.json` commits (`a402765` … `bcfd59f`), which only finish since `$ref` targets are compared as edges (#181). It reports the median and min–max wall time, peak RSS (`wait4`), and output bytes and SHA-256. With `--baseline BIN` it runs a second binary on the same inputs and exits 1 if any output differs where the baseline finished within `--baseline-timeout` (default `--timeout`); `--allow-different` reports differences without failing, for a baseline from before #181 on specs with `$ref`s. `--only stripe-releases` runs just the release pairs.

```bash
python3 scripts/benchmark-diff-refs.py --binary target/release/vimanam \
  --baseline /tmp/vimanam-main --corpus /tmp/vimanam-eval-corpus --runs 5
```

## `benchmark-public.py` and `eval-context-accuracy.py`

Reproducible evaluation scripts backing the [Benchmarks](https://docs.vimanam.dev/benchmarks/) section (one standalone page, one upgrade comparison and one external-tools page per release). Both use public open-source specifications (pinned SHAs for Stripe OpenAPI, OpenAI OpenAPI, GitHub GraphQL, SpaceX Land GraphQL, OpenTelemetry Proto, and gRPC Health) plus three checked-in synthetic multi-file Protobuf specs under `scripts/eval-fixtures/protos/`:

- `scripts/benchmark-public.py` → `scripts/benchmark-v<NN>-results.json` (one file per release; `benchmark-v22-results.json` is 2.2.0 against 2.1.0, `benchmark-v23-results.json` is 2.3.0 against 2.2.0, `benchmark-v24-results.json` is 2.4.0 against 2.3.0, `benchmark-v25-results.json` is 2.5.0 against 2.4.0): runs `hyperfine 2.0.0` (`median`, Q1–Q3 `IQR`, `min`, `max`, `mean`, `stddev`, peak RSS, CPU instructions, raw `samples_ms`, and disjoint-IQR checks), pins exact upstream commit SHAs (`PINNED_REVS`), compares `tiktoken` (`o200k_base`) BPE tokens against Vimanam's `chars / 4` estimate, benchmarks a generated 200-file `.proto` Git repo (`git fast-import`), compares against `oasdiff`, `buf breaking`, `graphql-inspector`, and `protoc-gen-doc`, and reconciles OpenAI `a01e367..373f26a` breaking findings.
- `scripts/eval-context-accuracy.py` → `scripts/eval-context-accuracy-v<NN>-results.json` (`eval-context-accuracy-results.json` is the 2.2.0 run; `--provider cursor --model auto` writes an additional second-client capture such as `eval-context-accuracy-v24-cursor-auto-results.json`): a serial (`--workers 1`), repeated-trial (`--trials 3`) evaluation with 11 tasks and 6 conditions, graded by deterministic programmatic JSON assertions on `claude-haiku-5-5` (zero tools, isolated system prompt) or Cursor CLI `agent -p --mode ask` (empty temp workspace). The conditions are `no_spec`, `summary`, `routed_e2e`, `fixed_slice`, `oracle_slice` and `raw_spec`.
  - **Cache protocol.** Every graded trial prepends a fresh nonce to each user prompt, so all graded trials are cold-cache calls and no trial reads another's cache. Right after trial 1 of each cell, its exact prompts are re-sent with the same nonce (`warm_replay`). The replay measures cost and token use only and is not graded. Each call records `uncached_input_tokens`, `cache_creation_input_tokens` and `cache_read_input_tokens`. Report cold against cold and warm against warm. Mixing the two inflated the earlier cost ratio from about 102× to 161×.
  - **`oracle_slice`** is the operation at `--schema-depth 2` plus `--schema` for exactly the named types that hold the answers. The build fails unless every task's `answer_markers` appear in it. `routed_e2e` vs `oracle_slice` isolates routing quality, and `oracle_slice` vs `raw_spec` isolates slice readability. `fixed_slice` (operation only, depth 2) remains a deliberately naive single-turn baseline.
  - **`answer_coverage`** is the fraction of answer markers present in each condition's context (per trial for `routed_e2e`). It separates "the answer was not retrieved" from "the answer was retrieved but misread".
  - **Tasks.** Three synthetic multi-file `.proto` fixtures (`scripts/eval-fixtures/protos/`) rule out memorization. `pb_otel_trace_export` is a real public spec whose answers sit beyond depth 2, so it exercises the follow-up path on non-synthetic input. It is memorization-prone: `no_spec` sometimes answers it fully from training data, so it shows the follow-up path runs, not that the context was needed. `--only-tasks a,b` runs a subset for smoke checks.
  - **Grading.** Each trial stores its parsed `answer`, so results can be re-graded without new API calls. `required_fields` accepts the `request.` / `body.` prefix that Vimanam renders on inline request bodies (#156). `routed_e2e` takes at most `MAX_SCHEMAS` (3) `--schema` names per turn, and both prompts state that limit.
  - Other recorded data include exact target routing (`route_target_matched`), follow-up use (`followup_rate`), Stripe `7.9 MB` raw overflow (`Prompt is too long`), SHA-256 of the entry spec for each task (`meta.corpus_sha256`), and Claude API tokens alongside `o200k_base` BPE and `chars / 4`.

### Corpus

Both scripts read public specs from `--corpus`. Use these exact revisions for the LLM eval. Its results record entry spec hashes in `meta.corpus_sha256`. The pinned OpenTelemetry checkout and the checked-in fixtures supply the Protobuf imports.

```bash
C=/tmp/vimanam-eval-corpus; mkdir -p "$C" && cd "$C"
git clone -q --filter=blob:none --no-checkout https://github.com/openai/openai-openapi.git openai-repo
git -C openai-repo show 498c71d:openapi.yaml > openai.yaml
git clone -q --filter=blob:none --no-checkout https://github.com/stripe/openapi.git stripe-openapi
git -C stripe-openapi checkout -q 5237fa0 -- openapi/spec3.json openapi/spec3.yaml
git clone -q --filter=blob:none --no-checkout https://github.com/octokit/graphql-schema.git octokit-graphql
git -C octokit-graphql checkout -q 82ff2d4 -- schema.graphql schema.json
git clone -q --no-checkout https://github.com/open-telemetry/opentelemetry-proto.git otel-proto
git -C otel-proto checkout -q d31f7ac -- opentelemetry
```

```bash
# Re-run public performance, BPE calibration, and 4 external baselines
uv run --with tiktoken python3 scripts/benchmark-public.py \
  --baseline /tmp/vimanam-v2.2.0/target/release/vimanam \
  --candidate target/release/vimanam \
  --corpus /tmp/vimanam-eval-corpus \
  --runs 10 \
  --output scripts/benchmark-v23-results.json

# Re-run the serial 3-trial LLM evaluation (cold trials + warm replays; ~1 h, a few USD)
uv run --with tiktoken python3 scripts/eval-context-accuracy.py \
  --vimanam target/release/vimanam \
  --corpus /tmp/vimanam-eval-corpus \
  --model haiku \
  --trials 3 \
  --workers 1 \
  --output scripts/eval-context-accuracy-v23-results.json
```

### v2.6.0 benchmarks

Use release binaries built with `cargo build --release --locked` from the
`v2.5.0` and `v2.6.0` source trees. Keep a copy of each binary, set
`BASELINE`, `CANDIDATE`, and `CORPUS` to absolute paths, and prepare the
[pinned corpus](#corpus). The timing capture used Apple M3 Pro, macOS 26.7.3,
Rust 1.96.1, Hyperfine 2.0.0, libprotoc 36.2, oasdiff 1.43.0,
openapi-changes 0.4.4, @useoptic/optic 1.0.9 (with transitive `ajv` pinned to
`8.17.1`), buf 1.76.0, GraphQL Inspector 7.0.10, and protoc-gen-doc 1.5.1. Run
timing commands in sequence on an otherwise idle machine.

Buf's Git-ref comparison needs a complete OpenTelemetry clone. The benchmark
clears `GIT_CONFIG_COUNT` for Buf's local Git command so inherited indexed
config values do not interfere with its subprocess.

```bash
uv run --with 'tiktoken==0.14.0' python3 scripts/benchmark-public.py \
  --baseline "$BASELINE" --candidate "$CANDIDATE" --corpus "$CORPUS" --runs 10 \
  --output scripts/benchmark-v26-results.json
python3 scripts/benchmark-diff-refs.py --baseline "$BASELINE" --binary "$CANDIDATE" \
  --allow-different --corpus "$CORPUS" --runs 5 \
  --output scripts/benchmark-diff-refs-v26-results.json
python3 scripts/benchmark-diff-accuracy.py --binary "$CANDIDATE" --corpus "$CORPUS" \
  --output scripts/benchmark-diff-accuracy-v26-results.json
for format in graphql protobuf; do
  python3 scripts/benchmark-diff-accuracy-formats.py "$format" \
    --binary "$CANDIDATE" --corpus "$CORPUS" \
    --output "scripts/benchmark-diff-accuracy-$format-v26-results.json"
done
uv run --with 'tiktoken==0.14.0' python3 scripts/benchmark-context-parity.py \
  --baseline "$BASELINE" --candidate "$CANDIDATE" --corpus "$CORPUS" \
  --replay scripts/eval-context-accuracy-v24-results.json \
  --replay scripts/eval-context-accuracy-v24-cursor-auto-results.json \
  --output scripts/benchmark-context-parity-v26-results.json
```

The offline replay checks entry spec hashes against the historical manifest.
That manifest has no hashes for transitive Protobuf imports, so prepare imports
from the pinned OpenTelemetry revision and checked-in synthetic fixtures above.
Both binaries read the same files in the rerun. The script checks equality of
their contexts and prompts with stored routing selections and follow-up
requests, then reproduces answer coverage and assertions with the stored answers.

### v2.7.0 benchmarks

The v2.7.0 candidate was built from the uncommitted working tree on
`codex/release-2.7.0`; its binary SHA-256,
the baseline binary SHA-256, tool versions, pinned revisions, and raw timing
samples are recorded in the result files below. The public corpus benchmark
uses the same macOS ARM64 machine, Rust 1.96.1, and Hyperfine 2.0.0 as the v2.6
capture; it uses libprotoc 37.0. Run the captures in sequence on an otherwise
idle machine:

The refreshed candidate includes the 25 package updates compatible with Rust
1.96. The original captures are retained as `*-v27-predeps-results.json`.
The captures were then re-run after the parse and render performance work
(the `$ref` description read, the typed sibling overlay, moving instead of
cloning during extraction, and single-pass introspection parsing); the
captures from before that work are retained as `*-v27-preperf-results.json`.
Candidate output is byte-identical between the two, and the diff accuracy
findings are unchanged. The re-run uses oasdiff 1.45.0 (1.44.0 before); the other
comparison tools were already at their latest releases.
The GraphQL accuracy capture was re-run once more after
`benchmark-diff-accuracy-formats.py` learned the message shapes
graphql-inspector 8 prints (`Object field Type.field was added`); before that,
26 of its 52 lines were counted as unparsed and its three breaking coordinates
were not matched. Vimanam's side of that capture is unchanged.
`serde` 1.0.230 and `serde_json` 1.0.157 were already the latest versions Cargo
selected for the Rust 1.96 compatibility floor, so they remain unchanged.

```bash
uv run --with 'tiktoken==0.14.0' python3 scripts/benchmark-public.py \
  --baseline "$BASELINE" --candidate "$CANDIDATE" --corpus "$CORPUS" --runs 10 \
  --output scripts/benchmark-v27-results.json
python3 scripts/benchmark-diff-refs.py --baseline "$BASELINE" --binary "$CANDIDATE" \
  --allow-different --corpus "$CORPUS" --runs 5 \
  --output scripts/benchmark-diff-refs-v27-results.json
python3 scripts/benchmark-diff-accuracy.py --binary "$CANDIDATE" --corpus "$CORPUS" \
  --output scripts/benchmark-diff-accuracy-v27-results.json
for format in graphql protobuf; do
  python3 scripts/benchmark-diff-accuracy-formats.py "$format" \
    --binary "$CANDIDATE" --corpus "$CORPUS" \
    --output "scripts/benchmark-diff-accuracy-$format-v27-results.json"
done
```

The local OpenAPI benchmark also runs the repository's ignored `swagger.json`,
`openapi.json`, and `openapiv2.swagger.json` files with full detail, schemas,
schema depth 2, and the report disabled. It uses two warmups and ten timed runs
per binary and writes the raw samples, input hashes, binary hashes, output hashes,
and byte-equality results to `scripts/benchmark-local-openapi-v27-results.json`.
Those local spec files may not exist in a fresh clone. To repeat the timing runs:

```bash
for spec in swagger.json openapi.json openapiv2.swagger.json; do
  hyperfine --warmup 2 --runs 10 \
    -n 2.6.0 "$BASELINE --detail full --include-schemas --schema-depth 2 --no-report $spec -o /dev/null" \
    -n 2.7.0 "$CANDIDATE --detail full --include-schemas --schema-depth 2 --no-report $spec -o /dev/null"
done
```

The refreshed local medians were 8.54→7.72 ms for `swagger.json`,
43.77→22.57 ms for `openapi.json`, and 42.87→30.35 ms for
`openapiv2.swagger.json`. The first and third outputs differ byte-for-byte; the
OpenAPI JSON output is identical. On the public corpus, Stripe JSON was
113.68→46.06 ms, Stripe YAML 206.40→161.79 ms, OpenAI YAML 46.93→38.78 ms, and
GitHub GraphQL SDL/introspection were 68.17→54.01 ms and 97.99→49.59 ms; all
five comparisons have disjoint IQRs. The full public
capture includes larger OpenAI and Stripe OpenAPI specs, plus GraphQL conversion
and diff cases. Its separate accuracy artifacts cover OpenAPI, GraphQL, and
Protobuf diffs. The strict v2.4 offline context replay was not comparable for
this release: it stopped at an OpenAI context mismatch because v2.7.0 renders
metadata and schema fields absent from v2.6.0.

### v2.7.1 benchmarks

2.7.1 is a patch release: it changes `diff` verdict rules for `enum`/`const`
and `nullable` respellings and a symlink check for split output, and nothing in
parsing or rendering. The captures compare a build of the `v2.7.0` tag
(the same binary, by SHA-256, as the 2.7.0 candidate above) with the 2.7.1
release build, on the same macOS ARM64 machine with Rust 1.96.1, Hyperfine
2.0.0 and the same pinned corpus revisions. Tool versions, binary hashes and
raw samples are recorded in the result files. Run the captures in sequence on
an otherwise idle machine:

```bash
uv run --with 'tiktoken==0.14.0' python3 scripts/benchmark-public.py \
  --baseline "$BASELINE" --candidate "$CANDIDATE" --corpus "$CORPUS" --runs 10 \
  --output scripts/benchmark-v271-results.json
python3 scripts/benchmark-diff-refs.py --baseline "$BASELINE" --binary "$CANDIDATE" \
  --allow-different --corpus "$CORPUS" --runs 5 \
  --output scripts/benchmark-diff-refs-v271-results.json
python3 scripts/benchmark-diff-accuracy.py --binary "$CANDIDATE" --corpus "$CORPUS" \
  --output scripts/benchmark-diff-accuracy-v271-results.json
for format in graphql protobuf; do
  python3 scripts/benchmark-diff-accuracy-formats.py "$format" \
    --binary "$CANDIDATE" --corpus "$CORPUS" \
    --output "scripts/benchmark-diff-accuracy-$format-v271-results.json"
done
```

`benchmark-diff-refs.py` reports every JSON output as different from 2.7.0,
because diff JSON carries `generator.version`. With that field removed, the
outputs differ only on the OpenAI pair, where the `enum`/`const` fix applies.
The offline context replay was not run for this release.

The three ignored local specs were timed as for 2.7.0 (two warmups, ten runs
per binary) into `scripts/benchmark-local-openapi-v271-results.json`. All three
outputs are byte-identical between the two versions. Medians were 6.34→6.45 ms,
21.13→24.55 ms and 29.30→28.52 ms; the middle pair's samples overlap, and a
20-run repeat of it gave equal means (26.3 ms each).

### v2.8.0 benchmarks

2.8.0 adds extension filtering to conversion and changes how shared OpenAPI
components that refer to one another are read. The captures compare the
2.7.1 release build (the same binary, by SHA-256, as the 2.7.1 candidate
above) with the 2.8.0 release build, on the same macOS ARM64 machine with Rust
1.96.1, Hyperfine 2.0.0 and the same pinned corpus revisions. oasdiff moved
from 1.45.0 to 1.46.0 and openapi-changes from 0.4.4 to 0.5.0. Run the captures
in sequence on an otherwise idle machine:

```bash
uv run --with 'tiktoken==0.14.0' python3 scripts/benchmark-public.py \
  --baseline "$BASELINE" --candidate "$CANDIDATE" --corpus "$CORPUS" --runs 10 \
  --output scripts/benchmark-v28-results.json
python3 scripts/benchmark-diff-refs.py --baseline "$BASELINE" --binary "$CANDIDATE" \
  --allow-different --corpus "$CORPUS" --runs 10 \
  --output scripts/benchmark-diff-refs-v28-results.json
python3 scripts/benchmark-local-openapi.py --baseline "$BASELINE" --candidate "$CANDIDATE" \
  --runs 30 --output scripts/benchmark-local-openapi-v28-results.json
python3 scripts/benchmark-history-tags.py --baseline "$BASELINE" --candidate "$CANDIDATE" \
  --tags 100 2500 --runs 3 --output scripts/benchmark-history-tags-v28-results.json
python3 scripts/benchmark-diff-accuracy.py --binary "$CANDIDATE" --corpus "$CORPUS" \
  --output scripts/benchmark-diff-accuracy-v28-results.json
for format in graphql protobuf; do
  python3 scripts/benchmark-diff-accuracy-formats.py "$format" \
    --binary "$CANDIDATE" --corpus "$CORPUS" \
    --output "scripts/benchmark-diff-accuracy-$format-v28-results.json"
done
```

Two scripts are new in this release:

- `benchmark-history-tags.py` times `history --refs tags` (#271) in generated
  repositories with one tagged commit per release and 12 tags in range. It
  counts Git processes in a separate run, outside the timers, and stops if the
  two binaries' timelines differ.
- `benchmark-local-openapi.py` repeats the timing of the ignored local specs
  that earlier releases ran by hand. It skips specs that are not present.

`benchmark-diff-refs.py` ran ten times per case instead of five. A first
five-run capture was discarded because the machine was busy: the slowest 2.7.1
sample of one case took 4.6 times as long as the fastest. The script reports
every JSON output as different from 2.7.1, because diff JSON carries
`generator.version`. With that field removed, v1 JSON, v2 JSON and v2 JSON with
`--omit-surfaces` are identical on all 17 distinct OpenAPI pairs. The
instruction counts on the upgrade page come from `/usr/bin/time -l` (median of
five runs), not from a script in this directory.

Outputs for the three local specs are byte-identical between the two versions.
Medians were 9.32→8.01 ms, 25.25→24.44 ms and 30.07→31.37 ms, and the 2.8.0
build retires 0.4% to 0.8% more instructions.

The LLM evaluation and the offline context replay were not run for this
release.

The benchmark corpus lives under `/tmp`, which the system may clean. If a clone
no longer opens, set it aside and repeat the [corpus](#corpus) steps; the
benchmarks read pinned revisions, so a fresh clone gives the same inputs.

### v2.9.0 benchmarks

Only the accuracy checks are recorded for 2.9.0. The timing scripts ran while
other builds were using the machine, and the results varied too much to publish:
47 of the 108 `benchmark-diff-refs.py` sample sets had an interquartile range
above 10% of their median, against 5 of 108 for 2.8.0. The timing pages will be
added from a capture on an idle machine.

```bash
python3 scripts/benchmark-diff-accuracy.py --binary "$CANDIDATE" --corpus "$CORPUS" \
  --output scripts/benchmark-diff-accuracy-v29-results.json
for format in graphql protobuf; do
  python3 scripts/benchmark-diff-accuracy-formats.py "$format" \
    --binary "$CANDIDATE" --corpus "$CORPUS" \
    --output "scripts/benchmark-diff-accuracy-$format-v29-results.json"
done
```

The three files are identical to those of 2.8.0 apart from the recorded version.
The `--exclude-extension` figures in the release notes are medians of four or
five runs of `/usr/bin/time -l`, not from a script in this directory.

## `benchmark-labelled-accuracy.py`

Measures precision and recall of breaking verdicts on 33 real version pairs whose
changes have labels. The [published page](https://docs.vimanam.dev/benchmarks/v2-9-labelled-accuracy/)
explains the results. AI agents made the labels, and no person checked them. The labels
were committed before this script first ran, except for two pairs, five entries and ten
changed labels that came later (`RUBRIC.md` lists them). Tool verdicts for 17 of the pairs
were already public, and the labeller had read them.

| File in `labelled-accuracy/` | Content |
|---|---|
| `RUBRIC.md` | Selection rule, what each label means, and every label changed after scoring |
| `corpus.json` | Each pair's repository, commits, paths, SHA-256 and licence, what was left out, and both pairs of every project of rule S3 |
| `labels/<pair>.json` | One entry per change, and the `vc2_` IDs that are about it |
| `labels/rules.json` | The wording of the rules behind the rule-based labels |
| `expected.json` | The verdicts that CI holds the code to. Written by `update-expected` |
| `compare.py` | Comparison of two raw documents that uses no tool; it decides what gets a label |
| `match.py` | Matches tool findings to labelled changes, and computes the metrics |

The gate and the published results are separate. `expected.json` follows the current
code. `benchmark-labelled-accuracy-v29-results.json` describes the released 2.9.0, and a
later change in Vimanam never touches it. Each release has a results file of its own.

`run` needs `yq`, `oasdiff`, `buf` and `graphql-inspector`. The other commands need
only Vimanam, and `yq` for the comparison of YAML inputs.

```bash
# Download about 100 MB of pinned inputs and check their hashes.
python3 scripts/benchmark-labelled-accuracy.py fetch --cache /tmp/labelled

# Score a release. Two runs give the same file.
python3 scripts/benchmark-labelled-accuracy.py run --cache /tmp/labelled \
  --binary "$RELEASED" --output scripts/benchmark-labelled-accuracy-v29-results.json

# What .github/workflows/labelled-accuracy.yml runs.
python3 scripts/benchmark-labelled-accuracy.py gate --cache /tmp/labelled --binary target/release/vimanam

# Offline tests of the scripts, the labels and the published results.
python3 -m unittest discover -s scripts -p 'test_labelled_accuracy.py'
```

### When the gate fails

The gate compares Vimanam's verdict on every change, and each pair's build decision, with
`expected.json`. For Protobuf it does so again for `--breaking wire`. It works that
decision out from the `impacts` of each record and doesn't run the option, which
`cargo test` covers. It fails on any difference, and prints one line for each: the pair,
the place, whether it is worse, better or a judgement call, the label, and both verdicts.

- **A verdict or build decision differs.** If you didn't mean it, fix the code. If you
  did, run `update-expected` and commit `expected.json`.
- **A labelled real break is no longer reported as breaking.** `update-expected`
  refuses this. If it is right, say why in the pull request and add
  `--accept-lost-breaks`.
- **`PROBLEM`: a change ID has no label, or a labelled ID is gone.** Vimanam now
  describes a change differently.
  1. Run `bind`. It ties every ID to the labels again by name, drops those that are gone,
     and prints the ones it can't place, without their severity. An ID that it could place
     before a change in `match.py` is listed too.
  2. Add those to `ids` in the labels file by hand, as shown below.
  3. Run the gate again. Until the IDs are right, it leaves out the differences per change
     in those pairs. Handle what it shows as above.
- **`PROBLEM`: a raw change has no label.** `corpus.json` or `compare.py` changed. Add an
  entry, and decide its label before you look at a verdict. Then go on as for a wrong
  label.

```bash
# Tie new change IDs to the labels.
python3 scripts/benchmark-labelled-accuracy.py bind --cache /tmp/labelled --binary target/release/vimanam

# Accept a deliberate change. It prints what it accepts.
python3 scripts/benchmark-labelled-accuracy.py update-expected --cache /tmp/labelled --binary target/release/vimanam
```

```json
"vc2_<id>": {"covers": ["GET /a <200/type"], "reason": "The record names the parent of the changed schema."},
"vc2_<id>": {"covers": [], "label": "non-breaking", "reason": "Says again that the path moved."}
```

Use the first form when the record is about a labelled change. Use the second when it is
about none. Such a record needs a label. It counts in the figures per record, not in
those per change, and `run` prints how many there are. Always give a reason: it marks the
entry as written by hand. `bind` and `run` keep those as long as they can't place the
record themselves, and never keep an entry without a reason.

### What changes the published results

| What happened after the release | Published results |
|---|---|
| Vimanam reports a new kind of record, drops one, or changes a verdict or its IDs | Never change |
| A label is wrong, or an entry was missing | Change: the published figures were wrong too |
| A pair is added | Don't change. Give the pair `"since": "<next release>"` in `corpus.json`, and it counts from that release on |
| A pair is removed because it should never have been in | Change |
| `match.py` or the script computes a figure differently | Change |

The script tests fail while the newest results file doesn't agree with the labels and
pairs. Older ones only have to agree with themselves. The tests can't see that `match.py`
now ties a finding to another change; only a new `run` shows that.

**A label is wrong.** Correct it only with evidence from the documents or the source,
never to make the gate pass, and log it in `RUBRIC.md`. Then run `bind`, `update-expected`,
and `run` with the *released* binary. `run` works out what each record of the release is
about by itself, so it doesn't matter that `ids` has moved on. Last, correct the page.

`--keep-baselines` is only for a corrected label. It takes the other tools' verdicts from
the results file, so you don't need them installed. `run` refuses it when entries or pairs
came or went, or when a pair, `match.py`, `compare.py` or the script itself changed since
that file was made. Then leave it out, and use the tool versions that the file names.

```bash
python3 scripts/benchmark-labelled-accuracy.py run --cache /tmp/labelled --keep-baselines \
  --binary "$RELEASED" --output scripts/benchmark-labelled-accuracy-v29-results.json
```

## `compare-baseline.sh`

Runs a released vimanam binary and a fresh build of the working tree over the same matrix of CLI invocations, then compares stdout, stderr, exit code and any files or directories written, byte for byte. Use it to prove a refactor changes no behaviour, or to see exactly which outputs an intentional change affects.

### Set up a baseline

Build the release you want to compare against into a fixed location, from a throwaway worktree so your checkout is untouched:

```bash
git worktree add /tmp/vimanam-v1.4.1 v1.4.1
cargo install --path /tmp/vimanam-v1.4.1 --root /tmp/vimanam-baseline --locked
git worktree remove /tmp/vimanam-v1.4.1
```

`/tmp/vimanam-baseline/bin/vimanam` is the default baseline path.

For the optional test-list check, also record the baseline's test names while the baseline commit is checked out:

```bash
cargo test -- --list 2>/dev/null | rg ': test$' | sort > /tmp/vimanam-tests-before.txt
```

### Run

```bash
scripts/compare-baseline.sh                      # baseline vs. a fresh release build
CHECK_TESTS=1 scripts/compare-baseline.sh        # also compare test names
VERBOSE=1 scripts/compare-baseline.sh            # print a short unified diff per difference
scripts/compare-baseline.sh OLD_BIN NEW_BIN      # compare two arbitrary binaries
```

| Variable | Effect |
|---|---|
| `SKIP_BUILD=1` | Don't run `cargo build`; use `NEW_BIN` or `target/release/vimanam`. |
| `KEEP=1` | Keep the temporary work directory, with every captured output and a manifest of each case's arguments. |
| `VERBOSE=1` | Print a truncated unified diff for each differing case. |
| `CHECK_TESTS=1` | Compare `cargo test -- --list` against `/tmp/vimanam-tests-before.txt`. |
| `ALLOW_SAME=1` | Allow the two binaries to be identical files (normally an error, since it would make every case pass). |

Requires `jq`, and `shasum` or `sha256sum`. Works with macOS bash 3.2 and Linux.

The script exits 0 when every case is identical and 1 otherwise, printing one line per differing case followed by `N cases, M differ`.

### What it covers

Inputs are every spec in `tests/fixtures/`, the extra fixtures in `scripts/compare-fixtures/`, and, when present, the large gitignored specs at the repo root (`swagger.json`, `openapi.json`, `openapiv2.swagger.json`). For each input, the matrix covers:

- conversion at every detail level and grouping mode, with schemas, inline schemas, examples, `--max-tokens` and `--stats`;
- `--schema-depth` cut-offs, `--schema` and `--schema-field` selections, including valid and invalid selectors;
- `--operation` and `--operation-id` selectors;
- `--split` and `--output-mode skill` directory trees;
- every `diff` output: Markdown and JSON, `--report`, `--fail-on-breaking`, `-o`, unchanged pairs and parse failures;
- shell completions.

`scripts/compare-fixtures/` exists because the test fixtures don't exercise everything the comparison needs, notably top-level `anyOf`/`oneOf`/`allOf`, nested compositions, `additionalProperties` refs, recursion through compositions, and a dangling `$ref`. The `diff_compositions_*` pair changes schemas inside composition members.

Error paths are compared like any other output: a case where both binaries fail with the same message and exit code passes.

### Test-list check

Moving tests between modules changes their paths (`diff::tests::x` becomes `diff::value::tests::x`), so names are compared after stripping everything up to the last `::`. They're compared as a multiset, so dropping one of two tests that share a name is still reported. The check reports missing and new names separately, and it fails the run if `cargo test -- --list` fails or lists nothing.

### Reading a failure

Rerun with `KEEP=1 VERBOSE=1`. The run prints the path of `manifest.txt` in its work directory; look up the failing case's name there to get its exact arguments. Captured outputs are in `baseline/` and `candidate/` next to the manifest, under the same case name. Absolute paths under each side's work directory are replaced with `<WORK>` in stderr before comparing, so a path difference alone isn't reported.

Before trusting a clean run on a new setup, check that the script can fail. A candidate that appends one line to every output should be reported as differing on nearly every case:

```bash
printf '#!/bin/sh\n/tmp/vimanam-baseline/bin/vimanam "$@"; rc=$?; echo x; exit $rc\n' > /tmp/vimanam-fake
chmod +x /tmp/vimanam-fake
SKIP_BUILD=1 scripts/compare-baseline.sh /tmp/vimanam-baseline/bin/vimanam /tmp/vimanam-fake
```
