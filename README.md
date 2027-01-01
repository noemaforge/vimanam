# Vimanam

[![Release](https://github.com/noemaforge/vimanam/actions/workflows/release.yml/badge.svg)](https://github.com/noemaforge/vimanam/actions/workflows/release.yml)
[![Docs](https://img.shields.io/badge/docs-Cloudflare-047857)](https://docs.vimanam.dev/)
[![crates.io](https://img.shields.io/crates/v/vimanam.svg)](https://crates.io/crates/vimanam)
[![License: Apache-2.0](https://img.shields.io/crates/l/vimanam.svg)](LICENSE)
[![MSRV](https://img.shields.io/badge/MSRV-1.96-blue.svg)](Cargo.toml)

Vimanam is a fast Rust CLI and library that converts **OpenAPI/Swagger** (JSON & YAML), **Protocol Buffers / gRPC** (`.proto` & binary descriptors), and **GraphQL** (SDL & introspection JSON) into token-budgeted Markdown, agent-navigable Skill trees, and deterministic breaking-change diffs.

*Vimanam* means airplane in Malayalam. Like an aircraft, it lets you fly at 20,000 feet (`--detail summary`), drop to one service or operation (`--operation`, `--schema-depth`), or inspect individual fields (`--schema-field`) without flooding an LLM context window.

Visit the **[Vimanam website](https://vimanam.dev/)** or read the **[documentation](https://docs.vimanam.dev/)** for guides, the CLI reference, and public benchmarks.

## Install

```bash
# Homebrew (macOS and Linux)
brew install noemaforge/tap/vimanam

# Shell installer (Linux and macOS)
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/noemaforge/vimanam/releases/latest/download/vimanam-installer.sh | sh

# Cargo prebuilt or from source (MSRV 1.96)
cargo binstall vimanam
cargo install vimanam

# Container image with Git, for CI (releases after 2.9.0)
docker run --rm ghcr.io/noemaforge/vimanam:latest --version
```

Windows PowerShell installers, SHA-256 archives, GitHub build-provenance attestations (`gh attestation verify`), the signed container image, shell completions (`bash`, `zsh`, `fish`, `elvish`, `nushell`, `powershell`), and `vimanam man` manual pages are documented in [Installation & completions](https://docs.vimanam.dev/installation/).

## Quickstart

### 1. OpenAPI / Swagger (JSON & pure-Rust YAML 1.2)

```bash
# Size services before rendering
vimanam openapi.yaml --stats --detail standard

# Render one operation with depth-bounded schemas for an LLM
vimanam openapi.yaml \
  --operation "POST /pets" \
  --detail full --include-schemas --schema-depth 2 --no-report

# Generate an agent-navigable SKILL.md directory tree
vimanam openapi.yaml \
  --output-mode skill --detail full --include-schemas -o ./api-skill
```

### 2. Protocol Buffers & gRPC (pure Rust — no `protoc` required)

```bash
# Compile .proto source directly with comments and Google well-known types
vimanam proto/service.proto -I proto --detail full --include-schemas --no-report

# Gate wire-breaking changes across Git commits (exit 3 on breaking changes)
vimanam diff --from-ref v1.0.0 --to-ref HEAD \
  --spec proto/service.proto -I proto --breaking wire --fail-on-breaking
```

### 3. GraphQL (single/multi-file SDL & introspection JSON)

```bash
# Merge an SDL directory and inspect one query
vimanam schema/ --operation "QUERY Query.user" --detail full --include-schemas --no-report

# Diff two schemas and emit token-budgeted context for affected root fields
vimanam diff old.graphql new.graphql --context --max-tokens 2000 --fail-on-breaking
```

## Supported formats

| Format | Inputs | Key capabilities |
|---|---|---|
| **OpenAPI / Swagger** | 2.0, 3.0, 3.1 (`.json`, `.yaml`, `.yml`) | Grouping, `$ref` linking, Spec Hygiene Report, moved-operation pairing, pagination inference |
| **Protocol Buffers / gRPC** | proto2/proto3 `.proto` (via `protox`), `.pb` / `FileDescriptorSet` | Zero-`protoc` compilation, `.proto` comments, wire vs source `--breaking` gates, in-memory Git-ref imports |
| **GraphQL** | `.graphql`/`.graphqls` files or directories (via `apollo-parser`), introspection JSON | `extend schema`, `@oneOf`, directional rules, Relay `edges`/`nodes` pagination, `diff --context` |

## Documentation

- **[Quickstart](https://docs.vimanam.dev/quickstart/)** — Install and run your first conversion, Skill tree, and diff
- **[Token budgets & selection](https://docs.vimanam.dev/llm-context/)** — `--stats`, `--costs`, `--operation`, `--schema`, `--schema-field`, `--schema-depth`, `--max-tokens`
- **[Split trees & Skill mode](https://docs.vimanam.dev/split-and-skills/)** — `--split`, `--output-mode skill`, `--overview-max-tokens`, and manifest protections
- **[OpenAPI & Swagger](https://docs.vimanam.dev/openapi/)** · **[Protocol Buffers & gRPC](https://docs.vimanam.dev/protobuf/)** · **[GraphQL](https://docs.vimanam.dev/graphql/)**
- **[Contract diff & Git refs](https://docs.vimanam.dev/diff/)** — Breaking-change CI gates (`exit 3`), rename-following Git diffs, and hygiene deltas
- **[Deprecation-aware removals](docs/deprecation-removal-policy.md)** — Opt-in notice periods and compatibility gates for supported OpenAPI, GraphQL and Protobuf removals
- **[Neutral JSON contract v2](https://docs.vimanam.dev/json-contracts/)** — Stable `ve2_`/`vc2_` SHA-256 IDs and `--contract 1` legacy mode
- **[Vimanam ❤️ Lean](https://docs.vimanam.dev/vimanam-hearts-lean/)** — How Lean 4 proofs, differential oracles, and negative mutation harnesses shaped Vimanam's accuracy and speed
- **[CI pipelines & Rust library](https://docs.vimanam.dev/ci-and-library/)** — [Vimanam Action v2](https://github.com/noemaforge/vimanam-action/releases/tag/v2) for Markdown generation and compatibility checks, GitLab, Jenkins and Buildkite examples, plus Rust embedding with `default-features = false`
- **[CLI reference](https://docs.vimanam.dev/cli-reference/)** — Complete options, subcommands (`diff`, `completions`, `man`), and exit codes
- **[Benchmarks & published analysis](https://docs.vimanam.dev/benchmarks/)** — Render and diff timings, offline context replay, BPE token counts, and breaking-change accuracy against `oasdiff`, `buf`, and `graphql-inspector` on public release histories; the [v2.8.0 vs v2.7.1 capture](scripts/README.md#v280-benchmarks) includes local OpenAPI spec timings, `history` timings in repositories with many tags, and accuracy artifacts

## Release history & license

See [CHANGELOG.md](CHANGELOG.md) for release notes. Licensed under the [Apache License 2.0](LICENSE).
