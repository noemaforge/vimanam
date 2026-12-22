//! CLI coverage for `diff --report-descriptions`.
use crate::common::{DIFF_NEW, DIFF_OLD, vimanam};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run_diff(args: &[&str]) -> Output {
    vimanam().arg("diff").args(args).output().unwrap()
}

fn code(out: &Output) -> i32 {
    out.status.code().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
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

fn description_kind(kind: &str) -> bool {
    matches!(
        kind,
        "description_changed" | "enum_value_description_changed"
    )
}

fn issue_openapi_pair() -> (Value, Value) {
    let old = json!({
        "swagger": "2.0",
        "info": {"title": "Demo", "version": "1.0"},
        "paths": {
            "/v1/exports": {
                "post": {
                    "operationId": "CreateExport",
                    "parameters": [{"name": "body", "in": "body", "required": true, "schema": {"$ref": "#/definitions/v1ExportRequest"}}],
                    "responses": {"200": {"description": "OK", "schema": {"$ref": "#/definitions/v1ExportRequest"}}}
                }
            }
        },
        "definitions": {
            "v1SpecVersion": {
                "type": "string",
                "enum": ["SPEC_VERSION_UNSPECIFIED", "SPEC_VERSION_1_5", "SPEC_VERSION_1_6"],
                "default": "SPEC_VERSION_UNSPECIFIED",
                "description": " - SPEC_VERSION_UNSPECIFIED: Unset. The export uses 1.5.\n - SPEC_VERSION_1_5: Version 1.5. The default when no version is requested.\n - SPEC_VERSION_1_6: Version 1.6."
            },
            "v1ExportRequest": {
                "type": "object",
                "properties": {
                    "spec_version": {"$ref": "#/definitions/v1SpecVersion", "description": "Leave unset to take the default of 1.5."}
                }
            }
        }
    });
    let new = json!({
        "swagger": "2.0",
        "info": {"title": "Demo", "version": "1.0"},
        "paths": {
            "/v1/exports": {
                "post": {
                    "operationId": "CreateExport",
                    "parameters": [{"name": "body", "in": "body", "required": true, "schema": {"$ref": "#/definitions/v1ExportRequest"}}],
                    "responses": {"200": {"description": "OK", "schema": {"$ref": "#/definitions/v1ExportRequest"}}}
                }
            }
        },
        "definitions": {
            "v1SpecVersion": {
                "type": "string",
                "enum": ["SPEC_VERSION_UNSPECIFIED", "SPEC_VERSION_1_5", "SPEC_VERSION_1_6"],
                "default": "SPEC_VERSION_UNSPECIFIED",
                "description": " - SPEC_VERSION_UNSPECIFIED: Unset. The export uses 1.6.\n - SPEC_VERSION_1_5: Version 1.5.\n - SPEC_VERSION_1_6: Version 1.6. The default when no version is requested."
            },
            "v1ExportRequest": {
                "type": "object",
                "properties": {
                    "spec_version": {"$ref": "#/definitions/v1SpecVersion", "description": "Leave unset to take the default of 1.6."}
                }
            }
        }
    });
    (old, new)
}

fn issue_proto_pair() -> (&'static str, &'static str) {
    (
        r#"syntax = "proto3";
package demo.v1;

// SpecVersion describes export versions.
enum SpecVersion {
  // Unset. The export uses 1.5.
  SPEC_VERSION_UNSPECIFIED = 0;
  // Version 1.5. The default when no version is requested.
  SPEC_VERSION_1_5 = 1;
  // Version 1.6.
  SPEC_VERSION_1_6 = 2;
}

message ExportRequest {
  // Leave unset to take the default of 1.5.
  SpecVersion spec_version = 1;
}
"#,
        r#"syntax = "proto3";
package demo.v1;

// SpecVersion describes export versions.
enum SpecVersion {
  // Unset. The export uses 1.6.
  SPEC_VERSION_UNSPECIFIED = 0;
  // Version 1.5.
  SPEC_VERSION_1_5 = 1;
  // Version 1.6. The default when no version is requested.
  SPEC_VERSION_1_6 = 2;
}

message ExportRequest {
  // Leave unset to take the default of 1.6.
  SpecVersion spec_version = 1;
}
"#,
    )
}

fn parse_stdout(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|error| {
        panic!(
            "invalid JSON ({error}): {}\nstderr: {}",
            text(&out.stdout),
            text(&out.stderr)
        )
    })
}

#[test]
fn diff_report_descriptions_openapi_reproduction_json_markdown_omit_surfaces() {
    let dir = tempfile::tempdir().unwrap();
    let (old_value, new_value) = issue_openapi_pair();
    let old = write_value(dir.path(), "old.json", &old_value);
    let new = write_value(dir.path(), "new.json", &new_value);

    let off_md = run_diff(&[&old, &new]);
    assert_eq!(code(&off_md), 0);
    assert_eq!(
        text(&off_md.stdout),
        "# API Diff: Demo 1.0 → 1.0\n\n**Summary:** No changes.\n"
    );
    let off_json = run_diff(&[&old, &new, "--format", "json", "--omit-surfaces"]);
    assert_eq!(code(&off_json), 0);
    let off_doc = parse_stdout(&off_json);
    assert_eq!(off_doc["changes"], json!([]));
    assert_eq!(off_doc["summary"]["review"], 0);

    let full = run_diff(&[&old, &new, "--format", "json", "--report-descriptions"]);
    assert_eq!(code(&full), 0, "{}", text(&full.stderr));
    let full_doc = parse_stdout(&full);
    assert_eq!(full_doc["changes"].as_array().unwrap().len(), 4);
    assert_eq!(full_doc["summary"]["operations_changed"], 1);
    assert_eq!(full_doc["summary"]["breaking"], 0);
    assert_eq!(full_doc["summary"]["non_breaking"], 0);
    assert_eq!(full_doc["summary"]["review"], 4);
    assert!(full_doc["old"]["contract"].is_object());
    assert!(full_doc["new"]["contract"].is_object());
    for change in full_doc["changes"].as_array().unwrap() {
        assert!(description_kind(change["kind"].as_str().unwrap()));
        assert_eq!(change["severity"], "review");
        assert_eq!(change["impacts"], json!(["source"]));
        assert_eq!(change["native_kind"], "surface_changed");
        let uses = change["uses"].as_array().unwrap();
        assert_eq!(uses.len(), 2);
        for id in uses {
            let entity = full_doc["new"]["contract"]["entities"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entity| entity["id"] == *id)
                .unwrap();
            assert_eq!(entity["native"]["method"], "POST");
            assert_eq!(entity["native"]["path"], "/v1/exports");
        }
    }

    let omit = run_diff(&[
        &old,
        &new,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
    ]);
    assert_eq!(code(&omit), 0, "{}", text(&omit.stderr));
    let omit_doc = parse_stdout(&omit);
    assert_eq!(omit_doc["surfaces_omitted"], true);
    assert_eq!(omit_doc["changes"], full_doc["changes"]);
    assert_eq!(omit_doc["summary"], full_doc["summary"]);

    let md = run_diff(&[&old, &new, "--report-descriptions"]);
    assert_eq!(code(&md), 0, "{}", text(&md.stderr));
    let md = text(&md.stdout);
    assert!(
        md.contains("### Independent type, pagination, and description facts"),
        "{md}"
    );
    assert!(
        !md.contains("### Independent type and pagination facts"),
        "{md}"
    );
    assert!(
        md.contains("Operation-, service-, and enum-value description facts"),
        "{md}"
    );
    assert!(md.contains("**v2 summary:** 0 operations added, 0 removed, 1 changed; 0 breaking, 0 non-breaking, 4 to review"), "{md}");
    assert!(md.contains("enum value description changed"), "{md}");
    assert!(md.contains("description changed"), "{md}");
    assert!(
        md.contains("\"pointer\"&#58;\"/description\",\"before\"&#58;{\"present\"&#58;true"),
        "{md}"
    );
    assert!(md.contains("SPEC&#95;VERSION&#95;1&#95;5"), "{md}");
}

#[test]
fn diff_report_descriptions_protobuf_and_graphql_cli() {
    let dir = tempfile::tempdir().unwrap();
    let (old_proto_text, new_proto_text) = issue_proto_pair();
    let old_proto = write_text(dir.path(), "old.proto", old_proto_text);
    let new_proto = write_text(dir.path(), "new.proto", new_proto_text);

    let off = run_diff(&[&old_proto, &new_proto]);
    assert_eq!(code(&off), 0);
    assert_eq!(
        text(&off.stdout),
        "# Protocol Buffers / gRPC changes\n\nNo contract changes.\n"
    );
    let full = run_diff(&[
        &old_proto,
        &new_proto,
        "--format",
        "json",
        "--report-descriptions",
    ]);
    assert_eq!(code(&full), 0, "{}", text(&full.stderr));
    let full_doc = parse_stdout(&full);
    assert_eq!(full_doc["changes"].as_array().unwrap().len(), 4);
    assert_eq!(full_doc["summary"]["review"], 4);
    assert_eq!(full_doc["summary"]["operations_changed"], 0);
    assert!(
        full_doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|change| {
                description_kind(change["kind"].as_str().unwrap())
                    && change["native_kind"] == "DESCRIPTION_CHANGED"
                    && change["severity"] == "review"
            })
    );
    let omit = run_diff(&[
        &old_proto,
        &new_proto,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
    ]);
    let omit_doc = parse_stdout(&omit);
    assert_eq!(omit_doc["changes"], full_doc["changes"]);
    assert_eq!(omit_doc["summary"], full_doc["summary"]);
    let md = run_diff(&[&old_proto, &new_proto, "--report-descriptions"]);
    assert_eq!(code(&md), 0);
    let md = text(&md.stdout);
    assert!(md.contains("DESCRIPTION_CHANGED"), "{md}");
    assert!(md.contains("EnumValueDescriptionChanged"), "{md}");
    assert!(md.contains("demo.v1.SPEC_VERSION_UNSPECIFIED"), "{md}");
    assert!(md.contains("demo.v1.ExportRequest.spec_version"), "{md}");

    // GraphQL SDL description-only changes, Markdown/context and JSON parity.
    let old_gql_text = r#""""old query docs"""
type Query {
  """old item docs"""
  item(
    """old id docs"""
    id: ID!
  ): Item
}

"""old item type docs"""
type Item {
  """old name docs"""
  name: String
}

"""old color docs"""
enum Color {
  """old red docs"""
  RED
  BLUE
}

"""old directive docs"""
directive @tag("""old tag name docs""" name: String) on FIELD_DEFINITION
"#;
    let new_gql_text = old_gql_text.replace("old ", "new ");
    let old_gql = write_text(dir.path(), "old.graphql", old_gql_text);
    let new_gql = write_text(dir.path(), "new.graphql", &new_gql_text);
    let off = run_diff(&[&old_gql, &new_gql]);
    assert_eq!(code(&off), 0);
    assert_eq!(
        text(&off.stdout),
        "# GraphQL schema changes\n\nNo contract changes.\n\n"
    );
    let full = run_diff(&[
        &old_gql,
        &new_gql,
        "--format",
        "json",
        "--report-descriptions",
    ]);
    assert_eq!(code(&full), 0, "{}", text(&full.stderr));
    let full_doc = parse_stdout(&full);
    assert_eq!(full_doc["changes"].as_array().unwrap().len(), 9);
    assert_eq!(full_doc["summary"]["review"], 9);
    assert_eq!(full_doc["summary"]["operations_changed"], 1);
    let omit = run_diff(&[
        &old_gql,
        &new_gql,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
    ]);
    let omit_doc = parse_stdout(&omit);
    assert_eq!(omit_doc["changes"], full_doc["changes"]);
    assert_eq!(omit_doc["summary"], full_doc["summary"]);
    let md = run_diff(&[&old_gql, &new_gql, "--report-descriptions"]);
    let md = text(&md.stdout);
    assert!(md.contains("DESCRIPTION_CHANGED"), "{md}");
    assert!(md.contains("Query.item"), "{md}");
    assert!(md.contains("enum_value_description_changed"), "{md}");
    let context = run_diff(&[&old_gql, &new_gql, "--report-descriptions", "--context"]);
    assert_eq!(code(&context), 0, "{}", text(&context.stderr));
    let context_text = text(&context.stdout);
    assert!(
        context_text.contains("## Focused context"),
        "{context_text}"
    );
    assert!(context_text.contains("Query.item"), "{context_text}");

    // Non-vacuous GraphQL SDL vs introspection description diff.
    let introspection = json!({
        "__schema": {
            "queryType": {"name": "Query"},
            "types": [
                {
                    "kind": "OBJECT",
                    "name": "Query",
                    "description": "new query docs",
                    "fields": [{
                        "name": "item",
                        "description": "new item docs",
                        "args": [{
                            "name": "id",
                            "description": "new id docs",
                            "type": {"kind": "NON_NULL", "ofType": {"kind": "SCALAR", "name": "ID", "ofType": null}}
                        }],
                        "type": {"kind": "OBJECT", "name": "Item", "ofType": null}
                    }]
                },
                {
                    "kind": "OBJECT",
                    "name": "Item",
                    "description": "new item type docs",
                    "fields": [{
                        "name": "name",
                        "description": "new name docs",
                        "args": [],
                        "type": {"kind": "SCALAR", "name": "String", "ofType": null}
                    }]
                },
                {
                    "kind": "ENUM",
                    "name": "Color",
                    "description": "new color docs",
                    "enumValues": [
                        {"name": "RED", "description": "new red docs"},
                        {"name": "BLUE"}
                    ]
                },
                {"kind": "SCALAR", "name": "ID"},
                {"kind": "SCALAR", "name": "String"},
                {"kind": "SCALAR", "name": "Boolean"}
            ],
            "directives": [{
                "name": "tag",
                "description": "new directive docs",
                "locations": ["FIELD_DEFINITION"],
                "args": [{
                    "name": "name",
                    "description": "new tag name docs",
                    "type": {"kind": "SCALAR", "name": "String", "ofType": null}
                }]
            }]
        }
    });
    let intro = write_value(dir.path(), "new.introspection.json", &introspection);
    let old_intro_sdl = write_text(
        dir.path(),
        "old-intro.graphql",
        r#""""old query docs"""
type Query {
  """old item docs"""
  item("""old id docs""" id: ID!): Item
}

"""old item type docs"""
type Item {
  """old name docs"""
  name: String
}

"""old color docs"""
enum Color {
  """old red docs"""
  RED
  BLUE
}

"""old directive docs"""
directive @tag("""old tag name docs""" name: String) on FIELD_DEFINITION
"#,
    );
    let off = run_diff(&[
        &old_intro_sdl,
        &intro,
        "--format",
        "json",
        "--omit-surfaces",
    ]);
    assert_eq!(code(&off), 0, "{}", text(&off.stderr));
    let off_doc = parse_stdout(&off);
    assert_eq!(off_doc["changes"], json!([]));
    let on = run_diff(&[
        &old_intro_sdl,
        &intro,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
    ]);
    assert_eq!(code(&on), 0, "{}", text(&on.stderr));
    let on_doc = parse_stdout(&on);
    assert_eq!(on_doc["changes"].as_array().unwrap().len(), 9);
    assert_eq!(on_doc["summary"]["review"], 9);
}

#[test]
fn diff_report_descriptions_never_changes_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let (old_value, new_value) = issue_openapi_pair();
    let old = write_value(dir.path(), "old.json", &old_value);
    let new = write_value(dir.path(), "new.json", &new_value);
    for flags in [
        vec!["--fail-on-breaking"],
        vec!["--fail-on-breaking", "--report-descriptions"],
    ] {
        let mut args = vec![old.as_str(), new.as_str()];
        args.extend(flags);
        let out = run_diff(&args);
        assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    }

    let breaking_off = run_diff(&[DIFF_OLD, DIFF_NEW, "--fail-on-breaking"]);
    let breaking_on = run_diff(&[
        DIFF_OLD,
        DIFF_NEW,
        "--fail-on-breaking",
        "--report-descriptions",
    ]);
    assert_eq!(code(&breaking_off), 3);
    assert_eq!(code(&breaking_on), 3);
    assert!(text(&breaking_on.stdout).contains("description changed"));

    let (old_proto_text, new_proto_text) = issue_proto_pair();
    let old_proto = write_text(dir.path(), "old.proto", old_proto_text);
    let new_proto = write_text(dir.path(), "new.proto", new_proto_text);
    for scope in ["wire", "source", "all"] {
        let out = run_diff(&[
            &old_proto,
            &new_proto,
            "--report-descriptions",
            "--fail-on-breaking",
            "--breaking",
            scope,
        ]);
        assert_eq!(code(&out), 0, "{scope}: {}", text(&out.stderr));
    }
}

#[test]
fn diff_report_descriptions_requires_contract_2_before_output() {
    let dir = tempfile::tempdir().unwrap();
    let (old_value, new_value) = issue_openapi_pair();
    let old = write_value(dir.path(), "old.json", &old_value);
    let new = write_value(dir.path(), "new.json", &new_value);

    for (format, name) in [("json", "out.json"), ("markdown", "out.md")] {
        let output = dir.path().join(name);
        let out = run_diff(&[
            &old,
            &new,
            "--format",
            format,
            "--contract",
            "1",
            "--report-descriptions",
            "-o",
            output.to_str().unwrap(),
        ]);
        assert_eq!(code(&out), 1, "{format}: {}", text(&out.stderr));
        assert!(!output.exists(), "{format} output must not be created");
        assert!(
            text(&out.stderr).contains("--report-descriptions requires --contract 2"),
            "{}",
            text(&out.stderr)
        );
    }

    let output = dir.path().join("ok.md");
    let out = run_diff(&[
        &old,
        &new,
        "--report-descriptions",
        "-o",
        output.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    assert!(
        fs::read_to_string(&output)
            .unwrap()
            .contains("description changed")
    );

    // v1 output without the flag remains the legacy contract.
    let v1_md = run_diff(&[&old, &new, "--contract", "1"]);
    assert_eq!(code(&v1_md), 0);
    assert_eq!(
        text(&v1_md.stdout),
        "# API Diff: Demo 1.0 → 1.0\n\n**Summary:** No changes.\n"
    );
    let v1_json = run_diff(&[&old, &new, "--format", "json", "--contract", "1"]);
    assert_eq!(code(&v1_json), 0);
    let v1_doc = parse_stdout(&v1_json);
    assert_eq!(v1_doc["schema_version"], 1);
    assert_eq!(v1_doc["changes"], json!([]));
}

#[test]
fn diff_report_descriptions_accept_report_extension_and_gitref_flags() {
    let dir = tempfile::tempdir().unwrap();
    let (old_value, new_value) = issue_openapi_pair();
    let old = write_value(dir.path(), "old.json", &old_value);
    let new = write_value(dir.path(), "new.json", &new_value);

    let base = run_diff(&[
        &old,
        &new,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
    ]);
    let base_doc = parse_stdout(&base);
    let changes = base_doc["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 4);
    let field_fact = changes
        .iter()
        .find(|change| change["kind"] == "description_changed")
        .unwrap();
    let value_fact = changes
        .iter()
        .find(|change| change["kind"] == "enum_value_description_changed")
        .unwrap();
    let field_id = field_fact["id"].as_str().unwrap();
    let field_coordinate = field_fact["native"]["pointer"].as_str().unwrap();
    let value_id = value_fact["id"].as_str().unwrap();
    let accept = write_text(
        dir.path(),
        "accept.toml",
        &format!(
            "[[accept]]\nid = \"{value_id}\"\nreason = \"docs\"\n\n[[accept]]\nid = \"{field_id}\"\nreason = \"docs narrowed\"\ncoordinate = \"{field_coordinate}\"\n"
        ),
    );
    let accepted = run_diff(&[
        &old,
        &new,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
        "--accept",
        &accept,
        "--strict-accept",
    ]);
    assert_eq!(code(&accepted), 0, "{}", text(&accepted.stderr));
    let accepted_doc = parse_stdout(&accepted);
    assert_eq!(accepted_doc["summary"]["accepted"]["review"], 2);
    assert_eq!(
        accepted_doc["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|change| change["accepted"] == true)
            .count(),
        2
    );
    assert!(accepted_doc.get("warnings").is_none(), "{accepted_doc:#?}");

    let stale_id = format!("vc2_{}", "0".repeat(64));
    let stale_accept = write_text(
        dir.path(),
        "stale.toml",
        &format!("[[accept]]\nid = \"{stale_id}\"\nreason = \"stale\"\n"),
    );
    let stale = run_diff(&[
        &old,
        &new,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
        "--accept",
        &stale_accept,
        "--strict-accept",
    ]);
    assert_eq!(code(&stale), 1);
    let stale_doc = parse_stdout(&stale);
    assert_eq!(stale_doc["warnings"][0]["code"], "accept_stale");

    // --report deltas are unchanged by the flag.
    let deltas_off = parse_stdout(&run_diff(&[
        &old,
        &new,
        "--format",
        "json",
        "--omit-surfaces",
        "--report",
    ]));
    let deltas_on = parse_stdout(&run_diff(&[
        &old,
        &new,
        "--format",
        "json",
        "--omit-surfaces",
        "--report",
        "--report-descriptions",
    ]));
    assert_eq!(deltas_off["deltas"], deltas_on["deltas"]);

    // --include-extensions attaches metadata to operation-scoped description
    // facts only, without changing IDs, and adds its own fact for the changed
    // extension (#272).
    let ext_old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Ext", "version": "1"},
        "paths": {"/items": {"post": {
            "operationId": "create",
            "x-owner": "team-a",
            "description": "old op",
            "responses": {"200": {"description": "ok"}}
        }}},
        "components": {"schemas": {"Thing": {"type": "string", "description": "old thing"}}}
    });
    let ext_new = {
        let mut value = ext_old.clone();
        value["paths"]["/items"]["post"]["x-owner"] = json!("team-b");
        value["paths"]["/items"]["post"]["description"] = json!("new op");
        value["components"]["schemas"]["Thing"]["description"] = json!("new thing");
        value
    };
    let ext_old_path = write_value(dir.path(), "ext-old.json", &ext_old);
    let ext_new_path = write_value(dir.path(), "ext-new.json", &ext_new);
    let without_ext = parse_stdout(&run_diff(&[
        &ext_old_path,
        &ext_new_path,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
    ]));
    let with_ext = parse_stdout(&run_diff(&[
        &ext_old_path,
        &ext_new_path,
        "--format",
        "json",
        "--omit-surfaces",
        "--report-descriptions",
        "--include-extensions",
        "x-owner",
    ]));
    let stripped: Vec<Value> = with_ext["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] != "extension_changed")
        .map(|change| {
            let mut change = change.clone();
            change.as_object_mut().unwrap().remove("extensions");
            change
        })
        .collect();
    assert_eq!(without_ext["changes"], json!(stripped));
    let ext_changes = with_ext["changes"].as_array().unwrap();
    let op_fact = ext_changes
        .iter()
        .find(|change| change["native"]["method"] == "POST")
        .unwrap();
    assert_eq!(op_fact["extensions"]["before"]["x-owner"], "team-a");
    assert_eq!(op_fact["extensions"]["after"]["x-owner"], "team-b");
    let component_fact = ext_changes
        .iter()
        .find(|change| change["native"]["method"].is_null())
        .unwrap();
    assert!(component_fact.get("extensions").is_none());

    // --deprecation-notice-days Markdown renders description facts.
    let policy = run_diff(&[
        &old,
        &new,
        "--report-descriptions",
        "--deprecation-notice-days",
        "30",
    ]);
    assert_eq!(code(&policy), 0, "{}", text(&policy.stderr));
    let policy_text = text(&policy.stdout);
    assert!(
        policy_text.contains("Deprecation removal policy enabled"),
        "{policy_text}"
    );
    assert!(policy_text.contains("## Needs review (4)"), "{policy_text}");
    assert!(policy_text.contains("surface changed"), "{policy_text}");

    // Git-ref input with --report-descriptions.
    let git_ok = Command::new("git").arg("--version").output();
    if git_ok.is_ok_and(|output| output.status.success()) {
        let repo = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(repo.path())
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                text(&output.stderr)
            );
            output.stdout
        };
        git(&["init", "-q"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "commit.gpgsign", "false"]);
        let api = repo.path().join("api.json");
        fs::write(&api, serde_json::to_vec_pretty(&old_value).unwrap()).unwrap();
        git(&["add", "api.json"]);
        git(&["commit", "-qm", "old"]);
        git(&["tag", "old-ref"]);
        fs::write(&api, serde_json::to_vec_pretty(&new_value).unwrap()).unwrap();
        git(&["add", "api.json"]);
        git(&["commit", "-qm", "new"]);
        git(&["tag", "new-ref"]);
        let out = vimanam()
            .current_dir(repo.path())
            .args([
                "diff",
                "--from-ref",
                "old-ref",
                "--to-ref",
                "new-ref",
                "--spec",
                "api.json",
                "--format",
                "json",
                "--omit-surfaces",
                "--report-descriptions",
            ])
            .output()
            .unwrap();
        assert_eq!(code(&out), 0, "{}", text(&out.stderr));
        let doc = parse_stdout(&out);
        assert_eq!(doc["changes"], base_doc["changes"]);
        assert_eq!(doc["summary"], base_doc["summary"]);
        let paired = vimanam()
            .current_dir(repo.path())
            .args([
                "diff",
                "--from-ref",
                "old-ref",
                "--to-ref",
                "new-ref",
                "--from-spec",
                "api.json",
                "--to-spec",
                "api.json",
                "--format",
                "json",
                "--omit-surfaces",
                "--report-descriptions",
            ])
            .output()
            .unwrap();
        assert_eq!(code(&paired), 0, "{}", text(&paired.stderr));
        let paired_doc = parse_stdout(&paired);
        assert_eq!(paired_doc["changes"], base_doc["changes"]);
    }
}

#[test]
fn diff_report_descriptions_surface_rejected_and_help_man_completions() {
    let dir = tempfile::tempdir().unwrap();
    let (old_value, new_value) = issue_openapi_pair();
    let old = write_value(dir.path(), "old.json", &old_value);
    let _ = write_value(dir.path(), "new.json", &new_value);

    for args in [
        vec!["surface", old.as_str(), "--report-descriptions"],
        vec!["--report-descriptions", "surface", old.as_str()],
    ] {
        let out = vimanam().args(&args).output().unwrap();
        assert_eq!(code(&out), 2, "{args:?}: {}", text(&out.stderr));
    }

    let help = vimanam().args(["diff", "--help"]).output().unwrap();
    assert_eq!(code(&help), 0);
    assert!(text(&help.stdout).contains("--report-descriptions"));

    let man_dir = tempfile::tempdir().unwrap();
    let man = vimanam()
        .args(["man", "--out-dir", man_dir.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(code(&man), 0, "{}", text(&man.stderr));
    let diff_man = fs::read_to_string(man_dir.path().join("vimanam-diff.1")).unwrap();
    assert!(
        diff_man.contains("--report-descriptions")
            || diff_man.contains(r"\-\-report\-descriptions"),
        "{diff_man}"
    );
    let surface_man = fs::read_to_string(man_dir.path().join("vimanam-surface.1")).unwrap();
    assert!(
        !surface_man.contains("report-descriptions"),
        "{surface_man}"
    );
    let surface_help = vimanam().args(["surface", "--help"]).output().unwrap();
    assert!(!text(&surface_help.stdout).contains("--report-descriptions"));

    for shell in ["bash", "zsh", "fish", "nushell", "elvish", "powershell"] {
        let out = vimanam().args(["completions", shell]).output().unwrap();
        assert_eq!(code(&out), 0, "{shell}");
        let script = text(&out.stdout);
        let token = if shell == "fish" {
            "-l report-descriptions"
        } else {
            "--report-descriptions"
        };
        assert!(script.contains(token), "{shell}: missing {token}");
    }
}

#[test]
fn diff_report_descriptions_default_byte_identity() {
    let golden = fs::read_to_string("tests/fixtures/diff_expected.md").unwrap();
    let default = run_diff(&[DIFF_OLD, DIFF_NEW]);
    assert_eq!(code(&default), 0);
    assert!(
        text(&default.stdout).starts_with(&golden),
        "{}",
        text(&default.stdout)
    );
    let golden_report = fs::read_to_string("tests/fixtures/diff_expected_report.md").unwrap();
    let report = run_diff(&[DIFF_OLD, DIFF_NEW, "--report"]);
    assert_eq!(code(&report), 0);
    assert!(text(&report.stdout).starts_with(&golden_report));
    assert!(!text(&default.stdout).contains("description changed"));

    let dir = tempfile::tempdir().unwrap();
    let (old_value, new_value) = issue_openapi_pair();
    let old = write_value(dir.path(), "old.json", &old_value);
    let new = write_value(dir.path(), "new.json", &new_value);
    let description_only = run_diff(&[&old, &new]);
    assert_eq!(
        text(&description_only.stdout),
        "# API Diff: Demo 1.0 → 1.0\n\n**Summary:** No changes.\n"
    );
    let json = parse_stdout(&run_diff(&[&old, &new, "--format", "json"]));
    assert_eq!(json["changes"], json!([]));
    assert_eq!(json["summary"]["review"], 0);
    assert_eq!(json["summary"]["operations_changed"], 0);
    // Surfaces match the standalone `surface` subcommand.
    let surface_old = vimanam().args(["surface", &old]).output().unwrap();
    assert_eq!(code(&surface_old), 0);
    let surface_doc = parse_stdout(&surface_old);
    assert_eq!(json["old"]["contract"], surface_doc["contract"]);
    assert!(
        json["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|change| change["kind"] != "description_changed"
                && change["kind"] != "enum_value_description_changed")
    );
}
