//! OpenAPI 3.1 read as 3.1 (#167): webhooks, boolean schemas, local pointer
//! targets, `$ref` siblings, and the document metadata 3.1 adds.
use crate::common::{load_json, vimanam, write_spec};
use serde_json::{Value, json};

const WEBHOOKS_ONLY: &str = "tests/fixtures/openapi31_webhooks_only.json";
const COMPONENTS_ONLY: &str = "tests/fixtures/openapi31_components_only.json";
const BOOLEANS: &str = "tests/fixtures/openapi31_booleans.json";
const DEFS: &str = "tests/fixtures/openapi31_defs.json";
const REF_SIBLINGS: &str = "tests/fixtures/openapi31_ref_siblings.json";
const METADATA: &str = "tests/fixtures/openapi31_metadata.json";

fn run(args: &[&str]) -> (String, i32) {
    let output = vimanam().args(args).output().unwrap();
    (
        String::from_utf8(output.stdout).unwrap(),
        output.status.code().unwrap(),
    )
}

/// Stdout and stderr together: diagnostics are errors on stderr.
fn run_both(args: &[&str]) -> (String, i32) {
    let output = vimanam().args(args).output().unwrap();
    (
        format!(
            "{}{}",
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap()
        ),
        output.status.code().unwrap(),
    )
}

fn diff_json(old: &str, new: &str, contract: &str) -> Value {
    let (stdout, _) = run(&["diff", old, new, "--format", "json", "--contract", contract]);
    serde_json::from_str(&stdout).unwrap()
}

// ── webhooks ────────────────────────────────────────────────────────────────

#[test]
fn a_webhooks_only_document_renders_its_webhooks() {
    let (stdout, code) = run(&[WEBHOOKS_ONLY, "--detail", "standard"]);
    assert_eq!(code, 0, "{stdout}");
    // A webhook renders as an operation under its tag's service, with the
    // identity line `METHOD webhooks/NAME`.
    assert!(stdout.contains("## pets"), "{stdout}");
    assert!(
        stdout.contains("**Operation:** POST webhooks/newPet"),
        "{stdout}"
    );
    // §4.8.1 gives `webhooks` no Specification Extensions clause, so an `x-`
    // key is a webhook named `x-newPet`, not metadata.
    assert!(
        stdout.contains("**Operation:** POST webhooks/x-newPet"),
        "{stdout}"
    );
    // The untagged `x-newPet` webhook is attributed to the default service and
    // counted as untagged in the hygiene report.
    assert!(stdout.contains("Untagged (no service tag) | 1"), "{stdout}");
}

#[test]
fn a_components_only_document_is_not_an_error() {
    let (stdout, code) = run(&[COMPONENTS_ONLY, "--detail", "full", "--include-schemas"]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("# Components only"), "{stdout}");
    // No operations: the title and version still render.
    assert!(stdout.contains("API Version: 1.0.0"), "{stdout}");
}

#[test]
fn the_operation_selector_accepts_a_webhook_identity() {
    let (stdout, code) = run(&[
        WEBHOOKS_ONLY,
        "--operation",
        "POST webhooks/newPet",
        "--detail",
        "basic",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{stdout}");
    assert!(
        stdout.contains("**Operation:** POST webhooks/newPet"),
        "{stdout}"
    );
    assert!(!stdout.contains("x-newPet"), "{stdout}");
}

#[test]
fn an_unmatched_webhook_selector_suggests_the_identity() {
    let (stdout, code) = run_both(&[
        WEBHOOKS_ONLY,
        "--operation",
        "POST /webhooks/newPet",
        "--detail",
        "basic",
    ]);
    assert_eq!(code, 1, "{stdout}");
    assert!(
        stdout.contains("did you mean \"POST webhooks/newPet\""),
        "{stdout}"
    );
}

/// `POST /a` with a body (request) or a 200 response schema, plus the same
/// schema as a webhook body or response.
fn requiredness_spec(webhook: bool, body: bool, required: bool) -> Value {
    let schema = json!({
        "type": "object",
        "properties": {"id": {"type": "string"}},
        "required": if required { json!(["id"]) } else { json!([]) }
    });
    let operation = if body {
        json!({
            "requestBody": {"content": {"application/json": {"schema": schema}}},
            "responses": {"200": {"description": "ok"}}
        })
    } else {
        json!({
            "responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": schema}}}}
        })
    };
    let mut spec = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"}
    });
    if webhook {
        spec["webhooks"] = json!({"event": {"post": operation}});
    } else {
        spec["paths"] = json!({"/a": {"post": operation}});
    }
    spec
}

fn requiredness_severity(
    webhook: bool,
    body: bool,
    old_required: bool,
    new_required: bool,
) -> String {
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(
        &dir,
        "old.json",
        &requiredness_spec(webhook, body, old_required),
    );
    let new = write_spec(
        &dir,
        "new.json",
        &requiredness_spec(webhook, body, new_required),
    );
    let document = diff_json(&old, &new, "1");
    document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["details"]["schema_change"]["pointer"] == json!("/required/id"))
        .unwrap_or_else(|| panic!("no /required/id record: {document}"))["severity"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_webhook_body_is_response_directional() {
    // A `required` member added narrows what the consumer must send, so for a
    // provider-written webhook body it is Non-breaking; the same change in a
    // path request body is Breaking.
    assert_eq!(requiredness_severity(false, true, false, true), "breaking");
    assert_eq!(
        requiredness_severity(true, true, false, true),
        "non_breaking"
    );
}

#[test]
fn a_webhook_response_is_request_directional() {
    // A `required` member removed from a path response is Breaking (clients
    // relied on it); the same change in a consumer-sent webhook response is
    // Non-breaking.
    assert_eq!(requiredness_severity(false, false, true, false), "breaking");
    assert_eq!(
        requiredness_severity(true, false, true, false),
        "non_breaking"
    );
}

/// `Shared` reached from a path response, from a webhook body, and (when
/// `path_body`) from the path request body too.
fn shared_spec(path_body: bool) -> Value {
    let mut operation = json!({
        "operationId": "createPet",
        "responses": {"200": {"description": "ok",
            "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Shared"}}}}}
    });
    if path_body {
        operation["requestBody"] = json!({"content": {"application/json":
            {"schema": {"$ref": "#/components/schemas/Shared"}}}});
    }
    json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {"/pets": {"post": operation}},
        "webhooks": {"petCreated": {"post": {
            "requestBody": {"content": {"application/json":
                {"schema": {"$ref": "#/components/schemas/Shared"}}}},
            "responses": {"200": {"description": "Acknowledged"}}
        }}},
        "components": {"schemas": {"Shared": {
            "type": "object",
            "properties": {"id": {"type": "string"}, "kind": {"type": "string"}}
        }}}
    })
}

/// The v2 facts of `Shared` widened, for `path_body` or not.
fn shared_facts(path_body: bool) -> Vec<Value> {
    let old = shared_spec(path_body);
    let mut new = old.clone();
    new["components"]["schemas"]["Shared"]["properties"]["id"]["type"] = json!("integer");
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &old);
    let new = write_spec(&dir, "new.json", &new);
    let document = diff_json(&old, &new, "2");
    document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["details"]["component"] == json!("Shared"))
        .cloned()
        .collect()
}

#[test]
fn a_component_reached_by_a_path_response_and_a_webhook_body_is_one_fact() {
    let facts = shared_facts(false);
    // Direction, not use count, decides how many records a component change
    // produces: the path response and the webhook body are both responses.
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_eq!(facts[0]["details"]["direction"], json!("response"));
    let uses = facts[0]["uses"].as_array().unwrap();
    assert_eq!(uses.len(), 2, "{facts:#?}");
}

#[test]
fn a_component_reached_in_both_directions_is_two_facts() {
    // A path request body reaches `Shared` request-directionally while the
    // path response and the webhook body reach it response-directionally: two
    // facts, distinguished by direction rather than by the number of uses.
    let facts = shared_facts(true);
    let mut directions: Vec<&str> = facts
        .iter()
        .map(|fact| fact["details"]["direction"].as_str().unwrap())
        .collect();
    directions.sort_unstable();
    assert_eq!(directions, ["request", "response"], "{facts:#?}");
    assert_eq!(facts.len(), 2, "{facts:#?}");
}

#[test]
fn a_renamed_webhook_is_a_removal_plus_an_addition() {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "webhooks": {"v1": {"post": {"operationId": "event", "responses": {"200": {"description": "ok"}}}}}
    });
    let new = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "webhooks": {"v2": {"post": {"operationId": "event", "responses": {"200": {"description": "ok"}}}}}
    });
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &old);
    let new = write_spec(&dir, "new.json", &new);
    // Markdown and v2 JSON pair path moves; a webhook keeps its exact identity,
    // so a rename is never a move even though the operationId is shared.
    let kinds: Vec<String> = diff_json(&old, &new, "2")["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["kind"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(kinds, ["operation_removed", "operation_added"], "{kinds:?}");
}

#[test]
fn split_tree_webhook_filenames_have_no_separator() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("tree");
    let (stdout, code) = run(&[
        WEBHOOKS_ONLY,
        "--split",
        "endpoint",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{stdout}");
    let mut names: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(out.join("endpoints")).unwrap() {
        names.push(entry.unwrap().file_name().to_string_lossy().into_owned());
    }
    assert!(!names.is_empty(), "{names:?}");
    for name in &names {
        assert!(
            !name.contains('/') && !name.contains('\\'),
            "{name} has a separator"
        );
    }
    // Stable across runs: the same input produces the same file names.
    let second = dir.path().join("tree2");
    let (stdout, code) = run(&[
        WEBHOOKS_ONLY,
        "--split",
        "endpoint",
        "-o",
        second.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{stdout}");
    let mut again: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(second.join("endpoints")).unwrap() {
        again.push(entry.unwrap().file_name().to_string_lossy().into_owned());
    }
    assert_eq!(names, again);
}

#[test]
fn stats_and_the_report_count_webhook_endpoints() {
    let (stdout, code) = run(&[WEBHOOKS_ONLY, "--stats"]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("pets"), "{stdout}");
    assert!(stdout.contains("TOTAL             2"), "{stdout}");
    let (stdout, code) = run(&[WEBHOOKS_ONLY, "--detail", "basic"]);
    assert_eq!(code, 0, "{stdout}");
    // Two webhooks are two endpoints, and the report counts both.
    assert!(
        stdout.contains("**2 endpoints** across **1 service**"),
        "{stdout}"
    );
}

// ── boolean schemas ─────────────────────────────────────────────────────────

#[test]
fn booleans_parse_and_render_as_any_and_never() {
    let (stdout, code) = run(&[
        BOOLEANS,
        "--detail",
        "full",
        "--include-schemas",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{stdout}");
    // The roots the renderer walks: a boolean component, a media-type schema
    // and a response schema.
    assert!(stdout.contains("| `BoolComponent` | any |"), "{stdout}");
    assert!(stdout.contains("| `(request body)` | any |"), "{stdout}");
    assert!(stdout.contains("| `(response body)` | never |"), "{stdout}");
    // …and the positions inside one: properties, items and compositions.
    assert!(stdout.contains("| `Everything.a` | any |"), "{stdout}");
    assert!(stdout.contains("| `Everything[1+]` | any |"), "{stdout}");
    assert!(
        stdout.contains("| `Everything.allOf[0]` | any |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `Everything.oneOf[0]` | never |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `Everything.anyOf[0]` | any |"),
        "{stdout}"
    );
}

#[test]
fn a_boolean_schema_round_trips_through_the_spec_json() {
    // `true` is not rewritten as `{}` anywhere the renderer or the differ reads
    // it: a document that is byte-identical to itself reports nothing.
    let (stdout, code) = run(&[
        "diff",
        BOOLEANS,
        BOOLEANS,
        "--format",
        "json",
        "--contract",
        "1",
    ]);
    assert_eq!(code, 0, "{stdout}");
    let document: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(document["changes"], json!([]), "{document:#?}");
}

#[test]
fn a_boolean_schema_selection_cannot_be_descended_into() {
    let (stdout, code) = run_both(&[BOOLEANS, "--schema-field", "BoolComponent#/properties/a"]);
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("boolean schema"), "{stdout}");
    assert!(stdout.contains("Cannot descend"), "{stdout}");
    // The boolean itself is a legal standalone selection.
    let (stdout, code) = run(&[BOOLEANS, "--schema", "BoolComponent", "--no-report"]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("| `BoolComponent` | any |"), "{stdout}");
}

// ── pointer targets ────────────────────────────────────────────────────────

#[test]
fn a_pointer_target_is_reported_once_per_reaching_use() {
    let old = load_json(DEFS);
    let mut new = old.clone();
    new["$defs"]["Pet"]["properties"]["id"]["type"] = json!("integer");
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &old);
    let new = write_spec(&dir, "new.json", &new);
    let document = diff_json(&old, &new, "1");
    let records: Vec<(&str, &str)> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            (
                change["details"]["schema_change"]["pointer"]
                    .as_str()
                    .unwrap(),
                change["details"]["component"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        records,
        [("/properties/id/type", "/$defs/Pet")],
        "{document:#?}"
    );
    // A pointer target is not an entity: no v2 fact is attributed to it, and
    // the fact's subject is the argument that reaches it.
    let document = diff_json(&old, &new, "2");
    let facts: Vec<&Value> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["details"]["component"] == json!("/$defs/Pet"))
        .collect();
    assert_eq!(facts.len(), 1, "{document:#?}");
    assert_eq_subject_is_argument(facts[0]);
    assert_eq!(facts[0]["native"]["path"], json!(null), "{facts:#?}");
    assert_eq!(
        facts[0]["native"]["pointer"],
        json!("/$defs/Pet/properties/id/type")
    );
}

fn assert_eq_subject_is_argument(fact: &Value) {
    // The subject is the body argument of `POST /pets`, whose entity id is
    // resolved from the surface; a type entity would be `ve2_` of `/types/…`.
    let subject = fact["subject"].as_str().unwrap();
    assert!(subject.starts_with("ve2_"), "{fact:#?}");
    assert_eq!(fact["kind"], json!("field_type_changed"));
}

#[test]
fn an_unescaped_component_path_is_a_pointer_and_an_escaped_one_is_the_component() {
    let old = load_json(DEFS);
    let mut new = old.clone();
    // `#/components/schemas/a~1b` is the component `a/b`.
    new["components"]["schemas"]["a/b"]["type"] = json!("number");
    // `#/components/schemas/a/b` is the pointer `/components/schemas/a/b`.
    new["components"]["schemas"]["a"]["b"]["type"] = json!("integer");
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &old);
    let new = write_spec(&dir, "new.json", &new);
    let document = diff_json(&old, &new, "1");
    let components: Vec<&str> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|change| change["details"]["component"].as_str())
        .collect();
    assert!(components.contains(&"a/b"), "{document:#?}");
    assert!(
        components.contains(&"/components/schemas/a/b"),
        "{document:#?}"
    );
}

#[test]
fn a_pointer_that_resolves_to_nothing_stays_literal() {
    let spec = |ty: &str| {
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"post": {"responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": {
                    "$ref": "#/$defs/Missing",
                    "properties": {"id": {"type": ty}}
                }}}}}}}}
        })
    };
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &spec("string"));
    let new = write_spec(&dir, "new.json", &spec("integer"));
    let document = diff_json(&old, &new, "1");
    let records: Vec<(&str, Option<&str>)> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            (
                change["details"]["schema_change"]["pointer"]
                    .as_str()
                    .unwrap(),
                change["details"]["component"].as_str(),
            )
        })
        .collect();
    // The reference is compared as written, at the use.
    assert_eq!(records, [("/properties/id/type", None)], "{document:#?}");
}

// ── `$ref` siblings ────────────────────────────────────────────────────────

#[test]
fn ref_siblings_override_the_target_description() {
    let (stdout, code) = run(&[
        REF_SIBLINGS,
        "--detail",
        "full",
        "--include-schemas",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{stdout}");
    // The Reference Object's description wins over the target's.
    assert!(stdout.contains("No such pet"), "{stdout}");
    // A Schema Object holding `$ref` applies its siblings in addition to the
    // target: the use site shows the overridden description.
    assert!(stdout.contains("The pet to create"), "{stdout}");
}

#[test]
fn a_ref_sibling_that_narrows_is_compared_at_the_reference() {
    let old = load_json(REF_SIBLINGS);
    let mut new = old.clone();
    // `required` beside a schema `$ref` narrows the referenced schema.
    new["paths"]["/pets"]["post"]["requestBody"]["content"]["application/json"]["schema"]["required"] =
        json!(["name", "id"]);
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &old);
    let new = write_spec(&dir, "new.json", &new);
    let document = diff_json(&old, &new, "1");
    let records: Vec<&str> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            change["details"]["schema_change"]["pointer"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(records, ["/required/id"], "{document:#?}");
}

// ── metadata ───────────────────────────────────────────────────────────────

#[test]
fn document_metadata_and_path_item_servers_render() {
    let (stdout, code) = run(&[METADATA, "--detail", "basic", "--no-report"]);
    assert_eq!(code, 0, "{stdout}");
    // `info.summary` sits beside the title and description.
    assert!(
        stdout.contains("Everything the Info Object can say"),
        "{stdout}"
    );
    // An SPDX identifier is a licence expression, not a URL.
    assert!(stdout.contains("License: Apache-2.0"), "{stdout}");
    // The dialect in effect is stated.
    assert!(
        stdout.contains("JSON Schema dialect: https://json-schema.org/draft/2020-12/schema"),
        "{stdout}"
    );
    // A Path Item's own `servers` override the root servers for its operations.
    assert!(
        stdout.contains("**Server:** https://pets.example.com/v2"),
        "{stdout}"
    );
    assert!(
        !stdout.contains("**Server:** https://api.example.com/v2"),
        "{stdout}"
    );
}

#[test]
fn the_removal_policy_reads_webhook_evidence() {
    // A removed webhook that was deprecated is a *supported* removal: the
    // policy's local evidence is keyed by the webhook's identity, so the fact
    // is Needs review rather than Breaking.
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "webhooks": {"ev": {"post": {"deprecated": true,
            "responses": {"200": {"description": "ok"}}}}}
    });
    let new = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"}
    });
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &old);
    let new = write_spec(&dir, "new.json", &new);
    let document = diff_json(&old, &new, "2");
    let removed = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["kind"] == json!("operation_removed"))
        .expect("operation_removed");
    assert_eq!(removed["severity"], json!("breaking"));
    let (stdout, code) = run(&[
        "diff",
        &old,
        &new,
        "--deprecation-notice-days",
        "30",
        "--old-snapshot-date",
        "2020-01-01",
        "--evaluation-date",
        "2020-02-01",
        "--format",
        "json",
        "--contract",
        "2",
    ]);
    assert_eq!(code, 0, "{stdout}");
    let document: Value = serde_json::from_str(&stdout).unwrap();
    let removed = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["kind"] == json!("operation_removed"))
        .expect("operation_removed");
    assert_eq!(removed["severity"], json!("review"), "{document:#?}");
}

#[test]
fn the_hygiene_report_counts_duplicate_operation_ids_across_surfaces() {
    let spec = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {"/p": {"post": {"operationId": "event",
            "responses": {"200": {"description": "ok"}}}}},
        "webhooks": {"ev": {"post": {"operationId": "event",
            "responses": {"200": {"description": "ok"}}}}}
    });
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "dup.json", &spec);
    let (stdout, code) = run(&[&path, "--detail", "basic"]);
    assert_eq!(code, 0, "{stdout}");
    assert!(
        stdout.contains("| Duplicate operationIds | 1 |"),
        "{stdout}"
    );
    assert!(stdout.contains("- `event`"), "{stdout}");
    assert!(stdout.contains("`POST webhooks/ev`"), "{stdout}");
}
