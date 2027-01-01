# Contributing to Vimanam

Thanks for your interest in improving Vimanam! This is a small project, so the
process is light. Bug reports, feature ideas, and pull requests are all welcome.

## Getting started

Vimanam is a standard Rust (edition 2024) CLI. You need a Rust toolchain; the
minimum supported version (MSRV) is **1.96**.

```bash
git clone https://github.com/noemaforge/vimanam.git
cd vimanam
cargo build
cargo run -- path/to/spec.json -o out.md
```

## Development loop

On macOS or Linux, enable the tracked hooks once per clone. Check for a
custom hooks directory first. If you already use one, have those hooks call
the scripts in `.githooks/` instead of replacing your configuration.

```bash
git config --get core.hooksPath
git config --local core.hooksPath .githooks
```

Use stable Rust with rustfmt and Clippy, Python 3.11+ and Git. Pre-commit
checks staged whitespace and runs `cargo fmt --check` on the working tree.
Pre-push runs formatting, Clippy with warnings denied, default and core-only
Rust tests, and the Python suite for each distinct commit being pushed.
A dirty checkout or a different branch uses a temporary worktree. Deleting
a ref requires no checks. To run the same checks on your working tree:

```bash
sh scripts/check-local.sh
```

Hooks are local and can be bypassed. Pull requests have no hosted test run,
so include your results in the PR. Release tags run the full suite before
packaging, including Rust 1.96, adapter and Wasm checks, Lean proofs,
model drift, labelled accuracy and the dependency audit. The audit also
runs weekly. See [release checks](scripts/README.md#release-workflow-maintenance).

`cargo test` runs the integration suite in `tests/cli.rs` against the fixtures
in `tests/fixtures/`. Run a single test by name substring, e.g.
`cargo test group_by_path`.

### Documentation site

The homepage at `vimanam.dev` lives in `site/cloudflare/home/`. The Starlight
guides at `docs.vimanam.dev` live in `site/src/content/docs/`. From the repository
root, use Node.js 24 to build both.

```bash
npm ci --prefix site --no-audit --no-fund
npm run build --prefix site
```

The `Docs` workflow builds both sites after site changes land on `main` and deploys `site/dist/`
to the Cloudflare Pages project `vimanam-docs` on `main` when the repository has
the `CLOUDFLARE_ACCOUNT_ID` variable and `CLOUDFLARE_API_TOKEN` secret. The API
token needs Cloudflare Pages edit permission for the hosting account. To deploy
locally with an authenticated Wrangler session, run this from the repository root.

```bash
npx --yes wrangler@4.120.0 pages deploy site/dist --project-name vimanam-docs --branch main
```

The Pages Worker serves the homepage on the apex and redirects old guide paths
to the docs subdomain. Use relative links between guides.

## Conventions worth knowing

- **Deterministic output is a tested invariant.** `output_is_deterministic` in
  `tests/cli.rs` asserts byte-identical output across runs. Order-sensitive maps
  (`paths`, `responses`, `content`, examples) use `IndexMap` — don't swap them
  back to `HashMap`.
- **Unknown spec fields are preserved**, not rejected: model structs carry a
  `#[serde(flatten)] extensions` map so vendor (`x-*`) fields survive.
- **`$ref`s are resolved during parsing**, not at render time (see
  `resolve_*_ref` in `src/utils.rs`).
- **Keep the CLI surface honest** — don't add a flag that only partially works;
  the project has a history of removing placeholder flags.
- **New tracked Markdown or fixtures need a `.gitignore` exception.** The blanket
  `*.md` ignore allowlists specific files (`README.md`, `CONTRIBUTING.md`,
  `tests/fixtures/**`, `.github/**/*.md`, …); add yours if you create one.

## Pull requests

- Keep changes focused; one logical change per PR is easiest to review.
- Add or update tests for behavior changes.
- Update the `## [Unreleased]` section of [`CHANGELOG.md`](CHANGELOG.md)
  (the project follows [Keep a Changelog](https://keepachangelog.com/) and
  [Semantic Versioning](https://semver.org/)).
- Reference the issue you're addressing (e.g. "Closes #12").

## Reporting bugs / requesting features

Open an issue using the templates. For security issues, please follow
[`SECURITY.md`](SECURITY.md) instead of filing a public issue.

By contributing, you agree that your contributions are licensed under the
project's [Apache-2.0 license](LICENSE).
