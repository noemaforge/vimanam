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
const KEYWORDS: &str = "tests/fixtures/openapi31_keywords.json";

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
    // A boolean `additionalProperties` renders where the table renders (Q-3).
    assert!(
        stdout.contains("| `Everything.*` | never | - | No additional properties |"),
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

// ── 2020-12 keywords ────────────────────────────────────────────────────────

#[test]
fn const_prefix_items_and_examples_render() {
    let (stdout, code) = run(&[
        KEYWORDS,
        "--detail",
        "full",
        "--include-schemas",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("Always `\"widget\"`"), "{stdout}");
    assert!(
        stdout.contains("| `Thing.point[0]` | string | - | - |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `Thing.point[1]` | integer | - | - |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `Thing.point[2+]` | never | - | - |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `Thing.named.*` | string | - | matches /^x-/ |"),
        "{stdout}"
    );
    assert!(stdout.contains("Examples: [\"a\",\"b\"]"), "{stdout}");
    // An object-shaped `examples` parses, renders and round-trips (B-1).
    assert!(
        stdout.contains("Examples: {\"Example1\":{\"value\":{\"a\":1}}}"),
        "{stdout}"
    );
}

#[test]
fn const_prefix_items_and_examples_diff_in_both_contracts() {
    let old = load_json(KEYWORDS);
    let mut new = old.clone();
    new["components"]["schemas"]["Thing"]["properties"]["kind"]["const"] = json!("gadget");
    new["components"]["schemas"]["Thing"]["properties"]["point"]["prefixItems"][0]["type"] =
        json!("integer");
    new["components"]["schemas"]["Thing"]["properties"]["samples"]["examples"][0] = json!("c");
    new["components"]["schemas"]["Thing"]["properties"]["objectExamples"]["examples"]["Example1"]
        ["value"]["a"] = json!(2);
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &old);
    let new = write_spec(&dir, "new.json", &new);

    // v1 records: pointers and verdicts.
    let (stdout, code) = run(&[
        "diff",
        &old,
        &new,
        "--format",
        "json",
        "--contract",
        "1",
        "--fail-on-breaking",
    ]);
    assert_eq!(code, 3, "{stdout}");
    let document: Value = serde_json::from_str(&stdout).unwrap();
    let records: Vec<(String, String)> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            (
                record["details"]["schema_change"]["pointer"]
                    .as_str()
                    .unwrap()
                    .to_string(),
                record["severity"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    for pointer in [
        "/properties/kind/const",
        "/properties/point/prefixItems/0/type",
        "/properties/samples/examples/0",
        "/properties/objectExamples/examples/Example1/value/a",
    ] {
        assert!(
            records.iter().any(|(p, _)| p == pointer),
            "missing {pointer}: {records:#?}"
        );
    }
    assert!(
        records
            .iter()
            .any(|(p, s)| { p == "/properties/kind/const" && s == "breaking" }),
        "{records:#?}"
    );
    assert!(
        records
            .iter()
            .any(|(p, s)| { p == "/properties/samples/examples/0" && s == "review" }),
        "{records:#?}"
    );

    // v2 facts: const, prefixItems element and schema examples are present.
    let document = diff_json(&old, &new, "2");
    let kinds: Vec<&str> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"constraint_changed"), "{document:#?}");
    assert!(kinds.contains(&"field_type_changed"), "{document:#?}");
    let example_facts: Vec<&Value> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| {
            change["details"]["schema_change"]["pointer"]
                .as_str()
                .is_some_and(|pointer| pointer.contains("/examples/"))
        })
        .collect();
    assert!(!example_facts.is_empty(), "{document:#?}");
}

#[test]
fn object_schema_examples_parse_render_and_diff() {
    let old = load_json(KEYWORDS);
    let mut new = old.clone();
    new["components"]["schemas"]["Thing"]["properties"]["objectExamples"]["examples"]["Example1"]
        ["value"]["a"] = json!(2);
    let dir = tempfile::tempdir().unwrap();
    let old_path = write_spec(&dir, "old.json", &old);
    let new_path = write_spec(&dir, "new.json", &new);
    let (stdout, code) = run(&[
        &old_path,
        "--detail",
        "full",
        "--include-schemas",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{stdout}");
    assert!(
        stdout.contains("Examples: {\"Example1\":{\"value\":{\"a\":1}}}"),
        "{stdout}"
    );
    let document = diff_json(&old_path, &new_path, "1");
    let records: Vec<&str> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            record["details"]["schema_change"]["pointer"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(
        records,
        [
            "/properties/objectExamples/examples/Example1/value/a",
            "/properties/objectExamples/examples/Example1/value/a",
        ],
        "{document:#?}"
    );
    assert!(
        document["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|change| change["severity"] == json!("review")),
        "{document:#?}"
    );
}

// ── `$ref` siblings, booleans and pointer collisions ───────────────────────

#[test]
fn ref_sibling_overlay_renders_identically_in_linked_and_inline_modes() {
    let spec = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {},
        "components": {"schemas": {
            "Pet": {"type": "object", "properties": {
                "id": {"type": "integer"},
                "name": {"type": "string"}
            }},
            "Holder": {"type": "object", "properties": {"p": {
                "$ref": "#/components/schemas/Pet",
                "type": "object",
                "required": ["name"],
                "enum": ["a", "b"],
                "properties": {"name": {"type": "string"}}
            }}}
        }}
    });
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "siblings.json", &spec);
    let table = |args: &[&str]| {
        let mut all = vec![path.as_str(), "--schema-field", "Holder#/properties/p"];
        all.extend_from_slice(args);
        let (stdout, code) = run(&all);
        assert_eq!(code, 0, "{stdout}");
        stdout
            .lines()
            .filter(|line| line.starts_with("| `Holder"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let linked = table(&[]);
    let inline = table(&["--inline-schemas"]);
    assert_eq!(linked, inline, "linked and inline rows must agree");
    assert!(
        linked
            .iter()
            .any(|row| row.contains("`Holder.p`") && row.contains("Enum: \"a\", \"b\"")),
        "{linked:#?}"
    );
    assert!(
        linked
            .iter()
            .any(|row| row.contains("`Holder.p.name`") && row.contains("| string | Yes |")),
        "{linked:#?}"
    );
    assert!(
        linked.iter().any(|row| row.contains("| object |")),
        "{linked:#?}"
    );
    // The overlay replaces the target's `properties` map (Q-1).
    assert!(!linked.iter().any(|row| row.contains("Holder.p.id")));
}

#[test]
fn boolean_ref_targets_with_siblings_render_and_diff_without_cycles() {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {"/a": {"post": {"operationId": "a", "responses": {"200": {
            "description": "ok",
            "content": {"application/json": {"schema": {
                "type": "object", "properties": {"x": {"type": "string"}}
            }}}
        }}}}},
        "components": {"schemas": {"Anything": true, "Never": false}},
        "$defs": {"Bool": true, "Never": false}
    });
    let mut new = old.clone();
    new["paths"]["/a"]["post"]["responses"]["200"]["content"]["application/json"]["schema"] = json!({
        "$ref": "#/components/schemas/Anything",
        "type": "object",
        "properties": {"x": {"type": "integer"}}
    });
    let dir = tempfile::tempdir().unwrap();
    let old_path = write_spec(&dir, "old.json", &old);
    let new_path = write_spec(&dir, "new.json", &new);
    let document = diff_json(&old_path, &new_path, "1");
    let records: Vec<&str> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            record["details"]["schema_change"]["pointer"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(records, ["/properties/x/type"], "{document:#?}");

    // A false target absorbs its siblings: the inline object became never.
    let mut never_new = old.clone();
    never_new["paths"]["/a"]["post"]["responses"]["200"]["content"]["application/json"]["schema"] = json!({
        "$ref": "#/components/schemas/Never",
        "properties": {"x": {"type": "integer"}}
    });
    let never_path = write_spec(&dir, "never.json", &never_new);
    let document = diff_json(&old_path, &never_path, "1");
    assert_eq!(
        document["changes"].as_array().unwrap().len(),
        1,
        "{document:#?}"
    );
    assert_eq!(
        document["changes"][0]["details"]["schema_change"]["pointer"],
        ""
    );
    assert_eq!(
        document["changes"][0]["details"]["schema_change"]["after"]["value"],
        json!(false)
    );

    // Pointer targets in the diff path: a true pointer target overlaid with
    // siblings behaves like the sibling, and a false pointer target absorbs
    // its siblings into never.
    let pointer_diff = |reference: &str, siblings: Value| {
        let mut spec = old.clone();
        let mut schema = json!({"$ref": reference});
        for (key, value) in siblings.as_object().unwrap() {
            schema[key] = value.clone();
        }
        spec["paths"]["/a"]["post"]["responses"]["200"]["content"]["application/json"]["schema"] =
            schema;
        spec
    };
    let pointer_true = write_spec(
        &dir,
        "pointer_true.json",
        &pointer_diff(
            "#/$defs/Bool",
            json!({"type": "object", "properties": {"x": {"type": "integer"}}}),
        ),
    );
    let document = diff_json(&old_path, &pointer_true, "1");
    let records: Vec<&str> = document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            record["details"]["schema_change"]["pointer"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(records, ["/properties/x/type"], "{document:#?}");
    let pointer_false = write_spec(
        &dir,
        "pointer_false.json",
        &pointer_diff(
            "#/$defs/Never",
            json!({"properties": {"x": {"type": "integer"}}}),
        ),
    );
    let document = diff_json(&old_path, &pointer_false, "1");
    assert_eq!(
        document["changes"].as_array().unwrap().len(),
        1,
        "{document:#?}"
    );
    assert_eq!(
        document["changes"][0]["details"]["schema_change"]["pointer"],
        ""
    );
    assert_eq!(
        document["changes"][0]["details"]["schema_change"]["after"]["value"],
        json!(false)
    );

    // Rendering both modes: no cycle error, true target shows its sibling,
    // false target stays never, and pointer targets behave the same way.
    let render_spec = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {
            "/t": {"post": {"operationId": "t", "responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": {
                    "$ref": "#/components/schemas/Anything",
                    "description": "overlay",
                    "properties": {"x": {"type": "string"}}
                }}}}}}},
            "/f": {"post": {"operationId": "f", "responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": {
                    "$ref": "#/components/schemas/Never",
                    "description": "overlay",
                    "properties": {"y": {"type": "integer"}}
                }}}}}}},
            "/pt": {"post": {"operationId": "pt", "responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": {
                    "$ref": "#/$defs/Bool", "description": "ptr overlay"
                }}}}}}},
            "/pf": {"post": {"operationId": "pf", "responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": {
                    "$ref": "#/$defs/Never", "description": "ptr overlay"
                }}}}}}}
        },
        "components": {"schemas": {"Anything": true, "Never": false}},
        "$defs": {"Bool": true, "Never": false}
    });
    let render_path = write_spec(&dir, "render.json", &render_spec);
    for inline in [false, true] {
        let mut args = vec![
            render_path.as_str(),
            "--detail",
            "full",
            "--include-schemas",
            "--no-report",
        ];
        if inline {
            args.push("--inline-schemas");
        }
        let (stdout, code) = run(&args);
        assert_eq!(code, 0, "{stdout}");
        assert!(!stdout.contains("Cycle detected"), "{stdout}");
        assert!(stdout.contains("overlay"), "{stdout}");
        assert!(stdout.contains("ptr overlay"), "{stdout}");
        assert!(stdout.contains("| `x` | string | No | - |"), "{stdout}");
        assert!(!stdout.contains("| `y` |"), "{stdout}");
        assert!(stdout.contains("| `(response body)` | never |"), "{stdout}");
    }
}

#[test]
fn boolean_additional_properties_renders_any_and_never() {
    let spec = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {},
        "components": {"schemas": {
            "Open": {"type": "object", "additionalProperties": true},
            "Closed": {"type": "object", "additionalProperties": false}
        }}
    });
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "ap.json", &spec);
    let (stdout, code) = run(&[
        &path,
        "--schema",
        "Open",
        "--schema",
        "Closed",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{stdout}");
    assert!(
        stdout.contains("| `Open.*` | any | - | Additional properties: any |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `Closed.*` | never | - | No additional properties |"),
        "{stdout}"
    );
}

#[test]
fn pointer_target_keys_do_not_collide_when_tokens_contain_slashes() {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {
            "/escaped": {"post": {"operationId": "escaped", "responses": {"200": {
                "description": "ok", "content": {"application/json": {
                    "schema": {"$ref": "#/$defs/a~1b"}
                }}
            }}}},
            "/nested": {"post": {"operationId": "nested", "responses": {"200": {
                "description": "ok", "content": {"application/json": {
                    "schema": {"$ref": "#/$defs/a/b"}
                }}
            }}}}
        },
        "$defs": {
            "a/b": {"type": "string"},
            "a": {"b": {"type": "integer"}}
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let old_path = write_spec(&dir, "old.json", &old);
    let (stdout, code) = run(&[
        &old_path,
        "--detail",
        "full",
        "--include-schemas",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("**Operation:** POST /escaped"), "{stdout}");
    assert!(stdout.contains("**Operation:** POST /nested"), "{stdout}");
    // Each use resolves to its own target: string vs integer.
    let escaped = stdout.split("### escaped").nth(1).unwrap();
    let nested = stdout.split("### nested").nth(1).unwrap();
    assert!(
        escaped.contains("| `(response body)` | string |"),
        "{escaped}"
    );
    assert!(
        nested.contains("| `(response body)` | integer |"),
        "{nested}"
    );

    // Changing one target reports only its use and its encoded pointer key.
    for (case, key, expected_component) in [
        ("escaped", "a/b", "/$defs/a~1b"),
        ("nested", "nested", "/$defs/a/b"),
    ] {
        let mut new = old.clone();
        if key == "a/b" {
            new["$defs"]["a/b"]["type"] = json!("boolean");
        } else {
            new["$defs"]["a"]["b"]["type"] = json!("number");
        }
        let new_path = write_spec(&dir, &format!("{case}.json"), &new);
        let document = diff_json(&old_path, &new_path, "1");
        let records: Vec<(&str, &str)> = document["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|record| {
                (
                    record["details"]["component"].as_str().unwrap(),
                    record["details"]["schema_change"]["pointer"]
                        .as_str()
                        .unwrap(),
                )
            })
            .collect();
        assert_eq!(records, [(expected_component, "/type")], "{document:#?}");
    }
}

#[test]
fn schema_keyword_and_dialect_changes_are_not_reported() {
    let spec = |dialect: &str, schema_dialect: &str| {
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "jsonSchemaDialect": dialect,
            "paths": {"/a": {"post": {"operationId": "a", "responses": {"200": {
                "description": "ok", "content": {"application/json": {
                    "schema": {"$ref": "#/components/schemas/P"}
                }}
            }}}}},
            "components": {"schemas": {"P": {
                "type": "object",
                "$schema": schema_dialect,
                "properties": {"id": {"type": "string"}}
            }}}
        })
    };
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(
        &dir,
        "old.json",
        &spec(
            "https://json-schema.org/draft/2020-12/schema",
            "https://json-schema.org/draft/2020-12/schema",
        ),
    );
    let new = write_spec(
        &dir,
        "new.json",
        &spec(
            "http://json-schema.org/draft-07/schema#",
            "http://json-schema.org/draft-07/schema#",
        ),
    );
    for contract in ["1", "2"] {
        let document = diff_json(&old, &new, contract);
        assert_eq!(
            document["changes"],
            json!([]),
            "contract {contract}: {document:#?}"
        );
    }
    let (stdout, code) = run(&["diff", &old, &new, "--fail-on-breaking"]);
    assert_eq!(code, 0, "{stdout}");
}
