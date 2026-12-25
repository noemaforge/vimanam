//! CLI coverage for `vimanam history` (#246): synthetic scratch repositories.
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{Value, json};

use super::common::{DIFF_NEW, DIFF_OLD, vimanam};
use tempfile::TempDir;

struct Repo(TempDir);

impl Repo {
    fn new() -> Option<Self> {
        match Command::new("git").arg("--version").output() {
            Ok(output) if output.status.success() => {}
            _ => {
                eprintln!("Skipping Git history test: git is unavailable on PATH");
                return None;
            }
        }
        let repo = Self(tempfile::tempdir().unwrap());
        repo.git(&["init", "-q"]);
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.invalid"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            repo.git(&["config", key, value]);
        }
        Some(repo)
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(self.root())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let path = self.root().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn write_text(&self, path: &str, text: &str) {
        self.write(path, text.as_bytes());
    }

    fn commit_at(&self, message: &str, date: &str) -> String {
        let output = Command::new("git")
            .current_dir(self.root())
            .args(["add", "--all"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let output = Command::new("git")
            .current_dir(self.root())
            .args(["commit", "-qm", message])
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "commit {message}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.git(&["rev-parse", "HEAD"])
    }

    fn tag(&self, name: &str) {
        self.git(&["tag", name]);
    }

    fn history(&self, args: &[&str]) -> Output {
        vimanam()
            .current_dir(self.root())
            .arg("history")
            .args(args)
            .output()
            .unwrap()
    }

    fn diff(&self, args: &[&str]) -> Output {
        vimanam()
            .current_dir(self.root())
            .arg("diff")
            .args(args)
            .output()
            .unwrap()
    }
}

fn json_output(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn empty_accept(repo: &Repo) -> String {
    let path = repo.root().join("empty-accept.toml");
    std::fs::write(&path, "").unwrap();
    path.display().to_string()
}

fn api_spec(paths: &str) -> String {
    format!(
        r#"{{"openapi":"3.0.3","info":{{"title":"Test API","version":"1"}},"paths":{{{paths}}}}}"#
    )
}

fn op(description: &str) -> String {
    format!(
        r#""/x":{{"get":{{"summary":"{description}","responses":{{"200":{{"description":"ok"}}}}}}}}"#
    )
}

fn assert_changes_match_diff(
    repo: &Repo,
    step: &Value,
    from_ref: &str,
    to_ref: &str,
    spec: &str,
    extra: &[&str],
) {
    let accept = empty_accept(repo);
    let mut args = vec![
        "--from-ref",
        from_ref,
        "--to-ref",
        to_ref,
        "--spec",
        spec,
        "--format",
        "json",
        "--accept",
        &accept,
    ];
    args.extend_from_slice(extra);
    let diff = repo.diff(&args);
    assert!(
        diff.status.success(),
        "diff stderr: {}",
        String::from_utf8_lossy(&diff.stderr)
    );
    let diff_doc: Value = serde_json::from_slice(&diff.stdout).unwrap();
    assert_eq!(
        serde_json::to_string(&step["changes"]).unwrap(),
        serde_json::to_string(&diff_doc["changes"]).unwrap(),
        "changes must match diff byte-for-byte"
    );
}

#[test]
fn openapi_tags_timeline_matches_diff_and_reports_series() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api/spec.json", &api_spec(&op("one")));
    let a = repo.commit_at("A", "2024-01-01T10:00:00+00:00");
    repo.tag("v1");
    repo.write_text(
        "api/spec.json",
        &api_spec(&format!(
            "{},{}",
            op("one"),
            r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#
        )),
    );
    let b = repo.commit_at("B", "2024-02-01T10:00:00+00:00");
    repo.tag("v2");
    repo.write_text(
        "api/spec.json",
        &api_spec(r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#),
    );
    let c = repo.commit_at("C", "2024-03-01T10:00:00+00:00");
    repo.tag("v3");

    let out = repo.history(&[
        "--from-ref",
        "v1",
        "--to-ref",
        "v3",
        "--spec",
        "api/spec.json",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    assert_eq!(doc["schema_version"], 1);
    assert_eq!(doc["spec"], "api/spec.json");
    assert_eq!(doc["format"], "openapi");
    assert_eq!(doc["selection"], "tags");
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0]["ref"], "v1");
    assert_eq!(steps[0]["commit"], a);
    assert_eq!(steps[0]["commit_date"], "2024-01-01T10:00:00Z");
    assert_eq!(steps[1]["ref"], "v2");
    assert_eq!(steps[1]["commit"], b);
    assert_eq!(steps[1]["base_ref"], "v1");
    assert_eq!(steps[1]["base_commit"], a);
    assert_eq!(steps[2]["ref"], "v3");
    assert_eq!(steps[2]["commit"], c);
    assert_eq!(steps[1]["path"], "api/spec.json");
    assert_eq!(steps[1]["endpoints"], 2);
    assert!(steps[1]["estimated_tokens"].as_u64().unwrap() > 0);
    assert_eq!(steps[1]["spec_sha256"].as_str().unwrap().len(), 64);
    assert!(steps[0].get("base_ref").is_none());
    assert!(steps[0].get("error").is_none());

    assert_changes_match_diff(&repo, &steps[1], "v1", "v2", "api/spec.json", &[]);
    assert_changes_match_diff(&repo, &steps[2], "v2", "v3", "api/spec.json", &[]);
    assert_eq!(steps[2]["summary"]["breaking"], 1);
    assert_eq!(steps[2]["summary"]["operations_removed"], 1);
    assert_eq!(doc["summary"]["breaking"], 1);
    assert_eq!(doc["first_seen"].as_object().unwrap().len(), 2);
    for change in steps[2]["changes"].as_array().unwrap() {
        let id = change["id"].as_str().unwrap();
        assert_eq!(doc["first_seen"][id]["ref"], "v3");
        assert_eq!(doc["first_seen"][id]["commit_date"], "2024-03-01T10:00:00Z");
    }

    // Determinism: identical bytes on a second run.
    let again = repo.history(&[
        "--from-ref",
        "v1",
        "--to-ref",
        "v3",
        "--spec",
        "api/spec.json",
        "--format",
        "json",
    ]);
    assert_eq!(out.stdout, again.stdout);

    // OpenAPI may omit --spec when the to-ref has one unique candidate.
    let auto = repo.history(&["--from-ref", "v1", "--to-ref", "v3", "--format", "json"]);
    assert_eq!(out.stdout, auto.stdout);
}

#[test]
fn commits_mode_follows_renames_and_skips_unrelated_commits() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("old.json", &api_spec(&op("one")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text("README.md", "unrelated\n");
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.git(&["mv", "old.json", "new.json"]);
    let c = repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");
    repo.write_text(
        "new.json",
        &api_spec(&format!(
            "{},{}",
            op("one"),
            r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#
        )),
    );
    let d = repo.commit_at("D", "2024-04-01T00:00:00+00:00");
    repo.tag("D");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "D",
        "--spec",
        "new.json",
        "--refs",
        "commits",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    let refs: Vec<_> = steps.iter().map(|s| s["ref"].as_str().unwrap()).collect();
    assert_eq!(refs, vec!["A", c.as_str(), "D"]);
    assert_eq!(steps[1]["path"], "new.json");
    assert_eq!(steps[2]["path"], "new.json");
    assert!(steps.iter().all(|s| s.get("error").is_none()));
    assert_changes_match_diff(&repo, &steps[2], &c, &d, "new.json", &[]);
}

#[test]
fn explicit_refs_dedup_endpoints_and_validate_order_and_range() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api.json", &api_spec(&op("one")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("v1");
    repo.write_text(
        "api.json",
        &api_spec(&format!(
            "{},{}",
            op("one"),
            r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#
        )),
    );
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("tags");
    repo.write_text(
        "api.json",
        &api_spec(r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#),
    );
    repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("v3");
    repo.write_text("api.json", &api_spec(&op("later")));
    repo.commit_at("D", "2024-04-01T00:00:00+00:00");

    let out = repo.history(&[
        "--from-ref",
        "v1",
        "--to-ref",
        "v3",
        "--spec",
        "api.json",
        "--refs",
        "v1,refs/tags/tags,v3",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    let refs: Vec<_> = steps.iter().map(|s| s["ref"].as_str().unwrap()).collect();
    assert_eq!(refs, vec!["v1", "refs/tags/tags", "v3"]);
    assert_eq!(steps[0]["ref"], "v1");

    let out_of_order = repo.history(&[
        "--from-ref",
        "v1",
        "--to-ref",
        "v3",
        "--spec",
        "api.json",
        "--refs",
        "v3,v1",
        "--format",
        "json",
    ]);
    assert_eq_failure(&out_of_order, 1, "ordered oldest to newest");

    let outside = repo.history(&[
        "--from-ref",
        "v1",
        "--to-ref",
        "v3",
        "--spec",
        "api.json",
        "--refs",
        "HEAD",
        "--format",
        "json",
    ]);
    assert_eq_failure(&outside, 1, "outside --from-ref..--to-ref");

    let same = repo.history(&[
        "--from-ref",
        "v1",
        "--to-ref",
        "v1",
        "--spec",
        "api.json",
        "--format",
        "json",
    ]);
    let doc = json_output(&same);
    assert_eq!(doc["steps"].as_array().unwrap().len(), 1);
    assert_eq!(doc["steps"][0]["ref"], "v1");
    assert!(doc["steps"][0].get("base_ref").is_none());
}

fn assert_eq_failure(output: &Output, code: i32, needle: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    assert!(stderr.contains(needle), "{stderr}");
    assert!(output.stdout.is_empty());
}

#[test]
fn protobuf_commits_mode_tracks_import_only_changes_through_fallback_roots() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text(
        "api/api.proto",
        "syntax = \"proto3\";\npackage test;\nimport \"common.proto\";\nservice Api { rpc Get(Common) returns (Common); }\n",
    );
    repo.write_text(
        "api/common.proto",
        "syntax = \"proto3\";\npackage test;\nmessage Common { string id = 1; }\n",
    );
    repo.write_text(
        "proto/other.proto",
        "syntax = \"proto3\";\npackage test;\nmessage Other { string id = 1; }\n",
    );
    let a = repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    // Import-only change resolved through the entry file's parent, not -I proto.
    repo.write_text(
        "api/common.proto",
        "syntax = \"proto3\";\npackage test;\nmessage Common { string id = 1; string name = 2; }\n",
    );
    let b = repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.write_text(
        "api/api.proto",
        "syntax = \"proto3\";\npackage test;\nimport \"common.proto\";\nservice Api { rpc Get(Common) returns (Common); rpc List(Common) returns (Common); }\n",
    );
    repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "C",
        "--spec",
        "api/api.proto",
        "-I",
        "proto",
        "--refs",
        "commits",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    assert_eq!(doc["format"], "protobuf");
    let steps = doc["steps"].as_array().unwrap();
    let refs: Vec<_> = steps.iter().map(|s| s["ref"].as_str().unwrap()).collect();
    assert_eq!(refs, vec!["A", b.as_str(), "C"]);
    assert_eq!(steps[0]["commit"], a);
    assert_changes_match_diff(&repo, &steps[1], "A", &b, "api/api.proto", &["-I", "proto"]);
    assert_changes_match_diff(&repo, &steps[2], &b, "C", "api/api.proto", &["-I", "proto"]);

    let absolute = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "C",
        "--spec",
        "api/api.proto",
        "-I",
        repo.root().to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq_failure(&absolute, 1, "relative");
}

#[test]
fn protobuf_commits_mode_follows_entry_rename_through_non_proto_name() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text(
        "api.proto",
        "syntax = \"proto3\";\npackage p;\nmessage M { string a = 1; }\n",
    );
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.git(&["mv", "api.proto", "api.txt"]);
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.write_text(
        "api.txt",
        "syntax = \"proto3\";\npackage p;\nmessage M { string a = 1; string b = 2; }\n",
    );
    let c = repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");
    repo.git(&["mv", "api.txt", "api.proto"]);
    repo.commit_at("D", "2024-04-01T00:00:00+00:00");
    repo.tag("D");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "D",
        "--spec",
        "api.proto",
        "--refs",
        "commits",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    let refs: Vec<_> = steps.iter().map(|s| s["ref"].as_str().unwrap()).collect();
    assert_eq!(
        refs,
        vec!["A", steps[1]["commit"].as_str().unwrap(), c.as_str(), "D"]
    );
    assert_eq!(steps[2]["commit"], c);
    assert_eq!(steps[2]["error"]["code"], "parse_error");
    assert_eq!(steps[3]["base_ref"], "A");
}

#[test]
fn merge_history_commits_mode_keeps_deletion_lifetime_and_reports_ambiguity() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api.json", &api_spec(&op("one")));
    let a = repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    let main = repo.git(&["symbolic-ref", "--short", "HEAD"]);
    repo.git(&["checkout", "-qb", "side"]);
    repo.write_text("README.md", "side\n");
    repo.commit_at("SIDE", "2024-01-15T00:00:00+00:00");
    repo.git(&["checkout", "-q", &main]);
    repo.git(&["rm", "-q", "api.json"]);
    let b = repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.write_text("api.json", &api_spec(&op("one")));
    let c = repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");
    repo.write_text(
        "api.json",
        &api_spec(&format!(
            "{},{}",
            op("one"),
            r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#
        )),
    );
    repo.commit_at("E", "2024-04-01T00:00:00+00:00");
    repo.tag("E");
    repo.git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "merge",
        "--no-ff",
        "-qm",
        "merge side",
        "side",
    ]);
    repo.tag("MERGE");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "MERGE",
        "--spec",
        "api.json",
        "--refs",
        "commits",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    assert!(
        steps
            .iter()
            .any(|s| s["commit"] == b && s["error"]["code"] == "spec_missing"),
        "merge fallback must select deletion commit B: {steps:#?}"
    );
    assert!(steps.iter().any(|s| s["commit"] == c));
    assert!(steps.iter().any(|s| s["commit"] == a));

    // Ambiguous merge history (renamed away, then same name re-created on a
    // branch and merged) reports a lineage error instead of guessing.
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api.json", &api_spec(&op("original")));
    repo.commit_at("BASE", "2024-01-01T00:00:00+00:00");
    repo.tag("BASE");
    let main = repo.git(&["symbolic-ref", "--short", "HEAD"]);
    repo.git(&["checkout", "-qb", "side"]);
    repo.git(&["rm", "-q", "api.json"]);
    repo.commit_at("DELETE", "2024-02-01T00:00:00+00:00");
    repo.write_text("api.json", &api_spec(&op("replacement")));
    repo.commit_at("REINTRO", "2024-03-01T00:00:00+00:00");
    repo.git(&["checkout", "-q", &main]);
    repo.write_text("README.md", "main\n");
    repo.commit_at("MAIN", "2024-03-15T00:00:00+00:00");
    repo.git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "merge",
        "--no-ff",
        "-qm",
        "merge",
        "side",
    ]);
    repo.tag("MERGE");

    let out = repo.history(&[
        "--from-ref",
        "BASE",
        "--to-ref",
        "MERGE",
        "--spec",
        "api.json",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps[0]["error"]["code"], "spec_lineage");
}

#[test]
fn graphql_sdl_history_matches_diff_and_rejects_protobuf_breaking_flag() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("schema.graphql", "type Query { a: String }\n");
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text("schema.graphql", "type Query { a: String b: Int }\n");
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "schema.graphql",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    assert_eq!(doc["format"], "graphql");
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps[1]["summary"]["operations_added"], 1);
    assert_changes_match_diff(&repo, &steps[1], "A", "B", "schema.graphql", &[]);

    let rejected = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "schema.graphql",
        "--breaking",
        "wire",
        "--format",
        "json",
    ]);
    assert_eq_failure(
        &rejected,
        1,
        "--breaking wire|source applies to protobuf only",
    );
}

#[test]
fn deletion_restoration_parse_failure_and_lifetime_break_continue() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api.json", &api_spec(&op("one")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.git(&["rm", "-q", "api.json"]);
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.write_text("api.json", &api_spec(&op("one")));
    repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");
    repo.write_text("api.json", "not json");
    repo.commit_at("D", "2024-04-01T00:00:00+00:00");
    repo.tag("D");
    repo.write_text(
        "api.json",
        &api_spec(&format!(
            "{},{}",
            op("one"),
            r#""/z":{"get":{"responses":{"200":{"description":"ok"}}}}"#
        )),
    );
    repo.commit_at("E", "2024-05-01T00:00:00+00:00");
    repo.tag("E");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "E",
        "--spec",
        "api.json",
        "--format",
        "json",
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 5);
    assert_eq!(steps[1]["ref"], "B");
    assert_eq!(steps[1]["error"]["code"], "spec_missing");
    assert!(steps[1].get("path").is_none());
    assert!(steps[1].get("spec_sha256").is_none());
    assert!(steps[1].get("endpoints").is_none());
    assert_eq!(steps[1]["changes"], json!([]));
    assert_eq!(steps[1]["summary"]["breaking"], 0);

    assert_eq!(steps[2]["ref"], "C");
    assert!(
        steps[2].get("base_ref").is_none(),
        "restored point starts a new lifetime baseline"
    );
    assert_eq!(steps[2]["changes"], json!([]));

    assert_eq!(steps[3]["ref"], "D");
    assert_eq!(steps[3]["error"]["code"], "parse_error");
    assert_eq!(steps[3]["path"], "api.json");
    assert_eq!(steps[3]["spec_sha256"].as_str().unwrap().len(), 64);
    assert!(steps[3].get("endpoints").is_none());
    assert!(steps[3].get("estimated_tokens").is_none());
    assert!(steps[3].get("base_ref").is_none());

    assert_eq!(steps[4]["ref"], "E");
    assert_eq!(steps[4]["base_ref"], "C");
    assert_eq!(steps[4]["summary"]["operations_added"], 1);
    assert!(stderr.contains("spec_missing") && stderr.contains("parse_error"));

    let commits = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "E",
        "--spec",
        "api.json",
        "--refs",
        "commits",
        "--format",
        "json",
    ]);
    let doc = json_output(&commits);
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 5);
    assert_eq!(steps[1]["error"]["code"], "spec_missing");
    assert!(steps[2].get("base_ref").is_none());
    assert_eq!(steps[3]["error"]["code"], "parse_error");
    assert_eq!(steps[4]["base_ref"], steps[2]["commit"]);
}

#[test]
fn annotated_and_duplicate_tags_are_ordered_and_max_refs_after_dedup() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api.json", &api_spec(&op("one")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text(
        "api.json",
        &api_spec(&format!(
            "{},{}",
            op("one"),
            r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#
        )),
    );
    let b = repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.git(&["tag", "-a", "b1", "-m", "annotated", &b]);
    repo.tag("b2");
    repo.write_text(
        "api.json",
        &api_spec(r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#),
    );
    repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "C",
        "--spec",
        "api.json",
        "--max-refs",
        "3",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let refs: Vec<_> = doc["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, vec!["A", "b1", "C"]);
    assert_eq!(doc["steps"][1]["commit"], b);

    let capped = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "C",
        "--spec",
        "api.json",
        "--max-refs",
        "2",
        "--format",
        "json",
    ]);
    assert_eq_failure(&capped, 1, "--max-refs 2");
}

#[test]
fn restore_invalid_clears_baseline_and_reused_filename_is_lineage_error() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api.json", &api_spec(&op("one")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.git(&["rm", "-q", "api.json"]);
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.write_text("api.json", "bad");
    repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");
    repo.write_text(
        "api.json",
        &api_spec(&format!(
            "{},{}",
            op("one"),
            r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#
        )),
    );
    repo.commit_at("D", "2024-04-01T00:00:00+00:00");
    repo.tag("D");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "D",
        "--spec",
        "api.json",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps[3]["ref"], "D");
    assert!(
        steps[3].get("base_ref").is_none(),
        "invalid restore still breaks lifetime"
    );
    assert_eq!(steps[3]["changes"], json!([]));

    // Reused old filename after rename: never fall back to the old file.
    let Some(repo) = Repo::new() else { return };
    repo.write_text("old.json", &api_spec(&op("old")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.git(&["mv", "old.json", "temp.txt"]);
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.git(&["mv", "temp.txt", "new.json"]);
    repo.write_text("old.json", &api_spec(&op("unrelated")));
    repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "C",
        "--spec",
        "old.json",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps[0]["error"]["code"], "spec_lineage");
    assert_eq!(steps[0]["changes"], json!([]));
    assert_eq!(steps[2]["ref"], "C");
    assert!(steps[2].get("error").is_none());
}

#[test]
fn format_change_resets_baseline_and_recovers() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("schema.json", &api_spec(&op("one")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text(
        "schema.json",
        r#"{"__schema":{"queryType":{"name":"Query"},"types":[{"kind":"OBJECT","name":"Query","fields":[{"name":"a","args":[],"type":{"kind":"SCALAR","name":"String"}}]},{"kind":"SCALAR","name":"String"}]}}"#,
    );
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.write_text(
        "schema.json",
        r#"{"__schema":{"queryType":{"name":"Query"},"types":[{"kind":"OBJECT","name":"Query","fields":[{"name":"a","args":[],"type":{"kind":"SCALAR","name":"String"}},{"name":"b","args":[],"type":{"kind":"SCALAR","name":"String"}}]},{"kind":"SCALAR","name":"String"}]}}"#,
    );
    repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "C",
        "--spec",
        "schema.json",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps[1]["error"]["code"], "format_mismatch");
    assert!(steps[1].get("base_ref").is_none());
    assert_eq!(steps[2]["base_ref"], "B");
    assert!(steps[2].get("error").is_none());
    assert_changes_match_diff(&repo, &steps[2], "B", "C", "schema.json", &[]);
}

#[test]
fn since_and_breaking_only_filters_and_first_seen() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api.json", &api_spec(&op("one")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text(
        "api.json",
        &api_spec(&format!(
            "{},{}",
            op("one"),
            r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#
        )),
    );
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");
    repo.write_text(
        "api.json",
        &api_spec(r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#),
    );
    repo.commit_at("C", "2024-03-01T00:00:00+00:00");
    repo.tag("C");

    let since = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "C",
        "--spec",
        "api.json",
        "--since",
        "2024-02-15",
        "--format",
        "json",
    ]);
    let doc = json_output(&since);
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0]["ref"], "C");
    assert_eq!(steps[0]["base_ref"], "B");
    assert_eq!(steps[0]["summary"]["breaking"], 1);
    assert_eq!(doc["summary"]["breaking"], 1);

    let only = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "C",
        "--spec",
        "api.json",
        "--breaking-only",
        "--format",
        "json",
    ]);
    let doc = json_output(&only);
    let steps = doc["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert!(steps[0]["changes"].as_array().unwrap().is_empty());
    assert!(steps[1]["changes"].as_array().unwrap().is_empty());
    assert_eq!(steps[1]["summary"]["non_breaking"], 0);
    assert_eq!(steps[2]["changes"].as_array().unwrap().len(), 1);
    assert_eq!(steps[2]["summary"]["breaking"], 1);
    assert_eq!(doc["summary"]["changes"], 1);
    assert_eq!(doc["summary"]["breaking"], 1);
    assert_eq!(doc["first_seen"].as_object().unwrap().len(), 1);
}

#[test]
fn deduplicated_summary_counts_same_edit_as_links_once_but_keeps_all_changes() {
    let Some(repo) = Repo::new() else { return };
    let old = r##"{"swagger":"2.0","info":{"title":"T","version":"1"},"paths":{"/widgets":{"post":{"parameters":[{"in":"body","name":"b","schema":{"$ref":"#/definitions/Widget"}}],"responses":{"200":{"description":"ok"}}}}},"definitions":{"Widget":{"type":"object","properties":{"name":{"type":"string"},"color":{"type":"string"}}}}}"##;
    let new = r##"{"swagger":"2.0","info":{"title":"T","version":"1"},"paths":{"/widgets":{"post":{"parameters":[{"in":"body","name":"b","schema":{"$ref":"#/definitions/Widget"}}],"responses":{"200":{"description":"ok"}}}}},"definitions":{"Widget":{"type":"object","properties":{"name":{"type":"string"}}}}}"##;
    repo.write_text("api.json", old);
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text("api.json", new);
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");

    let out = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "api.json",
        "--format",
        "json",
    ]);
    let doc = json_output(&out);
    let step = &doc["steps"][1];
    let changes = step["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(
        changes
            .iter()
            .filter(|c| c.get("same_edit_as").is_some())
            .count(),
        1
    );
    assert_eq!(step["summary"]["breaking"], 1);
    assert_eq!(step["summary"]["operations_changed"], 1);
    assert_eq!(doc["summary"]["changes"], 1);
    assert_eq!(doc["summary"]["breaking"], 1);
    assert_eq!(doc["first_seen"].as_object().unwrap().len(), 2);
    assert_eq!(
        step["summary"]["breaking"].as_u64().unwrap()
            + step["summary"]["non_breaking"].as_u64().unwrap()
            + step["summary"]["review"].as_u64().unwrap(),
        1
    );
    assert_changes_match_diff(&repo, step, "A", "B", "api.json", &[]);
}

#[test]
fn accept_file_is_ignored_and_policy_dates_match_diff() {
    let Some(repo) = Repo::new() else { return };
    let fixture = |name: &str| {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
    };
    repo.write_text("old.json", &fixture(DIFF_OLD));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text("old.json", &fixture(DIFF_NEW));
    repo.commit_at("B", "2024-06-01T00:00:00+00:00");
    repo.tag("B");

    let first = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "old.json",
        "--deprecation-notice-days",
        "30",
        "--format",
        "json",
    ]);
    let first_doc = json_output(&first);
    let id = first_doc["steps"][1]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "operation_removed" && c["severity"] == "review")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // A default accept file in cwd must not change history output.
    repo.write_text(
        ".vimanam/accept.toml",
        &format!("[[accept]]\nid = {id:?}\nreason = \"known\"\n"),
    );
    let second = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "old.json",
        "--deprecation-notice-days",
        "30",
        "--format",
        "json",
    ]);
    assert_eq!(first.stdout, second.stdout);
    assert!(
        second
            .stdout
            .windows(b"accepted".len())
            .all(|w| w != b"accepted")
    );

    // Parity with diff requires derived dates, empty accept and the same flags.
    let accept = empty_accept(&repo);
    let diff = repo.diff(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "old.json",
        "--format",
        "json",
        "--deprecation-notice-days",
        "30",
        "--old-snapshot-date",
        "2024-01-01",
        "--evaluation-date",
        "2024-06-01",
        "--accept",
        &accept,
        "--exclude-extension",
        "x-internal=true",
    ]);
    assert!(
        diff.status.success(),
        "{}",
        String::from_utf8_lossy(&diff.stderr)
    );
    let diff_doc: Value = serde_json::from_slice(&diff.stdout).unwrap();
    let history = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "old.json",
        "--deprecation-notice-days",
        "30",
        "--format",
        "json",
        "--exclude-extension",
        "x-internal=true",
    ]);
    let history_doc = json_output(&history);
    assert_eq!(
        serde_json::to_string(&history_doc["steps"][1]["changes"]).unwrap(),
        serde_json::to_string(&diff_doc["changes"]).unwrap()
    );
}

#[test]
fn options_validation_and_fail_on_breaking_gate() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text("api.json", &api_spec(&op("one")));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text(
        "api.json",
        &api_spec(r#""/y":{"get":{"responses":{"200":{"description":"ok"}}}}"#),
    );
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");

    let out_path = repo.root().join("out.json");
    let out_str = out_path.to_str().unwrap();
    for (args, code, needle) in [
        (
            vec![
                "--from-ref",
                "A",
                "--to-ref",
                "B",
                "--spec",
                "api.json",
                "--format",
                "markdown",
                "-o",
                out_str,
            ],
            1,
            "JSON-only",
        ),
        (
            vec![
                "--from-ref",
                "A",
                "--to-ref",
                "B",
                "--spec",
                "api.json",
                "--contract",
                "1",
                "-o",
                out_str,
            ],
            1,
            "--contract 2",
        ),
        (
            vec![
                "--from-ref",
                "B",
                "--to-ref",
                "A",
                "--spec",
                "api.json",
                "-o",
                out_str,
            ],
            1,
            "ancestor",
        ),
        (
            vec![
                "--from-ref",
                "A",
                "--to-ref",
                "B",
                "--spec",
                "../api.json",
                "-o",
                out_str,
            ],
            1,
            "relative",
        ),
        (
            vec![
                "--from-ref",
                "A",
                "--to-ref",
                "B",
                "--spec",
                "api.json",
                "--max-refs",
                "1",
                "-o",
                out_str,
            ],
            1,
            "--max-refs",
        ),
        (
            vec![
                "--from-ref",
                "A",
                "--to-ref",
                "B",
                "--spec",
                "api.json",
                "--since",
                "bad",
                "-o",
                out_str,
            ],
            2,
            "YYYY-MM-DD",
        ),
        (
            vec![
                "--from-ref",
                "A",
                "--to-ref",
                "B",
                "--spec",
                "api.json",
                "--max-refs",
                "0",
                "-o",
                out_str,
            ],
            2,
            "invalid value",
        ),
    ] {
        let output = repo.history(&args);
        assert_eq!(
            output.status.code(),
            Some(code),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(needle),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !out_path.exists(),
            "output file must not be created for {args:?}"
        );
    }

    let failing = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "api.json",
        "--fail-on-breaking",
        "--format",
        "json",
        "-o",
        out_str,
    ]);
    assert_eq!(failing.status.code(), Some(3));
    assert!(out_path.exists());
    let doc: Value = serde_json::from_slice(&std::fs::read(&out_path).unwrap()).unwrap();
    assert_eq!(doc["summary"]["breaking"], 1);

    let non_failing = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "api.json",
        "--format",
        "json",
    ]);
    assert!(non_failing.status.success());
}

#[test]
fn protobuf_breaking_only_interacts_with_breaking_scope_gate() {
    let Some(repo) = Repo::new() else { return };
    repo.write_text(
        "api.proto",
        "syntax = \"proto3\";\npackage p;\nmessage M { string a = 1; }\n",
    );
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text(
        "api.proto",
        "syntax = \"proto3\";\npackage p;\nmessage M { string b = 1; }\n",
    );
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");

    let wire = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "api.proto",
        "--breaking",
        "wire",
        "--breaking-only",
        "--fail-on-breaking",
        "--format",
        "json",
    ]);
    let doc = json_output(&wire);
    assert_eq!(doc["steps"][1]["summary"]["breaking"], 2);
    let changes = doc["steps"][1]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c["severity"] == "breaking"));
    assert!(
        changes
            .iter()
            .all(|c| !c["impacts"].as_array().unwrap().iter().any(|i| i == "wire"))
    );

    let all = repo.history(&[
        "--from-ref",
        "A",
        "--to-ref",
        "B",
        "--spec",
        "api.proto",
        "--breaking",
        "all",
        "--breaking-only",
        "--fail-on-breaking",
        "--format",
        "json",
    ]);
    assert_eq!(all.status.code(), Some(3));
}

/// History filters each pair of refs together, as `diff` does: a type only an
/// excluded operation used never appears, whichever ref still has the operation.
#[test]
fn excluded_operations_take_their_types_out_of_every_step() {
    let Some(repo) = Repo::new() else { return };
    let internal = r##""/admin":{"get":{"tags":["Admin"],"x-internal":true,"responses":{"200":{"description":"ok","content":{"application/json":{"schema":{"$ref":"#/components/schemas/AdminReport"}}}}}}}"##;
    let public = r#""/pets":{"get":{"tags":["Pets"],"responses":{"200":{"description":"ok"}}}}"#;
    let document = |paths: &str, schemas: &str| {
        format!(
            r#"{{"openapi":"3.0.3","info":{{"title":"H","version":"1"}},"paths":{{{paths}}},"components":{{"schemas":{{{schemas}}}}}}}"#
        )
    };
    let report = r#""AdminReport":{"type":"object"}"#;
    let steps = [
        document(public, ""),
        document(&format!("{internal},{public}"), report),
        document(public, report),
    ];
    for (index, (tag, text)) in ["A", "B", "C"].into_iter().zip(&steps).enumerate() {
        repo.write_text("api.json", text);
        repo.commit_at(tag, &format!("2024-0{}-01T00:00:00+00:00", index + 1));
        repo.tag(tag);
    }
    let range = ["--from-ref", "A", "--to-ref", "C", "--spec", "api.json"];
    let exclude = ["--exclude-extension", "x-internal=true"];
    for refs in ["tags", "commits"] {
        let args = [&range[..], &exclude, &["--refs", refs]].concat();
        let document = json_output(&repo.history(&args));
        let steps = document["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 3, "{refs}: {document:#}");
        for step in steps {
            assert_eq!(step["changes"], json!([]), "{refs}: {step:#}");
        }
        assert!(
            !document.to_string().contains("AdminReport"),
            "{refs}: {document:#}"
        );
    }
    let unfiltered = json_output(&repo.history(&range));
    assert!(unfiltered.to_string().contains("AdminReport"));
}

#[test]
fn a_named_extension_changing_alone_is_a_history_change() {
    let Some(repo) = Repo::new() else { return };
    let operation = |marker: &str| {
        api_spec(&format!(
            r#""/c":{{"get":{{{marker}"responses":{{"200":{{"description":"ok"}}}}}}}}"#
        ))
    };
    repo.write_text("api.json", &operation(r#""x-internal":true,"#));
    repo.commit_at("A", "2024-01-01T00:00:00+00:00");
    repo.tag("A");
    repo.write_text("api.json", &operation(""));
    repo.commit_at("B", "2024-02-01T00:00:00+00:00");
    repo.tag("B");

    let range = ["--from-ref", "A", "--to-ref", "B", "--spec", "api.json"];
    let plain = json_output(&repo.history(&range));
    assert_eq!(plain["steps"][1]["changes"], json!([]), "{plain:#}");
    let include = ["--include-extensions", "x-internal"];
    let named = json_output(&repo.history(&[&range[..], &include].concat()));
    let changes = named["steps"][1]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "{named:#}");
    assert_eq!(changes[0]["kind"], "extension_changed");
    assert_eq!(changes[0]["details"]["before"]["value"], json!(true));
    assert_eq!(changes[0]["details"]["after"]["present"], json!(false));
}

/// A malformed definition is warned about only where a comparison includes it.
/// Here v2 keeps an internal operation's definition after the operation is
/// gone, and neither pair compares it.
#[test]
fn warnings_do_not_name_definitions_every_comparison_excludes() {
    let Some(repo) = Repo::new() else { return };
    let document = |paths: &str| {
        format!(
            r#"{{"swagger":"2.0","info":{{"title":"W","version":"1"}},"paths":{{{paths}}},"definitions":{{"SecretBad":{{"properties":7}}}}}}"#
        )
    };
    let internal = r##""/adm":{"get":{"x-internal":true,"responses":{"200":{"description":"ok","schema":{"$ref":"#/definitions/SecretBad"}}}}}"##;
    for (index, (tag, paths)) in [("A", internal), ("B", ""), ("C", internal)]
        .into_iter()
        .enumerate()
    {
        repo.write_text("api.json", &document(paths));
        repo.commit_at(tag, &format!("2024-0{}-01T00:00:00+00:00", index + 1));
        repo.tag(tag);
    }
    let range = ["--from-ref", "A", "--to-ref", "C", "--spec", "api.json"];
    let exclude = ["--exclude-extension", "x-internal=true"];
    let excluded = repo.history(&[&range[..], &exclude].concat());
    json_output(&excluded);
    let stderr = String::from_utf8(excluded.stderr).unwrap();
    assert!(!stderr.contains("SecretBad"), "{stderr}");

    // A filter that matches nothing leaves every point's warning in place.
    let other = ["--exclude-extension", "x-other=true"];
    for args in [&range[..], &[&range[..], &other].concat()] {
        let output = repo.history(args);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(
            stderr.matches("/definitions/SecretBad").count(),
            3,
            "{stderr}"
        );
    }
}

/// Points every setting that names a command, and that a read-only Git call
/// could reach, at one that records that it ran. The last commit claims to be
/// signed, and the index asks for the file system monitor.
#[cfg(unix)]
fn plant_commands(repo: &Repo, ran: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let command = repo.root().join(".git/planted");
    let script = format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n", ran.display());
    std::fs::write(&command, script).unwrap();
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).unwrap();

    let commit = repo.git(&["cat-file", "commit", "HEAD"]);
    let (header, message) = commit.split_once("\n\n").unwrap();
    let signature = "-----BEGIN PGP SIGNATURE-----\n \n iQ\n -----END PGP SIGNATURE-----";
    std::fs::write(
        repo.root().join(".git/signed"),
        format!("{header}\ngpgsig {signature}\n\n{message}\n"),
    )
    .unwrap();
    let signed = repo.git(&["hash-object", "-t", "commit", "-w", ".git/signed"]);
    repo.git(&["update-ref", "HEAD", &signed]);

    repo.git(&["update-index", "--fsmonitor"]);
    std::fs::write(
        repo.root().join(".git/info/attributes"),
        "* diff=planted filter=planted merge=planted\n",
    )
    .unwrap();
    let command = command.to_str().unwrap();
    for key in [
        "core.fsmonitor",
        "gpg.program",
        "gpg.ssh.program",
        "gpg.x509.program",
        "core.pager",
        "pager.log",
        "pager.show",
        "pager.diff-tree",
        "core.editor",
        "core.askPass",
        "core.sshCommand",
        "credential.helper",
        "diff.external",
        "diff.planted.command",
        "diff.planted.textconv",
        "filter.planted.clean",
        "filter.planted.smudge",
        "filter.planted.process",
        "merge.planted.driver",
    ] {
        repo.git(&["config", key, command]);
    }
    repo.git(&["config", "log.showSignature", "true"]);
    let _ = std::fs::remove_file(ran);
}

#[cfg(unix)]
#[test]
fn commands_in_the_repository_config_do_not_run() {
    let Some(repo) = Repo::new() else { return };
    repo.write("api/spec.json", &std::fs::read(DIFF_OLD).unwrap());
    repo.commit_at("old", "2026-01-01T00:00:00Z");
    repo.tag("v1");
    // Renames make Git compare file contents, where drivers and filters apply.
    repo.git(&["mv", "api/spec.json", "api/moved.json"]);
    repo.commit_at("rename", "2026-01-02T00:00:00Z");
    repo.write("api/moved.json", &std::fs::read(DIFF_NEW).unwrap());
    repo.commit_at("new", "2026-01-03T00:00:00Z");

    let scratch = tempfile::tempdir().unwrap();
    let ran = scratch.path().join("ran");
    plant_commands(&repo, &ran);
    repo.tag("v2");
    let _ = std::fs::remove_file(&ran);

    let spec = ["--spec", "api/moved.json", "--format", "json"];
    let runs = |extra: &[&str]| {
        let refs = ["--from-ref", "v1", "--to-ref", "v2"];
        let diff = repo.diff(&[&refs[..], &spec].concat());
        let history = repo.history(&[&refs[..], &spec, extra].concat());
        (json_output(&diff), json_output(&history))
    };
    for mode in ["tags", "commits"] {
        let (diff, history) = runs(&["--refs", mode]);
        assert!(diff["summary"]["breaking"].as_u64().unwrap() > 0);
        assert!(!history["steps"].as_array().unwrap().is_empty());
    }
    assert!(
        !ran.exists(),
        "a planted command ran with: {}",
        std::fs::read_to_string(&ran).unwrap()
    );

    // The same calls without Vimanam's settings do run it, so the check above
    // is not passing for want of a trap.
    for args in [
        &["diff-tree", "-r", "-M", "v1", "v2"][..],
        &["show", "-s", "--format=%ct", "v2"],
    ] {
        let _ = std::fs::remove_file(&ran);
        repo.git(args);
        assert!(
            ran.exists(),
            "git {args:?} no longer runs a planted command"
        );
    }
}

/// A partial clone fetches the old spec when it is read. That is Git's own
/// behaviour and follows the repository's config, and `GIT_NO_LAZY_FETCH`
/// (Git 2.45 or later) turns it off.
#[cfg(unix)]
#[test]
fn partial_clones_fetch_missing_specs_unless_told_not_to() {
    let Some(repo) = Repo::new() else { return };
    repo.write("spec.json", &std::fs::read(DIFF_OLD).unwrap());
    repo.commit_at("old", "2026-01-01T00:00:00Z");
    repo.write("spec.json", &std::fs::read(DIFF_NEW).unwrap());
    repo.commit_at("new", "2026-01-02T00:00:00Z");
    repo.git(&["config", "uploadpack.allowFilter", "true"]);
    repo.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);

    let scratch = tempfile::tempdir().unwrap();
    let clone = scratch.path().join("clone");
    let url = format!("file://{}", repo.root().display());
    let clone_path = clone.to_str().unwrap();
    repo.git(&["clone", "-q", "--filter=blob:none", &url, clone_path]);
    let diff = |no_fetch: &str| {
        vimanam()
            .current_dir(&clone)
            .args(["diff", "--from-ref", "HEAD~1", "--to-ref", "HEAD"])
            .args(["--spec", "spec.json", "--format", "json"])
            .env("GIT_NO_LAZY_FETCH", no_fetch)
            .output()
            .unwrap()
    };
    let version = repo.git(&["version"]);
    let mut version = version["git version ".len()..].split(['.', ' ']);
    let mut number = || version.next().unwrap().parse::<u32>().unwrap();
    if (number(), number()) >= (2, 45) {
        assert_eq_failure(&diff("1"), 1, "Git could not read committed blob");
    }
    let fetched = json_output(&diff("0"));
    assert!(fetched["summary"]["breaking"].as_u64().unwrap() > 0);
}
