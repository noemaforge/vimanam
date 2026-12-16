#![cfg(feature = "cli")]
//! GraphQL through the CLI: diff report/JSON/gates, focused context, Git refs,
//! directory merging and native Markdown/Skill rendering.
use assert_cmd::Command as AssertCommand;
use predicates::{prelude::PredicateBooleanExt, str::contains};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn fixture(n: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/graphql")
        .join(n)
}
fn binary() -> AssertCommand {
    AssertCommand::new(assert_cmd::cargo::cargo_bin!("vimanam"))
}
const OLD: &str = "spacex-land-64a7fa9.graphql";
const NEW: &str = "spacex-land-0a482d1.graphql";

#[test]
fn markdown_report_groups_by_verdict() {
    let out = binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .arg("--report")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("# GraphQL schema changes\n"));
    assert!(text.contains("## Breaking (1)\n\n- `Result.count` — `FIELD_REMOVED` (field_removed)"));
    assert!(text.contains("## Non-breaking (8)"));
    assert!(text.contains("| Root fields | 33 | 37 |"), "{text}");
    let hist = text.find("`HistoriesResult`").unwrap();
    let ships = text.find("`ShipsResult`").unwrap();
    assert!(hist < ships, "rows sorted by coordinate");
}

#[test]
fn json_is_contract_v2_and_fail_on_breaking_exits_3() {
    let out = binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .args(["--format", "json", "--fail-on-breaking"])
        .assert()
        .code(3)
        .get_output()
        .stdout
        .clone();
    let json: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(json["schema_version"], 2);
    assert_eq!(json["new"]["contract"]["format"], "graphql");
    assert_eq!(json["summary"]["breaking"], 1);
    assert_eq!(
        json["old"]["file_sha256"],
        vimanam::diff::json::sha256_hex(&fs::read(fixture(OLD)).unwrap())
    );
    // Non-breaking direction passes the gate.
    binary()
        .args(["diff"])
        .arg(fixture(NEW))
        .arg(fixture(NEW))
        .arg("--fail-on-breaking")
        .assert()
        .success()
        .stdout(contains("No contract changes."));
}

#[test]
fn introspection_json_inputs_are_sniffed() {
    let out = binary()
        .args(["diff"])
        .arg(fixture("spacex-land-64a7fa9.introspection.json"))
        .arg(fixture(NEW))
        .args(["--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(json["changes"].as_array().unwrap().len(), 9);
}

#[test]
fn unsupported_options_fail_before_output_creation() {
    let t = tempfile::tempdir().unwrap();
    for (args, message) in [
        (vec!["--format", "json", "--contract", "1"], "OpenAPI-only"),
        (vec!["--breaking", "wire"], "protobuf only"),
        (vec!["--format", "json", "--context"], "cannot be combined"),
    ] {
        let output = t.path().join("out");
        binary()
            .args(["diff"])
            .arg(fixture(OLD))
            .arg(fixture(NEW))
            .args(&args)
            .arg("-o")
            .arg(&output)
            .assert()
            .failure()
            .stderr(contains(message));
        assert!(!output.exists(), "{args:?}");
    }
    // Mixed formats are refused.
    binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/petstore_oas3.json"))
        .assert()
        .failure()
        .stderr(contains("different contract formats"));
    // --context is GraphQL-only.
    binary()
        .args(["diff"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/diff_old_oas3.json"))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/diff_new_oas3.json"))
        .arg("--context")
        .assert()
        .failure()
        .stderr(contains("GraphQL-only"));
    // --max-tokens requires --context.
    binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .args(["--max-tokens", "100"])
        .assert()
        .code(2);
}

#[test]
fn focused_context_respects_max_tokens() {
    let full = binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .arg("--context")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let full = String::from_utf8(full).unwrap();
    let context = &full[full.find("## Focused context\n").unwrap()..];
    assert!(context.contains("### Query.launchesPastResult"));
    assert!(context.contains("totalCount"));
    assert!(!context.contains("### Query.launches "));
    let budgeted = binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .args(["--context", "--max-tokens", "500"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let budgeted = String::from_utf8(budgeted).unwrap();
    let section = &budgeted[budgeted.find("## Focused context\n\n").unwrap() + 20..];
    assert!(vimanam::markdown::estimate_tokens(section.as_bytes()) <= 500);
    assert!(section.contains("Query.historiesResult"));
}

#[test]
fn focused_context_honors_token_estimator_and_rejects_without_context() {
    use vimanam::TokenEstimator;
    use vimanam::markdown::{estimate_tokens, estimate_tokens_with};

    let full = binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .arg("--context")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let full = String::from_utf8(full).unwrap();
    let full_context = &full[full.find("## Focused context\n\n").unwrap() + 20..];
    let default_tokens = estimate_tokens(full_context.as_bytes());
    let claude_tokens = estimate_tokens_with(full_context.as_bytes(), TokenEstimator::Claude);
    assert!(claude_tokens > default_tokens);

    // Pick a budget strictly between default_tokens and claude_tokens so default
    // keeps full context while --token-estimator claude (and --chars-per-token 2.4)
    // step detail down.
    let budget = (default_tokens + claude_tokens) / 2;
    let budget_str = budget.to_string();

    let under_default = binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .args([
            "--context",
            "--max-tokens",
            &budget_str,
            "--token-estimator",
            "default",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(String::from_utf8(under_default).unwrap(), full);

    let under_claude_out = binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .args([
            "--context",
            "--max-tokens",
            &budget_str,
            "--token-estimator",
            "claude",
        ])
        .assert()
        .success()
        .get_output()
        .clone();
    let claude_text = String::from_utf8(under_claude_out.stdout.clone()).unwrap();
    let claude_section = &claude_text[claude_text.find("## Focused context\n\n").unwrap() + 20..];
    assert!(
        claude_section.len() < full_context.len(),
        "claude estimator must reduce context detail at budget {budget}"
    );
    assert!(
        estimate_tokens_with(claude_section.as_bytes(), TokenEstimator::Claude) <= budget,
        "claude-estimated focused context must fit budget {budget}"
    );
    assert!(
        String::from_utf8_lossy(&under_claude_out.stderr).contains("reduced to --detail"),
        "expected detail-reduction notice on stderr"
    );

    // --chars-per-token 2.4 produces identical stdout to --token-estimator claude.
    let under_custom = binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .args([
            "--context",
            "--max-tokens",
            &budget_str,
            "--chars-per-token",
            "2.4",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(under_custom, under_claude_out.stdout);

    // Reject --token-estimator / --chars-per-token without --context, mutual conflicts,
    // and non-GraphQL diffs before creating any output file.
    let t = tempfile::tempdir().unwrap();
    let out_file = t.path().join("must_not_exist.md");
    for bad in [
        vec!["--token-estimator", "claude"],
        vec!["--chars-per-token", "2.4"],
        vec![
            "--context",
            "--token-estimator",
            "claude",
            "--chars-per-token",
            "2.4",
        ],
        vec!["--context", "--chars-per-token", "0.001"],
    ] {
        binary()
            .args(["diff"])
            .arg(fixture(OLD))
            .arg(fixture(NEW))
            .args(&bad)
            .arg("-o")
            .arg(&out_file)
            .assert()
            .code(2);
        assert!(
            !out_file.exists(),
            "output file created on clap error {bad:?}"
        );
    }
    binary()
        .args(["diff"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/diff_old_oas3.json"))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/diff_new_oas3.json"))
        .args(["--context", "--token-estimator", "claude"])
        .arg("-o")
        .arg(&out_file)
        .assert()
        .code(1)
        .stderr(contains("GraphQL-only"));
    assert!(!out_file.exists());
}

#[test]
fn directory_inputs_merge_sdl_files() {
    let t = tempfile::tempdir().unwrap();
    for (version, extra) in [("old", ""), ("new", "\nextend type Query { pong: Int! }\n")] {
        let dir = t.path().join(version).join("nested");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.graphqls"), "type Query { ping: Int }").unwrap();
        fs::write(
            t.path().join(version).join("b.graphql"),
            format!("extend type Query {{ x: String }}{extra}"),
        )
        .unwrap();
        fs::write(t.path().join(version).join("notes.txt"), "ignored").unwrap();
    }
    let out = binary()
        .args(["diff"])
        .arg(t.path().join("old"))
        .arg(t.path().join("new"))
        .args(["--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(json["summary"]["operations_added"], 1);
    assert_eq!(json["changes"][0]["native"]["coordinate"], "Query.pong");
    binary()
        .arg(t.path().join("new"))
        .args(["--operation", "QUERY Query.pong", "--no-report"])
        .assert()
        .success()
        .stdout(contains("* Query.pong"))
        .stdout(contains("Query.ping").not());
}

fn git(root: &Path, args: &[&str]) {
    let o = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn git_refs_use_committed_schema_bytes() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "user.name", "Public test"]);
    git(root, &["config", "user.email", "test@example.invalid"]);
    fs::create_dir(root.join("api")).unwrap();
    fs::copy(fixture(OLD), root.join("api/schema.graphql")).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "old"]);
    git(root, &["tag", "old"]);
    fs::copy(fixture(NEW), root.join("api/schema.graphql")).unwrap();
    git(root, &["commit", "-qam", "new"]);
    git(root, &["tag", "new"]);
    fs::write(root.join("api/schema.graphql"), "broken worktree bytes").unwrap();
    let out = binary()
        .current_dir(root)
        .args([
            "diff",
            "--from-ref",
            "old",
            "--to-ref",
            "new",
            "--spec",
            "api/schema.graphql",
            "--format",
            "json",
            "--fail-on-breaking",
        ])
        .assert()
        .code(3)
        .get_output()
        .stdout
        .clone();
    let json: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(json["changes"].as_array().unwrap().len(), 9);
    // Committed introspection JSON is recognised from its bytes.
    fs::copy(
        fixture("spacex-land-64a7fa9.introspection.json"),
        root.join("api/schema.json"),
    )
    .unwrap();
    git(root, &["checkout", "-q", "api/schema.graphql"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "introspection"]);
    binary()
        .current_dir(root)
        .args([
            "diff",
            "--from-ref",
            "HEAD",
            "--to-ref",
            "HEAD",
            "--from-spec",
            "api/schema.json",
            "--to-spec",
            "api/schema.graphql",
        ])
        .assert()
        .success()
        .stdout(contains("## Breaking (1)"));
}

#[test]
fn native_markdown_budget_and_skill_tree() {
    let out = binary()
        .arg(fixture(NEW))
        .args([
            "--operation",
            "QUERY Query.shipsResult",
            "--detail",
            "full",
            "--include-schemas",
            "--no-report",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("**Operation:** QUERY Query.shipsResult"));
    assert!(text.contains("#### Arguments"));
    assert!(text.contains("| `limit` | argument | No | `Int` |"));
    assert!(text.contains("#### Result"));
    assert!(text.contains("| result | graphql | `ShipsResult` |"));
    assert!(text.contains("ShipsResult"));
    assert!(!text.contains("| 200 |"));
    assert!(!text.contains("### Query.rockets "));
    binary()
        .arg(fixture("spacex-land-0a482d1.introspection.json"))
        .args([
            "--operation-id",
            "Query.shipsResult",
            "--max-tokens",
            "100",
            "--no-report",
        ])
        .assert()
        .success();
    binary()
        .arg(fixture(NEW))
        .args(["--schema", "ShipsResult", "--no-report"])
        .assert()
        .success()
        .stdout(contains("GraphQL object"));
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().canonicalize().unwrap().join("skill");
    binary()
        .arg(fixture(NEW))
        .args([
            "--output-mode",
            "skill",
            "--detail",
            "full",
            "--include-schemas",
            "-o",
        ])
        .arg(&dir)
        .assert()
        .success();
    assert!(
        fs::read_to_string(dir.join("SKILL.md"))
            .unwrap()
            .contains("GraphQL schema")
    );
    assert!(dir.join("schemas").is_dir());
}

#[test]
fn group_by_method_keeps_graphql_operations() {
    binary()
        .arg(fixture(NEW))
        .args([
            "--group-by",
            "method",
            "--detail",
            "standard",
            "--no-report",
        ])
        .assert()
        .success()
        .stdout(contains("## QUERY {#query}"))
        .stdout(contains("### Query.shipsResult"));
}

#[test]
fn focused_context_overage_notice_goes_to_stderr() {
    binary()
        .args(["diff"])
        .arg(fixture(OLD))
        .arg(fixture(NEW))
        .args(["--context", "--max-tokens", "5"])
        .assert()
        .success()
        .stderr(contains("5-token budget"));
}

#[test]
fn missing_graphql_file_is_labelled_graphql() {
    binary()
        .args(["diff", "missing-old.graphql", "missing-new.graphql"])
        .assert()
        .failure()
        .stderr(contains("GraphQL schema"));
}

/// #170: argument input types are linked and expanded like request bodies.
#[test]
fn argument_input_types_are_linked_and_expanded() {
    let run = |extra: &[&str]| {
        let out = binary()
            .arg(fixture(OLD))
            .args([
                "--operation",
                "QUERY Query.launchesPastResult",
                "--detail",
                "full",
                "--include-schemas",
                "--no-report",
            ])
            .args(extra)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(out).unwrap()
    };

    let text = run(&[]);
    assert!(
        text.contains(
            "#### Request Schema\n| Field | Type | Required | Description |\n|------|------|---------:|-------------|\n| `find` | [LaunchFind](#schema-launchfind) | No | GraphQL input object |\n\n"
        ),
        "{text}"
    );
    let definitions = &text[text.find("## Schema Definitions").unwrap()..];
    assert!(
        definitions.contains("### LaunchFind {#schema-launchfind}"),
        "{text}"
    );
    assert!(definitions.contains("| `LaunchFind.end` | [Date](#schema-date) |"));
    // Built-in scalar arguments stay in the Arguments table only.
    assert!(!text.contains("| `limit` | Int |"), "{text}");

    // Depth-limited: the argument row keeps its type and a retrieval command.
    let shallow = run(&["--schema-depth", "0"]);
    assert!(
        shallow.contains("| `find` | ref LaunchFind | No | GraphQL input object; Omitted nested expansion at schema depth 0. Retrieve full detail:"),
        "{shallow}"
    );
    assert!(shallow.contains("--schema 'LaunchFind'"), "{shallow}");
    assert!(!shallow.contains("### LaunchFind"), "{shallow}");

    // Inline mode expands under the argument name.
    let inline = run(&["--inline-schemas"]);
    assert!(inline.contains("| `find` | object | No | GraphQL input object |"));
    assert!(
        inline.contains("| `find.apoapsis_km` | Float | No |"),
        "{inline}"
    );
}

#[test]
fn skill_endpoint_pages_link_argument_input_types() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().canonicalize().unwrap().join("skill");
    binary()
        .arg(fixture(OLD))
        .args([
            "--operation",
            "QUERY Query.launchesPastResult",
            "--detail",
            "full",
            "--include-schemas",
            "--output-mode",
            "skill",
            "-o",
        ])
        .arg(&out)
        .assert()
        .success();
    let endpoint = fs::read_dir(out.join("endpoints"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("query-query-launchespastresult-")
        })
        .unwrap();
    let page = fs::read_to_string(endpoint).unwrap();
    assert!(
        page.contains("| ` find ` | [LaunchFind](../schemas/launchfind-"),
        "{page}"
    );
    let has_schema_page = fs::read_dir(out.join("schemas")).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("launchfind-")
    });
    assert!(has_schema_page);
}

/// #170: list-wrapped and nested input arguments, with argument requiredness
/// on the root rows.
#[test]
fn list_wrapped_argument_input_types_are_expanded() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("schema.graphql");
    fs::write(
        &path,
        "type Query { q(o: Outer!, xs: [Inner!], n: Int): Int }\ninput Outer { i: Inner }\ninput Inner { v: Int }\n",
    )
    .unwrap();
    let run = |extra: &[&str]| {
        let out = binary()
            .arg(&path)
            .args(["--operation-id", "Query.q", "--detail", "full"])
            .args(["--include-schemas", "--no-report"])
            .args(extra)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(out).unwrap()
    };
    let text = run(&[]);
    assert!(
        text.contains(
            "| `o` | [Outer](#schema-outer) | Yes | GraphQL input object |\n| `xs` | array<ref Inner> | No | - |\n| `xs[]` | [Inner](#schema-inner) | - | GraphQL input object |\n\n"
        ),
        "{text}"
    );
    assert!(text.contains("### Outer {#schema-outer}"), "{text}");
    assert!(text.contains("### Inner {#schema-inner}"), "{text}");
    assert!(!text.contains("| `n` | Int"), "{text}");

    // The list wrapper consumes one depth level.
    let shallow = run(&["--schema-depth", "1"]);
    assert!(
        shallow.contains("| `xs[]` | ref Inner | - | GraphQL input object; Omitted nested expansion at schema depth 1."),
        "{shallow}"
    );
    assert!(shallow.contains("| `o` | [Outer](#schema-outer) | Yes |"));
}

/// #163: identical duplicates warn on stderr and convert; conflicting
/// duplicates fail before any output.
#[test]
fn duplicate_sdl_members_warn_or_fail() {
    let t = tempfile::tempdir().unwrap();
    let identical = t.path().join("identical.graphql");
    fs::write(&identical, "type Query { x: Int x: Int }\n").unwrap();
    binary()
        .arg(&identical)
        .arg("--no-report")
        .assert()
        .success()
        .stdout(contains("Query.x"))
        .stderr(contains(
            "vimanam: ignoring identical duplicate GraphQL field Query.x in",
        ));

    let conflicting = t.path().join("conflicting.graphql");
    fs::write(&conflicting, "type Query { x: Int x: String }\n").unwrap();
    let out = t.path().join("out.md");
    binary()
        .arg(&conflicting)
        .arg("-o")
        .arg(&out)
        .assert()
        .code(1)
        .stderr(
            contains("Duplicate GraphQL field Query.x in")
                .and(contains("with a conflicting definition")),
        );
    assert!(!out.exists());

    // diff reports the warning once per side, labelled.
    binary()
        .args(["diff"])
        .arg(&identical)
        .arg(&identical)
        .assert()
        .success()
        .stderr(
            contains("vimanam: old: ignoring identical duplicate GraphQL field Query.x").and(
                contains("vimanam: new: ignoring identical duplicate GraphQL field Query.x"),
            ),
        );
}

/// #201: removing a GraphQL directive or adding a required argument fails
/// `--fail-on-breaking` with exit 3 across Markdown and v2 JSON outputs.
#[test]
fn directive_changes_fail_on_breaking_in_markdown_and_json() {
    let t = tempfile::tempdir().unwrap();
    let old = t.path().join("old.graphql");
    let new = t.path().join("new.graphql");
    fs::write(
        &old,
        "directive @defer(label: String) on FRAGMENT_SPREAD | INLINE_FRAGMENT\ndirective @tag(name: String!) on FIELD_DEFINITION\ntype Query { a: String }\n",
    )
    .unwrap();
    fs::write(
        &new,
        "directive @tag(name: String!, extra: Int!) on FIELD_DEFINITION\ntype Query { a: String }\n",
    )
    .unwrap();

    let md = binary()
        .args(["diff"])
        .arg(&old)
        .arg(&new)
        .args(["--report", "--fail-on-breaking"])
        .assert()
        .code(3)
        .get_output()
        .stdout
        .clone();
    let md = String::from_utf8(md).unwrap();
    assert!(md.contains("## Breaking (2)"), "{md}");
    assert!(md.contains("`@defer` — `DIRECTIVE_REMOVED`"), "{md}");
    assert!(md.contains("`@tag(extra:)` — `ARG_ADDED_REQUIRED`"), "{md}");
    assert!(md.contains("| Directives | 2 | 1 |"), "{md}");

    let json_bytes = binary()
        .args(["diff"])
        .arg(&old)
        .arg(&new)
        .args(["--format", "json", "--fail-on-breaking"])
        .assert()
        .code(3)
        .get_output()
        .stdout
        .clone();
    let parsed: Value = serde_json::from_slice(&json_bytes).unwrap();
    assert_eq!(parsed["summary"]["breaking"], 2);
    assert_eq!(parsed["summary"]["operations_changed"], 0);
    assert_eq!(parsed["changes"].as_array().unwrap().len(), 2);
    assert!(parsed["changes"].as_array().unwrap().iter().any(|c| {
        c["native"]["coordinate"] == "@defer" && c["native_kind"] == "DIRECTIVE_REMOVED"
    }));
    assert!(parsed["changes"].as_array().unwrap().iter().any(|c| {
        c["native"]["coordinate"] == "@tag(extra:)" && c["native_kind"] == "ARG_ADDED_REQUIRED"
    }));

    // `--omit-surfaces` preserves identical directive changes, IDs, and summary counts.
    let omitted_bytes = binary()
        .args(["diff"])
        .arg(&old)
        .arg(&new)
        .args(["--format", "json", "--omit-surfaces", "--fail-on-breaking"])
        .assert()
        .code(3)
        .get_output()
        .stdout
        .clone();
    let omitted: Value = serde_json::from_slice(&omitted_bytes).unwrap();
    assert_eq!(omitted["surfaces_omitted"], true);
    assert_eq!(omitted["summary"], parsed["summary"]);
    assert_eq!(omitted["changes"], parsed["changes"]);
}

fn write_dup_sdl(root: &Path, nested: bool) -> (std::path::PathBuf, std::path::PathBuf) {
    let file_dir = if nested {
        root.join("sub")
    } else {
        root.to_path_buf()
    };
    fs::create_dir_all(&file_dir).unwrap();
    let file = file_dir.join("dup.graphql");
    fs::write(&file, "type Query { x: Int x: Int }\n").unwrap();
    (file, root.to_path_buf())
}

#[test]
fn duplicate_sdl_warning_labels_under_flags() {
    let t = tempfile::tempdir().unwrap();
    let root_a = t.path().join("checkoutA");
    let root_b = t.path().join("checkoutB");
    for root in [&root_a, &root_b] {
        fs::create_dir_all(root).unwrap();
        write_dup_sdl(root, false);
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();
        write_dup_sdl(&nested, true);
    }

    let run = |input: &Path, extra: &[&str]| {
        binary()
            .arg(input)
            .args(extra)
            .args(["--no-report"])
            .env_remove("RUST_LOG")
            .output()
            .unwrap()
    };
    let stderr =
        |output: &std::process::Output| String::from_utf8_lossy(&output.stderr).into_owned();

    // Single file.
    let file_a = root_a.join("dup.graphql");
    let default = run(&file_a, &[]);
    assert!(default.status.success());
    assert!(
        stderr(&default).contains(&format!("in {}", file_a.display())),
        "{}",
        stderr(&default)
    );
    let labeled = run(&file_a, &["--source-label", "api"]);
    assert!(labeled.status.success());
    assert!(
        stderr(&labeled).contains("in api (2 identical definitions)"),
        "{}",
        stderr(&labeled)
    );
    assert!(!stderr(&labeled).contains("checkoutA"));
    let no_hints = run(&file_a, &["--no-retrieval-hints"]);
    assert!(no_hints.status.success());
    assert!(
        stderr(&no_hints).contains("in dup.graphql (2 identical definitions)"),
        "{}",
        stderr(&no_hints)
    );
    assert!(!stderr(&no_hints).contains("checkoutA"));

    // Directory input: nested file labels.
    let dir_a = root_a.join("nested");
    let default = run(&dir_a, &[]);
    assert!(default.status.success());
    assert!(
        stderr(&default).contains(&format!("in {}", dir_a.join("sub/dup.graphql").display())),
        "{}",
        stderr(&default)
    );
    let labeled = run(&dir_a, &["--source-label", "api"]);
    assert!(labeled.status.success());
    assert!(
        stderr(&labeled).contains("in api/sub/dup.graphql (2 identical definitions)"),
        "{}",
        stderr(&labeled)
    );
    assert!(!stderr(&labeled).contains("checkoutA"));
    let no_hints = run(&dir_a, &["--no-retrieval-hints"]);
    assert!(no_hints.status.success());
    assert!(
        stderr(&no_hints).contains("in sub/dup.graphql (2 identical definitions)"),
        "{}",
        stderr(&no_hints)
    );
    assert!(!stderr(&no_hints).contains("checkoutA"));

    // Cross-checkout stderr is identical under either flag.
    for extra in [vec!["--source-label", "api"], vec!["--no-retrieval-hints"]] {
        for (a, b) in [
            (root_a.join("dup.graphql"), root_b.join("dup.graphql")),
            (root_a.join("nested"), root_b.join("nested")),
        ] {
            let out_a = run(&a, &extra);
            let out_b = run(&b, &extra);
            assert!(out_a.status.success());
            assert!(out_b.status.success());
            assert_eq!(stderr(&out_a), stderr(&out_b), "{extra:?} {a:?}");
        }
    }
}

#[test]
fn graphql_parse_and_read_error_contexts_under_flags() {
    let t = tempfile::tempdir().unwrap();
    let root_a = t.path().join("checkoutA");
    let root_b = t.path().join("checkoutB");
    for root in [&root_a, &root_b] {
        fs::create_dir_all(root.join("nested/sub")).unwrap();
        fs::write(root.join("bad.graphql"), "type Query { x: }\n").unwrap();
        fs::write(root.join("nested/sub/bad.graphql"), "type Query { x: }\n").unwrap();
        fs::write(root.join("invalid-utf8.graphql"), [0xff, 0xfe, 0xfd]).unwrap();
    }

    let run = |input: &Path, extra: &[&str]| {
        binary()
            .arg(input)
            .args(extra)
            .args(["--no-report"])
            .env_remove("RUST_LOG")
            .output()
            .unwrap()
    };
    let stderr =
        |output: &std::process::Output| String::from_utf8_lossy(&output.stderr).into_owned();

    // Parse error, single file.
    let bad_a = root_a.join("bad.graphql");
    let default = run(&bad_a, &[]);
    assert_eq!(default.status.code(), Some(1));
    assert!(
        stderr(&default).contains(&format!("Failed to parse GraphQL schema: {bad_a:?}")),
        "{}",
        stderr(&default)
    );
    for (extra, expected) in [
        (
            vec!["--source-label", "api"],
            "Failed to parse GraphQL schema: api",
        ),
        (
            vec!["--no-retrieval-hints"],
            "Failed to parse GraphQL schema: bad.graphql",
        ),
    ] {
        let output = run(&bad_a, &extra);
        assert_eq!(output.status.code(), Some(1));
        let err = stderr(&output);
        assert!(err.contains(expected), "{extra:?}: {err}");
        assert!(!err.contains("checkoutA"), "{extra:?}: {err}");
        assert_eq!(err, stderr(&run(&root_b.join("bad.graphql"), &extra)));
    }

    // Parse error inside a directory SDL file uses per-file labels.
    let dir_a = root_a.join("nested");
    for (extra, expected) in [
        (
            vec![],
            format!(
                "Invalid GraphQL SDL in {}",
                dir_a.join("sub/bad.graphql").display()
            ),
        ),
        (
            vec!["--source-label", "api"],
            "Invalid GraphQL SDL in api/sub/bad.graphql".to_string(),
        ),
        (
            vec!["--no-retrieval-hints"],
            "Invalid GraphQL SDL in sub/bad.graphql".to_string(),
        ),
    ] {
        let output = run(&dir_a, &extra);
        assert_eq!(output.status.code(), Some(1));
        let err = stderr(&output);
        assert!(err.contains(&expected), "{extra:?}: {err}");
        if !extra.is_empty() {
            assert!(!err.contains("checkoutA"), "{extra:?}: {err}");
            assert_eq!(err, stderr(&run(&root_b.join("nested"), &extra)));
        }
    }

    // Read error, single file (missing .graphql path).
    let missing_a = root_a.join("missing.graphql");
    let default = run(&missing_a, &[]);
    assert_eq!(default.status.code(), Some(1));
    assert!(
        stderr(&default).contains(&format!("Failed to read GraphQL schema: {missing_a:?}")),
        "{}",
        stderr(&default)
    );
    for (extra, expected) in [
        (
            vec!["--source-label", "api"],
            "Failed to read GraphQL schema: api",
        ),
        (
            vec!["--no-retrieval-hints"],
            "Failed to read GraphQL schema: missing.graphql",
        ),
    ] {
        let output = run(&missing_a, &extra);
        assert_eq!(output.status.code(), Some(1));
        let err = stderr(&output);
        assert!(err.contains(expected), "{extra:?}: {err}");
        assert!(!err.contains("checkoutA"), "{extra:?}: {err}");
        assert_eq!(err, stderr(&run(&root_b.join("missing.graphql"), &extra)));
    }

    // Read error inside a directory SDL file (invalid UTF-8).
    let dir_parent_a = root_a.join("utf8dir");
    let dir_parent_b = root_b.join("utf8dir");
    for root in [&root_a, &root_b] {
        fs::create_dir_all(root.join("utf8dir")).unwrap();
        fs::write(
            root.join("utf8dir/invalid-utf8.graphql"),
            [0xff, 0xfe, 0xfd],
        )
        .unwrap();
    }
    let default = run(&dir_parent_a, &[]);
    assert_eq!(default.status.code(), Some(1));
    assert!(
        stderr(&default).contains(&format!(
            "Failed to read GraphQL SDL: {:?}",
            dir_parent_a.join("invalid-utf8.graphql")
        )),
        "{}",
        stderr(&default)
    );
    for (extra, expected) in [
        (
            vec!["--source-label", "api"],
            "Failed to read GraphQL SDL: api/invalid-utf8.graphql".to_string(),
        ),
        (
            vec!["--no-retrieval-hints"],
            "Failed to read GraphQL SDL: invalid-utf8.graphql".to_string(),
        ),
    ] {
        let output = run(&dir_parent_a, &extra);
        assert_eq!(output.status.code(), Some(1));
        let err = stderr(&output);
        assert!(err.contains(&expected), "{extra:?}: {err}");
        assert!(!err.contains("checkoutA"), "{extra:?}: {err}");
        assert_eq!(err, stderr(&run(&dir_parent_b, &extra)));
    }
}
