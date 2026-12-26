//! `vimanam diff` on changed `security` requirements (#280), through every
//! output and gate.
use std::fs;
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::TempDir;

use crate::common::{vimanam, write_spec};

/// `/orders` starts to need a key, `/items` accepts a second scheme, and the
/// token of `/users` comes from another URL. `/health` needs nothing.
fn spec(new: bool) -> Value {
    let pick = |old: Value, updated: Value| if new { updated } else { old };
    let open = json!({"200": {"description": "ok"}});
    json!({
        "openapi": "3.0.3",
        "info": {"title": "Shop", "version": if new { "2" } else { "1" }},
        "security": pick(json!([]), json!([{"api_key": []}])),
        "components": {"securitySchemes": {
            "api_key": {"type": "apiKey", "in": "header", "name": "X-Key"},
            "oauth": {"type": "oauth2", "flows": {"clientCredentials": {
                "tokenUrl": pick(json!("https://a.example/token"), json!("https://b.example/token")),
                "scopes": {"read": "Read"}
            }}}
        }},
        "paths": {
            "/orders": {"get": {"responses": open}},
            "/items": {"get": {
                "security": pick(json!([{"api_key": []}]), json!([{"api_key": []}, {"oauth": ["read"]}])),
                "responses": open
            }},
            "/users": {"get": {"security": [{"oauth": ["read"]}], "responses": open}},
            "/health": {"get": {"security": [], "responses": open}}
        }
    })
}

fn pair(dir: &TempDir) -> (String, String) {
    (
        write_spec(dir, "old.json", &spec(false)),
        write_spec(dir, "new.json", &spec(true)),
    )
}

fn run(args: &[&str]) -> Output {
    vimanam().arg("diff").args(args).output().unwrap()
}

fn stdout(args: &[&str]) -> String {
    let output = run(args);
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn changes(args: &[&str]) -> Vec<Value> {
    let args = [args, &["--format", "json"]].concat();
    let document: Value = serde_json::from_str(&stdout(&args)).unwrap();
    document["changes"].as_array().unwrap().clone()
}

/// (operation, severity) of each change, all of them security changes.
fn verdicts(changes: &[Value]) -> Vec<(&str, &str)> {
    changes
        .iter()
        .map(|change| {
            assert_eq!(change["kind"], "security_changed", "{change}");
            let place = ["native", "endpoint"]
                .iter()
                .find_map(|key| change[key]["path"].as_str())
                .unwrap();
            (place, change["severity"].as_str().unwrap())
        })
        .collect()
}

const VERDICTS: [(&str, &str); 3] = [
    ("/orders", "breaking"),
    ("/items", "non_breaking"),
    ("/users", "review"),
];

#[test]
fn markdown_names_the_requirement_and_what_changed_in_a_scheme() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = pair(&dir);
    let report = stdout(&[&old, &new]);
    for row in [
        "1 breaking, 1 non-breaking, 1 to review",
        "| Security requirement changed | `GET /orders` | none → `api_key` |",
        "| Security requirement changed | `GET /items` | `api_key` → `api_key` or `oauth` (`read`) |",
        "| Security requirement changed | `GET /users` | scheme `oauth`: \
         `{\"type\":\"oauth2\",\"flows\":{\"clientCredentials\":{\"tokenUrl\":\"https://a.example/token\"}}}` → \
         `{\"type\":\"oauth2\",\"flows\":{\"clientCredentials\":{\"tokenUrl\":\"https://b.example/token\"}}}` |",
    ] {
        assert!(report.contains(row), "{row}\n{report}");
    }
    assert!(!report.contains("/health"), "{report}");
}

#[test]
fn markdown_cuts_long_lists() {
    let dir = tempfile::tempdir().unwrap();
    let scopes: Vec<String> = (10..99).map(|i| format!("s{i}")).collect();
    let mut long = spec(false);
    long["paths"]["/health"]["get"]["security"] = json!([{"oauth": scopes}]);
    let (old, _) = pair(&dir);
    let new = write_spec(&dir, "long.json", &long);
    let report = stdout(&[&old, &new]);
    assert!(
        report.contains("none → `oauth` (`s10`, `s11`, ")
            && report.contains("`s19`, 79 more) |")
            && !report.contains("s20"),
        "{report}"
    );
}

#[test]
fn both_json_contracts_report_the_change() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = pair(&dir);
    let v2 = changes(&[&old, &new]);
    assert_eq!(verdicts(&v2), VERDICTS);
    assert_eq!(v2[0]["native_kind"], "security_changed");
    let key = json!({"type": "apiKey", "in": "header", "name": "X-Key"});
    assert_eq!(
        v2[0]["details"],
        json!({
            "before": [],
            "after": [{"api_key": []}],
            "schemes": [{"name": "api_key", "after": key}]
        })
    );
    let v1 = changes(&[&old, &new, "--contract", "1"]);
    assert_eq!(verdicts(&v1), VERDICTS);
    assert_eq!(v1[0]["details"], v2[0]["details"]);

    // IDs are the same on every run, and do not depend on how a requirement
    // is written.
    let mut rewritten = spec(true);
    rewritten["paths"]["/items"]["get"]["security"] =
        json!([{"oauth": ["read", "read"]}, {"api_key": []}, {"api_key": []}]);
    rewritten["paths"]["/orders"]["get"]["security"] = json!([{"api_key": []}]);
    let rewritten = write_spec(&dir, "rewritten.json", &rewritten);
    let ids = |changes: &[Value]| -> Vec<Value> {
        changes.iter().map(|change| change["id"].clone()).collect()
    };
    assert_eq!(ids(&changes(&[&old, &rewritten])), ids(&v2));
    assert!(ids(&v2)[0].as_str().unwrap().starts_with("vc2_"));
    assert!(ids(&v1)[0].as_str().unwrap().starts_with("vc1_"));
}

#[test]
fn ci_formats_report_the_change() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = pair(&dir);
    let id = changes(&[&old, &new])[0]["id"].clone();
    let id = id.as_str().unwrap();
    for format in ["sarif", "github", "junit"] {
        let report = stdout(&[&old, &new, "--format", format]);
        assert!(
            report.contains("Breaking: security changed at GET /orders. Before: []; after: "),
            "{format}\n{report}"
        );
        assert!(report.contains(id), "{format}\n{report}");
    }
}

#[test]
fn the_gate_and_the_accept_file_apply() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = pair(&dir);
    for extra in [
        &[][..],
        &["--format", "json"],
        &["--contract", "1", "--format", "json"],
    ] {
        let args = [&[&old, &new, "--fail-on-breaking"], extra].concat();
        assert_eq!(run(&args).status.code(), Some(3), "{extra:?}");
    }
    let id = changes(&[&old, &new])[0]["id"].clone();
    let accept = dir.path().join("accept.toml");
    fs::write(
        &accept,
        format!("[[accept]]\nid = {id}\nreason = \"announced\"\n"),
    )
    .unwrap();
    let accept = accept.to_str().unwrap();
    for extra in [&[][..], &["--format", "json"], &["--format", "sarif"]] {
        let args = [
            &[&old, &new, "--fail-on-breaking", "--accept", accept],
            extra,
        ]
        .concat();
        assert_eq!(run(&args).status.code(), Some(0), "{extra:?}");
    }
    // Only non-breaking and review changes left.
    let mut kept = spec(true);
    kept["security"] = json!([]);
    let kept = write_spec(&dir, "kept.json", &kept);
    assert_eq!(
        run(&[&old, &kept, "--fail-on-breaking"]).status.code(),
        Some(0)
    );
}

#[test]
fn a_moved_operation_keeps_its_security_change() {
    let dir = tempfile::tempdir().unwrap();
    let side = |path: &str, security: Value| {
        json!({
            "swagger": "2.0",
            "info": {"title": "T", "version": "1"},
            "securityDefinitions": {"basic": {"type": "basic"}},
            "paths": {path: {"get": {"security": security, "responses": {"200": {"description": "ok"}}}}}
        })
    };
    let old = write_spec(&dir, "old.json", &side("/v1/a", json!([])));
    let new = write_spec(&dir, "new.json", &side("/v2/a", json!([{"basic": []}])));
    let kinds = |args: &[&str]| -> Vec<(String, String)> {
        changes(args)
            .iter()
            .map(|change| {
                let text = |value: &Value| value.as_str().unwrap().to_string();
                (text(&change["kind"]), text(&change["native"]["path"]))
            })
            .collect()
    };
    let expected = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    assert_eq!(
        kinds(&[&old, &new]),
        expected(&[("operation_moved", "/v2/a"), ("security_changed", "/v2/a")])
    );
    // An added or removed operation has no security change of its own.
    assert_eq!(
        kinds(&[&old, &new, "--exact-paths"]),
        expected(&[("operation_removed", "/v1/a"), ("operation_added", "/v2/a")])
    );
}

#[test]
fn an_excluded_operation_is_not_reported() {
    let dir = tempfile::tempdir().unwrap();
    let internal = |new: bool| {
        let mut spec = spec(new);
        spec["paths"]["/orders"]["get"]["x-internal"] = json!(true);
        spec
    };
    let old = write_spec(&dir, "old.json", &internal(false));
    let new = write_spec(&dir, "new.json", &internal(true));
    let found = changes(&[&old, &new, "--exclude-extension", "x-internal=true"]);
    assert_eq!(verdicts(&found), VERDICTS[1..]);
}

#[test]
fn history_reports_the_change() {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("Skipping Git history test: git is unavailable on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(dir.path())
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    git(&["init", "-q"]);
    for new in [false, true] {
        write_spec(&dir, "api.json", &spec(new));
        git(&["add", "api.json"]);
        git(&["commit", "-q", "-m", "spec"]);
    }
    let output = vimanam()
        .current_dir(dir.path())
        .args(["history", "--spec", "api.json", "--refs", "commits"])
        .args(["--from-ref", "HEAD~1", "--to-ref", "HEAD"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let timeline: Value = serde_json::from_slice(&output.stdout).unwrap();
    let steps = timeline["steps"].as_array().unwrap();
    let found = steps.last().unwrap()["changes"].as_array().unwrap();
    assert_eq!(verdicts(found), VERDICTS, "{timeline:#}");
}

/// `$ref` entries used to reject the whole document (#280).
#[test]
fn a_scheme_may_be_a_reference() {
    let dir = tempfile::tempdir().unwrap();
    let mut by_ref = spec(false);
    by_ref["components"]["securitySchemes"]["alias"] =
        json!({"$ref": "#/components/securitySchemes/api_key"});
    let path = write_spec(&dir, "ref.json", &by_ref);
    let output = vimanam()
        .args([&path, "--include-auth", "--no-report"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("alias") && !text.contains("unknown"),
        "{text}"
    );
}
