use crate::common::vimanam;
use serde_json::Value;
const OLD: &str = "tests/fixtures/diff_old_oas3.json";
const NEW: &str = "tests/fixtures/diff_new_oas3.json";
fn run(extra: &[&str]) -> std::process::Output {
    vimanam()
        .args(["diff", OLD, NEW, "--format", "json"])
        .args(extra)
        .output()
        .unwrap()
}
#[test]
fn default_is_v2_and_explicit_v2_matches_bytes() {
    let default = run(&[]);
    let explicit = run(&["--contract", "2"]);
    assert_eq!(default.stdout, explicit.stdout);
    let document: Value = serde_json::from_slice(&default.stdout).unwrap();
    assert_eq!(document["schema_version"], 2);
    assert!(
        document["new"]["contract"]["entities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "type")
    );
    assert!(
        document["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["id"].as_str().unwrap().starts_with("vc2_"))
    );
    let breaking = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["severity"] == "breaking")
        .count();
    assert_eq!(document["summary"]["breaking"], breaking);
    let gated = run(&["--fail-on-breaking"]);
    assert_eq!(gated.status.code(), Some(if breaking > 0 { 3 } else { 0 }));
    assert_eq!(default.stdout, gated.stdout);
}
#[test]
fn explicit_v1_retains_legacy_envelope_and_ids() {
    let output = run(&["--contract", "1"]);
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["schema_version"], 1);
    assert!(
        document["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["id"].as_str().unwrap().starts_with("vc1_"))
    );
}
#[test]
fn invalid_contract_is_usage_error_and_report_file_matches_stdout() {
    assert_eq!(run(&["--contract", "3"]).status.code(), Some(2));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diff.json");
    let file = run(&["--report", "-o", path.to_str().unwrap()]);
    assert!(file.status.success());
    let stdout = run(&["--report"]);
    assert_eq!(std::fs::read(path).unwrap(), stdout.stdout);
    let document: Value = serde_json::from_slice(&stdout.stdout).unwrap();
    assert!(document["deltas"].is_object());
}

/// Swagger 2 keeps non-body parameter keywords and unmodelled schema keywords
/// in `extensions` `HashMap`s; v2 JSON used to serialize them in random key
/// order, so identical runs differed byte-for-byte.
#[test]
fn swagger_2_v2_json_is_byte_deterministic() {
    let spec = |page_type: &str| {
        serde_json::json!({
            "swagger": "2.0",
            "info": {"title": "Items", "version": "1"},
            "paths": {"/items": {"get": {
                "operationId": "listItems",
                "parameters": [
                    {"name": "page_token", "in": "query", "type": "string",
                     "format": "byte", "minLength": 1, "maxLength": 64,
                     "pattern": "^[a-z]+$", "default": "a", "x-order": 1},
                    {"name": "page_size", "in": "query", "type": page_type,
                     "format": "int32", "minimum": 1, "maximum": 100,
                     "default": 10, "multipleOf": 1, "x-order": 2}
                ],
                "responses": {"200": {"description": "ok", "schema": {
                    "$ref": "#/definitions/Page"}}}
            }}},
            "definitions": {"Page": {"type": "object", "properties": {
                "items": {"type": "array", "items": {"type": "string",
                    "readOnly": true, "minLength": 1, "maxLength": 9,
                    "pattern": "^x", "x-name": "Item", "uniqueItems": false}},
                "nextPageToken": {"type": "string", "readOnly": true,
                    "minLength": 1, "maxLength": 64, "pattern": "^[a-z]+$",
                    "x-name": "Token", "x-order": 3}
            }}}
        })
    };
    let dir = tempfile::tempdir().unwrap();
    let old = crate::common::write_spec(&dir, "old.json", &spec("integer"));
    let new = crate::common::write_spec(&dir, "new.json", &spec("number"));
    let run = || {
        vimanam()
            .args(["diff", &old, &new, "--format", "json"])
            .output()
            .unwrap()
            .stdout
    };
    let first = run();
    for _ in 0..7 {
        assert_eq!(first, run(), "v2 JSON differed between identical runs");
    }
    // Extension-derived keys serialize sorted.
    let document: Value = serde_json::from_slice(&first).unwrap();
    let argument = document["new"]["contract"]["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "argument" && e["name"] == "page_token")
        .unwrap();
    let keys: Vec<&String> = argument["attributes"]["schema"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
}

// --- OpenAPI 3.1 type arrays (#166) and response enum narrowing (#169) ---

const TYPE_ARRAY: &str = "tests/fixtures/type_array_nullable.json";

/// `(kind, native_kind, pointer, severity)` of one v2 change.
type ChangeRow = (String, String, String, String);

/// v2 JSON changes between the type-array fixture and an edited copy, plus the exit code under
/// `--fail-on-breaking`.
fn type_array_changes(edit: impl FnOnce(&mut Value)) -> (Vec<ChangeRow>, Option<i32>) {
    let dir = tempfile::tempdir().unwrap();
    let mut spec: Value =
        serde_json::from_str(&std::fs::read_to_string(TYPE_ARRAY).unwrap()).unwrap();
    edit(&mut spec);
    let new = dir.path().join("new.json");
    std::fs::write(&new, serde_json::to_string(&spec).unwrap()).unwrap();
    let output = vimanam()
        .args(["diff", TYPE_ARRAY])
        .arg(&new)
        .args(["--format", "json", "--fail-on-breaking"])
        .output()
        .unwrap();
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let changes = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                text(&c["kind"]),
                text(&c["native_kind"]),
                text(&c["native"]["pointer"]),
                text(&c["severity"]),
            )
        })
        .collect();
    (changes, output.status.code())
}

/// The directional facts about shared component `schema` (#181): reported
/// once at the type, with the reaching uses as context.
fn component_change<'a>(changes: &'a [ChangeRow], schema: &str) -> Vec<&'a ChangeRow> {
    let prefix = format!("/types/{schema}/");
    changes
        .iter()
        .filter(|c| c.1 == "component_schema_changed" && c.2.starts_with(&prefix))
        .collect()
}

#[test]
fn v2_type_array_reorder_and_duplicates_are_unchanged() {
    let (changes, code) = type_array_changes(|spec| {
        spec["components"]["schemas"]["Item"]["properties"]["key"]["type"] =
            serde_json::json!(["integer", "string"]);
        spec["components"]["schemas"]["Item"]["properties"]["count"]["type"] =
            serde_json::json!(["null", "integer"]);
    });
    assert_eq!(changes, vec![]);
    assert_eq!(code, Some(0));
}

#[test]
fn v2_type_array_null_follows_nullable_direction() {
    // Response: ["string", "null"] -> "string" is non-breaking.
    let (changes, code) = type_array_changes(|spec| {
        spec["components"]["schemas"]["Item"]["properties"]["label"]["type"] =
            serde_json::json!("string");
    });
    let response = component_change(&changes, "Item");
    assert_eq!(response.len(), 1, "{changes:?}");
    assert_eq!(response[0].0, "nullability_changed");
    assert_eq!(response[0].2, "/types/Item/properties/label/nullable");
    assert_eq!(response[0].3, "non_breaking");
    assert_eq!(code, Some(0));

    // Request: "string" -> ["string", "null"] is non-breaking too.
    let (changes, code) = type_array_changes(|spec| {
        spec["components"]["schemas"]["ItemInput"]["properties"]["note"]["type"] =
            serde_json::json!(["string", "null"]);
    });
    let request = component_change(&changes, "ItemInput");
    assert_eq!(request.len(), 1, "{changes:?}");
    assert_eq!(request[0].0, "nullability_changed");
    assert_eq!(request[0].3, "non_breaking");
    assert_eq!(code, Some(0));
}

#[test]
fn v2_response_enum_value_removed_is_not_breaking() {
    let (changes, code) = type_array_changes(|spec| {
        spec["components"]["schemas"]["Item"]["properties"]["state"]["enum"] =
            serde_json::json!(["active"]);
    });
    let response = component_change(&changes, "Item");
    assert_eq!(response.len(), 1, "{changes:?}");
    assert_eq!(response[0].0, "enum_value_removed");
    assert_eq!(response[0].3, "non_breaking");
    assert_eq!(code, Some(0));

    let (changes, code) = type_array_changes(|spec| {
        spec["components"]["schemas"]["ItemInput"]["properties"]["status"]["enum"] =
            serde_json::json!(["active"]);
    });
    let request = component_change(&changes, "ItemInput");
    assert_eq!(request.len(), 1, "{changes:?}");
    assert_eq!(request[0].0, "enum_value_removed");
    assert_eq!(request[0].3, "breaking");
    assert_eq!(code, Some(3));
}

#[test]
fn v2_whole_enum_keyword_follows_direction() {
    let drop = |schema: &'static str, field: &'static str| {
        move |spec: &mut Value| {
            spec["components"]["schemas"][schema]["properties"][field]
                .as_object_mut()
                .unwrap()
                .remove("enum");
        }
    };

    let (changes, code) = type_array_changes(drop("Item", "state"));
    let response = component_change(&changes, "Item");
    assert_eq!(response.len(), 1, "{changes:?}");
    assert_eq!(response[0].2, "/types/Item/properties/state/enum");
    assert_eq!(response[0].3, "review");
    assert_eq!(code, Some(0));

    let (changes, code) = type_array_changes(drop("ItemInput", "status"));
    let request = component_change(&changes, "ItemInput");
    assert_eq!(request.len(), 1, "{changes:?}");
    assert_eq!(request[0].2, "/types/ItemInput/properties/status/enum");
    assert_eq!(request[0].3, "non_breaking");
    assert_eq!(code, Some(0));
}

/// Pins the JSON shape of a whole-`enum` keyword change (`Location::Enum`):
/// target `other` at the `/enum` pointer, in both contract versions.
#[test]
fn dropped_request_enum_json_shape_in_v1_and_v2() {
    let dir = tempfile::tempdir().unwrap();
    let mut spec: Value =
        serde_json::from_str(&std::fs::read_to_string(TYPE_ARRAY).unwrap()).unwrap();
    spec["components"]["schemas"]["ItemInput"]["properties"]["status"]
        .as_object_mut()
        .unwrap()
        .remove("enum");
    let new = dir.path().join("new.json");
    std::fs::write(&new, serde_json::to_string(&spec).unwrap()).unwrap();
    let run = |contract: &str| -> Value {
        let output = vimanam()
            .args(["diff", TYPE_ARRAY])
            .arg(&new)
            .args(["--format", "json", "--contract", contract])
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let request_change = |document: &Value| -> Value {
        let matches: Vec<&Value> = document["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| {
                c["details"]["schema_change"]["pointer"] == "/properties/status/enum"
                    && (c["kind"] == "request_schema_changed"
                        || (c["native_kind"] == "component_schema_changed"
                            && c["details"]["direction"] == "request"))
            })
            .collect();
        assert_eq!(matches.len(), 1, "{document}");
        matches[0].clone()
    };

    let v2 = request_change(&run("2"));
    assert_eq!(v2["kind"], "constraint_changed");
    assert_eq!(v2["severity"], "non_breaking");
    assert_eq!(
        v2["native"]["pointer"],
        "/types/ItemInput/properties/status/enum"
    );
    assert_eq!(v2["details"]["component"], "ItemInput");
    assert_eq!(v2["uses"].as_array().map(Vec::len), Some(1));
    assert_eq!(v2["details"]["schema_change"]["target"], "other");
    assert_eq!(v2["details"]["schema_change"]["operation"], "removed");
    assert_eq!(v2["details"]["schema_change"]["member"], Value::Null);

    let v1 = request_change(&run("1"));
    assert_eq!(v1["kind"], "request_schema_changed");
    assert_eq!(v1["details"]["component"], "ItemInput");
    assert_eq!(v1["severity"], "non_breaking");
    assert_eq!(v1["details"]["schema_change"]["target"], "other");
    assert_eq!(v1["details"]["schema_change"]["operation"], "removed");
    assert_eq!(v1["details"]["schema_change"]["member"], Value::Null);
}

// --- #241: `same_edit_as` links type facts to component facts (CLI) ---

#[test]
fn v2_json_links_type_fact_to_component_fact_for_same_edit() {
    let old = serde_json::json!({
        "swagger": "2.0",
        "info": {"title": "Widgets", "version": "1"},
        "paths": {
            "/v1/widgets": {
                "post": {
                    "operationId": "createWidget",
                    "parameters": [{
                        "name": "body",
                        "in": "body",
                        "required": true,
                        "schema": {"$ref": "#/definitions/v1Widget"}
                    }],
                    "responses": {"200": {"description": "ok"}}
                }
            }
        },
        "definitions": {
            "v1Widget": {
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "color": {"type": "string"}
                }
            }
        }
    });
    let mut new = old.clone();
    new["definitions"]["v1Widget"]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("color");
    let dir = tempfile::tempdir().unwrap();
    let old_path = crate::common::write_spec(&dir, "a.json", &old);
    let new_path = crate::common::write_spec(&dir, "b.json", &new);

    let run = |extra: &[&str]| {
        vimanam()
            .args(["diff", &old_path, &new_path, "--format", "json"])
            .args(extra)
            .output()
            .unwrap()
    };
    let gated = run(&["--fail-on-breaking"]);
    assert_eq!(gated.status.code(), Some(3));
    let full = run(&[]);
    assert_eq!(full.stdout, gated.stdout);
    let document: Value = serde_json::from_slice(&full.stdout).unwrap();
    assert_eq!(document["summary"]["operations_changed"], 1);
    assert_eq!(document["summary"]["breaking"], 2);
    assert_eq!(document["summary"]["non_breaking"], 0);
    assert_eq!(document["summary"]["review"], 0);
    let changes = document["changes"].as_array().unwrap();
    let component = changes
        .iter()
        .find(|c| c["native_kind"] == "component_schema_changed")
        .unwrap();
    let surface = changes
        .iter()
        .find(|c| c["native_kind"] == "surface_changed")
        .unwrap();
    let component_id = component["id"].as_str().unwrap();
    assert_eq!(surface["same_edit_as"], serde_json::json!([component_id]));
    assert!(component.get("same_edit_as").is_none());
    assert!(
        surface["same_edit_as"]
            .as_array()
            .unwrap()
            .iter()
            .all(|id| id.as_str().unwrap().starts_with("vc2_"))
    );

    // v1 output has no `same_edit_as`.
    let v1 = run(&["--contract", "1"]);
    assert_ne!(v1.status.code(), Some(1));
    let v1_text = String::from_utf8(v1.stdout).unwrap();
    assert!(!v1_text.contains("same_edit_as"));
    let v1_document: Value = serde_json::from_str(&v1_text).unwrap();
    assert_eq!(v1_document["schema_version"], 1);

    // `--omit-surfaces` preserves the same `changes`, including the link.
    let omitted = run(&["--omit-surfaces"]);
    assert_eq!(omitted.status.code(), full.status.code());
    let omitted_document: Value = serde_json::from_slice(&omitted.stdout).unwrap();
    assert_eq!(omitted_document["surfaces_omitted"], Value::Bool(true));
    assert_eq!(omitted_document["changes"], document["changes"]);
    assert_eq!(
        omitted_document["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["native_kind"] == "surface_changed")
            .unwrap()["same_edit_as"],
        serde_json::json!([component_id])
    );
}

#[test]
fn v2_json_fail_closed_and_multi_edit_links() {
    // Fail-closed fixture: no change carries a link and no link targets an
    // unparsed/expansion-cut fact.
    let fixture = |name: &str| {
        format!(
            "{}/formal/refdiff/cases/r8-bad-def-oneside-resp.{name}.json",
            env!("CARGO_MANIFEST_DIR")
        )
    };
    let old_path = fixture("old");
    let new_path = fixture("new");
    let output = vimanam()
        .args(["diff", &old_path, &new_path, "--format", "json"])
        .output()
        .unwrap();
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    let changes = document["changes"].as_array().unwrap();
    assert!(
        changes
            .iter()
            .any(|c| c["native_kind"] == "unparsed_definition_changed")
    );
    assert!(changes.iter().all(|c| c.get("same_edit_as").is_none()));
    assert!(
        !serde_json::to_string(&document)
            .unwrap()
            .contains("same_edit_as")
    );
    assert_eq!(document["summary"]["breaking"], 2);
    assert_eq!(document["summary"]["review"], 1);
    let known: std::collections::BTreeMap<&str, &Value> = changes
        .iter()
        .map(|c| (c["id"].as_str().unwrap(), c))
        .collect();
    for change in changes {
        for target in change
            .get("same_edit_as")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let target = known[target.as_str().unwrap()];
            assert_ne!(target["native_kind"], "unparsed_definition_changed");
            assert_ne!(target["native_kind"], "expansion_cut");
        }
    }

    // 94-property synthetic shape: every surface fact links one-to-one to the
    // component fact with the same pointer; summary and exit gate unchanged.
    let properties: serde_json::Map<String, Value> = (0..94)
        .map(|i| (format!("p{i}"), serde_json::json!({"type": "string"})))
        .collect();
    let old = serde_json::json!({
        "swagger": "2.0",
        "info": {"title": "W", "version": "1"},
        "paths": {
            "/v1/widgets": {
                "post": {
                    "parameters": [{
                        "name": "body",
                        "in": "body",
                        "schema": {"$ref": "#/definitions/v1Widget"}
                    }],
                    "responses": {"200": {"description": "ok"}}
                }
            }
        },
        "definitions": {"v1Widget": {"type": "object", "properties": properties}}
    });
    let mut new = old.clone();
    new["definitions"]["v1Widget"]["properties"] = serde_json::json!({});
    let dir = tempfile::tempdir().unwrap();
    let old_path = crate::common::write_spec(&dir, "old94.json", &old);
    let new_path = crate::common::write_spec(&dir, "new94.json", &new);
    let output = vimanam()
        .args([
            "diff",
            &old_path,
            &new_path,
            "--format",
            "json",
            "--fail-on-breaking",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["summary"]["operations_changed"], 1);
    assert_eq!(document["summary"]["breaking"], 188);
    assert_eq!(document["summary"]["non_breaking"], 0);
    assert_eq!(document["summary"]["review"], 0);
    let changes = document["changes"].as_array().unwrap();
    let components: std::collections::BTreeMap<&str, &Value> = changes
        .iter()
        .filter(|c| c["native_kind"] == "component_schema_changed")
        .map(|c| (c["id"].as_str().unwrap(), c))
        .collect();
    let surfaces: Vec<_> = changes
        .iter()
        .filter(|c| c["native_kind"] == "surface_changed")
        .collect();
    assert_eq!(components.len(), 94);
    assert_eq!(surfaces.len(), 94);
    let mut linked_targets = std::collections::BTreeSet::new();
    for surface in &surfaces {
        let links = surface["same_edit_as"].as_array().unwrap();
        assert_eq!(links.len(), 1, "{surface}");
        let target_id = links[0].as_str().unwrap();
        assert_ne!(target_id, surface["id"].as_str().unwrap());
        assert!(linked_targets.insert(target_id.to_string()));
        let target = components[target_id];
        assert_eq!(target["subject"], surface["subject"]);
        assert_eq!(target["kind"], surface["kind"]);
        assert_eq!(target["native"]["pointer"], surface["native"]["pointer"]);
        assert_eq!(
            target["details"]["schema_change"]["pointer"],
            surface["details"]["pointer"]
        );
    }
    assert_eq!(linked_targets.len(), 94);
}
