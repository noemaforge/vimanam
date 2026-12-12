#![cfg(feature = "cli")]
//! `diff --format json --omit-surfaces` (#159): the v2 document without the
//! `old.contract` / `new.contract` surfaces must otherwise equal the default
//! document of the same comparison (hashes, summary, changes and every ID in
//! them, deltas), with the same exit code, for OpenAPI, GraphQL and protobuf,
//! from file pairs and Git refs. Elsewhere the flag is rejected before any
//! output exists. The library shape is tested ungated in
//! tests/neutral_contract.rs.
use assert_cmd::Command as AssertCommand;
use serde_json::Value;
use std::{fs, path::Path, path::PathBuf, process::Command};

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(path)
}

fn binary() -> AssertCommand {
    AssertCommand::new(assert_cmd::cargo::cargo_bin!("vimanam"))
}

/// Runs `vimanam diff <args> --format json`, with and without
/// `--omit-surfaces`, from `dir`; returns (exit code, stdout) of each.
fn run_both(dir: Option<&Path>, args: &[&str]) -> ((i32, Vec<u8>), (i32, Vec<u8>)) {
    let run = |omit: bool| {
        let mut command = binary();
        if let Some(dir) = dir {
            command.current_dir(dir);
        }
        command.arg("diff").args(args).args(["--format", "json"]);
        if omit {
            command.arg("--omit-surfaces");
        }
        let output = command.output().unwrap();
        assert!(
            matches!(output.status.code(), Some(0 | 3)),
            "{args:?} omit={omit}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        (output.status.code().unwrap(), output.stdout)
    };
    (run(false), run(true))
}

/// Every `ve2_` ID mentioned anywhere in `value`.
fn entity_ids(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) if s.starts_with("ve2_") => out.push(s.clone()),
        Value::Array(items) => items.iter().for_each(|v| entity_ids(v, out)),
        Value::Object(map) => map.values().for_each(|v| entity_ids(v, out)),
        _ => {}
    }
}

/// Asserts the omitted document is the full one minus the surfaces, with the
/// marker, the documented key order and the same exit code. Returns the
/// full document.
fn assert_same_but_surfaces(dir: Option<&Path>, args: &[&str]) -> Value {
    let ((full_code, full_bytes), (omit_code, omit_bytes)) = run_both(dir, args);
    assert_eq!(full_code, omit_code, "{args:?}: exit codes differ");
    let mut full: Value = serde_json::from_slice(&full_bytes).unwrap();
    let omitted: Value = serde_json::from_slice(&omit_bytes).unwrap();
    assert!(
        full.get("surfaces_omitted").is_none(),
        "default gained a field"
    );
    for side in ["old", "new"] {
        assert!(full[side]["contract"]["entities"].is_array());
        let keys: Vec<_> = omitted[side].as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            ["file_sha256"],
            "{args:?}: {side} kept more than its hash"
        );
    }
    let keys: Vec<_> = omitted.as_object().unwrap().keys().cloned().collect();
    let mut expected = vec![
        "schema_version",
        "generator",
        "surfaces_omitted",
        "old",
        "new",
        "summary",
        "changes",
    ];
    if full.get("deltas").is_some() {
        expected.push("deltas");
    }
    assert_eq!(keys, expected);
    assert_eq!(omitted["surfaces_omitted"], Value::Bool(true));

    // Every entity a change refers to is a real entity of the full surfaces.
    let mut referenced = vec![];
    entity_ids(&full["changes"], &mut referenced);
    let known: std::collections::BTreeSet<_> = ["old", "new"]
        .iter()
        .flat_map(|side| full[side]["contract"]["entities"].as_array().unwrap())
        .map(|e| e["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(referenced.iter().all(|id| known.contains(id)));

    let surfaces_free = {
        let mut stripped = full.clone();
        for side in ["old", "new"] {
            stripped[side].as_object_mut().unwrap().remove("contract");
        }
        let mut omitted = omitted.clone();
        omitted.as_object_mut().unwrap().remove("surfaces_omitted");
        (stripped, omitted)
    };
    assert_eq!(surfaces_free.0, surfaces_free.1, "{args:?}");
    full.as_object_mut().unwrap().remove("surfaces_omitted");
    full
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn openapi_file_pairs_match_the_full_document() {
    for (old, new) in [
        ("diff_old_oas3.json", "diff_new_oas3.json"),
        ("diff_old_oas2.json", "diff_new_oas2.json"),
    ] {
        let (old, new) = (fixture(old), fixture(new));
        for extra in [
            &[][..],
            &["--report"],
            &["--fail-on-breaking"],
            &["--exact-paths", "--report", "--fail-on-breaking"],
        ] {
            let mut args = vec![path(&old), path(&new)];
            args.extend_from_slice(extra);
            let full = assert_same_but_surfaces(None, &args);
            assert!(full["summary"]["breaking"].as_u64().unwrap() > 0);
        }
    }
    // A breaking diff exits 3 under the flag too.
    binary()
        .arg("diff")
        .args([fixture("diff_old_oas3.json"), fixture("diff_new_oas3.json")])
        .args(["--format", "json", "--omit-surfaces", "--fail-on-breaking"])
        .assert()
        .code(3);
}

#[test]
fn output_file_matches_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("diff.json");
    let args = |cmd: &mut AssertCommand| {
        cmd.arg("diff")
            .args([fixture("diff_old_oas3.json"), fixture("diff_new_oas3.json")])
            .args(["--format", "json", "--omit-surfaces", "--report"]);
    };
    let mut to_file = binary();
    args(&mut to_file);
    to_file.arg("-o").arg(&out).assert().success();
    let mut to_stdout = binary();
    args(&mut to_stdout);
    let stdout = to_stdout.assert().success().get_output().stdout.clone();
    assert_eq!(fs::read(&out).unwrap(), stdout);
}

#[test]
fn graphql_file_pairs_match_the_full_document() {
    for (old, new) in [
        ("spacex-land-64a7fa9.graphql", "spacex-land-0a482d1.graphql"),
        (
            "spacex-land-64a7fa9.introspection.json",
            "spacex-land-0a482d1.introspection.json",
        ),
    ] {
        let (old, new) = (
            fixture(&format!("graphql/{old}")),
            fixture(&format!("graphql/{new}")),
        );
        let full = assert_same_but_surfaces(None, &[path(&old), path(&new), "--fail-on-breaking"]);
        assert!(full["summary"]["breaking"].as_u64().unwrap() > 0);
    }
}

/// A protobuf pair with a wire-and-source break (field type) and a
/// source-only break (same-number rename), so each `--breaking` scope has a
/// different gate.
fn proto_pair(dir: &Path) -> (PathBuf, PathBuf) {
    let old = dir.join("old.proto");
    let new = dir.join("new.proto");
    fs::write(
        &old,
        "syntax = \"proto3\"; package p; message M { int32 id = 1; string name = 2; }\n\
         service S { rpc Get(M) returns (M); }\n",
    )
    .unwrap();
    fs::write(
        &new,
        "syntax = \"proto3\"; package p; message M { int32 id = 1; string title = 2; }\n\
         service S { rpc Get(M) returns (M); }\n",
    )
    .unwrap();
    (old, new)
}

#[test]
fn protobuf_file_pairs_match_the_full_document_under_every_gate() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = proto_pair(dir.path());
    let pb = (
        fixture("protobuf/health-v1.0.0.pb"),
        fixture("protobuf/health-v1.20.0.pb"),
    );
    let src = (
        fixture("protobuf/health-v1.0.0.proto"),
        fixture("protobuf/health-v1.20.0.proto"),
    );
    let mut codes = vec![];
    for scope in ["all", "wire", "source"] {
        for (old, new) in [(&old, &new), (&pb.0, &pb.1), (&src.0, &src.1)] {
            let args = [
                path(old),
                path(new),
                "--breaking",
                scope,
                "--fail-on-breaking",
            ];
            assert_same_but_surfaces(None, &args);
        }
        let ((code, _), _) = run_both(
            None,
            &[
                path(&old),
                path(&new),
                "--breaking",
                scope,
                "--fail-on-breaking",
            ],
        );
        codes.push(code);
    }
    // The rename is source-only, so the wire gate passes while the others trip.
    assert_eq!(codes, [3, 0, 3]);
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn git_refs_match_the_full_document() {
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        eprintln!("Skipping Git integration test: git is unavailable on PATH");
        return;
    }
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-q"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(root, &["config", key, value]);
    }
    let scratch = tempfile::tempdir().unwrap();
    let (old_proto, new_proto) = proto_pair(scratch.path());
    let sides = [
        (
            "old",
            fixture("diff_old_oas3.json"),
            fixture("graphql/spacex-land-64a7fa9.graphql"),
            old_proto,
        ),
        (
            "new",
            fixture("diff_new_oas3.json"),
            fixture("graphql/spacex-land-0a482d1.graphql"),
            new_proto,
        ),
    ];
    for (tag, openapi, graphql, proto) in &sides {
        fs::copy(openapi, root.join("openapi.json")).unwrap();
        fs::copy(graphql, root.join("schema.graphql")).unwrap();
        fs::copy(proto, root.join("api.proto")).unwrap();
        git(root, &["add", "--all"]);
        git(root, &["commit", "-qm", tag]);
        git(root, &["tag", tag]);
    }
    // The worktree must never be read in Git-ref mode.
    for file in ["openapi.json", "schema.graphql", "api.proto"] {
        fs::write(root.join(file), "broken worktree bytes").unwrap();
    }
    let refs = ["--from-ref", "old", "--to-ref", "new", "--fail-on-breaking"];
    for spec in ["openapi.json", "schema.graphql"] {
        let mut args = refs.to_vec();
        args.extend(["--spec", spec]);
        assert_same_but_surfaces(Some(root), &args);
    }
    for scope in ["all", "wire", "source"] {
        let mut args = refs.to_vec();
        args.extend(["--spec", "api.proto", "--breaking", scope]);
        assert_same_but_surfaces(Some(root), &args);
    }
}

#[test]
fn rejected_outside_v2_json_before_any_output() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("diff.out");
    let (proto_old, proto_new) = proto_pair(dir.path());
    let pairs = [
        (fixture("diff_old_oas3.json"), fixture("diff_new_oas3.json")),
        (
            fixture("graphql/spacex-land-64a7fa9.graphql"),
            fixture("graphql/spacex-land-0a482d1.graphql"),
        ),
        (proto_old, proto_new),
    ];
    for (old, new) in &pairs {
        for (args, message) in [
            (
                &["--format", "markdown"][..],
                "--omit-surfaces requires --format json",
            ),
            (&[][..], "--omit-surfaces requires --format json"),
            (
                &["--format", "json", "--contract", "1"][..],
                "--omit-surfaces requires --contract 2",
            ),
        ] {
            let output = binary()
                .arg("diff")
                .args([old, new])
                .args(args)
                .args(["--omit-surfaces", "--fail-on-breaking", "-o"])
                .arg(&out)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{args:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(message), "{args:?}: {stderr}");
            assert!(output.stdout.is_empty());
            assert!(!out.exists(), "{args:?}: output created");
        }
    }
}

#[test]
fn openapi_surface_free_modes_match_full_json_and_markdown_across_policy_extensions_and_v2_only() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, value: serde_json::Value| -> PathBuf {
        let p = dir.path().join(name);
        fs::write(&p, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        p
    };

    // 1. `--deprecation-notice-days` mature vs immature parity for `--omit-surfaces` and Markdown.
    let old_dep = write(
        "dep_old.json",
        serde_json::json!({
            "openapi": "3.0.3",
            "info": {"title": "Policy", "version": "1"},
            "paths": {
                "/legacy": {
                    "get": {
                        "deprecated": true,
                        "responses": {"200": {"description": "ok"}}
                    }
                },
                "/keep": {
                    "get": {
                        "responses": {"200": {"description": "ok"}}
                    }
                }
            }
        }),
    );
    let new_dep = write(
        "dep_new.json",
        serde_json::json!({
            "openapi": "3.0.3",
            "info": {"title": "Policy", "version": "2"},
            "paths": {
                "/keep": {
                    "get": {
                        "responses": {"200": {"description": "ok"}}
                    }
                }
            }
        }),
    );
    for (eval_date, expected_code) in [("2026-03-01", 0), ("2026-01-15", 3)] {
        let policy_args = [
            path(&old_dep),
            path(&new_dep),
            "--deprecation-notice-days",
            "30",
            "--old-snapshot-date",
            "2026-01-01",
            "--evaluation-date",
            eval_date,
            "--fail-on-breaking",
        ];
        assert_same_but_surfaces(None, &policy_args);

        let md = binary().arg("diff").args(policy_args).output().unwrap();
        assert_eq!(md.status.code(), Some(expected_code), "eval={eval_date}");
        let md_text = String::from_utf8(md.stdout).unwrap();
        assert!(md_text.contains("Deprecation removal policy enabled."));
        if expected_code == 0 {
            assert!(
                md_text.contains("0 breaking, 0 non-breaking, 1 to review"),
                "{md_text}"
            );
        } else {
            assert!(
                md_text.contains("1 breaking, 0 non-breaking, 0 to review"),
                "{md_text}"
            );
        }
    }

    // 2. `--include-extensions` with moved operations under `--omit-surfaces`.
    let old_ext = write(
        "ext_old.json",
        serde_json::json!({
            "openapi": "3.0.3",
            "info": {"title": "Ext", "version": "1"},
            "paths": {
                "/v1/items": {
                    "get": {
                        "operationId": "listItems",
                        "x-owner": "core",
                        "parameters": [{"name": "old_q", "in": "query", "schema": {"type": "string"}}],
                        "responses": {"200": {"description": "ok"}}
                    }
                }
            }
        }),
    );
    let new_ext = write(
        "ext_new.json",
        serde_json::json!({
            "openapi": "3.0.3",
            "info": {"title": "Ext", "version": "2"},
            "paths": {
                "/v2/items": {
                    "get": {
                        "operationId": "listItems",
                        "x-owner": "platform",
                        "parameters": [{"name": "new_q", "in": "query", "schema": {"type": "string"}}],
                        "responses": {"200": {"description": "ok"}}
                    }
                }
            }
        }),
    );
    assert_same_but_surfaces(
        None,
        &[
            path(&old_ext),
            path(&new_ext),
            "--include-extensions",
            "x-owner",
            "--fail-on-breaking",
        ],
    );

    // 3. Empty legacy diff with non-empty v2 diff (unused type edit + inline deprecation)
    //    and unparsed `definitions` warnings in both Markdown and `--omit-surfaces` JSON.
    let old_v2 = write(
        "v2_old.json",
        serde_json::json!({
            "swagger": "2.0",
            "info": {"title": "V2Only", "version": "1"},
            "paths": {
                "/ping": {
                    "get": {
                        "responses": {
                            "200": {
                                "description": "ok",
                                "schema": {
                                    "type": "object",
                                    "properties": {"legacy": {"type": "string", "deprecated": false}}
                                }
                            }
                        }
                    }
                }
            },
            "definitions": {
                "Unused": {"type": "object", "properties": {"a": {"type": "string"}}},
                "Broken": 123
            }
        }),
    );
    let new_v2 = write(
        "v2_new.json",
        serde_json::json!({
            "swagger": "2.0",
            "info": {"title": "V2Only", "version": "1"},
            "paths": {
                "/ping": {
                    "get": {
                        "responses": {
                            "200": {
                                "description": "ok",
                                "schema": {
                                    "type": "object",
                                    "properties": {"legacy": {"type": "string", "deprecated": true}}
                                }
                            }
                        }
                    }
                }
            },
            "definitions": {
                "Unused": {"type": "object", "properties": {"a": {"type": "integer"}}},
                "Broken": 123
            }
        }),
    );
    let ((full_code, full_bytes), (omit_code, omit_bytes)) =
        run_both(None, &[path(&old_v2), path(&new_v2), "--fail-on-breaking"]);
    assert_eq!(full_code, omit_code);
    let mut full: Value = serde_json::from_slice(&full_bytes).unwrap();
    let omitted: Value = serde_json::from_slice(&omit_bytes).unwrap();
    assert_eq!(full["warnings"], omitted["warnings"]);
    assert!(!omitted["warnings"].as_array().unwrap().is_empty());
    for side in ["old", "new"] {
        full[side].as_object_mut().unwrap().remove("contract");
    }
    full["surfaces_omitted"] = Value::Bool(true);
    assert_eq!(full, omitted);

    let md = binary()
        .arg("diff")
        .args([path(&old_v2), path(&new_v2), "--fail-on-breaking"])
        .output()
        .unwrap();
    assert_eq!(md.status.code(), Some(0));
    let md_text = String::from_utf8(md.stdout).unwrap();
    assert!(
        md_text.contains("> **Warning:** `/definitions/Broken`"),
        "{md_text}"
    );
    assert!(
        md_text.contains("No legacy changes; see contract v2 facts below."),
        "{md_text}"
    );
    assert!(md_text.contains("/types/Unused"), "{md_text}");
}
