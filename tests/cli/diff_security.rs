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
         `flows.clientCredentials.tokenUrl` `https://a.example/token` → `https://b.example/token` |",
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

/// A CI report without the escaping of its format.
fn readable(report: &str) -> String {
    report.replace("\\\"", "\"").replace("&quot;", "\"")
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
            readable(&report).contains(
                "Breaking: security changed at GET /orders. none → \"api_key\". Native kind: "
            ),
            "{format}\n{report}"
        );
        // GitHub gets no annotation for a Non-breaking change.
        if format != "github" {
            assert!(
                readable(&report)
                    .contains("\"api_key\" → \"api_key\" or \"oauth\" (\"read\"). Native kind: "),
                "{format}\n{report}"
            );
        }
        assert!(
            readable(&report).contains(
                "scheme \"oauth\": \"flows.clientCredentials.tokenUrl\" \
                 \"https://a.example/token\" → \"https://b.example/token\". Native kind: "
            ),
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

/// The output of `history` over the commits of `specs`, one each.
fn history(specs: &[Value]) -> Option<Output> {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("Skipping Git history test: git is unavailable on PATH");
        return None;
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
    for spec in specs {
        write_spec(&dir, "api.json", spec);
        git(&["add", "api.json"]);
        git(&["commit", "-q", "-m", "spec"]);
    }
    let first = format!("HEAD~{}", specs.len() - 1);
    let output = vimanam()
        .current_dir(dir.path())
        .args(["history", "--spec", "api.json", "--refs", "commits"])
        .args(["--from-ref", &first, "--to-ref", "HEAD"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    Some(output)
}

#[test]
fn history_reports_the_change() {
    let Some(output) = history(&[spec(false), spec(true)]) else {
        return;
    };
    let timeline: Value = serde_json::from_slice(&output.stdout).unwrap();
    let steps = timeline["steps"].as_array().unwrap();
    let found = steps.last().unwrap()["changes"].as_array().unwrap();
    assert_eq!(verdicts(found), VERDICTS, "{timeline:#}");
}

/// Once for each snapshot, though all but two are compared twice.
#[test]
fn history_warns_of_a_scheme_that_leads_nowhere() {
    let side = |version: usize| {
        let mut spec = one_operation(json!({"u": {"$ref": "#/x-none"}}), json!([{"u": []}]));
        spec["info"]["version"] = json!(version.to_string());
        spec
    };
    let Some(output) = history(&[side(1), side(2), side(3)]) else {
        return;
    };
    let stderr = String::from_utf8(output.stderr).unwrap();
    let warnings = stderr.matches("leads to `#/x-none`, which does not exist");
    assert_eq!(warnings.count(), 3, "{stderr}");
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

/// The operation `GET /x` with these schemes and its own requirement.
fn one_operation(schemes: Value, security: Value) -> Value {
    json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "components": {"securitySchemes": schemes},
        "paths": {"/x": {"get": {"security": security, "responses": {"200": {"description": "ok"}}}}}
    })
}

const READABLE: [&str; 4] = ["markdown", "github", "junit", "sarif"];

/// The report of the two specs in every format that people read, with all text
/// from the spec in double quotes.
fn reports(old: &Value, new: &Value) -> Vec<(&'static str, String)> {
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", old);
    let new = write_spec(&dir, "new.json", new);
    READABLE
        .iter()
        .map(|format| {
            let report = readable(&stdout(&[&old, &new, "--format", format]));
            (*format, report.replace('`', "\""))
        })
        .collect()
}

/// A rename is no change by itself. Beside another change it says why the two
/// names are not two schemes.
#[test]
fn renames_are_named() {
    let bearer = json!({"type": "http", "scheme": "bearer"});
    let old = one_operation(
        json!({"user": bearer, "a": {"type": "mutualTLS"}, "b": {"type": "mutualTLS"}}),
        json!([{"user": []}, {"a": []}]),
    );
    let renamed = one_operation(
        json!({"client": bearer, "a": {"type": "mutualTLS"}, "b": {"type": "mutualTLS"}}),
        json!([{"client": ["admin"]}, {"a": []}]),
    );
    for (format, report) in reports(&old, &renamed) {
        assert!(
            report.contains(
                "\"a\" or \"user\" → \"a\" or \"client\" (\"admin\"); renamed: \"client\" is \"user\""
            ),
            "{format}\n{report}"
        );
    }
    let merged = one_operation(
        json!({"user": bearer, "c": {"type": "mutualTLS"}}),
        json!([{"user": []}, {"c": []}]),
    );
    for (format, report) in reports(&old, &merged) {
        assert!(
            report
                .contains("\"a\" or \"user\" → \"c\" or \"user\"; perhaps renamed: \"a\" → \"c\""),
            "{format}\n{report}"
        );
    }
    // `a` is still used, though nothing declares it.
    let undeclared = one_operation(
        json!({"user": bearer, "c": {"type": "mutualTLS"}}),
        json!([{"a": [], "c": []}, {"user": []}]),
    );
    for (format, report) in reports(&old, &undeclared) {
        assert!(
            report.contains("perhaps renamed: \"a\" → \"c\"; scheme \"a\": \"type\" \"mutualTLS\" → not declared"),
            "{format}\n{report}"
        );
    }
    // OpenAI: another audience, and no word of a rename.
    let audience = |name: &str| {
        one_operation(
            json!({"ApiKeyAuth": bearer, "AdminApiKeyAuth": bearer}),
            json!([{name: []}]),
        )
    };
    for (format, report) in reports(&audience("ApiKeyAuth"), &audience("AdminApiKeyAuth")) {
        assert!(
            report.contains("\"ApiKeyAuth\" → \"AdminApiKeyAuth\"") && !report.contains("renamed"),
            "{format}\n{report}"
        );
    }
}

/// The new name was in use before: whoever sent `admin` may not have sent what
/// `user` was.
#[test]
fn a_name_that_was_in_use_is_named() {
    let side = |declared: &str, first: &str| {
        let bearer = json!({"type": "http", "scheme": "bearer"});
        let mut spec = one_operation(json!({declared: bearer}), json!([{first: []}]));
        spec["paths"]["/y"] = json!({"get": {"security": [{"admin": []}], "responses": {}}});
        spec
    };
    let (old, new) = (side("user", "user"), side("admin", "admin"));
    for (format, report) in reports(&old, &new) {
        assert!(
            report.contains(
                "\"user\" → \"admin\"; perhaps renamed: \"user\" → \"admin\" \
                 (the old spec uses \"admin\" too)"
            ),
            "{format}\n{report}"
        );
    }
    for (format, report) in reports(&new, &old) {
        assert!(
            report.contains(
                "perhaps renamed: \"admin\" → \"user\" (the new spec uses \"admin\" too)"
            ),
            "{format}\n{report}"
        );
    }
}

/// Two requirements that differ only after what fits say that they do.
#[test]
fn requirements_that_look_alike_say_that_they_differ() {
    let side = |last: &str| {
        let mut names: Vec<String> = (0..9).map(|i| format!("a{i}{}", "n".repeat(97))).collect();
        names.push(last.into());
        let security: Vec<Value> = names.iter().map(|name| json!({name: []})).collect();
        one_operation(json!({}), security.into())
    };
    for (format, report) in reports(&side("b"), &side("c")) {
        assert!(
            report.contains(" or 1 more (they differ in what is left out here)"),
            "{format}\n{report}"
        );
    }
}

/// The warnings of a scheme that leads nowhere, for both specs.
fn unresolved(old: &Value, new: &Value) -> [String; 2] {
    let line = |name: &str, spec: &str, reference: &Value, why: &str| {
        let reference = reference.as_str().unwrap();
        format!(
            "`/components/securitySchemes/{name}` in the {spec} spec leads to `{reference}`, \
             which {why}; what it asks of a caller was not compared"
        )
    };
    let reference = |spec: &Value| spec["components"]["securitySchemes"]["u"]["$ref"].clone();
    [
        line("u", "old", &reference(old), "is in another document"),
        line("u", "new", &reference(new), "does not exist"),
    ]
}

/// A scheme that cannot be read may have changed. Every report of an operation
/// that uses it says so.
#[test]
fn a_scheme_that_leads_nowhere_is_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let side = |reference: &str, security: Value| {
        one_operation(
            json!({"u": {"$ref": reference}, "k": {"type": "mutualTLS"}}),
            security,
        )
    };
    let used = || json!([{"u": []}]);
    let specs = [side("auth.json#/u", used()), side("#/x-none", used())];
    let lines = unresolved(&specs[0], &specs[1]);
    let old = write_spec(&dir, "old.json", &specs[0]);
    let new = write_spec(&dir, "new.json", &specs[1]);
    let formats: [&[&str]; 6] = [
        &[],
        &["--format", "json"],
        &["--format", "json", "--contract", "1"],
        &["--format", "github"],
        &["--format", "sarif"],
        &["--format", "junit"],
    ];
    for format in formats {
        let output = run(&[&[old.as_str(), new.as_str()], format].concat());
        assert!(output.status.success(), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        for line in &lines {
            let line = format!("vimanam: warning: {line}\n");
            assert_eq!(stderr.matches(&line).count(), 1, "{format:?}\n{stderr}");
        }
    }
    let markdown = stdout(&[&old, &new]);
    for line in &lines {
        assert!(
            markdown.contains(&format!("> **Warning:** {line}.\n")),
            "{markdown}"
        );
    }
    let json: Value = serde_json::from_str(&stdout(&[&old, &new, "--format", "json"])).unwrap();
    let warning = |spec: &str, message: &str| {
        json!({
            "code": "unresolved_security_scheme", "spec": spec,
            "pointer": "/components/securitySchemes/u", "message": message
        })
    };
    assert_eq!(
        json["warnings"],
        json!([warning("old", &lines[0]), warning("new", &lines[1])])
    );
    // Only the reference is compared.
    assert_eq!(json["changes"][0]["severity"], "review");

    // Nothing else changed, and there is still a warning.
    let same: Value = serde_json::from_str(&stdout(&[&old, &old, "--format", "json"])).unwrap();
    assert_eq!(same["changes"], json!([]));
    assert_eq!(same["warnings"].as_array().unwrap().len(), 2);

    let warnings = |old: &Value, new: &Value| {
        let old = write_spec(&dir, "a.json", old);
        let new = write_spec(&dir, "b.json", new);
        let document = stdout(&[&old, &new, "--format", "json"]);
        let document: Value = serde_json::from_str(&document).unwrap();
        let warnings = document["warnings"].as_array().cloned();
        let warnings = warnings.unwrap_or_default().into_iter();
        warnings
            .map(|warning| warning["spec"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    // Inherited, and used where the other side does not ask for it.
    let mut inherited = side("#/x-none", json!([]));
    inherited["security"] = used();
    assert_eq!(warnings(&inherited, &inherited), [""; 0]);
    let operation = inherited["paths"]["/x"]["get"].as_object_mut().unwrap();
    operation.remove("security");
    assert_eq!(warnings(&inherited, &inherited), ["old", "new"]);
    let other = side("#/x-none", json!([{"k": []}]));
    assert_eq!(warnings(&inherited, &other), ["old"]);
    assert_eq!(warnings(&other, &specs[1]), ["new"]);
    // Declared, but nothing asks for it.
    assert_eq!(warnings(&other, &other), [""; 0]);
}

/// Names and lines that break Markdown or a workflow log stay in their place.
#[test]
fn warnings_keep_the_text_of_the_spec_in_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let name = "a`b\n::error::c|";
    let reference = format!("#/x\n::error::{}", "y".repeat(5_000));
    let spec = one_operation(json!({name: {"$ref": reference}}), json!([{name: []}]));
    let old = write_spec(&dir, "old.json", &spec);
    for format in ["markdown", "github"] {
        let output = run(&[&old, &old, "--format", format]);
        for text in [output.stdout, output.stderr] {
            let text = String::from_utf8(text).unwrap();
            assert!(!text.contains("\n::error::c"), "{format}\n{text}");
            assert!(!text.contains("\n::error::y"), "{format}\n{text}");
            assert!(text.len() < 5_000, "{format}\n{text}");
        }
    }
}

/// Amazon API Gateway exports every authorizer as an API key in
/// `Authorization` and tells them apart by an extension alone.
#[test]
fn a_rename_with_other_fields_is_to_review_and_says_which() {
    let side = |name: &str, kind: &str| {
        json!({
            "swagger": "2.0",
            "info": {"title": "T", "version": "1"},
            "securityDefinitions": {name: {
                "type": "apiKey", "name": "Authorization", "in": "header",
                "x-amazon-apigateway-authtype": kind
            }},
            "paths": {"/pets": {"get": {"security": [{name: []}], "responses": {}}}}
        })
    };
    let old = side("sigv4", "awsSigv4");
    let new = side("cognito", "cognito_user_pools");
    for (format, report) in reports(&old, &new) {
        assert!(
            report.contains(
                "\"sigv4\" → \"cognito\"; perhaps renamed: \"sigv4\" → \"cognito\" \
                 (\"x-amazon-apigateway-authtype\" \"awsSigv4\" → \"cognito_user_pools\")"
            ),
            "{format}\n{report}"
        );
    }

    let dir = TempDir::new().unwrap();
    let old = write_spec(&dir, "old.json", &old);
    let review = write_spec(&dir, "new.json", &new);
    let same = write_spec(&dir, "same.json", &side("cognito", "awsSigv4"));
    for contract in ["1", "2"] {
        let args = [&old, &review, "--contract", contract];
        let found = changes(&args);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0]["severity"], "review");
        let args = [&old, &same, "--contract", contract];
        assert_eq!(changes(&args), Vec::<Value>::new());
    }
}

/// Names and scopes that begin alike are shown from where they do not.
#[test]
fn long_names_and_scopes_are_told_apart() {
    let long = format!("https://api.example.com/{}", "a".repeat(80));
    let bearer = json!({"type": "http", "scheme": "bearer"});
    let side = |name: &str, security: Value| {
        one_operation(json!({name: bearer, "kept": bearer}), security)
    };
    let told_apart = |old: &Value, new: &Value, only_old: &str, only_new: &str| {
        for (format, report) in reports(old, new) {
            let line = report
                .lines()
                .find(|line| line.contains(only_old))
                .unwrap_or_else(|| panic!("{format}: no {only_old} in\n{report}"));
            let (before, after) = line.split_once(" → ").unwrap();
            assert!(
                before.contains(only_old) && !before.contains(only_new) && after.contains(only_new),
                "{format}\n{line}"
            );
        }
    };

    let scope = |end: &str| side("a", json!([{"kept": [format!("{long}{end}")]}]));
    told_apart(
        &scope(".read"),
        &scope(".admin"),
        "aaa.read\"",
        "aaa.admin\"",
    );
    let name = |end: &str| {
        let name = format!("{long}{end}");
        side(&name, json!([{&name: ["w"]}, {"kept": []}]))
    };
    let other = side(
        &format!("{long}.admin"),
        json!([{format!("{long}.admin"): ["w", "x"]}, {"kept": []}]),
    );
    told_apart(&name(".user"), &other, "aaa.user\"", "aaa.admin\"");
    // A rename, and one that needs a scope.
    let renamed = format!("{long}.new");
    let renamed = side(&renamed, json!([{&renamed: []}, {"kept": []}]));
    for (format, report) in reports(&renamed, &name(".old")) {
        let note = report.split_once("renamed: ").unwrap().1;
        let (old, new) = note.split_once(" is ").unwrap();
        assert!(
            new.contains("aaa.new\"") && old.contains("aaa.old\""),
            "{format}\n{report}"
        );
    }

    // Among many that are alike, the ones that are new come first.
    let scopes = |last: &str| {
        let mut scopes: Vec<String> = (10..40).map(|i| format!("{long}.{i}")).collect();
        scopes.push(format!("{long}.{last}"));
        side("a", json!([{"kept": scopes}]))
    };
    told_apart(
        &scopes("read"),
        &scopes("write"),
        "aaa.read\"",
        "aaa.write\"",
    );
    let names = |last: &str| {
        let names = (10..40).map(|i| format!("{long}.{i}"));
        let names = names.chain([format!("{long}.{last}")]);
        let security: Vec<Value> = names.map(|name| json!({name: []})).collect();
        side("a", security.into())
    };
    told_apart(&names("user"), &names("vip"), "aaa.user\"", "aaa.vip\"");
}

/// Cutting a long value or list never hides what is different.
#[test]
fn what_changed_is_shown_however_long_the_rest_is() {
    let long = "p".repeat(150);
    let side = |refresh: &str, scope: &str| {
        let flow = json!({
            "authorizationUrl": format!("https://a.example/{long}"),
            "tokenUrl": format!("https://a.example/{long}/token"),
            "refreshUrl": refresh,
            "scopes": {}
        });
        let mut scopes: Vec<String> = (10..40).map(|i| format!("s{i}")).collect();
        scopes.push(scope.into());
        one_operation(
            json!({"oauth": {"type": "oauth2", "flows": {"authorizationCode": flow}}}),
            json!([{"oauth": scopes}]),
        )
    };
    let shown = |old: &Value, new: &Value, expected: &str| {
        for (format, report) in reports(old, new) {
            assert!(report.contains(expected), "{format}\n{report}");
            assert!(!report.contains("tokenUrl"), "{format}\n{report}");
        }
    };
    shown(
        &side("a", "z"),
        &side("b", "z"),
        "scheme \"oauth\": \"flows.authorizationCode.refreshUrl\" \"a\" → \"b\"",
    );
    shown(
        &side(&format!("https://a.example/{long}?v=1"), "z"),
        &side(&format!("https://a.example/{long}?v=2"), "z"),
        &format!("refreshUrl\" \"…{0}?v=1\" → \"…{0}?v=2\"", "p".repeat(17)),
    );
    // One that only goes on.
    let longer = "p".repeat(400);
    shown(
        &side(&format!("{longer}1"), "z"),
        &side(&longer, "z"),
        &format!("refreshUrl\" \"…{0}1\" → \"…{0}\"", "p".repeat(20)),
    );
    shown(
        &side("a", "y"),
        &side("a", "z"),
        "\"oauth\" (\"y\", \"s10\", \"s11\", \"s12\", \"s13\", \"s14\", \"s15\", \"s16\", \"s17\", \"s18\", \
         21 more) → \"oauth\" (\"z\", \"s10\"",
    );
    let keys = |last: &str| {
        let names: Vec<String> = (10..40).map(|i| format!("k{i}")).collect();
        let security: Vec<Value> = names
            .iter()
            .map(String::as_str)
            .chain([last])
            .map(|name| json!({name: []}))
            .collect();
        one_operation(json!({}), security.into())
    };
    shown(&keys("y"), &keys("z"), "\"y\" or \"k10\" or \"k11\"");
    shown(
        &keys("y"),
        &keys("z"),
        "21 more → \"z\" or \"k10\" or \"k11\"",
    );
}

#[test]
fn a_definition_on_one_side_only_is_described() {
    let used = || json!([{"s": []}]);
    let key = one_operation(
        json!({"s": {"type": "apiKey", "in": "header", "name": "K"}}),
        used(),
    );
    for (other, expected) in [
        (json!({}), "scheme \"s\": not declared → "),
        (json!({"s": {}}), "scheme \"s\": no definition → "),
    ] {
        for (format, report) in reports(&one_operation(other, used()), &key) {
            let expected =
                format!("{expected}\"type\" \"apiKey\", \"in\" \"header\", \"name\" \"K\"");
            assert!(report.contains(&expected), "{format}\n{report}");
        }
    }
}

#[test]
fn every_format_says_that_the_limit_was_reached() {
    let side = |scopes: usize| {
        let scopes: Vec<String> = (0..scopes).map(|i| format!("s{i}")).collect();
        one_operation(json!({}), json!([{"key": scopes}]))
    };
    let expected = "; fails closed: comparison limit reached (512 schemes and scopes on each side)";
    for (format, report) in reports(&side(600), &side(599)) {
        assert!(
            report.contains(expected) && report.to_lowercase().contains("breaking"),
            "{format}\n{report}"
        );
    }
    for (format, report) in reports(&side(500), &side(499)) {
        assert!(!report.contains("limit"), "{format}\n{report}");
    }
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &side(600));
    let new = write_spec(&dir, "new.json", &side(599));
    for contract in ["1", "2"] {
        let change = &changes(&[&old, &new, "--contract", contract])[0];
        assert_eq!(change["details"]["fail_closed"], "requirement_limit");
        assert_eq!(change["kind"], "security_changed");
    }
}

/// An ID accepted for a webhook that inherits the document's requirement, or
/// for a renamed scheme, does not cover the same edit where it is Breaking.
#[test]
fn an_accepted_id_does_not_cover_a_worse_change() {
    let dir = tempfile::tempdir().unwrap();
    let bearer = json!({"type": "http", "scheme": "bearer"});
    let mtls = json!({"type": "mutualTLS"});
    let webhook = |inherits: bool, security: Value| {
        let mut operation = json!({"responses": {"200": {"description": "ok"}}});
        let mut spec = json!({
            "openapi": "3.1.0",
            "info": {"title": "T", "version": "1"},
            "components": {"securitySchemes": {"user": bearer, "mtls": mtls}}
        });
        if inherits {
            spec["security"] = security;
        } else {
            operation["security"] = security;
        }
        spec["webhooks"] = json!({"x": {"post": operation}});
        spec
    };
    let renamed = |names: &[&str], security: Value| {
        let schemes: serde_json::Map<String, Value> = names
            .iter()
            .map(|name| (name.to_string(), bearer.clone()))
            .collect();
        one_operation(schemes.into(), security)
    };
    let (one, two) = (json!([{"user": []}]), json!([{"user": []}, {"mtls": []}]));
    let before = json!([{"a": ["r", "w"]}]);
    let after = json!([{"b": ["r"]}]);
    for (row, mild, worse) in [
        (
            "inherited",
            [webhook(true, one.clone()), webhook(true, two.clone())],
            [webhook(false, one), webhook(false, two)],
        ),
        (
            "renamed",
            [
                renamed(&["a"], before.clone()),
                renamed(&["b"], after.clone()),
            ],
            [renamed(&["a"], before), renamed(&["a", "b"], after)],
        ),
    ] {
        let write = |name: &str, spec: &Value| write_spec(&dir, name, spec);
        let (old, new) = (write("old.json", &mild[0]), write("new.json", &mild[1]));
        let accepted = changes(&[&old, &new]);
        assert_ne!(accepted[0]["severity"], "breaking", "{row}");
        let accept = dir.path().join("accept.toml");
        fs::write(
            &accept,
            format!(
                "[[accept]]\nid = {}\nreason = \"known\"\n",
                accepted[0]["id"]
            ),
        )
        .unwrap();
        let (old, new) = (write("old.json", &worse[0]), write("new.json", &worse[1]));
        let args = [&old, &new, "--fail-on-breaking", "--accept"].map(|arg| arg as &str);
        let args = [&args[..], &[accept.to_str().unwrap()]].concat();
        assert_eq!(run(&args).status.code(), Some(3), "{row}");
        assert_eq!(changes(&[&old, &new])[0]["severity"], "breaking", "{row}");
    }
}

/// A path's operation and a webhook that inherit one change share what is said
/// of it, except for whose callers it is about.
#[test]
fn a_webhook_does_not_share_the_details_of_an_operation() {
    let side = |security: Value| {
        let mut spec = one_operation(json!({}), Value::Null);
        spec["security"] = security;
        let operation = spec["paths"]["/x"]["get"].as_object_mut().unwrap();
        operation.remove("security");
        spec["webhooks"] = json!({"x": {"post": operation}});
        spec
    };
    let (old, new) = (side(json!([{"a": []}])), side(json!([{"b": []}])));
    let dir = tempfile::tempdir().unwrap();
    let (old_path, new_path) = (
        write_spec(&dir, "old.json", &old),
        write_spec(&dir, "new.json", &new),
    );
    for contract in ["1", "2"] {
        let changes = changes(&[&old_path, &new_path, "--contract", contract]);
        let [operation, webhook] = &changes[..] else {
            panic!("{changes:?}");
        };
        assert_eq!(operation["severity"], "breaking", "{contract}");
        assert_eq!(operation["details"].get("inherited"), None, "{contract}");
        assert_eq!(webhook["severity"], "review", "{contract}");
        assert_eq!(webhook["details"]["inherited"], true, "{contract}");
        assert_ne!(operation["id"], webhook["id"], "{contract}");
    }
    let note = "a webhook that inherits the document's requirement";
    for (format, report) in reports(&old, &new) {
        if ["sarif", "github", "junit"].contains(&format) {
            let report = report.replace("&apos;", "'").replace("&#39;", "'");
            let of_webhook = report.split("webhooks/x").count();
            assert!(of_webhook > 1, "{format}: {report}");
            let notes = report.matches(note).count();
            assert!(notes > 0, "{format}: {report}");
            for (at, _) in report.match_indices(note) {
                let before = &report[..at];
                assert!(
                    before.rfind("webhooks/x") > before.rfind("`GET /x`"),
                    "{format}: {report}"
                );
            }
        }
    }
}

/// Operations that share a change also share its text in Markdown, and those
/// that share another one don't.
#[test]
fn markdown_tells_shared_changes_apart() {
    let side = |inherited: &str, own: &str| {
        let mut spec = one_operation(json!({}), Value::Null);
        spec["security"] = json!([{inherited: []}]);
        let inherits = json!({"get": {"responses": {}}});
        let has_own = json!({"get": {"security": [{own: []}], "responses": {}}});
        spec["paths"] = json!({"/a": inherits, "/b": has_own, "/c": inherits, "/d": has_own});
        spec
    };
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &side("one", "three"));
    let new = write_spec(&dir, "new.json", &side("two", "four"));
    let report = stdout(&[&old, &new]);
    for (path, detail) in [
        ("/a", "`one` → `two`"),
        ("/b", "`three` → `four`"),
        ("/c", "`one` → `two`"),
        ("/d", "`three` → `four`"),
    ] {
        let row = format!("| Security requirement changed | `GET {path}` | {detail}");
        assert!(report.contains(&row), "{row}\n{report}");
    }
}

#[test]
fn markdown_keeps_names_in_their_cell() {
    let dir = tempfile::tempdir().unwrap();
    let name = "a`b``c|d\re\r\nf";
    let mut new = one_operation(json!({}), json!([{name: ["`s`"]}]));
    new["paths"]["/x"]["get"]["parameters"] =
        json!([{"name": "p`q\rr", "in": "query", "schema": {"type": "string"}}]);
    let old = write_spec(&dir, "old.json", &one_operation(json!({}), json!([])));
    let new = write_spec(&dir, "new.json", &new);
    let report = stdout(&[&old, &new]);
    assert!(!report.contains('\r'), "{report:?}");
    for cell in [
        "| none → ``` a`b``c\\|d<br/>e<br/>f ``` (`` `s` ``) |",
        "| `` p`q<br/>r `` (query), optional |",
    ] {
        assert!(report.contains(cell), "{cell}\n{report}");
    }
}

/// `--include-auth` shows a scheme as it always did, and a reference to one
/// with the nearest description.
#[test]
fn authentication_lines_of_references_and_scalars() {
    let dir = tempfile::tempdir().unwrap();
    let long = "d".repeat(300);
    let path = dir.path().join("spec.yaml");
    fs::write(
        &path,
        format!(
            "openapi: 3.1.0
info: {{title: T, version: '1'}}
components:
  securitySchemes:
    number: {{type: apiKey, in: header, name: 1, description: 5}}
    target: {{type: http, scheme: bearer, description: theirs}}
    plain: {{$ref: '#/components/securitySchemes/target'}}
    own: {{$ref: '#/components/securitySchemes/target', description: mine}}
    through: {{$ref: '#/components/securitySchemes/own'}}
    long: {{type: mutualTLS, description: {long}}}
    short: {{$ref: '#/components/securitySchemes/long'}}
    nowhere: {{$ref: '#/components/securitySchemes/gone', description: lost}}
    round: {{$ref: '#/components/securitySchemes/round'}}
paths:
  /x: {{get: {{responses: {{'200': {{description: ok}}}}}}}}
"
        ),
    )
    .unwrap();
    let output = vimanam()
        .args([path.to_str().unwrap(), "--include-auth", "--no-report"])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    for line in [
        "* **number**: 5 (apiKey)\n",
        "* **target**: theirs (http)\n",
        "* **plain**: theirs (http)\n",
        "* **own**: mine (http)\n",
        "* **through**: mine (http)\n",
        &format!("* **long**: {long} (mutualTLS)\n"),
        &format!("* **short**: {}… (mutualTLS)\n", "d".repeat(200)),
        "* **nowhere**: lost (unknown)\n",
        "* **round**:  (unknown)\n",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

/// Each reference is followed once. Followed one by one, chains and circles of
/// this length take minutes.
#[test]
fn long_reference_chains_are_followed_once() {
    let dir = tempfile::tempdir().unwrap();
    let count = 30_000;
    let side = |last: Value, place: &str| {
        let mut schemes: serde_json::Map<String, Value> = (0..count)
            .map(|i| {
                let next = format!("#/components/securitySchemes/s{}", i + 1);
                (format!("s{i}"), json!({"$ref": next}))
            })
            .collect();
        schemes.insert(format!("s{count}"), last);
        schemes.insert(
            "key".into(),
            json!({"type": "apiKey", "in": place, "name": "K"}),
        );
        one_operation(schemes.into(), json!([{"s0": [], "key": []}]))
    };
    let key = |place: &str| json!({"type": "apiKey", "in": place, "name": "K"});
    let old = write_spec(&dir, "old.json", &side(key("header"), "header"));
    let new = write_spec(&dir, "new.json", &side(key("query"), "header"));
    assert_eq!(verdicts(&changes(&[&old, &new])), [("/x", "breaking")]);
    let circle = json!({"$ref": "#/components/securitySchemes/s0"});
    let old = write_spec(&dir, "old.json", &side(circle.clone(), "header"));
    let new = write_spec(&dir, "new.json", &side(circle, "query"));
    assert_eq!(verdicts(&changes(&[&old, &new])), [("/x", "breaking")]);
}
