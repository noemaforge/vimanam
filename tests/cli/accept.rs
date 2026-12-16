//! `diff --accept` / `--strict-accept` acceptance, validation and gates (#209).

use crate::common::{DIFF_NEW, DIFF_OLD, vimanam};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(rel: &str) -> String {
    root().join(rel).to_string_lossy().into_owned()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn run(args: &[&str]) -> Output {
    vimanam().args(args).output().unwrap()
}

fn diff_out(args: &[&str]) -> Output {
    vimanam().arg("diff").args(args).output().unwrap()
}

fn diff_in(dir: &Path, args: &[&str]) -> Output {
    vimanam()
        .current_dir(dir)
        .arg("diff")
        .args(args)
        .output()
        .unwrap()
}

fn code(out: &Output) -> i32 {
    out.status.code().unwrap()
}

fn write_text(dir: &Path, name: &str, content: &str) -> String {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, content).unwrap();
    path.to_string_lossy().into_owned()
}

fn write_value(dir: &Path, name: &str, value: &Value) -> String {
    write_text(dir, name, &serde_json::to_string_pretty(value).unwrap())
}

fn toml_str(value: &str) -> String {
    serde_json::to_string(value).unwrap()
}

fn entry(
    id: &str,
    reason: &str,
    expires: Option<&str>,
    path: Option<&str>,
    coordinate: Option<&str>,
) -> String {
    let mut out = format!(
        "[[accept]]\nid = {}\nreason = {}\n",
        toml_str(id),
        toml_str(reason)
    );
    if let Some(expires) = expires {
        out.push_str(&format!("expires = {}\n", toml_str(expires)));
    }
    if let Some(path) = path {
        out.push_str(&format!("path = {}\n", toml_str(path)));
    }
    if let Some(coordinate) = coordinate {
        out.push_str(&format!("coordinate = {}\n", toml_str(coordinate)));
    }
    out
}

fn accept_file(dir: &Path, name: &str, entries: &[String]) -> String {
    write_text(dir, name, &entries.concat())
}

fn valid_id(prefix: &str, byte: u8) -> String {
    format!("{prefix}{}", format!("{byte:02x}").repeat(32))
}

fn v2_doc(old: &str, new: &str, extra: &[&str]) -> Value {
    let mut args = vec![old, new, "--format", "json"];
    args.extend_from_slice(extra);
    let out = diff_out(&args);
    assert_ne_code(&out, 1);
    serde_json::from_slice(&out.stdout).unwrap()
}

fn assert_ne_code(out: &Output, unexpected: i32) {
    assert_ne!(
        code(out),
        unexpected,
        "stdout:\n{}\nstderr:\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
}

fn breaking_ids(old: &str, new: &str, extra: &[&str]) -> Vec<String> {
    let doc = v2_doc(old, new, extra);
    doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["severity"] == "breaking")
        .map(|change| change["id"].as_str().unwrap().to_string())
        .collect()
}

fn accept_all_breaking(dir: &Path, old: &str, new: &str, extra: &[&str]) -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let entries: Vec<String> = breaking_ids(old, new, extra)
        .into_iter()
        .map(|id| entry(&id, "known breaking change", None, None, None))
        .collect();
    assert!(!entries.is_empty(), "fixture must have a breaking change");
    let name = format!("accept-all-{}.toml", NEXT.fetch_add(1, Ordering::Relaxed));
    accept_file(dir, &name, &entries)
}

fn simple_old() -> Value {
    json!({
        "openapi": "3.0.3",
        "info": {"title": "Accept API", "version": "1.0.0"},
        "paths": {
            "/items": {
                "get": {
                    "parameters": [
                        {"name": "q", "in": "query", "schema": {"type": "string"}},
                        {"name": "keep", "in": "query", "schema": {"type": "string"}}
                    ],
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    })
}

fn removed_param_specs(dir: &Path) -> (String, String) {
    let old = simple_old();
    let mut new = old.clone();
    new["paths"]["/items"]["get"]["parameters"] = json!([
        {"name": "keep", "in": "query", "schema": {"type": "string"}}
    ]);
    (
        write_value(dir, "old.json", &old),
        write_value(dir, "new.json", &new),
    )
}

fn inline_schema_specs(dir: &Path) -> (String, String) {
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Inline", "version": "1"},
        "paths": {"/items": {"get": {"responses": {"200": {
            "description": "ok",
            "content": {"application/json": {"schema": {
                "type": "object",
                "properties": {"x": {"type": "string"}}
            }}}
        }}}}}
    });
    let mut new = old.clone();
    new["paths"]["/items"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]["properties"]
        ["x"]["type"] = json!("integer");
    (
        write_value(dir, "inline-old.json", &old),
        write_value(dir, "inline-new.json", &new),
    )
}

fn moved_specs(dir: &Path) -> (String, String) {
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Moved", "version": "1"},
        "paths": {"/v1/items": {"get": {
            "operationId": "listItems",
            "parameters": [{"name": "q", "in": "query", "schema": {"type": "string"}}],
            "responses": {"200": {"description": "ok"}}
        }}}
    });
    let new = json!({
        "openapi": "3.0.3",
        "info": {"title": "Moved", "version": "2"},
        "paths": {"/v2/items": {"get": {
            "operationId": "listItems",
            "responses": {"200": {"description": "ok"}}
        }}}
    });
    (
        write_value(dir, "moved-old.json", &old),
        write_value(dir, "moved-new.json", &new),
    )
}

fn proto_breaking(dir: &Path) -> (String, String) {
    let old = write_text(
        dir,
        "old.proto",
        "syntax = \"proto3\";\npackage p;\nmessage M { string a = 1; string b = 2; }\n",
    );
    let new = write_text(
        dir,
        "new.proto",
        "syntax = \"proto3\";\npackage p;\nmessage M { string a = 1; }\n",
    );
    (old, new)
}

fn graphql_breaking(dir: &Path, two: bool) -> (String, String) {
    let old = if two {
        "type Query { a: Int b: Int keep: Int }\n"
    } else {
        "type Query { a: Int keep: Int }\n"
    };
    let new = "type Query { keep: Int }\n";
    (
        write_text(dir, "old.graphql", old),
        write_text(dir, "new.graphql", new),
    )
}

fn shared_component_specs(dir: &Path, both_directions: bool) -> (String, String) {
    let mut old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Shared", "version": "1"},
        "paths": {"/a": {"post": {
            "responses": {"200": {"description": "ok", "content": {"application/json": {
                "schema": {"$ref": "#/components/schemas/Widget"}
            }}}}
        }}},
        "components": {"schemas": {"Widget": {
            "type": "object",
            "properties": {"id": {"type": "string"}, "name": {"type": "string"}}
        }}}
    });
    if both_directions {
        old["paths"]["/a"]["post"]["requestBody"] = json!({"content": {"application/json": {
            "schema": {"$ref": "#/components/schemas/Widget"}
        }}});
    }
    let mut new = old.clone();
    new["components"]["schemas"]["Widget"]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("name");
    (
        write_value(dir, "shared-old.json", &old),
        write_value(dir, "shared-new.json", &new),
    )
}

fn pointer_target_specs(dir: &Path) -> (String, String) {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "Defs", "version": "1"},
        "paths": {
            "/a": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {
                "schema": {"$ref": "#/$defs/Pet"}
            }}}}}},
            "/b": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {
                "schema": {"$ref": "#/$defs/Pet"}
            }}}}}}
        },
        "$defs": {"Pet": {"type": "object", "properties": {
            "id": {"type": "string"}, "name": {"type": "string"}
        }}}
    });
    let mut new = old.clone();
    new["$defs"]["Pet"]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("name");
    (
        write_value(dir, "defs-old.json", &old),
        write_value(dir, "defs-new.json", &new),
    )
}

fn webhook_specs(dir: &Path) -> (String, String) {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "Hooks", "version": "1"},
        "paths": {},
        "webhooks": {"newPet": {"post": {
            "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
            "responses": {"200": {"description": "ok"}, "201": {"description": "created"}}
        }}}
    });
    let mut new = old.clone();
    new["webhooks"]["newPet"]["post"]["responses"]
        .as_object_mut()
        .unwrap()
        .remove("201");
    (
        write_value(dir, "hook-old.json", &old),
        write_value(dir, "hook-new.json", &new),
    )
}

fn deprecation_pointer_specs(dir: &Path) -> (String, String) {
    let spec = |dep: bool| {
        json!({
            "openapi": "3.0.3",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"post": {"responses": {"200": {"description": "ok", "content": {
                "application/json": {"schema": {"$ref": "#/definitions/Bad"}}
            }}}}}},
            "components": {"schemas": {}},
            "definitions": {"Bad": {"type": "object", "properties": [
                {"type": "string", "deprecated": dep}
            ]}}
        })
    };
    (
        write_value(dir, "dep-old.json", &spec(false)),
        write_value(dir, "dep-new.json", &spec(true)),
    )
}

fn retarget_specs(dir: &Path) -> (String, String) {
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Retarget", "version": "1"},
        "paths": {"/a": {"post": {"responses": {"200": {"description": "ok", "content": {
            "application/json": {"schema": {"$ref": "#/components/schemas/A"}}
        }}}}}},
        "components": {"schemas": {
            "A": {"type": "object", "properties": {"id": {"type": "string"}}},
            "B": {"type": "object", "properties": {"id": {"type": "string"}}}
        }}
    });
    let mut new = old.clone();
    new["paths"]["/a"]["post"]["responses"]["200"]["content"]["application/json"]["schema"]["$ref"] =
        json!("#/components/schemas/B");
    (
        write_value(dir, "retarget-old.json", &old),
        write_value(dir, "retarget-new.json", &new),
    )
}

// ── parsing, validation, discovery ─────────────────────────────────────────

#[test]
fn accept_file_parses_entries_and_optional_fields() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let doc = v2_doc(&old, &new, &[]);
    let changes = doc["changes"].as_array().unwrap();
    let first = changes
        .iter()
        .find(|c| c["severity"] == "breaking" && c["native"]["method"] == "GET")
        .unwrap();
    let id1 = first["id"].as_str().unwrap();
    let path1 = format!(
        "{} {}",
        first["native"]["method"].as_str().unwrap(),
        first["native"]["path"].as_str().unwrap()
    );
    let component = changes
        .iter()
        .find(|c| {
            c["native_kind"] == "component_schema_changed"
                && c["native"]["pointer"]
                    .as_str()
                    .is_some_and(|p| !p.is_empty())
        })
        .unwrap();
    let id2 = component["id"].as_str().unwrap();
    let coordinate = component["native"]["pointer"].as_str().unwrap();
    let accept = accept_file(
        dir.path(),
        "accept.toml",
        &[
            entry(id1, "first", Some("2099-01-01"), Some(&path1), None),
            entry(id2, "second", None, None, Some(coordinate)),
        ],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--strict-accept",
        "--evaluation-date",
        "2026-12-16",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let accepted: Vec<_> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["accepted"] == true)
        .collect();
    assert_eq!(accepted.len(), 2);
    let reasons: Vec<_> = accepted
        .iter()
        .map(|c| c["accept_reason"].as_str().unwrap())
        .collect();
    assert!(reasons.contains(&"first") && reasons.contains(&"second"));
}

#[test]
fn accept_file_rejects_unknown_root_and_entry_keys() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    for content in [
        "unknown = 1\n".to_string(),
        format!(
            "[[accept]]\nid = {}\nreason = \"x\"\nextra = 1\n",
            toml_str(&id)
        ),
    ] {
        let accept = write_text(dir.path(), "bad.toml", &content);
        let output = dir.path().join("out.md");
        let out = diff_out(&[
            &old,
            &new,
            "--accept",
            &accept,
            "-o",
            output.to_str().unwrap(),
        ]);
        assert_eq!(code(&out), 1, "{}", text(&out.stderr));
        assert!(!output.exists());
    }
}

#[test]
fn accept_file_rejects_missing_id_or_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    for content in [
        "[[accept]]\nreason = \"x\"\n",
        "[[accept]]\nid = \"vc2_0000000000000000000000000000000000000000000000000000000000000000\"\n",
    ] {
        let accept = write_text(dir.path(), "bad.toml", content);
        let out = diff_out(&[&old, &new, "--accept", &accept]);
        assert_eq!(code(&out), 1, "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("Failed to parse accept file"));
    }
}

#[test]
fn accept_file_rejects_blank_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    for reason in ["", "   ", "\t"] {
        let accept = write_text(
            dir.path(),
            "bad.toml",
            &format!(
                "[[accept]]\nid = {}\nreason = {}\n",
                toml_str(&id),
                toml_str(reason)
            ),
        );
        let out = diff_out(&[&old, &new, "--accept", &accept]);
        assert_eq!(code(&out), 1, "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("reason must not be empty"));
    }
}

#[test]
fn accept_file_rejects_malformed_id_prefix_or_hex() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let hex = "0".repeat(64);
    for bad in [
        format!("vc3_{hex}"),
        format!("vc2_{}", "A".repeat(64)),
        format!("vc2_{}", "0".repeat(63)),
        format!("vc2_{}0", "0".repeat(64)),
        format!("x_{}", "0".repeat(65)),
    ] {
        let accept = write_text(
            dir.path(),
            "bad.toml",
            &format!("[[accept]]\nid = {}\nreason = \"x\"\n", toml_str(&bad)),
        );
        let out = diff_out(&[&old, &new, "--accept", &accept]);
        assert_eq!(code(&out), 1, "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("id must be"));
    }
}

#[test]
fn accept_file_rejects_invalid_expires() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    for expires in [
        "2027-02-30",
        "2027-13-01",
        "0000-01-01",
        "not-a-date",
        "2027-3-1",
    ] {
        let accept = write_text(
            dir.path(),
            "bad.toml",
            &entry(&id, "x", Some(expires), None, None),
        );
        let out = diff_out(&[&old, &new, "--accept", &accept]);
        assert_eq!(code(&out), 1, "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("expires"));
    }
}

#[test]
fn accept_file_rejects_unquoted_toml_date_type_error() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let accept = write_text(
        dir.path(),
        "bad.toml",
        &format!(
            "[[accept]]\nid = {}\nreason = \"x\"\nexpires = 2027-03-01\n",
            toml_str(&id)
        ),
    );
    let output = dir.path().join("out.md");
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "-o",
        output.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 1, "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("Failed to parse accept file"));
    assert!(!output.exists());
}

#[test]
fn accept_file_rejects_blank_path_or_coordinate() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    for (path, coordinate) in [(Some("  "), None), (None, Some("")), (None, Some(" \t"))] {
        let accept = write_text(
            dir.path(),
            "bad.toml",
            &entry(&id, "x", None, path, coordinate),
        );
        let out = diff_out(&[&old, &new, "--accept", &accept]);
        assert_eq!(code(&out), 1, "{}", text(&out.stderr));
    }
}

#[test]
fn accept_file_rejects_duplicate_id_within_and_across_files() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let one = accept_file(
        dir.path(),
        "one.toml",
        &[
            entry(&id, "a", None, None, None),
            entry(&id, "b", None, None, None),
        ],
    );
    let out = diff_out(&[&old, &new, "--accept", &one]);
    assert_eq!(code(&out), 1, "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("Duplicate accept entry id"));
    let a = accept_file(dir.path(), "a.toml", &[entry(&id, "a", None, None, None)]);
    let b = accept_file(dir.path(), "b.toml", &[entry(&id, "b", None, None, None)]);
    let out = diff_out(&[&old, &new, "--accept", &a, "--accept", &b]);
    assert_eq!(code(&out), 1, "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("Duplicate accept entry id"));
}

#[test]
fn accept_file_rejects_invalid_toml_syntax() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let accept = write_text(dir.path(), "bad.toml", "[[accept]\nid = \"x\"\n");
    let out = diff_out(&[&old, &new, "--accept", &accept]);
    assert_eq!(code(&out), 1, "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("Failed to parse accept file"));
}

#[test]
fn empty_accept_file_is_allowed_and_strict_passes() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    for content in ["", "accept = []\n"] {
        let accept = write_text(dir.path(), "empty.toml", content);
        let out = diff_out(&[&old, &new, "--accept", &accept, "--strict-accept"]);
        assert_eq!(code(&out), 0, "{}", text(&out.stderr));
        assert!(text(&out.stderr).is_empty());
    }
}

#[test]
fn explicit_missing_accept_file_exits_1_without_creating_output() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let missing = dir.path().join("missing.toml");
    let output = dir.path().join("out.md");
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        missing.to_str().unwrap(),
        "-o",
        output.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 1);
    assert!(text(&out.stderr).contains("Failed to read accept file"));
    assert!(!output.exists());
}

#[test]
fn default_accept_file_absent_is_silent_and_output_byte_identical() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let empty = write_text(dir.path(), "empty.toml", "");
    for args in [
        vec!["--format", "markdown"],
        vec!["--format", "json", "--contract", "1"],
        vec!["--format", "json", "--contract", "2"],
    ] {
        let mut baseline = vec![old.as_str(), new.as_str()];
        baseline.extend(args.iter().copied());
        let base = diff_in(dir.path(), &baseline);
        let with_empty = diff_in(
            dir.path(),
            &[baseline.as_slice(), &["--accept", empty.as_str()]].concat(),
        );
        assert_eq!(code(&base), 0, "{}", text(&base.stderr));
        assert_eq!(base.stdout, with_empty.stdout);
        assert!(text(&base.stderr).is_empty());
    }
}

#[test]
fn default_accept_file_is_loaded_from_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    write_text(
        dir.path(),
        ".vimanam/accept.toml",
        &entry(&id, "default cwd", None, None, None),
    );
    let out = diff_in(dir.path(), &[&old, &new, "--fail-on-breaking"]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("Accepted changes (1)"));
    // No upward search: a subdirectory does not inherit the root file.
    let sub = dir.path().join("sub");
    fs::create_dir_all(&sub).unwrap();
    let out = diff_in(&sub, &[&old, &new, "--fail-on-breaking"]);
    assert_eq!(code(&out), 3, "{}", text(&out.stderr));
}

#[test]
fn accept_discovery_from_subdir_file_pair_and_git_ref_uses_cwd_only() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let old = simple_old();
    let mut new = old.clone();
    new["paths"]["/items"]["get"]["parameters"] = json!([
        {"name": "keep", "in": "query", "schema": {"type": "string"}}
    ]);
    let old_path = write_value(repo, "api/old.json", &old);
    let new_path = write_value(repo, "api/new.json", &new);
    let id = breaking_ids(&old_path, &new_path, &[])[0].clone();
    write_text(
        repo,
        ".vimanam/accept.toml",
        &entry(&id, "root accept", None, None, None),
    );
    let api = repo.join("api");
    let out = diff_in(&api, &["old.json", "new.json", "--fail-on-breaking"]);
    assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    let out = diff_in(
        &api,
        &[
            "old.json",
            "new.json",
            "--accept",
            "../.vimanam/accept.toml",
            "--fail-on-breaking",
        ],
    );
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));

    // Git-ref diff from the same subdirectory resolves the spec from the repo
    // root, but default accept discovery still uses the subdirectory cwd.
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    let root_old = write_value(repo, "api.json", &old);
    let _ = root_old;
    git(&["add", "api.json"]);
    git(&["commit", "-qm", "old"]);
    git(&["tag", "old-ref"]);
    write_value(repo, "api.json", &new);
    git(&["add", "api.json"]);
    git(&["commit", "-qm", "new"]);
    git(&["tag", "new-ref"]);
    // The git-ref ID is content-derived and equal to the file-pair v2 ID.
    let out = diff_in(
        &api,
        &[
            "--from-ref",
            "old-ref",
            "--to-ref",
            "new-ref",
            "--spec",
            "api.json",
            "--fail-on-breaking",
        ],
    );
    assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    let out = diff_in(
        &api,
        &[
            "--from-ref",
            "old-ref",
            "--to-ref",
            "new-ref",
            "--spec",
            "api.json",
            "--accept",
            "../.vimanam/accept.toml",
            "--fail-on-breaking",
        ],
    );
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let _ = new_path;
}

#[test]
fn explicit_accept_replaces_default_and_multiple_files_merge_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = graphql_breaking(dir.path(), true);
    let ids = breaking_ids(&old, &new, &[]);
    assert_eq!(ids.len(), 2);
    write_text(
        dir.path(),
        ".vimanam/accept.toml",
        &entry(&ids[0], "default", None, None, None),
    );
    let only_second = accept_file(
        dir.path(),
        "second.toml",
        &[entry(&ids[1], "second", None, None, None)],
    );
    let out = diff_in(
        dir.path(),
        &[
            &old,
            &new,
            "--accept",
            &only_second,
            "--format",
            "json",
            "--fail-on-breaking",
        ],
    );
    assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["breaking"], 1);
    let accepted_id = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["accepted"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap();
    assert_eq!(accepted_id, ids[1]);

    let first = accept_file(
        dir.path(),
        "first.toml",
        &[entry(&ids[0], "first", None, None, None)],
    );
    let stale = accept_file(
        dir.path(),
        "stale.toml",
        &[entry(&valid_id("vc2_", 0xaa), "stale", None, None, None)],
    );
    let out = diff_in(
        dir.path(),
        &[
            &old,
            &new,
            "--accept",
            &first,
            "--accept",
            &only_second,
            "--accept",
            &stale,
            "--format",
            "json",
            "--fail-on-breaking",
        ],
    );
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["breaking"], 2);
    let warnings = doc["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0]["code"], "accept_stale");
}

#[test]
fn accept_flags_on_surface_are_usage_errors_exit_2() {
    let dir = tempfile::tempdir().unwrap();
    let (old, _) = removed_param_specs(dir.path());
    let accept = write_text(dir.path(), "a.toml", "");
    for args in [
        vec!["surface", old.as_str(), "--accept", accept.as_str()],
        vec!["surface", old.as_str(), "--strict-accept"],
    ] {
        let out = run(&args);
        assert_eq!(code(&out), 2, "{args:?}: {}", text(&out.stderr));
    }
}

fn surface_completion_section(shell: &str, script: &str) -> String {
    match shell {
        "bash" => {
            let marker = "\n        vimanam__subcmd__surface)\n";
            let start = script.find(marker).expect("bash surface case block") + 1;
            let rest = &script[start..];
            let end = rest
                .find("\n        vimanam__subcmd__")
                .or_else(|| rest.find("\n    esac"))
                .unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        "zsh" => {
            let marker = "(surface)\n_arguments";
            let start = script.find(marker).expect("zsh surface case block");
            let rest = &script[start..];
            let end = rest.find("\n;;").unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        "fish" => script
            .lines()
            .filter(|line| line.contains("-n \"__fish_vimanam_using_subcommand surface\""))
            .collect::<Vec<_>>()
            .join("\n"),
        "nushell" => {
            let marker = "export extern \"vimanam surface\" [";
            let start = script.find(marker).expect("nushell surface extern");
            let rest = &script[start..];
            let end = rest.find("\n  ]").unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        "elvish" => {
            let marker = "&'vimanam;surface'= {";
            let start = script.find(marker).expect("elvish surface block");
            let rest = &script[start..];
            let end = rest.find("\n        }").unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        "powershell" => {
            let marker = "'vimanam;surface' {";
            let start = script.find(marker).expect("powershell surface block");
            let rest = &script[start..];
            let end = rest.find("\n        }").unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        other => panic!("unexpected shell {other}"),
    }
}

#[test]
fn diff_accept_flags_appear_in_diff_help_man_and_completions() {
    let help = run(&["diff", "--help"]);
    assert_eq!(code(&help), 0);
    let help = text(&help.stdout);
    assert!(help.contains("--accept <FILE>"), "{help}");
    assert!(help.contains("--strict-accept"), "{help}");

    let man_dir = tempfile::tempdir().unwrap();
    let out = run(&["man", "--out-dir", man_dir.path().to_str().unwrap()]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let diff_man = fs::read_to_string(man_dir.path().join("vimanam-diff.1")).unwrap();
    for flag in ["accept", "strict-accept"] {
        let escaped = format!(r"\-\-{}", flag.replace('-', r"\-"));
        assert!(diff_man.contains(&escaped), "diff man missing {escaped}");
        assert!(
            diff_man.replace("\\-", "-").contains(&format!("--{flag}")),
            "diff man missing --{flag}"
        );
    }
    let surface_man = fs::read_to_string(man_dir.path().join("vimanam-surface.1")).unwrap();
    for token in ["accept", "strict-accept"] {
        assert!(
            !surface_man.contains(&format!("--{token}")),
            "surface man leaked {token}"
        );
        assert!(
            !surface_man.contains(&format!(r"\-\-{token}")),
            "surface man leaked {token}"
        );
    }

    let surface_help = text(&run(&["surface", "--help"]).stdout);
    assert!(!surface_help.contains("--accept"));
    assert!(!surface_help.contains("--strict-accept"));

    for shell in ["bash", "zsh", "fish", "nushell", "elvish", "powershell"] {
        let out = run(&["completions", shell]);
        assert_eq!(code(&out), 0);
        let script = text(&out.stdout);
        for name in ["accept", "strict-accept"] {
            let token = if shell == "fish" {
                format!("-l {name}")
            } else {
                format!("--{name}")
            };
            assert!(script.contains(&token), "{shell}: missing {token}");
        }
        let section = surface_completion_section(shell, &script);
        for name in ["accept", "strict-accept"] {
            let token = if shell == "fish" {
                format!("-l {name}")
            } else {
                format!("--{name}")
            };
            assert!(
                !section.contains(&token),
                "{shell}: surface section leaked {token}"
            );
        }
    }
}

// ── matching, namespaces, scope ─────────────────────────────────────────────

#[test]
fn vc2_id_marks_change_accepted_in_v2_json_openapi_protobuf_graphql() {
    let dir = tempfile::tempdir().unwrap();
    let (o_old, o_new) = removed_param_specs(dir.path());
    let (p_old, p_new) = proto_breaking(dir.path());
    let (g_old, g_new) = graphql_breaking(dir.path(), false);
    for (old, new, extra) in [
        (o_old.as_str(), o_new.as_str(), vec![]),
        (p_old.as_str(), p_new.as_str(), vec![]),
        (g_old.as_str(), g_new.as_str(), vec![]),
    ] {
        let accept = accept_all_breaking(dir.path(), old, new, &extra);
        let mut args = vec![old, new, "--format", "json", "--accept", accept.as_str()];
        args.extend(extra.iter().copied());
        let out = diff_out(&args);
        assert_eq!(code(&out), 0, "{}", text(&out.stderr));
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let accepted: Vec<_> = doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["accepted"] == true)
            .collect();
        assert!(!accepted.is_empty());
        for change in accepted {
            assert_eq!(change["accept_reason"], "known breaking change");
        }
        assert!(doc["summary"]["accepted"].is_object());
    }
}

#[test]
fn vc1_id_marks_change_accepted_in_v1_json() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &["--contract", "1"])[0].clone();
    assert!(id.starts_with("vc1_"));
    let accept = accept_file(dir.path(), "a.toml", &[entry(&id, "v1", None, None, None)]);
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--contract",
        "1",
        "--accept",
        &accept,
        "--fail-on-breaking",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["breaking"], 1);
    let accepted = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["accepted"] == true)
        .unwrap();
    assert_eq!(accepted["id"], id);
    assert_eq!(accepted["accept_reason"], "v1");
}

#[test]
fn vc1_and_vc2_entries_do_not_mix_or_report_other_namespace_stale() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let v1_id = breaking_ids(&old, &new, &["--contract", "1"])[0].clone();
    let v2_id = breaking_ids(&old, &new, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "both.toml",
        &[
            entry(&v1_id, "v1 entry", None, None, None),
            entry(&v2_id, "v2 entry", None, None, None),
        ],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--contract",
        "1",
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["breaking"], 1);
    assert_eq!(
        doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["accepted"] == true)
            .count(),
        1
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--contract",
        "2",
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["breaking"], 1);
    assert!(text(&out.stderr).is_empty());
}

#[test]
fn wrong_namespace_only_file_yields_zero_warnings_and_strict_exit_0() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let v1_id = breaking_ids(&old, &new, &["--contract", "1"])[0].clone();
    let accept = accept_file(
        dir.path(),
        "wrong.toml",
        &[entry(
            &v1_id,
            "wrong namespace",
            Some("2020-01-01"),
            Some("nope"),
            None,
        )],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--strict-accept",
        "--evaluation-date",
        "2026-12-16",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(text(&out.stderr).is_empty());
    assert!(!text(&out.stdout).contains("Warning"));
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--strict-accept",
    ]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(doc.get("warnings").is_none());
    assert_eq_code(&out, 0);
    assert!(text(&out.stderr).is_empty());

    // vc2 entries are likewise ignored by a v1 run.
    let v2_id = breaking_ids(&old, &new, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "wrong2.toml",
        &[entry(&v2_id, "wrong namespace", None, None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--contract",
        "1",
        "--accept",
        &accept,
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(text(&out.stderr).is_empty());
}

fn assert_eq_code(out: &Output, expected: i32) {
    assert_eq!(
        code(out),
        expected,
        "stdout:\n{}\nstderr:\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
}

#[test]
fn path_narrows_openapi_operation_identity_and_webhooks() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let good = accept_file(
        dir.path(),
        "good.toml",
        &[entry(&id, "path match", None, Some("GET /items"), None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &good,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let bad = accept_file(
        dir.path(),
        "bad.toml",
        &[entry(&id, "path mismatch", None, Some("POST /items"), None)],
    );
    let out = diff_out(&[&old, &new, "--format", "json", "--accept", &bad]);
    assert_eq!(code(&out), 0);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["warnings"][0]["code"], "accept_scope_mismatch");
    assert!(
        doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c.get("accepted").is_none())
    );

    let (hook_old, hook_new) = webhook_specs(dir.path());
    let hook_id = breaking_ids(&hook_old, &hook_new, &[])[0].clone();
    let hook_accept = accept_file(
        dir.path(),
        "hook.toml",
        &[entry(
            &hook_id,
            "webhook",
            None,
            Some("POST webhooks/newPet"),
            None,
        )],
    );
    let out = diff_out(&[
        &hook_old,
        &hook_new,
        "--accept",
        &hook_accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let hook_bad = accept_file(
        dir.path(),
        "hook-bad.toml",
        &[entry(
            &hook_id,
            "webhook",
            None,
            Some("POST /webhooks/newPet"),
            None,
        )],
    );
    let out = diff_out(&[
        &hook_old,
        &hook_new,
        "--accept",
        &hook_bad,
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 1);
    assert!(
        text(&out.stderr).contains("accept_scope_mismatch")
            || text(&out.stderr).contains("path/coordinate")
    );
}

#[test]
fn path_does_not_match_openapi_component_fact() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = shared_component_specs(dir.path(), false);
    let doc = v2_doc(&old, &new, &[]);
    let component = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["native_kind"] == "component_schema_changed")
        .unwrap();
    let id = component["id"].as_str().unwrap();
    let accept = accept_file(
        dir.path(),
        "component-path.toml",
        &[entry(id, "component", None, Some("POST /a"), None)],
    );
    let out = diff_out(&[&old, &new, "--accept", &accept, "--strict-accept"]);
    assert_eq!(code(&out), 1);
    assert!(text(&out.stderr).contains("path/coordinate does not match"));
    let out = diff_out(&[&old, &new, "--format", "json", "--accept", &accept]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["warnings"][0]["code"], "accept_scope_mismatch");
}

#[test]
fn coordinate_matches_non_empty_openapi_pointer_only_and_never_empty_pointer_operation_facts() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = inline_schema_specs(dir.path());
    let doc = v2_doc(&old, &new, &[]);
    let change = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| {
            c["native"]["method"].is_string()
                && c["native"]["path"].is_string()
                && c["native"]["pointer"]
                    .as_str()
                    .is_some_and(|p| !p.is_empty())
        })
        .expect("inline schema fact has a non-empty pointer");
    let id = change["id"].as_str().unwrap();
    let pointer = change["native"]["pointer"].as_str().unwrap();
    let good = accept_file(
        dir.path(),
        "coord.toml",
        &[entry(id, "pointer", None, None, Some(pointer))],
    );
    let out = diff_out(&[&old, &new, "--accept", &good, "--strict-accept"]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));

    let (op_old, op_new) = removed_param_specs(dir.path());
    let op_id = breaking_ids(&op_old, &op_new, &[])[0].clone();
    let bad = accept_file(
        dir.path(),
        "coord-op.toml",
        &[entry(&op_id, "op", None, None, Some("GET /items"))],
    );
    let out = diff_out(&[&op_old, &op_new, "--accept", &bad, "--strict-accept"]);
    assert_eq!(code(&out), 1);
    assert!(text(&out.stderr).contains("path/coordinate does not match"));

    let (g_old, g_new) = graphql_breaking(dir.path(), false);
    let g_doc = v2_doc(&g_old, &g_new, &[]);
    let g_change = g_doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["severity"] == "breaking")
        .unwrap();
    let g_id = g_change["id"].as_str().unwrap();
    let g_coord = g_change["native"]["coordinate"].as_str().unwrap();
    let g_accept = accept_file(
        dir.path(),
        "gql-coord.toml",
        &[entry(g_id, "gql", None, None, Some(g_coord))],
    );
    let out = diff_out(&[
        &g_old,
        &g_new,
        "--accept",
        &g_accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));

    let (p_old, p_new) = proto_breaking(dir.path());
    let p_doc = v2_doc(&p_old, &p_new, &[]);
    let p_change = p_doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["severity"] == "breaking")
        .unwrap();
    let p_id = p_change["id"].as_str().unwrap();
    let p_name = p_change["native"]["full_name"].as_str().unwrap();
    let p_accept = accept_file(
        dir.path(),
        "pb-coord.toml",
        &[entry(p_id, "pb", None, None, Some(p_name))],
    );
    let out = diff_out(&[&p_old, &p_new, "--accept", &p_accept, "--strict-accept"]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
}

#[test]
fn coordinate_never_matches_v1_record() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let doc = v2_doc(&old, &new, &["--contract", "1"]);
    let change = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["severity"] == "breaking")
        .unwrap();
    let id = change["id"].as_str().unwrap();
    let accept = accept_file(
        dir.path(),
        "v1-coord.toml",
        &[entry(id, "coord", None, None, Some("GET /items"))],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--contract",
        "1",
        "--accept",
        &accept,
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 1);
    assert!(text(&out.stderr).contains("path/coordinate does not match"));
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--contract",
        "1",
        "--accept",
        &accept,
    ]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c.get("accepted").is_none())
    );
    assert!(doc.get("warnings").is_none());
}

#[test]
fn both_path_and_coordinate_must_match() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = inline_schema_specs(dir.path());
    let doc = v2_doc(&old, &new, &[]);
    let change = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| {
            c["native"]["method"].is_string()
                && c["native"]["pointer"]
                    .as_str()
                    .is_some_and(|p| !p.is_empty())
        })
        .unwrap();
    let id = change["id"].as_str().unwrap();
    let pointer = change["native"]["pointer"].as_str().unwrap();
    let path = format!(
        "{} {}",
        change["native"]["method"].as_str().unwrap(),
        change["native"]["path"].as_str().unwrap()
    );
    let good = accept_file(
        dir.path(),
        "both-good.toml",
        &[entry(id, "both", None, Some(&path), Some(pointer))],
    );
    let out = diff_out(&[&old, &new, "--accept", &good, "--strict-accept"]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let bad_path = accept_file(
        dir.path(),
        "both-bad-path.toml",
        &[entry(id, "bad", None, Some("GET /other"), Some(pointer))],
    );
    let out = diff_out(&[&old, &new, "--accept", &bad_path, "--strict-accept"]);
    assert_eq!(code(&out), 1);
    let bad_coord = accept_file(
        dir.path(),
        "both-bad-coord.toml",
        &[entry(id, "bad", None, Some(&path), Some("/nope"))],
    );
    let out = diff_out(&[&old, &new, "--accept", &bad_coord, "--strict-accept"]);
    assert_eq!(code(&out), 1);
}

#[test]
fn accepted_applies_to_non_breaking_and_review_without_changing_gate() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let doc = v2_doc(&old, &new, &[]);
    let non_breaking = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["severity"] == "non_breaking")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let review = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["severity"] == "review")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let accept = accept_file(
        dir.path(),
        "nonbreaking.toml",
        &[
            entry(non_breaking, "nb", None, None, None),
            entry(review, "review", None, None, None),
        ],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--fail-on-breaking",
    ]);
    assert_eq!(code(&out), 3);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["non_breaking"], 1);
    assert_eq!(doc["summary"]["accepted"]["review"], 1);
    assert_eq!(doc["summary"]["accepted"]["breaking"], 0);
    let accepted: Vec<_> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["accepted"] == true)
        .collect();
    assert_eq!(accepted.len(), 2);
    assert_eq!(accepted[0]["severity"], "non_breaking");
    assert_eq!(accepted[1]["severity"], "review");
}

#[test]
fn unknown_id_reports_stale_warning() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let accept = accept_file(
        dir.path(),
        "stale.toml",
        &[entry(&valid_id("vc2_", 0x11), "stale", None, None, None)],
    );
    let out = diff_out(&[&old, &new, "--format", "json", "--accept", &accept]);
    assert_eq!(code(&out), 0);
    assert!(text(&out.stderr).contains("matches no change; it is stale"));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["warnings"][0]["code"], "accept_stale");
}

#[test]
fn scope_mismatch_reports_warning_not_stale() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "scope.toml",
        &[entry(&id, "scope", None, Some("GET /nope"), None)],
    );
    let out = diff_out(&[&old, &new, "--format", "json", "--accept", &accept]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["warnings"][0]["code"], "accept_scope_mismatch");
    assert!(text(&out.stderr).contains("path/coordinate does not match"));
    assert!(!text(&out.stderr).contains("stale"));
}

#[test]
fn stale_and_expired_warning_order_deterministic() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let ids = breaking_ids(&old, &new, &[]);
    let accept = accept_file(
        dir.path(),
        "order.toml",
        &[
            entry(&valid_id("vc2_", 0x22), "stale", None, None, None),
            entry(&ids[0], "expired", Some("2020-01-01"), None, None),
            entry(&ids[1], "scope", None, Some("GET /nope"), None),
        ],
    );
    let mut previous = None;
    for _ in 0..2 {
        let out = diff_out(&[
            &old,
            &new,
            "--format",
            "json",
            "--accept",
            &accept,
            "--evaluation-date",
            "2026-12-16",
        ]);
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let codes: Vec<&str> = doc["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["code"].as_str().unwrap())
            .collect();
        assert_eq!(
            codes,
            ["accept_stale", "accept_expired", "accept_scope_mismatch"]
        );
        if let Some(prev) = &previous {
            assert_eq!(prev, &(text(&out.stdout), text(&out.stderr)));
        }
        previous = Some((text(&out.stdout), text(&out.stderr)));
    }
    // Expired takes precedence over stale for the same entry.
    let accept = accept_file(
        dir.path(),
        "precedence.toml",
        &[entry(
            &valid_id("vc2_", 0x33),
            "expired stale",
            Some("2020-01-01"),
            None,
            None,
        )],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--evaluation-date",
        "2026-12-16",
    ]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(doc["warnings"][0]["code"], "accept_expired");
}

#[test]
fn accepted_id_does_not_suppress_different_change_on_same_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let doc = v2_doc(&old, &new, &[]);
    let same_endpoint: Vec<_> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| {
            c["severity"] == "breaking"
                && c["native"]["method"] == "GET"
                && c["native"]["path"] == "/widgets/{id}"
        })
        .collect();
    assert!(same_endpoint.len() >= 2);
    let accept = accept_file(
        dir.path(),
        "one.toml",
        &[entry(
            same_endpoint[0]["id"].as_str().unwrap(),
            "one",
            None,
            None,
            None,
        )],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--fail-on-breaking",
    ]);
    assert_eq!(code(&out), 3);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["breaking"], 1);
    assert!(
        doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["severity"] == "breaking" && c.get("accepted").is_none())
    );
}

// ── expiry, evaluation date, strict, gates ──────────────────────────────────

#[test]
fn accept_expiry_is_inclusive_on_expires_date() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = graphql_breaking(dir.path(), false);
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "expires.toml",
        &[entry(&id, "expiring", Some("2026-12-16"), None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--evaluation-date",
        "2026-12-16",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(text(&out.stderr).is_empty());
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--evaluation-date",
        "2026-12-17",
    ]);
    assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("expired on 2026-12-16 (evaluation date 2026-12-17)"));
}

#[test]
fn expired_entry_stops_applying_and_warns() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "expired.toml",
        &[entry(&id, "old", Some("2026-12-15"), None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--evaluation-date",
        "2026-12-16",
    ]);
    assert_eq!(code(&out), 3);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c.get("accepted").is_none())
    );
    assert_eq!(doc["warnings"][0]["code"], "accept_expired");
    assert!(text(&out.stderr).contains("accept entry"));
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--evaluation-date",
        "2026-12-16",
    ]);
    assert_eq!(code(&out), 0);
    assert!(text(&out.stdout).contains("> **Warning:** accept entry"));
}

#[test]
fn accept_expiry_without_evaluation_date_uses_current_utc_clock() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    // Far future: active under the default UTC clock.
    let future = accept_file(
        dir.path(),
        "future.toml",
        &[entry(&id, "future", Some("2999-01-01"), None, None)],
    );
    let out = diff_out(&[&old, &new, "--accept", &future, "--fail-on-breaking"]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    // Far past: expired under the default UTC clock.
    let past = accept_file(
        dir.path(),
        "past.toml",
        &[entry(&id, "past", Some("1970-01-01"), None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &past,
        "--fail-on-breaking",
        "--format",
        "json",
    ]);
    assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["warnings"][0]["code"], "accept_expired");
}

#[test]
fn evaluation_date_works_standalone_without_deprecation_notice_days() {
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let baseline = diff_out(&[&old, &new, "--format", "json"]);
    let standalone = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--evaluation-date",
        "2026-06-01",
    ]);
    assert_eq!(code(&baseline), 0);
    assert_eq!(code(&standalone), 0, "{}", text(&standalone.stderr));
    assert_eq!(baseline.stdout, standalone.stdout);
    let doc: Value = serde_json::from_slice(&baseline.stdout).unwrap();
    assert!(
        doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| { c["kind"] == "operation_removed" && c["severity"] == "breaking" })
    );

    // Standalone --evaluation-date is used for accept expiry without enabling
    // the removal policy.
    let dir = tempfile::tempdir().unwrap();
    let (o, n) = removed_param_specs(dir.path());
    let id = breaking_ids(&o, &n, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "accept.toml",
        &[entry(&id, "expired", Some("2000-01-01"), None, None)],
    );
    let out = diff_out(&[
        &o,
        &n,
        "--accept",
        &accept,
        "--evaluation-date",
        "2026-12-16",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("accept entry") && text(&out.stderr).contains("expired"));

    // With --deprecation-notice-days, the policy still downgrades a matured
    // deprecated removal.
    let policy = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--deprecation-notice-days",
        "30",
        "--old-snapshot-date",
        "2026-01-01",
        "--evaluation-date",
        "2026-06-01",
    ]);
    let policy_doc: Value = serde_json::from_slice(&policy.stdout).unwrap();
    assert!(
        policy_doc["summary"]["breaking"].as_u64().unwrap()
            < doc["summary"]["breaking"].as_u64().unwrap()
    );
}

#[test]
fn old_snapshot_date_still_requires_deprecation_notice_days() {
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let out = diff_out(&[&old, &new, "--old-snapshot-date", "2026-01-01"]);
    assert_eq!(code(&out), 2, "{}", text(&out.stderr));
}

#[test]
fn strict_accept_fails_exit_1_after_writing_report() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let cases = [
        (
            "stale",
            entry(&valid_id("vc2_", 0x44), "stale", None, None, None),
            None,
        ),
        (
            "expired",
            entry(&id, "expired", Some("2020-01-01"), None, None),
            Some("2026-12-16"),
        ),
        (
            "scope",
            entry(&id, "scope", None, Some("GET /nope"), None),
            None,
        ),
    ];
    for (name, entry_text, eval) in cases {
        let accept = write_text(dir.path(), &format!("{name}.toml"), &entry_text);
        let mut args = vec![
            old.as_str(),
            new.as_str(),
            "--accept",
            accept.as_str(),
            "--strict-accept",
        ];
        if let Some(eval) = eval {
            args.extend(["--evaluation-date", eval]);
        }
        let stdout_out = diff_out(&args);
        assert_eq!(code(&stdout_out), 1, "{name}: {}", text(&stdout_out.stderr));
        let stdout = text(&stdout_out.stdout);
        assert!(stdout.starts_with("# API Diff:"), "{name}: {stdout}");
        let stderr = text(&stdout_out.stderr);
        assert!(stderr.contains("Error: --strict-accept: 1 accept entries did not apply"));
        assert!(stderr.contains("vimanam: warning:"));

        let output = dir.path().join(format!("{name}.md"));
        let mut file_args = args.clone();
        file_args.extend(["-o", output.to_str().unwrap()]);
        let file_out = diff_out(&file_args);
        assert_eq!(code(&file_out), 1, "{name}");
        let written = fs::read_to_string(&output).unwrap();
        assert_eq!(written, stdout, "{name}: -o output differs from stdout");
    }
}

#[test]
fn strict_accept_precedes_fail_on_breaking() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let accept = accept_file(
        dir.path(),
        "stale.toml",
        &[entry(&valid_id("vc2_", 0x55), "stale", None, None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--strict-accept",
        "--fail-on-breaking",
    ]);
    assert_eq!(code(&out), 1, "{}", text(&out.stderr));
    assert!(text(&out.stdout).starts_with("# API Diff:"));
    assert!(text(&out.stderr).contains("Error: --strict-accept:"));
}

#[test]
fn accepted_breaking_exits_0_with_fail_on_breaking() {
    let dir = tempfile::tempdir().unwrap();
    let (o_old, o_new) = removed_param_specs(dir.path());
    let v2_accept = accept_all_breaking(dir.path(), &o_old, &o_new, &[]);
    let v1_accept = accept_all_breaking(dir.path(), &o_old, &o_new, &["--contract", "1"]);
    let (p_old, p_new) = proto_breaking(dir.path());
    let p_accept = accept_all_breaking(dir.path(), &p_old, &p_new, &[]);
    let (g_old, g_new) = graphql_breaking(dir.path(), false);
    let g_accept = accept_all_breaking(dir.path(), &g_old, &g_new, &[]);
    let policy_dates = [
        "--deprecation-notice-days",
        "30",
        "--old-snapshot-date",
        "2026-01-01",
        "--evaluation-date",
        "2026-06-01",
    ];
    let cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        (
            "OpenAPI Markdown",
            vec![&o_old, &o_new],
            vec!["--accept", &v2_accept],
        ),
        (
            "OpenAPI v2 JSON",
            vec![&o_old, &o_new, "--format", "json"],
            vec!["--accept", &v2_accept],
        ),
        (
            "OpenAPI v2 JSON omit",
            vec![&o_old, &o_new, "--format", "json", "--omit-surfaces"],
            vec!["--accept", &v2_accept],
        ),
        (
            "OpenAPI v1 JSON",
            vec![&o_old, &o_new, "--format", "json", "--contract", "1"],
            vec!["--accept", &v1_accept],
        ),
        (
            "OpenAPI policy Markdown",
            vec![&o_old, &o_new],
            vec!["--accept", &v2_accept],
        ),
        (
            "OpenAPI policy JSON",
            vec![&o_old, &o_new, "--format", "json"],
            vec!["--accept", &v2_accept],
        ),
        (
            "Protobuf Markdown",
            vec![&p_old, &p_new],
            vec!["--accept", &p_accept],
        ),
        (
            "Protobuf JSON",
            vec![&p_old, &p_new, "--format", "json"],
            vec!["--accept", &p_accept],
        ),
        (
            "GraphQL Markdown",
            vec![&g_old, &g_new],
            vec!["--accept", &g_accept],
        ),
        (
            "GraphQL JSON",
            vec![&g_old, &g_new, "--format", "json"],
            vec!["--accept", &g_accept],
        ),
    ];
    for (name, base, extra) in cases {
        let mut args = base;
        args.extend(extra);
        if name.contains("policy") {
            args.extend(policy_dates);
        }
        args.push("--fail-on-breaking");
        let out = diff_out(&args);
        assert_eq!(code(&out), 0, "{name}: {}", text(&out.stderr));
        assert!(!out.stdout.is_empty(), "{name}");
    }
}

#[test]
fn mixed_accepted_and_unaccepted_breaking_exits_3() {
    let dir = tempfile::tempdir().unwrap();
    let (o_old, o_new) = removed_param_specs(dir.path());
    let v2_id = breaking_ids(&o_old, &o_new, &[])[0].clone();
    let v1_id = breaking_ids(&o_old, &o_new, &["--contract", "1"])[0].clone();
    // OpenAPI has multiple breaking facts? Use DIFF fixture for a genuinely
    // mixed set, and two-field GraphQL for its own mixed set.
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let di = dir.path();
    let accept_v2 = accept_file(
        di,
        "mixed.toml",
        &[entry(
            &breaking_ids(&old, &new, &[])[0],
            "one",
            None,
            None,
            None,
        )],
    );
    let accept_v1 = accept_file(
        di,
        "mixed-v1.toml",
        &[entry(
            &breaking_ids(&old, &new, &["--contract", "1"])[0],
            "one",
            None,
            None,
            None,
        )],
    );
    for args in [
        vec![
            old.as_str(),
            new.as_str(),
            "--accept",
            accept_v2.as_str(),
            "--fail-on-breaking",
        ],
        vec![
            old.as_str(),
            new.as_str(),
            "--format",
            "json",
            "--accept",
            accept_v2.as_str(),
            "--fail-on-breaking",
        ],
        vec![
            old.as_str(),
            new.as_str(),
            "--format",
            "json",
            "--contract",
            "1",
            "--accept",
            accept_v1.as_str(),
            "--fail-on-breaking",
        ],
    ] {
        let out = diff_out(&args);
        assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    }
    let (p_old, p_new) = proto_breaking(dir.path());
    let p_accept = accept_file(
        dir.path(),
        "mixed-p.toml",
        &[entry(
            &breaking_ids(&p_old, &p_new, &[])[0],
            "one",
            None,
            None,
            None,
        )],
    );
    for args in [
        vec![
            p_old.as_str(),
            p_new.as_str(),
            "--accept",
            p_accept.as_str(),
            "--fail-on-breaking",
        ],
        vec![
            p_old.as_str(),
            p_new.as_str(),
            "--format",
            "json",
            "--accept",
            p_accept.as_str(),
            "--fail-on-breaking",
        ],
    ] {
        let out = diff_out(&args);
        assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    }
    let (g_old, g_new) = graphql_breaking(dir.path(), true);
    let g_accept = accept_file(
        dir.path(),
        "mixed-g.toml",
        &[entry(
            &breaking_ids(&g_old, &g_new, &[])[0],
            "one",
            None,
            None,
            None,
        )],
    );
    for args in [
        vec![
            g_old.as_str(),
            g_new.as_str(),
            "--accept",
            g_accept.as_str(),
            "--fail-on-breaking",
        ],
        vec![
            g_old.as_str(),
            g_new.as_str(),
            "--format",
            "json",
            "--accept",
            g_accept.as_str(),
            "--fail-on-breaking",
        ],
    ] {
        let out = diff_out(&args);
        assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    }
    let _ = (v2_id, v1_id);
}

#[test]
fn accept_exit_code_matrix_all_formats() {
    let dir = tempfile::tempdir().unwrap();
    let (o_old, o_new) = removed_param_specs(dir.path());
    let (p_old, p_new) = proto_breaking(dir.path());
    let (g_old, g_new) = graphql_breaking(dir.path(), false);

    struct Case {
        name: &'static str,
        args: Vec<String>,
        id_args: Vec<String>,
        namespace: &'static str,
        scope_mismatch: (Option<&'static str>, Option<&'static str>),
        json_v2: bool,
    }
    let o2 = o_old.clone();
    let o2n = o_new.clone();
    let p2 = p_old.clone();
    let p2n = p_new.clone();
    let g2 = g_old.clone();
    let g2n = g_new.clone();
    let cases = vec![
        Case {
            name: "openapi-markdown",
            args: vec![o_old.clone(), o_new.clone()],
            id_args: vec![o_old.clone(), o_new.clone()],
            namespace: "vc2_",
            scope_mismatch: (Some("GET /nope"), None),
            json_v2: false,
        },
        Case {
            name: "openapi-v2-json",
            args: vec![
                o_old.clone(),
                o_new.clone(),
                "--format".into(),
                "json".into(),
            ],
            id_args: vec![o_old.clone(), o_new.clone()],
            namespace: "vc2_",
            scope_mismatch: (Some("GET /nope"), None),
            json_v2: true,
        },
        Case {
            name: "openapi-v2-json-omit",
            args: vec![
                o_old.clone(),
                o_new.clone(),
                "--format".into(),
                "json".into(),
                "--omit-surfaces".into(),
            ],
            id_args: vec![o_old.clone(), o_new.clone()],
            namespace: "vc2_",
            scope_mismatch: (Some("GET /nope"), None),
            json_v2: true,
        },
        Case {
            name: "openapi-v1-json",
            args: vec![
                o_old.clone(),
                o_new.clone(),
                "--format".into(),
                "json".into(),
                "--contract".into(),
                "1".into(),
            ],
            id_args: vec![
                o_old.clone(),
                o_new.clone(),
                "--contract".into(),
                "1".into(),
            ],
            namespace: "vc1_",
            scope_mismatch: (Some("GET /nope"), None),
            json_v2: false,
        },
        Case {
            name: "protobuf-markdown",
            args: vec![p_old.clone(), p_new.clone()],
            id_args: vec![p_old.clone(), p_new.clone()],
            namespace: "vc2_",
            scope_mismatch: (None, Some("no.such.Symbol")),
            json_v2: false,
        },
        Case {
            name: "protobuf-json",
            args: vec![
                p_old.clone(),
                p_new.clone(),
                "--format".into(),
                "json".into(),
            ],
            id_args: vec![p_old.clone(), p_new.clone()],
            namespace: "vc2_",
            scope_mismatch: (None, Some("no.such.Symbol")),
            json_v2: true,
        },
        Case {
            name: "graphql-markdown",
            args: vec![g_old.clone(), g_new.clone()],
            id_args: vec![g_old.clone(), g_new.clone()],
            namespace: "vc2_",
            scope_mismatch: (None, Some("No.such")),
            json_v2: false,
        },
        Case {
            name: "graphql-json",
            args: vec![
                g_old.clone(),
                g_new.clone(),
                "--format".into(),
                "json".into(),
            ],
            id_args: vec![g_old.clone(), g_new.clone()],
            namespace: "vc2_",
            scope_mismatch: (None, Some("No.such")),
            json_v2: true,
        },
    ];
    let _ = (o2, o2n, p2, p2n, g2, g2n);

    for case in cases {
        let id_args: Vec<&str> = case.id_args.iter().map(String::as_str).collect();
        let doc = v2_doc(id_args[0], id_args[1], &id_args[2..]);
        let breaking: Vec<String> = doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["severity"] == "breaking")
            .map(|c| c["id"].as_str().unwrap().to_string())
            .collect();
        assert!(!breaking.is_empty(), "{}", case.name);
        let first = breaking[0].clone();
        let base: Vec<&str> = case.args.iter().map(String::as_str).collect();

        // 1. accepted breaking -> exit 0 with --fail-on-breaking
        let accepted = accept_file(
            dir.path(),
            &format!("{}-accepted.toml", case.name),
            &breaking
                .iter()
                .map(|id| entry(id, "accepted", None, None, None))
                .collect::<Vec<_>>(),
        );
        let out = diff_out(
            &[
                base.as_slice(),
                &["--accept", &accepted, "--fail-on-breaking"],
            ]
            .concat(),
        );
        assert_eq!(
            code(&out),
            0,
            "{} accepted: {}",
            case.name,
            text(&out.stderr)
        );

        // 2. expired entry -> exit 3 with --fail-on-breaking + warning
        let expired = accept_file(
            dir.path(),
            &format!("{}-expired.toml", case.name),
            &[entry(&first, "expired", Some("2020-01-01"), None, None)],
        );
        let out = diff_out(
            &[
                base.as_slice(),
                &[
                    "--accept",
                    &expired,
                    "--fail-on-breaking",
                    "--evaluation-date",
                    "2026-12-16",
                ],
            ]
            .concat(),
        );
        assert_eq!(
            code(&out),
            3,
            "{} expired: {}",
            case.name,
            text(&out.stderr)
        );
        assert!(
            text(&out.stderr).contains("expired on 2020-01-01"),
            "{}: {}",
            case.name,
            text(&out.stderr)
        );
        if case.json_v2 {
            let json: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                json["warnings"][0]["code"], "accept_expired",
                "{}",
                case.name
            );
        } else if case.name.ends_with("markdown") {
            assert!(text(&out.stdout).contains("> **Warning:** accept entry"));
        } else {
            // v1 JSON has no warnings array.
            let json: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert!(json.get("warnings").is_none(), "{}", case.name);
        }

        // 3. stale entry -> exit 0 without strict; strict exit 1 after report
        let stale = accept_file(
            dir.path(),
            &format!("{}-stale.toml", case.name),
            &[entry(
                &valid_id(case.namespace, 0x66),
                "stale",
                None,
                None,
                None,
            )],
        );
        let out = diff_out(&[base.as_slice(), &["--accept", &stale]].concat());
        assert_eq!(code(&out), 0, "{} stale: {}", case.name, text(&out.stderr));
        assert!(text(&out.stderr).contains("stale"), "{}", case.name);
        let out = diff_out(&[base.as_slice(), &["--accept", &stale, "--strict-accept"]].concat());
        assert_eq!(
            code(&out),
            1,
            "{} stale strict: {}",
            case.name,
            text(&out.stderr)
        );
        assert!(
            !out.stdout.is_empty(),
            "{} stale strict report missing",
            case.name
        );
        assert!(
            text(&out.stderr).contains("Error: --strict-accept:"),
            "{}",
            case.name
        );

        // 4. scope mismatch -> strict exit 1 after report; breaking gate still 3
        let scoped = accept_file(
            dir.path(),
            &format!("{}-scope.toml", case.name),
            &[entry(
                &first,
                "scope",
                None,
                case.scope_mismatch.0,
                case.scope_mismatch.1,
            )],
        );
        let out = diff_out(
            &[
                base.as_slice(),
                &["--accept", &scoped, "--fail-on-breaking"],
            ]
            .concat(),
        );
        assert_eq!(code(&out), 3, "{} scope: {}", case.name, text(&out.stderr));
        assert!(
            text(&out.stderr).contains("path/coordinate does not match"),
            "{}: {}",
            case.name,
            text(&out.stderr)
        );
        let out = diff_out(&[base.as_slice(), &["--accept", &scoped, "--strict-accept"]].concat());
        assert_eq!(
            code(&out),
            1,
            "{} scope strict: {}",
            case.name,
            text(&out.stderr)
        );
        assert!(
            !out.stdout.is_empty(),
            "{} scope strict report missing",
            case.name
        );
        assert!(
            text(&out.stderr).contains("Error: --strict-accept:"),
            "{}",
            case.name
        );
    }
}

#[test]
fn protobuf_breaking_scope_excludes_accepted_in_wire_source_all() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = proto_breaking(dir.path());
    let doc = v2_doc(&old, &new, &[]);
    let breaking: Vec<String> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["severity"] == "breaking")
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    assert!(breaking.len() >= 2);
    let accept = accept_file(
        dir.path(),
        "accept.toml",
        &breaking
            .iter()
            .map(|id| entry(id, "accepted", None, None, None))
            .collect::<Vec<_>>(),
    );
    for scope in ["all", "wire", "source"] {
        let out = diff_out(&[
            &old,
            &new,
            "--accept",
            &accept,
            "--fail-on-breaking",
            "--breaking",
            scope,
        ]);
        assert_eq!(code(&out), 0, "scope {scope}: {}", text(&out.stderr));
    }
    // Accepting only the wire fact leaves source-scope breaking changes.
    let wire = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| {
            c["severity"] == "breaking"
                && c["impacts"].as_array().unwrap().iter().any(|i| i == "wire")
        })
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let only_wire = accept_file(
        dir.path(),
        "wire.toml",
        &[entry(wire, "wire", None, None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &only_wire,
        "--fail-on-breaking",
        "--breaking",
        "source",
    ]);
    assert_eq!(code(&out), 3);
}

#[test]
fn removal_policy_runs_before_accept() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let policy_dates = [
        "--deprecation-notice-days",
        "30",
        "--old-snapshot-date",
        "2026-01-01",
        "--evaluation-date",
        "2026-06-01",
    ];
    let mut args = vec![old.as_str(), new.as_str(), "--format", "json"];
    args.extend(policy_dates);
    let out = diff_out(&args);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let downgraded = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "operation_removed" && c["severity"] == "review")
        .expect("policy downgrades the deprecated removal");
    let id = downgraded["id"].as_str().unwrap();
    let accept = accept_file(
        dir.path(),
        "a.toml",
        &[entry(id, "accepted", None, None, None)],
    );
    args.extend(["--accept", accept.as_str()]);
    let out = diff_out(&args);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["review"], 1);
    assert_eq!(doc["summary"]["accepted"]["breaking"], 0);
    let change = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap();
    assert_eq!(change["severity"], "review");
    assert_eq!(change["accepted"], true);
}

#[test]
fn accept_file_load_error_precedes_output_creation() {
    let dir = tempfile::tempdir().unwrap();
    let (o_old, o_new) = removed_param_specs(dir.path());
    let (p_old, p_new) = proto_breaking(dir.path());
    let (g_old, g_new) = graphql_breaking(dir.path(), false);
    let missing = dir.path().join("missing.toml");
    for (name, old, new) in [
        ("openapi", o_old.as_str(), o_new.as_str()),
        ("protobuf", p_old.as_str(), p_new.as_str()),
        ("graphql", g_old.as_str(), g_new.as_str()),
    ] {
        let output = dir.path().join(format!("{name}.md"));
        let out = diff_out(&[
            old,
            new,
            "--accept",
            missing.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ]);
        assert_eq!(code(&out), 1, "{name}: {}", text(&out.stderr));
        assert!(text(&out.stderr).contains("Failed to read accept file"));
        assert!(!output.exists(), "{name} created output");
    }
}

// ── JSON identity, summary, warnings, parity ───────────────────────────────

#[test]
fn accepted_fields_and_summary_counts_v2_json() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let baseline = v2_doc(&old, &new, &[]);
    let accept = accept_all_breaking(dir.path(), &old, &new, &[]);
    let doc = v2_doc(&old, &new, &["--accept", &accept]);
    assert_eq!(doc["summary"]["breaking"], baseline["summary"]["breaking"]);
    assert_eq!(
        doc["summary"]["accepted"]["breaking"],
        baseline["summary"]["breaking"]
    );
    let total = doc["summary"]["breaking"].as_u64().unwrap()
        + doc["summary"]["non_breaking"].as_u64().unwrap()
        + doc["summary"]["review"].as_u64().unwrap();
    assert_eq!(total as usize, doc["changes"].as_array().unwrap().len());
    let baseline_ids: Vec<&str> = baseline["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    let ids: Vec<&str> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(baseline_ids, ids);
    for change in doc["changes"].as_array().unwrap() {
        if change["accepted"] == true {
            assert_eq!(change["accept_reason"], "known breaking change");
        } else {
            assert!(change.get("accepted").is_none());
            assert!(change.get("accept_reason").is_none());
        }
    }
    // Old JSON without the new fields deserializes with defaults.
    let old_doc: vimanam::contract::json::JsonDiff =
        serde_json::from_value(baseline.clone()).unwrap();
    assert!(old_doc.summary.accepted.is_zero());
    assert!(
        old_doc
            .changes
            .iter()
            .all(|c| !c.accepted && c.accept_reason.is_none())
    );
}

#[test]
fn accepted_fields_and_summary_counts_v1_json() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let baseline = v2_doc(&old, &new, &["--contract", "1"]);
    let accept = accept_all_breaking(dir.path(), &old, &new, &["--contract", "1"]);
    let doc = v2_doc(&old, &new, &["--contract", "1", "--accept", &accept]);
    assert!(doc.get("warnings").is_none());
    assert_eq!(doc["summary"]["breaking"], baseline["summary"]["breaking"]);
    assert_eq!(
        doc["summary"]["accepted"]["breaking"],
        baseline["summary"]["breaking"]
    );
    let baseline_ids: Vec<&str> = baseline["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    let ids: Vec<&str> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(baseline_ids, ids);
    for change in doc["changes"].as_array().unwrap() {
        if change["accepted"] == true {
            assert_eq!(change["accept_reason"], "known breaking change");
        } else {
            assert!(change.get("accepted").is_none());
        }
    }
    let old_doc: vimanam::diff::json::JsonDiff = serde_json::from_value(baseline.clone()).unwrap();
    assert!(old_doc.summary.accepted.is_zero());
    assert!(!old_doc.has_breaking() || old_doc.summary.breaking > 0);
    assert!(
        old_doc
            .changes
            .iter()
            .all(|c| !c.accepted && c.accept_reason.is_none())
    );
    let accepted_doc: vimanam::diff::json::JsonDiff = serde_json::from_value(doc).unwrap();
    assert!(!accepted_doc.has_breaking());
}

#[test]
fn no_accept_output_is_byte_identical() {
    let dir = tempfile::tempdir().unwrap();
    let empty = write_text(dir.path(), "empty.toml", "");
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let (p_old, p_new) = proto_breaking(dir.path());
    let (g_old, g_new) = graphql_breaking(dir.path(), false);
    let cases = vec![
        vec![old.as_str(), new.as_str()],
        vec![old.as_str(), new.as_str(), "--format", "json"],
        vec![
            old.as_str(),
            new.as_str(),
            "--format",
            "json",
            "--contract",
            "1",
        ],
        vec![p_old.as_str(), p_new.as_str()],
        vec![p_old.as_str(), p_new.as_str(), "--format", "json"],
        vec![g_old.as_str(), g_new.as_str()],
        vec![g_old.as_str(), g_new.as_str(), "--format", "json"],
    ];
    for base in cases {
        let plain = diff_out(&base);
        let mut with_empty = base.clone();
        with_empty.extend(["--accept", empty.as_str()]);
        let accepted = diff_out(&with_empty);
        assert_eq!(plain.stdout, accepted.stdout, "{base:?}");
        let out = text(&plain.stdout);
        assert!(!out.contains("Accepted changes"));
        assert!(!out.contains("\"accepted\""));
        assert!(!out.contains("(accepted)"));
    }
}

#[test]
fn omit_surfaces_preserves_accepted_fields_summary_warnings_and_gate() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let first = breaking_ids(&old, &new, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "a.toml",
        &[
            entry(&first, "accepted", None, None, None),
            entry(&valid_id("vc2_", 0x77), "stale", None, None, None),
        ],
    );
    let full = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--fail-on-breaking",
    ]);
    let omit = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--omit-surfaces",
        "--accept",
        &accept,
        "--fail-on-breaking",
    ]);
    assert_eq!(code(&full), 3);
    assert_eq!(code(&omit), 3);
    let full_doc: Value = serde_json::from_slice(&full.stdout).unwrap();
    let omit_doc: Value = serde_json::from_slice(&omit.stdout).unwrap();
    assert_eq!(full_doc["changes"], omit_doc["changes"]);
    assert_eq!(full_doc["summary"], omit_doc["summary"]);
    assert_eq!(full_doc["warnings"], omit_doc["warnings"]);
    assert_eq!(omit_doc["surfaces_omitted"], true);
    assert!(
        full_doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["accepted"] == true)
    );
    assert_eq!(omit_doc["warnings"][0]["code"], "accept_stale");
}

#[test]
fn accept_warnings_in_v2_json_warnings_array() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let ids = breaking_ids(&old, &new, &[]);
    let accept = accept_file(
        dir.path(),
        "warnings.toml",
        &[
            entry(&ids[0], "expired", Some("2020-01-01"), None, None),
            entry(&valid_id("vc2_", 0x88), "stale", None, None, None),
            entry(&ids[1], "scope", None, Some("GET /nope"), None),
        ],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--evaluation-date",
        "2026-12-16",
    ]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let warnings = doc["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 3);
    for (warning, (code, pointer)) in warnings.iter().zip([
        ("accept_expired", ids[0].as_str()),
        ("accept_stale", valid_id("vc2_", 0x88).as_str()),
        ("accept_scope_mismatch", ids[1].as_str()),
    ]) {
        assert_eq!(warning["code"], code);
        assert_eq!(warning["spec"], "accept");
        assert_eq!(warning["pointer"], pointer);
        assert!(
            warning["message"]
                .as_str()
                .unwrap()
                .contains("accept entry")
        );
    }
}

#[test]
fn accept_warning_stderr_line_matches_json_message_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let cases = [
        (
            entry(&id, "expired", Some("2020-01-01"), None, None),
            vec!["--evaluation-date", "2026-12-16"],
        ),
        (
            entry(&valid_id("vc2_", 0x99), "stale", None, None, None),
            vec![],
        ),
        (entry(&id, "scope", None, Some("GET /nope"), None), vec![]),
    ];
    for (i, (entry_text, extra)) in cases.into_iter().enumerate() {
        let accept = write_text(dir.path(), &format!("w{i}.toml"), &entry_text);
        let mut args = vec![
            old.as_str(),
            new.as_str(),
            "--format",
            "json",
            "--accept",
            accept.as_str(),
        ];
        args.extend(extra);
        let out = diff_out(&args);
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let warning = &doc["warnings"][0];
        let line = format!(
            "vimanam: warning: {}\n",
            warning["message"].as_str().unwrap()
        );
        assert_eq!(text(&out.stderr), line);
    }
}

// ── Markdown and legacy map ─────────────────────────────────────────────────

#[test]
fn markdown_openapi_default_marks_legacy_rows_and_v2_facts_and_lists_accepted_section() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let doc = v2_doc(&old, &new, &[]);
    let changes = doc["changes"].as_array().unwrap();
    let operation_breaking = changes
        .iter()
        .find(|c| c["severity"] == "breaking" && c["native_kind"] == "parameter_required_changed")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let component = changes
        .iter()
        .find(|c| c["native_kind"] == "component_schema_changed" && c["severity"] == "non_breaking")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let independent = changes
        .iter()
        .find(|c| c["native_kind"] == "surface_changed" && c["severity"] == "non_breaking")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let accept = accept_file(
        dir.path(),
        "a.toml",
        &[
            entry(operation_breaking, "op", None, None, None),
            entry(component, "component", None, None, None),
            entry(independent, "type", None, None, None),
        ],
    );
    let out = diff_out(&[&old, &new, "--accept", &accept]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let md = text(&out.stdout);
    assert!(
        md.contains("| Parameter newly required (accepted) |"),
        "{md}"
    );
    assert!(md.contains("; 2 accepted"), "{md}");
    assert!(
        md.contains("; accepted: 1 breaking, 2 non-breaking, 0 to review"),
        "{md}"
    );
    assert!(md.contains("field added (accepted)"), "{md}");
    let accepted_pos = md
        .find("## Accepted changes (3)")
        .expect("accepted section");
    assert!(md.contains("| Change ID | Severity | Location | Reason |"));
    let section = &md[accepted_pos..];
    assert!(
        section.contains("| Breaking | `GET /widgets/{id}` | op |"),
        "{section}"
    );
    assert!(
        section.contains("| Non-breaking | `/types/Widget/properties/pricing` | component |"),
        "{section}"
    );
    let again = diff_out(&[&old, &new, "--accept", &accept]);
    assert_eq!(out.stdout, again.stdout);
}

#[test]
fn markdown_openapi_legacy_gate_excludes_accepted_via_legacy_fact_map() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "a.toml",
        &[entry(&id, "known", None, None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let md = text(&out.stdout);
    assert!(md.contains("| Parameter removed (accepted) |"), "{md}");
    assert!(md.contains("; 1 accepted"), "{md}");
    assert!(
        md.contains("; accepted: 1 breaking, 0 non-breaking, 0 to review"),
        "{md}"
    );
    assert!(!text(&out.stderr).contains("stale"));
}

#[test]
fn moved_operation_removal_accepted_v2_id_clears_default_markdown_legacy_gate() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = moved_specs(dir.path());
    let doc = v2_doc(&old, &new, &[]);
    let changes = doc["changes"].as_array().unwrap();
    let moved_id = changes
        .iter()
        .find(|c| c["kind"] == "operation_moved")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let removal_id = changes
        .iter()
        .find(|c| c["kind"] == "argument_removed")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let removal_only = accept_file(
        dir.path(),
        "removal.toml",
        &[entry(&removal_id, "post-restore", None, None, None)],
    );
    let out = diff_out(&[&old, &new, "--accept", &removal_only, "--strict-accept"]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(!text(&out.stderr).contains("stale"));
    assert!(text(&out.stdout).contains("| Parameter removed (accepted) |"));
    let both = accept_file(
        dir.path(),
        "both.toml",
        &[
            entry(&moved_id, "moved", None, None, None),
            entry(&removal_id, "post-restore", None, None, None),
        ],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &both,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let md = text(&out.stdout);
    assert!(md.contains("| Endpoint moved (accepted) |"), "{md}");
    assert!(md.contains("| Parameter removed (accepted) |"), "{md}");
}

#[test]
fn fail_closed_shared_component_accepted_via_vc2_clears_legacy_gate() {
    let dir = tempfile::tempdir().unwrap();
    let old = fixture("formal/refdiff/cases/r8-bad-def-oneside-resp.old.json");
    let new = fixture("formal/refdiff/cases/r8-bad-def-oneside-resp.new.json");
    let ids = breaking_ids(&old, &new, &[]);
    assert_eq!(ids.len(), 2);
    let accept = accept_file(
        dir.path(),
        "failclosed.toml",
        &ids.iter()
            .map(|id| entry(id, "known fail-closed", None, None, None))
            .collect::<Vec<_>>(),
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let md = text(&out.stdout);
    assert_eq!(
        md.matches("Component schema changed (accepted)").count(),
        2,
        "{md}"
    );
    assert!(!text(&out.stderr).contains("stale"));
}

#[test]
fn fail_closed_deprecation_pointer_accepted_via_v2_id_clears_legacy_gate() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = deprecation_pointer_specs(dir.path());
    let doc = v2_doc(&old, &new, &[]);
    let change = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "deprecated_changed")
        .unwrap();
    let id = change["id"].as_str().unwrap();
    let accept = accept_file(
        dir.path(),
        "dep.toml",
        &[entry(id, "deprecation", None, None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let md = text(&out.stdout);
    assert!(md.contains("Component schema changed (accepted)"), "{md}");
    let json = diff_out(&[
        &old,
        &new,
        "--format",
        "json",
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&json), 0, "{}", text(&json.stderr));
    let doc: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(doc["summary"]["accepted"]["review"], 1);
}

#[test]
fn retarget_ref_accepted_clears_legacy_gate() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = retarget_specs(dir.path());
    let doc = v2_doc(&old, &new, &[]);
    let change = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["native_kind"] == "component_schema_changed")
        .unwrap();
    let id = change["id"].as_str().unwrap();
    let accept = accept_file(
        dir.path(),
        "retarget.toml",
        &[entry(id, "retarget", None, None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("Component schema changed (accepted)"));
    assert!(!text(&out.stderr).contains("stale"));
}

#[test]
fn pointer_target_defs_accepted_all_per_use_ids_clears_legacy_gate_and_partial_leaves_breaking() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = pointer_target_specs(dir.path());
    let doc = v2_doc(&old, &new, &[]);
    let ids: Vec<String> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["severity"] == "breaking")
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 2);
    let partial = accept_file(
        dir.path(),
        "partial.toml",
        &[entry(&ids[0], "one", None, None, None)],
    );
    let out = diff_out(&[&old, &new, "--accept", &partial, "--fail-on-breaking"]);
    assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    assert!(!text(&out.stderr).contains("stale"));
    let all = accept_file(
        dir.path(),
        "all.toml",
        &ids.iter()
            .map(|id| entry(id, "all", None, None, None))
            .collect::<Vec<_>>(),
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &all,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("Component schema changed (accepted)"));
}

#[test]
fn shared_component_both_directions_accepting_one_id_leaves_other_legacy_row_breaking() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = shared_component_specs(dir.path(), true);
    let doc = v2_doc(&old, &new, &[]);
    let component_ids: Vec<String> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["native_kind"] == "component_schema_changed")
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(component_ids.len(), 2);
    let one = accept_file(
        dir.path(),
        "one.toml",
        &[entry(&component_ids[0], "request", None, None, None)],
    );
    let out = diff_out(&[&old, &new, "--accept", &one, "--fail-on-breaking"]);
    assert_eq!(code(&out), 3, "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("Component schema changed (accepted)"));
    let both = accept_file(
        dir.path(),
        "both.toml",
        &component_ids
            .iter()
            .map(|id| entry(id, "both", None, None, None))
            .collect::<Vec<_>>(),
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &both,
        "--fail-on-breaking",
        "--strict-accept",
    ]);
    // The independent named-type fact still gates v2 JSON, but default
    // Markdown's legacy gate is cleared by both component facts.
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
}

#[test]
fn same_edit_as_linked_ids_gate_divergence_and_accepting_both_clears_both() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = shared_component_specs(dir.path(), false);
    let doc = v2_doc(&old, &new, &[]);
    let changes = doc["changes"].as_array().unwrap();
    let component = changes
        .iter()
        .find(|c| c["native_kind"] == "component_schema_changed")
        .unwrap();
    let component_id = component["id"].as_str().unwrap().to_string();
    let type_fact = changes
        .iter()
        .find(|c| c["native_kind"] == "surface_changed")
        .unwrap();
    let type_id = type_fact["id"].as_str().unwrap().to_string();
    assert_eq!(type_fact["same_edit_as"], json!([component_id]));

    let only_c = accept_file(
        dir.path(),
        "c.toml",
        &[entry(&component_id, "component", None, None, None)],
    );
    let only_t = accept_file(
        dir.path(),
        "t.toml",
        &[entry(&type_id, "type", None, None, None)],
    );
    let both = accept_file(
        dir.path(),
        "both.toml",
        &[
            entry(&component_id, "component", None, None, None),
            entry(&type_id, "type", None, None, None),
        ],
    );
    let md = |accept: &str| diff_out(&[&old, &new, "--accept", accept, "--fail-on-breaking"]);
    let json = |accept: &str| {
        diff_out(&[
            &old,
            &new,
            "--format",
            "json",
            "--accept",
            accept,
            "--fail-on-breaking",
        ])
    };
    let policy = |accept: &str| {
        diff_out(&[
            &old,
            &new,
            "--accept",
            accept,
            "--fail-on-breaking",
            "--deprecation-notice-days",
            "30",
            "--old-snapshot-date",
            "2026-01-01",
            "--evaluation-date",
            "2026-06-01",
        ])
    };
    // Accepting only C clears default Markdown; v2 JSON and policy Markdown
    // still see the unaccepted type fact.
    assert_eq!(code(&md(&only_c)), 0, "{}", text(&md(&only_c).stderr));
    assert_eq!(code(&json(&only_c)), 3);
    assert_eq!(code(&policy(&only_c)), 3);
    // Accepting only T does not clear either gate: v2 JSON still sees C.
    assert_eq!(code(&md(&only_t)), 3);
    assert_eq!(code(&json(&only_t)), 3);
    // Accepting both clears both.
    assert_eq!(code(&md(&both)), 0, "{}", text(&md(&both).stderr));
    assert_eq!(code(&json(&both)), 0, "{}", text(&json(&both).stderr));
    assert_eq!(code(&policy(&both)), 0, "{}", text(&policy(&both).stderr));
}

#[test]
fn accepted_table_escapes_reasons_against_markup_and_table_cells() {
    let dir = tempfile::tempdir().unwrap();
    let reason = "bad | newline\nbacktick ` [link](x) <b>";
    let escaped_markers = ["&#124;", "<br/>", "&#96;", "&#91;link&#93;", "&lt;b&gt;"];
    let check = |md: &str, name: &str| {
        let pos = md
            .find("## Accepted changes (1)")
            .unwrap_or_else(|| panic!("{name}: missing accepted section\n{md}"));
        let section = &md[pos..];
        assert!(
            !section.contains("bad |"),
            "{name}: raw pipe leaked\n{section}"
        );
        assert!(
            !section.contains("[link](x)"),
            "{name}: raw link leaked\n{section}"
        );
        assert!(
            !section.contains("<b>"),
            "{name}: raw html leaked\n{section}"
        );
        for marker in escaped_markers {
            assert!(
                section.contains(marker),
                "{name}: missing {marker}\n{section}"
            );
        }
        let row = section
            .lines()
            .find(|line| line.contains("bad "))
            .unwrap_or_else(|| panic!("{name}: reason row missing\n{section}"));
        assert_eq!(row.matches('|').count(), 5, "{name}: extra cell: {row}");
    };

    // OpenAPI default Markdown.
    let (o_old, o_new) = removed_param_specs(dir.path());
    let o_id = breaking_ids(&o_old, &o_new, &[])[0].clone();
    let o_accept = accept_file(
        dir.path(),
        "o.toml",
        &[entry(&o_id, reason, None, None, None)],
    );
    let out = diff_out(&[&o_old, &o_new, "--accept", &o_accept]);
    check(&text(&out.stdout), "openapi default");

    // OpenAPI removal-policy Markdown.
    let out = diff_out(&[
        &o_old,
        &o_new,
        "--accept",
        &o_accept,
        "--deprecation-notice-days",
        "30",
    ]);
    check(&text(&out.stdout), "openapi policy");

    // Protobuf Markdown.
    let (p_old, p_new) = proto_breaking(dir.path());
    let p_id = breaking_ids(&p_old, &p_new, &[])[0].clone();
    let p_accept = accept_file(
        dir.path(),
        "p.toml",
        &[entry(&p_id, reason, None, None, None)],
    );
    let out = diff_out(&[&p_old, &p_new, "--accept", &p_accept]);
    check(&text(&out.stdout), "protobuf");

    // GraphQL Markdown.
    let (g_old, g_new) = graphql_breaking(dir.path(), false);
    let g_id = breaking_ids(&g_old, &g_new, &[])[0].clone();
    let g_accept = accept_file(
        dir.path(),
        "g.toml",
        &[entry(&g_id, reason, None, None, None)],
    );
    let out = diff_out(&[&g_old, &g_new, "--accept", &g_accept]);
    check(&text(&out.stdout), "graphql");
}

#[test]
fn markdown_removal_policy_marks_accepted_and_section() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let id = breaking_ids(&old, &new, &[])[0].clone();
    let accept = accept_file(
        dir.path(),
        "a.toml",
        &[entry(&id, "policy", None, None, None)],
    );
    let out = diff_out(&[
        &old,
        &new,
        "--accept",
        &accept,
        "--deprecation-notice-days",
        "30",
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    let md = text(&out.stdout);
    assert!(md.contains("parameter removed (accepted)"), "{md}");
    assert!(
        md.contains("; accepted: 1 breaking, 0 non-breaking, 0 to review"),
        "{md}"
    );
    let accepted_pos = md
        .find("## Accepted changes (1)")
        .expect("accepted section");
    let affected_pos = md.find("## Affected operations").unwrap_or(md.len());
    assert!(accepted_pos < affected_pos, "{md}");
}

#[test]
fn markdown_protobuf_marks_accepted_and_section() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = proto_breaking(dir.path());
    let doc = v2_doc(&old, &new, &[]);
    let breaking: Vec<_> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["severity"] == "breaking")
        .collect();
    let accept = accept_file(
        dir.path(),
        "a.toml",
        &breaking
            .iter()
            .map(|c| entry(c["id"].as_str().unwrap(), "pb", None, None, None))
            .collect::<Vec<_>>(),
    );
    let out = diff_out(&[&old, &new, "--accept", &accept]);
    let md = text(&out.stdout);
    assert!(md.contains("(accepted)\n"), "{md}");
    assert!(md.contains("## Accepted changes ("), "{md}");
    assert!(
        md.contains("| Change ID | Severity | Location | Reason |"),
        "{md}"
    );
    assert!(md.contains("p&#46;M&#46;b #2"), "{md}");
    // Changes order in the accepted table.
    let section = &md[md.find("## Accepted changes").unwrap()..];
    let ids: Vec<_> = section
        .lines()
        .filter(|l| l.starts_with("| `vc2"))
        .collect();
    let expected: Vec<_> = breaking.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), expected.len());
    for (line, id) in ids.iter().zip(expected) {
        assert!(line.contains(&id.replace('_', "&#95;")), "{line}");
    }
}

#[test]
fn markdown_graphql_marks_accepted_and_section() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = graphql_breaking(dir.path(), true);
    let doc = v2_doc(&old, &new, &[]);
    let breaking: Vec<_> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["severity"] == "breaking")
        .collect();
    let accept = accept_file(
        dir.path(),
        "a.toml",
        &breaking
            .iter()
            .map(|c| entry(c["id"].as_str().unwrap(), "gql", None, None, None))
            .collect::<Vec<_>>(),
    );
    let out = diff_out(&[&old, &new, "--accept", &accept]);
    let md = text(&out.stdout);
    assert!(md.contains("(accepted)\n"), "{md}");
    let section_pos = md
        .find("## Accepted changes (2)")
        .expect("accepted section");
    let report_pos = md.find("## Report").unwrap_or(md.len());
    assert!(section_pos < report_pos);
    let section = &md[section_pos..];
    let rows: Vec<_> = section
        .lines()
        .filter(|l| l.starts_with("| `vc2"))
        .collect();
    let expected: Vec<_> = breaking.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(rows.len(), expected.len());
    for (row, id) in rows.iter().zip(expected) {
        assert!(row.contains(&id.replace('_', "&#95;")), "{row}");
    }
}

#[test]
fn markdown_accept_warning_block_all_formats() {
    let dir = tempfile::tempdir().unwrap();
    let stale = entry(&valid_id("vc2_", 0xaa), "stale", None, None, None);
    let accept = accept_file(dir.path(), "stale.toml", &[stale]);
    let (o_old, o_new) = removed_param_specs(dir.path());
    let (p_old, p_new) = proto_breaking(dir.path());
    let (g_old, g_new) = graphql_breaking(dir.path(), false);
    for (name, old, new, extra) in [
        ("openapi", o_old.as_str(), o_new.as_str(), vec![]),
        (
            "policy",
            o_old.as_str(),
            o_new.as_str(),
            vec!["--deprecation-notice-days", "30"],
        ),
        ("protobuf", p_old.as_str(), p_new.as_str(), vec![]),
        ("graphql", g_old.as_str(), g_new.as_str(), vec![]),
    ] {
        let mut args = vec![old, new, "--accept", accept.as_str()];
        args.extend(extra);
        let out = diff_out(&args);
        let md = text(&out.stdout);
        let marker = "> **Warning:** accept entry";
        assert!(md.contains(marker), "{name}: {md}");
        let warning_pos = md.find(marker).unwrap();
        let title_pos = md.find('\n').unwrap();
        assert!(warning_pos > title_pos, "{name}");
    }
}

#[test]
fn markdown_accepted_section_omitted_without_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let empty = write_text(dir.path(), "empty.toml", "");
    let old = fixture(DIFF_OLD);
    let new = fixture(DIFF_NEW);
    let plain = diff_out(&[&old, &new]);
    let with_empty = diff_out(&[&old, &new, "--accept", &empty]);
    assert_eq!(plain.stdout, with_empty.stdout);
    let md = text(&plain.stdout);
    assert!(!md.contains("## Accepted changes"));
    assert!(!md.contains("(accepted)"));
}

#[test]
fn accepted_context_fields_excluded_from_ids() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = removed_param_specs(dir.path());
    let v2_before = v2_doc(&old, &new, &[]);
    let v1_before = v2_doc(&old, &new, &["--contract", "1"]);
    let v2_id = breaking_ids(&old, &new, &[])[0].clone();
    let v1_id = breaking_ids(&old, &new, &["--contract", "1"])[0].clone();
    let accept = accept_file(
        dir.path(),
        "ids.toml",
        &[
            entry(&v2_id, "v2", None, None, None),
            entry(&v1_id, "v1", None, None, None),
        ],
    );
    let v2_after = v2_doc(&old, &new, &["--accept", &accept]);
    let v1_after = v2_doc(&old, &new, &["--contract", "1", "--accept", &accept]);
    for (before, after) in [(&v2_before, &v2_after), (&v1_before, &v1_after)] {
        let ids = |doc: &Value| -> Vec<String> {
            doc["changes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["id"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(ids(before), ids(after));
        assert!(
            after["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["accepted"] == true)
        );
    }
    // Old JSON without the new fields deserializes with defaults.
    let old_v2: vimanam::contract::json::JsonDiff =
        serde_json::from_value(v2_before.clone()).unwrap();
    assert!(old_v2.summary.accepted.is_zero());
    assert!(
        old_v2
            .changes
            .iter()
            .all(|c| !c.accepted && c.accept_reason.is_none())
    );
    let old_v1: vimanam::diff::json::JsonDiff = serde_json::from_value(v1_before).unwrap();
    assert!(old_v1.summary.accepted.is_zero());
    assert!(
        old_v1
            .changes
            .iter()
            .all(|c| !c.accepted && c.accept_reason.is_none())
    );
}

// ── library API additions ───────────────────────────────────────────────────

#[test]
fn library_summary_has_breaking_uses_accepted_counts() {
    let mut summary = vimanam::contract::json::Summary {
        operations_added: 0,
        operations_removed: 0,
        operations_changed: 0,
        breaking: 2,
        non_breaking: 0,
        review: 0,
        accepted: Default::default(),
    };
    assert!(summary.has_breaking());
    summary.accepted.breaking = 2;
    assert!(!summary.has_breaking());
    let v1 = vimanam::diff::json::JsonSummary {
        endpoints_added: 0,
        endpoints_removed: 0,
        endpoints_changed: 0,
        breaking: 1,
        non_breaking: 0,
        review: 0,
        accepted: vimanam::diff::json::AcceptedSummary {
            breaking: 1,
            ..Default::default()
        },
    };
    assert_eq!(v1.accepted.breaking, 1);
}
