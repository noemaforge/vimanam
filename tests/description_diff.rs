//! Opt-in description facts (`--report-descriptions`) across adapters.
use prost::Message as _;
use serde_json::{Value, json};
use std::path::Path;
use vimanam::contract::{
    self, Change, ChangeKind, DiffOptions, EntityKind, Format, NativeLocation, Severity, graphql,
    json as json_contract, openapi, protobuf,
};
use vimanam::{ApiDocumentation, diff::EndpointMatching};

fn parse(value: &Value) -> ApiDocumentation {
    vimanam::parse_openapi_bytes(&serde_json::to_vec(value).unwrap(), "json", None).unwrap()
}

fn opts() -> DiffOptions {
    DiffOptions {
        report_descriptions: true,
    }
}

fn description_kind(kind: ChangeKind) -> bool {
    matches!(
        kind,
        ChangeKind::DescriptionChanged | ChangeKind::EnumValueDescriptionChanged
    )
}

fn only_description_facts(changes: Vec<Change>) -> Vec<Change> {
    changes
        .into_iter()
        .filter(|change| description_kind(change.kind))
        .collect()
}

fn openapi_all(old: &Value, new: &Value, options: DiffOptions) -> Vec<Change> {
    openapi::diff_with_options(
        &parse(old),
        &parse(new),
        EndpointMatching::Exact,
        &[],
        options,
    )
    .unwrap()
}

fn openapi_desc(old: &Value, new: &Value) -> Vec<Change> {
    only_description_facts(openapi_all(old, new, opts()))
}

fn presence(text: &str) -> Value {
    json!({"present": true, "value": text})
}

fn absent() -> Value {
    json!({"present": false})
}

fn find_fact<'a>(facts: &'a [Change], subject: &str, pointer: &str) -> &'a Change {
    let matching: Vec<_> = facts
        .iter()
        .filter(|change| change.subject == subject && change.details["pointer"] == json!(pointer))
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "expected one fact for {subject} {pointer} in {facts:#?}"
    );
    matching[0]
}

fn assert_before_after(change: &Change, before: Value, after: Value) {
    assert_eq!(change.details["before"], before, "{change:#?}");
    assert_eq!(change.details["after"], after, "{change:#?}");
}

#[allow(clippy::type_complexity)]
fn openapi_location(
    change: &Change,
) -> (
    &Option<String>,
    &Option<String>,
    &Option<String>,
    &Option<String>,
    &str,
    bool,
) {
    match &change.native {
        NativeLocation::Openapi {
            method,
            path,
            parameter_in,
            status,
            pointer,
            resolved,
        } => (method, path, parameter_in, status, pointer, *resolved),
        other => panic!("expected OpenAPI native location, got {other:?}"),
    }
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

#[test]
fn openapi_issue_247_reproduction_reports_field_and_per_value_enum_descriptions() {
    let (old, new) = issue_openapi_pair();
    assert!(openapi_all(&old, &new, DiffOptions::default()).is_empty());
    let old_doc = parse(&old);
    let new_doc = parse(&new);
    let facts =
        openapi::diff_with_options(&old_doc, &new_doc, EndpointMatching::Exact, &[], opts())
            .unwrap();
    assert_eq!(facts.len(), 4, "{facts:#?}");
    assert!(facts.iter().all(|change| {
        change.severity == Severity::Review
            && change.impacts == vec!["source".to_string()]
            && change.native_kind == "surface_changed"
            && change.details["pointer"] == "/description"
    }));
    assert_eq!(
        facts
            .iter()
            .filter(|change| change.kind == ChangeKind::EnumValueDescriptionChanged)
            .count(),
        3
    );
    assert_eq!(
        facts
            .iter()
            .filter(|change| change.kind == ChangeKind::DescriptionChanged)
            .count(),
        1
    );

    let type_id = "ve2_83e7c565912a03e0bc921b0c5817a1b2b752c21e493161bfb2d3d812e909123a";
    assert!(
        facts.iter().all(|change| change.subject != type_id),
        "split enum must not also emit a Type blob fact: {facts:#?}"
    );

    let cases = [
        (
            "ve2_acc16fb0e5031422df130d7c0be5bbec49459b6cf2412143750ff6898b03cf23",
            "SPEC_VERSION_UNSPECIFIED",
            "Unset. The export uses 1.5.",
            "Unset. The export uses 1.6.",
        ),
        (
            "ve2_18e387d0bde116ee1fff8a61eb178a8075dc610f603ccf67df6f044b6e582d6c",
            "SPEC_VERSION_1_5",
            "Version 1.5. The default when no version is requested.",
            "Version 1.5.",
        ),
        (
            "ve2_adb2434aa0fc3c8652c167f9a602e2b2d3742e690d99c70158441f474d9d8c1e",
            "SPEC_VERSION_1_6",
            "Version 1.6.",
            "Version 1.6. The default when no version is requested.",
        ),
    ];
    for (subject, name, before, after) in cases {
        let change = find_fact(&facts, subject, "/description");
        assert_eq!(change.kind, ChangeKind::EnumValueDescriptionChanged);
        assert_before_after(change, presence(before), presence(after));
        let (method, path, parameter_in, status, pointer, resolved) = openapi_location(change);
        assert_eq!(method, &None);
        assert_eq!(path, &None);
        assert_eq!(parameter_in, &None);
        assert_eq!(status, &None);
        assert!(!resolved);
        assert_eq!(
            pointer,
            &format!("/types/v1SpecVersion/enum/\"{name}\"/description")
        );
    }

    let field_id = "ve2_2b91eff7cc89ffc4b520a405441280ac96678cc10eb7acd10cf3879a810de18e";
    let field = find_fact(&facts, field_id, "/description");
    assert_eq!(field.kind, ChangeKind::DescriptionChanged);
    assert_before_after(
        field,
        presence("Leave unset to take the default of 1.5."),
        presence("Leave unset to take the default of 1.6."),
    );
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(field);
    assert_eq!(method, &None);
    assert_eq!(path, &None);
    assert_eq!(parameter_in, &None);
    assert_eq!(status, &None);
    assert!(!resolved);
    assert_eq!(
        pointer,
        "/types/v1ExportRequest/properties/spec_version/description"
    );

    // The per-value Value subjects are parented by the v1SpecVersion Type entity.
    let old_surface = openapi::adapt(&old_doc);
    let new_surface = openapi::adapt(&new_doc);
    for surface in [&old_surface, &new_surface] {
        for (subject, _, _, _) in cases {
            let entity = surface
                .entities
                .iter()
                .find(|entity| entity.id == subject)
                .unwrap();
            assert_eq!(entity.kind, EntityKind::Value);
            assert_eq!(entity.parent.as_deref(), Some(type_id));
        }
        let field_entity = surface
            .entities
            .iter()
            .find(|entity| entity.id == field_id)
            .unwrap();
        assert_eq!(field_entity.kind, EntityKind::Field);
    }
}

fn enum_schema_spec(description: Option<&str>, enum_values: Value) -> Value {
    let mut schema = json!({"type": "string", "enum": enum_values});
    if let Some(description) = description {
        schema["description"] = json!(description);
    }
    json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {},
        "components": {"schemas": {"E": schema}}
    })
}

fn enum_pair(
    old_desc: Option<&str>,
    new_desc: Option<&str>,
    old_values: &[Value],
    new_values: &[Value],
) -> Vec<Change> {
    let old = enum_schema_spec(old_desc, json!(old_values));
    let new = enum_schema_spec(new_desc, json!(new_values));
    openapi_desc(&old, &new)
}

fn assert_single_blob(facts: &[Change], old_raw: Option<&str>, new_raw: Option<&str>) {
    assert_eq!(facts.len(), 1, "{facts:#?}");
    let change = &facts[0];
    assert_eq!(change.kind, ChangeKind::DescriptionChanged, "{change:#?}");
    assert_eq!(
        change.subject,
        contract::entity_id(Format::Openapi, EntityKind::Type, "/types/E")
    );
    assert_eq!(change.details["pointer"], "/description");
    let before = match old_raw {
        Some(text) => presence(text),
        None => absent(),
    };
    let after = match new_raw {
        Some(text) => presence(text),
        None => absent(),
    };
    assert_before_after(change, before, after);
}

fn assert_per_value(facts: &[Change], key: &str, before: Option<&str>, after: Option<&str>) {
    let subject = contract::entity_id(
        Format::Openapi,
        EntityKind::Value,
        &format!("/types/E/enum/{key}"),
    );
    let change = find_fact(facts, &subject, "/description");
    assert_eq!(change.kind, ChangeKind::EnumValueDescriptionChanged);
    assert_before_after(
        change,
        match before {
            Some(text) => presence(text),
            None => absent(),
        },
        match after {
            Some(text) => presence(text),
            None => absent(),
        },
    );
}

#[test]
fn openapi_generated_enum_summaries_and_wrapped_values() {
    let ab = [json!("A"), json!("B")];
    let old = "Export formats.\r\n\r\n - A: first\r\nwrapped\r\n\r\nMore detail.\r\n - B: two";
    let new = "Export formats.\n\n - A: first\nedited\n\nMore detail.\n - B: two";
    let facts = enum_pair(Some(old), Some(new), &ab, &ab);
    assert_eq!(facts.len(), 1);
    assert_per_value(
        &facts,
        "\"A\"",
        Some("first\nwrapped\n\nMore detail."),
        Some("first\nedited\n\nMore detail."),
    );

    let summary = "Supported formats.\n\n - A: first\nedited\n\nMore detail.\n - B: two";
    let facts = enum_pair(Some(new), Some(summary), &ab, &ab);
    assert_single_blob(&facts, Some("Export formats."), Some("Supported formats."));

    let trimmed = "- A: first\nedited\n\nMore detail.\n - B: two";
    let facts = enum_pair(Some(trimmed), Some(summary), &ab, &ab);
    assert_single_blob(&facts, None, Some("Supported formats."));

    let unknown = "Export formats.\n\n - A: first\nwrapped\n - UNKNOWN: two";
    let facts = enum_pair(Some(old), Some(unknown), &ab, &ab);
    assert_single_blob(&facts, Some(old), Some(unknown));

    let added = format!("{new}\n - C: three");
    let abc = [json!("A"), json!("B"), json!("C")];
    assert!(enum_pair(Some(new), Some(&added), &ab, &abc).is_empty());
    assert!(enum_pair(Some(&added), Some(new), &abc, &ab).is_empty());
}

#[test]
fn openapi_generated_enum_summaries_keep_markdown_bullets() {
    let a = [json!("A")];
    let ab = [json!("A"), json!("B")];
    for (summary, edited_summary) in [
        ("- Choose one.", "- Select a mode."),
        ("Modes.\n - Use one.", "Modes.\n - Pick one."),
    ] {
        let old = format!("{summary}\n\n - A: old");
        let new = format!("{summary}\n\n - A: new");
        let facts = enum_pair(Some(&old), Some(&new), &a, &a);
        assert_eq!(facts.len(), 1);
        assert_per_value(&facts, "\"A\"", Some("old"), Some("new"));

        let added = format!("{old}\n - B: added");
        assert!(enum_pair(Some(&old), Some(&added), &a, &ab).is_empty());

        let edited = format!("{edited_summary}\n\n - A: old");
        let facts = enum_pair(Some(&old), Some(&edited), &a, &a);
        assert_single_blob(&facts, Some(summary), Some(edited_summary));

        let unknown = format!("{summary}\n\n - UNKNOWN: text\n - A: old");
        let duplicate = format!("{old}\n - A: repeated");
        for malformed in [&unknown, &duplicate] {
            let facts = enum_pair(Some(&old), Some(malformed), &a, &a);
            assert_single_blob(&facts, Some(&old), Some(malformed));
        }
    }
}

#[test]
fn openapi_description_uses_follow_shared_components_without_changing_ids() {
    let (mut old, mut new) = issue_openapi_pair();
    let baseline = openapi_desc(&old, &new);
    for doc in [&mut old, &mut new] {
        let enumeration = &mut doc["definitions"]["v1SpecVersion"];
        enumeration["description"] = json!(format!(
            "Export formats.\n\n{}",
            enumeration["description"].as_str().unwrap()
        ));
        doc["definitions"]["v1ExportRequest"]["properties"]["next"] =
            json!({"$ref":"#/definitions/v1ExportRequest"});
        doc["paths"]["/formats"] = json!({"get":{"responses":{"200":{
            "description":"OK", "schema":{"type":"array","items":{"$ref":"#/definitions/v1SpecVersion"}}
        }}}});
    }
    let facts = openapi_desc(&old, &new);
    assert_eq!(facts.len(), 4);
    let request = contract::entity_id(
        Format::Openapi,
        EntityKind::Argument,
        "/paths/~1v1~1exports/post/arguments/body/body",
    );
    let response = contract::entity_id(
        Format::Openapi,
        EntityKind::Result,
        "/paths/~1v1~1exports/post/results/200",
    );
    let formats = contract::entity_id(
        Format::Openapi,
        EntityKind::Result,
        "/paths/~1formats/get/results/200",
    );
    for (fact, original) in facts.iter().zip(&baseline) {
        assert_eq!(fact.id, original.id);
        let mut expected = vec![request.clone(), response.clone()];
        if fact.kind == ChangeKind::EnumValueDescriptionChanged {
            expected.push(formats.clone());
        }
        expected.sort();
        assert_eq!(fact.uses, expected);
    }

    new["definitions"]["v1ExportRequest"]["description"] = json!("Export request.");
    let facts = openapi_desc(&old, &new);
    let owner = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/v1ExportRequest");
    let mut expected = vec![request, response];
    expected.sort();
    assert_eq!(find_fact(&facts, &owner, "/description").uses, expected);
}

#[test]
fn openapi_description_uses_resolve_to_matched_request_bodies() {
    let before =
        json!({"type": "string", "enum": ["A", "B"], "description": " - A: before\n - B: same"});
    let mut after = before.clone();
    after["description"] = json!(" - A: after\n - B: same");

    let swagger = |path: &str, name: &str, schema: &Value| {
        json!({
            "swagger": "2.0",
            "info": {"title": "Demo", "version": "1"},
            "paths": {path: {"post": {
                "operationId": "create",
                "parameters": [{"in": "body", "name": name, "schema": {"$ref": "#/definitions/Choice"}}],
                "responses": {"200": {"description": "OK"}}
            }}},
            "definitions": {"Choice": schema}
        })
    };
    let oas3 = |path: &str, media_type: &str, multiple: bool, schema: &Value| {
        let mut content = json!({media_type: {"schema": {"$ref": "#/components/schemas/Choice"}}});
        if multiple {
            content["application/xml"] = json!({"schema": {"type": "string"}});
        }
        json!({
            "openapi": "3.0.3",
            "info": {"title": "Demo", "version": "1"},
            "paths": {path: {"post": {
                "operationId": "create",
                "requestBody": {"content": content},
                "responses": {"200": {"description": "OK"}}
            }}},
            "components": {"schemas": {"Choice": schema}}
        })
    };
    for new_path in ["/v1/a", "/v2/a"] {
        for (old, new, body) in [
            (
                swagger("/v1/a", "old", &before),
                swagger(new_path, "new", &after),
                "new",
            ),
            (
                oas3("/v1/a", "application/json", false, &before),
                oas3(new_path, "application/json", true, &after),
                "requestBody (application~1json)",
            ),
            (
                oas3("/v1/a", "application/json", true, &before),
                oas3(new_path, "application/json", false, &after),
                "requestBody",
            ),
            (
                oas3("/v1/a", "application/json", true, &before),
                oas3(new_path, "Application/JSON", true, &after),
                "requestBody (Application~1JSON)",
            ),
        ] {
            let document = json_contract::openapi_with_options(
                &parse(&old),
                &parse(&new),
                None,
                "old",
                "new",
                EndpointMatching::Moves,
                &[],
                opts(),
            )
            .unwrap();
            let expected = contract::entity_id(
                Format::Openapi,
                EntityKind::Argument,
                &format!(
                    "/paths/{}/post/arguments/body/{body}",
                    new_path.replace('/', "~1")
                ),
            );
            assert!(
                document
                    .new
                    .contract
                    .entities
                    .iter()
                    .any(|entity| entity.id == expected)
            );
            let facts = only_description_facts(document.changes);
            assert_eq!(facts.len(), 1);
            assert_eq!(facts[0].kind, ChangeKind::EnumValueDescriptionChanged);
            assert_eq!(facts[0].uses, [expected]);
            assert_eq!(document.summary.operations_changed, 1);
        }
    }
}

#[test]
fn openapi_description_uses_hide_overlaid_fields_and_enum_values() {
    let mut old = json!({
        "openapi": "3.1.0",
        "info": {"title": "Demo", "version": "1"},
        "paths": {},
        "components": {"schemas": {
            "Choice": {"type": "string", "enum": ["A", "B"], "description": " - A: before\n - B: same"},
            "Root": {"type": "object", "description": "old root", "properties": {
                "choice": {"$ref": "#/components/schemas/Choice", "description": "old field"}
            }},
            "Alias": {"$ref": "#/components/schemas/Root"},
            "Nested": {"properties": {"alias": {"$ref": "#/components/schemas/Alias", "properties": {}}}}
        }}
    });
    for (path, schema) in [
        ("/plain", json!({"$ref": "#/components/schemas/Root"})),
        (
            "/masked",
            json!({"$ref": "#/components/schemas/Root", "properties": {}}),
        ),
        (
            "/alias",
            json!({"$ref": "#/components/schemas/Alias", "properties": {}}),
        ),
        ("/nested", json!({"$ref": "#/components/schemas/Nested"})),
        (
            "/enum",
            json!({"$ref": "#/components/schemas/Choice", "enum": ["Z"]}),
        ),
        (
            "/both",
            json!({"allOf": [
                {"$ref": "#/components/schemas/Alias", "properties": {}},
                {"$ref": "#/components/schemas/Root"}
            ]}),
        ),
    ] {
        old["paths"][path] = json!({"get": {"responses": {
            "200": {"description": "OK", "content": {"application/json": {"schema": schema}}}
        }}});
    }
    let mut new = old.clone();
    let schemas = &mut new["components"]["schemas"];
    schemas["Choice"]["description"] = json!(" - A: after\n - B: same");
    schemas["Root"]["description"] = json!("new root");
    schemas["Root"]["properties"]["choice"]["description"] = json!("new field");

    let facts = openapi_desc(&old, &new);
    assert_eq!(facts.len(), 3);
    for fact in &facts {
        let pointer = openapi_location(fact).4;
        let paths: &[_] = match pointer {
            "/types/Root/description" => &["alias", "both", "masked", "nested", "plain"],
            "/types/Root/properties/choice/description"
            | "/types/Choice/enum/\"A\"/description" => &["both", "plain"],
            _ => panic!("unexpected description pointer {pointer}"),
        };
        let mut expected: Vec<_> = paths
            .iter()
            .map(|path| {
                contract::entity_id(
                    Format::Openapi,
                    EntityKind::Result,
                    &format!("/paths/~1{path}/get/results/200"),
                )
            })
            .collect();
        expected.sort_unstable();
        assert_eq!(fact.uses, expected, "{pointer}");
    }
}

#[test]
fn openapi_enum_description_parser_matrix() {
    let ab = vec![json!("A"), json!("B")];

    // Split format both sides; internal `: ` preserved; no blob double report.
    let facts = enum_pair(
        Some(" - A: first: part\n - B: second"),
        Some(" - A: first: part changed\n - B: second"),
        &ab,
        &ab,
    );
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_eq!(facts[0].kind, ChangeKind::EnumValueDescriptionChanged);
    assert_per_value(
        &facts,
        "\"A\"",
        Some("first: part"),
        Some("first: part changed"),
    );
    assert!(
        facts
            .iter()
            .all(|change| change.kind != ChangeKind::DescriptionChanged)
    );

    // CRLF and a single trailing CRLF/LF are tolerated.
    let facts = enum_pair(
        Some(" - A: old\r\n - B: same\r\n"),
        Some(" - A: new\r\n - B: same\r\n"),
        &ab,
        &ab,
    );
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_per_value(&facts, "\"A\"", Some("old"), Some("new"));
    let facts = enum_pair(
        Some(" - A: old\n - B: same\n"),
        Some(" - A: new\n - B: same\n"),
        &ab,
        &ab,
    );
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_per_value(&facts, "\"A\"", Some("old"), Some("new"));
    let facts = enum_pair(
        Some(" - A: old\r\n - B: same"),
        Some(" - A: new\r\n - B: same"),
        &ab,
        &ab,
    );
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_per_value(&facts, "\"A\"", Some("old"), Some("new"));

    // Two trailing newlines / interior blank / whitespace-only trailing line.
    let facts = enum_pair(
        Some(" - A: old\n\n"),
        Some(" - A: new\n\n"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_single_blob(&facts, Some(" - A: old\n\n"), Some(" - A: new\n\n"));
    let facts = enum_pair(
        Some(" - A: old\n\n - B: two"),
        Some(" - A: new\n\n - B: two"),
        &ab,
        &ab,
    );
    assert_single_blob(
        &facts,
        Some(" - A: old\n\n - B: two"),
        Some(" - A: new\n\n - B: two"),
    );
    let facts = enum_pair(
        Some(" - A: old\n   "),
        Some(" - A: new\n   "),
        &[json!("A")],
        &[json!("A")],
    );
    assert_single_blob(&facts, Some(" - A: old\n   "), Some(" - A: new\n   "));

    // Order-only change emits nothing; missing line is present:false.
    let facts = enum_pair(
        Some(" - A: one\n - B: two"),
        Some(" - B: two\n - A: one"),
        &ab,
        &ab,
    );
    assert!(facts.is_empty(), "{facts:#?}");
    let facts = enum_pair(Some(" - A: one\n - B: two"), Some(" - A: one"), &ab, &ab);
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_per_value(&facts, "\"B\"", Some("two"), None);

    // Empty text after the colon, trailing spaces preserved, `: ` preserved.
    let facts = enum_pair(
        Some(" - A:"),
        Some(" - A: text"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_per_value(&facts, "\"A\"", Some(""), Some("text"));
    let facts = enum_pair(
        Some(" - A: text  "),
        Some(" - A: text"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_per_value(&facts, "\"A\"", Some("text  "), Some("text"));

    // Non-string enum tokens use canonical_json(v) (number/bool/null/object/array).
    let values = vec![
        json!(1),
        json!(true),
        json!(null),
        json!({"a": 1, "b": 2}),
        json!([1, "x"]),
    ];
    let old =
        " - 1: old\n - true: yes\n - null: none\n - {\"a\":1,\"b\":2}: obj\n - [1,\"x\"]: arr";
    let new =
        " - 1: new\n - true: yes\n - null: none\n - {\"a\":1,\"b\":2}: obj\n - [1,\"x\"]: arr";
    let facts = enum_pair(Some(old), Some(new), &values, &values);
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_per_value(&facts, "1", Some("old"), Some("new"));

    // Absent/empty vs split, split vs prose -> whole-description fallback.
    let facts = enum_pair(None, Some(" - A: text"), &[json!("A")], &[json!("A")]);
    assert_single_blob(&facts, None, Some(" - A: text"));
    let facts = enum_pair(Some(""), Some(" - A: text"), &[json!("A")], &[json!("A")]);
    assert_single_blob(&facts, Some(""), Some(" - A: text"));
    let facts = enum_pair(None, Some(""), &[json!("A")], &[json!("A")]);
    assert_single_blob(&facts, None, Some(""));
    let facts = enum_pair(
        Some(" - A: old"),
        Some("prose"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_single_blob(&facts, Some(" - A: old"), Some("prose"));
    let facts = enum_pair(
        Some("prose"),
        Some(" - A: new"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_single_blob(&facts, Some("prose"), Some(" - A: new"));

    // Prose without a blank separator, unknown, duplicate or empty tokens.
    let facts = enum_pair(
        Some("intro\n - A: old"),
        Some("intro\n - A: new"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_single_blob(&facts, Some("intro\n - A: old"), Some("intro\n - A: new"));
    let facts = enum_pair(
        Some(" - A: old\ncontinued"),
        Some(" - A: new\ncontinued"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_eq!(facts.len(), 1);
    assert_per_value(
        &facts,
        "\"A\"",
        Some("old\ncontinued"),
        Some("new\ncontinued"),
    );
    let facts = enum_pair(
        Some(" - A: old\n - B: x"),
        Some(" - A: new\n - B: x"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_single_blob(
        &facts,
        Some(" - A: old\n - B: x"),
        Some(" - A: new\n - B: x"),
    );
    let facts = enum_pair(
        Some(" - A: old\n - A: again"),
        Some(" - A: new\n - A: again"),
        &[json!("A")],
        &[json!("A")],
    );
    assert_single_blob(
        &facts,
        Some(" - A: old\n - A: again"),
        Some(" - A: new\n - A: again"),
    );
    let facts = enum_pair(
        Some(" - A: old"),
        Some(" - A: new"),
        &[json!("A"), json!("A")],
        &[json!("A"), json!("A")],
    );
    assert_single_blob(&facts, Some(" - A: old"), Some(" - A: new"));
    let facts = enum_pair(
        Some(" - : old"),
        Some(" - : new"),
        &[json!("")],
        &[json!("")],
    );
    assert_single_blob(&facts, Some(" - : old"), Some(" - : new"));

    // Prefix-ambiguous enum tokens "A" and "A:B" fall back.
    let ambiguous = vec![json!("A"), json!("A:B")];
    let facts = enum_pair(
        Some(" - A:B: old"),
        Some(" - A:B: new"),
        &ambiguous,
        &ambiguous,
    );
    assert_single_blob(&facts, Some(" - A:B: old"), Some(" - A:B: new"));
    assert!(
        facts
            .iter()
            .all(|change| change.kind != ChangeKind::EnumValueDescriptionChanged)
    );

    // Added/removed enum values are not reported as description facts, and no
    // whole-blob fact is emitted when both sides split successfully.
    let facts = enum_pair(
        Some(" - A: same\n - B: old"),
        Some(" - A: same\n - C: new"),
        &[json!("A"), json!("B")],
        &[json!("A"), json!("C")],
    );
    assert!(facts.is_empty(), "{facts:#?}");
}

#[test]
fn openapi_description_scope_service_operation_argument_result_and_components() {
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Scope", "version": "1"},
        "tags": [{"name": "S", "description": "old service"}],
        "paths": {
            "/items": {
                "post": {
                    "operationId": "create",
                    "tags": ["S"],
                    "summary": "old summary",
                    "description": "old op",
                    "parameters": [
                        {"name": "q", "in": "query", "description": "old param", "schema": {"type": "string", "description": "old param schema"}}
                    ],
                    "responses": {
                        "200": {"description": "old response object", "content": {"application/json": {"schema": {"type": "object", "description": "old result schema"}}}}
                    }
                }
            }
        },
        "components": {
            "schemas": {
                "Thing": {
                    "type": "object",
                    "description": "old thing",
                    "properties": {
                        "list": {"type": "array", "description": "old list", "items": {"type": "string", "description": "old item"}},
                        "neg": {"not": {"type": "string", "description": "old neg"}}
                    }
                },
                "Unionish": {"allOf": [{"type": "object", "description": "old allof"}]},
                "Holder": {"type": "object", "properties": {"version": {"$ref": "#/components/schemas/Thing", "description": "old sibling"}}}
            }
        }
    });
    let mut new = old.clone();
    new["tags"][0]["description"] = json!("new service");
    new["paths"]["/items"]["post"]["summary"] = json!("new summary");
    new["paths"]["/items"]["post"]["description"] = json!("new op");
    new["paths"]["/items"]["post"]["parameters"][0]["description"] = json!("new param");
    new["paths"]["/items"]["post"]["parameters"][0]["schema"]["description"] =
        json!("new param schema");
    new["paths"]["/items"]["post"]["responses"]["200"]["description"] =
        json!("new response object");
    new["paths"]["/items"]["post"]["responses"]["200"]["content"]["application/json"]["schema"]["description"] =
        json!("new result schema");
    new["components"]["schemas"]["Thing"]["description"] = json!("new thing");
    new["components"]["schemas"]["Thing"]["properties"]["list"]["description"] = json!("new list");
    new["components"]["schemas"]["Thing"]["properties"]["list"]["items"]["description"] =
        json!("new item");
    new["components"]["schemas"]["Thing"]["properties"]["neg"]["not"]["description"] =
        json!("new neg");
    new["components"]["schemas"]["Unionish"]["allOf"][0]["description"] = json!("new allof");
    new["components"]["schemas"]["Holder"]["properties"]["version"]["description"] =
        json!("new sibling");

    let old_doc = parse(&old);
    let new_doc = parse(&new);
    let facts =
        openapi::diff_with_options(&old_doc, &new_doc, EndpointMatching::Exact, &[], opts())
            .unwrap();
    assert_eq!(facts.len(), 11, "{facts:#?}");
    assert!(facts.iter().all(|change| description_kind(change.kind)));
    assert!(
        facts
            .iter()
            .all(|change| change.severity == Severity::Review)
    );

    let old_ids: std::collections::HashSet<_> = openapi::adapt(&old_doc)
        .entities
        .into_iter()
        .map(|entity| entity.id)
        .collect();
    let new_ids: std::collections::HashSet<_> = openapi::adapt(&new_doc)
        .entities
        .into_iter()
        .map(|entity| entity.id)
        .collect();
    for change in &facts {
        assert!(
            old_ids.contains(&change.subject) && new_ids.contains(&change.subject),
            "unresolved subject: {change:#?}"
        );
    }

    let service_id = contract::entity_id(Format::Openapi, EntityKind::Service, "/services/S");
    let service = find_fact(&facts, &service_id, "/description");
    assert_before_after(service, presence("old service"), presence("new service"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(service);
    assert_eq!(
        (method, path, parameter_in, status, resolved),
        (&None, &None, &None, &None, false)
    );
    assert_eq!(pointer, "/services/S/description");

    let op_root = "/paths/~1items/post";
    let op_id = contract::entity_id(Format::Openapi, EntityKind::Operation, op_root);
    let operation = find_fact(&facts, &op_id, "/description");
    assert_before_after(operation, presence("old op"), presence("new op"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(operation);
    assert_eq!(method.as_deref(), Some("POST"));
    assert_eq!(path.as_deref(), Some("/items"));
    assert_eq!(parameter_in, &None);
    assert_eq!(status, &None);
    assert_eq!(pointer, "/description");
    assert!(!resolved);
    assert!(
        facts.iter().all(|change| {
            change.details["before"] != json!({"present": true, "value": "old summary"})
                && change.details["after"] != json!({"present": true, "value": "new summary"})
        }),
        "operation summary must not be reported"
    );

    let arg_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Argument,
        "/paths/~1items/post/arguments/query/q",
    );
    let arg_own = find_fact(&facts, &arg_id, "/description");
    assert_before_after(arg_own, presence("old param"), presence("new param"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(arg_own);
    assert_eq!(method.as_deref(), Some("POST"));
    assert_eq!(path.as_deref(), Some("/items"));
    assert_eq!(parameter_in.as_deref(), Some("query"));
    assert_eq!(status, &None);
    assert_eq!(pointer, "/description");
    assert!(!resolved);

    let arg_schema = find_fact(&facts, &arg_id, "/schema/description");
    assert_before_after(
        arg_schema,
        presence("old param schema"),
        presence("new param schema"),
    );
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(arg_schema);
    assert_eq!(method.as_deref(), Some("POST"));
    assert_eq!(path.as_deref(), Some("/items"));
    assert_eq!(parameter_in.as_deref(), Some("query"));
    assert_eq!(status, &None);
    assert_eq!(pointer, "/schema/description");
    assert!(!resolved);

    let result_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Result,
        "/paths/~1items/post/results/200",
    );
    let result = find_fact(&facts, &result_id, "/description");
    assert_before_after(
        result,
        presence("old result schema"),
        presence("new result schema"),
    );
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(result);
    assert_eq!(method.as_deref(), Some("POST"));
    assert_eq!(path.as_deref(), Some("/items"));
    assert_eq!(parameter_in, &None);
    assert_eq!(status.as_deref(), Some("200"));
    assert_eq!(pointer, "/description");
    assert!(!resolved);

    let thing_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Thing");
    let thing = find_fact(&facts, &thing_id, "/description");
    assert_before_after(thing, presence("old thing"), presence("new thing"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(thing);
    assert_eq!(
        (method, path, parameter_in, status, resolved),
        (&None, &None, &None, &None, false)
    );
    assert_eq!(pointer, "/types/Thing/description");

    let list_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Field,
        "/types/Thing/properties/list",
    );
    let list = find_fact(&facts, &list_id, "/description");
    assert_before_after(list, presence("old list"), presence("new list"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(list);
    assert_eq!(
        (method, path, parameter_in, status, resolved),
        (&None, &None, &None, &None, false)
    );
    assert_eq!(pointer, "/types/Thing/properties/list/description");
    let list_items = find_fact(&facts, &list_id, "/items/description");
    assert_before_after(list_items, presence("old item"), presence("new item"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(list_items);
    assert_eq!(
        (method, path, parameter_in, status, resolved),
        (&None, &None, &None, &None, false)
    );
    assert_eq!(pointer, "/types/Thing/properties/list/items/description");
    assert!(
        facts
            .iter()
            .all(|change| !(change.subject == thing_id
                && change.details["pointer"] != "/description")),
        "component property description must not duplicate onto the Type subject"
    );

    let neg_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Field,
        "/types/Thing/properties/neg",
    );
    let neg = find_fact(&facts, &neg_id, "/not/description");
    assert_before_after(neg, presence("old neg"), presence("new neg"));
    let (_, _, _, _, pointer, resolved) = openapi_location(neg);
    assert_eq!(pointer, "/types/Thing/properties/neg/not/description");
    assert!(!resolved);

    let union_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Unionish");
    let allof = find_fact(&facts, &union_id, "/allOf/0/description");
    assert_before_after(allof, presence("old allof"), presence("new allof"));
    let (_, _, _, _, pointer, resolved) = openapi_location(allof);
    assert_eq!(pointer, "/types/Unionish/allOf/0/description");
    assert!(!resolved);

    let sibling_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Field,
        "/types/Holder/properties/version",
    );
    let sibling = find_fact(&facts, &sibling_id, "/description");
    assert_before_after(sibling, presence("old sibling"), presence("new sibling"));
    let (_, _, _, _, pointer, resolved) = openapi_location(sibling);
    assert_eq!(pointer, "/types/Holder/properties/version/description");
    assert!(!resolved);
}

#[test]
fn openapi_description_operation_local_fields_values_and_multimedia_request_body() {
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Local", "version": "1"},
        "paths": {
            "/items": {
                "post": {
                    "operationId": "create",
                    "parameters": [
                        {"name": "q", "in": "query", "schema": {
                            "type": "object",
                            "properties": {
                                "label": {"type": "string", "description": "old label"},
                                "filter": {"type": "string", "enum": ["X", "Y"], "description": " - X: old x\n - Y: same"}
                            }
                        }}
                    ],
                    "responses": {
                        "200": {"description": "ok", "content": {"application/json": {"schema": {
                            "type": "object",
                            "properties": {
                                "state": {"type": "string", "enum": ["ON", "OFF"], "description": " - ON: old on\n - OFF: same"},
                                "note": {"type": "string", "description": "old note"}
                            }
                        }}}}
                    }
                }
            },
            "/multi": {
                "post": {
                    "operationId": "multi",
                    "requestBody": {
                        "description": "old body",
                        "content": {
                            "application/json": {"schema": {"type": "string"}},
                            "application/xml": {"schema": {"type": "string"}}
                        }
                    },
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    });
    let mut new = old.clone();
    new["paths"]["/items"]["post"]["parameters"][0]["schema"]["properties"]["label"]["description"] =
        json!("new label");
    new["paths"]["/items"]["post"]["parameters"][0]["schema"]["properties"]["filter"]["description"] =
        json!(" - X: new x\n - Y: same");
    new["paths"]["/items"]["post"]["responses"]["200"]["content"]["application/json"]["schema"]["properties"]
        ["state"]["description"] = json!(" - ON: new on\n - OFF: same");
    new["paths"]["/items"]["post"]["responses"]["200"]["content"]["application/json"]["schema"]["properties"]
        ["note"]["description"] = json!("new note");
    new["paths"]["/multi"]["post"]["requestBody"]["description"] = json!("new body");

    let facts = openapi_desc(&old, &new);
    assert_eq!(facts.len(), 6, "{facts:#?}");
    let op_root = "/paths/~1items/post";

    let label_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Field,
        "/paths/~1items/post/arguments/query/q/properties/label",
    );
    let label = find_fact(&facts, &label_id, "/description");
    assert_before_after(label, presence("old label"), presence("new label"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(label);
    assert_eq!(method.as_deref(), Some("POST"));
    assert_eq!(path.as_deref(), Some("/items"));
    assert_eq!(parameter_in, &None);
    assert_eq!(status, &None);
    assert_eq!(pointer, "/properties/label/description");
    assert!(!resolved);

    let value_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Value,
        "/paths/~1items/post/arguments/query/q/properties/filter/enum/\"X\"",
    );
    let value = find_fact(&facts, &value_id, "/description");
    assert_eq!(value.kind, ChangeKind::EnumValueDescriptionChanged);
    assert_before_after(value, presence("old x"), presence("new x"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(value);
    assert_eq!(method.as_deref(), Some("POST"));
    assert_eq!(path.as_deref(), Some("/items"));
    assert_eq!(parameter_in, &None);
    assert_eq!(status, &None);
    assert_eq!(pointer, "/properties/filter/enum/\"X\"/description");
    assert!(!resolved);

    let result_value_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Value,
        "/paths/~1items/post/results/200/properties/state/enum/\"ON\"",
    );
    let result_value = find_fact(&facts, &result_value_id, "/description");
    assert_eq!(result_value.kind, ChangeKind::EnumValueDescriptionChanged);
    assert_before_after(result_value, presence("old on"), presence("new on"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(result_value);
    assert_eq!(method.as_deref(), Some("POST"));
    assert_eq!(path.as_deref(), Some("/items"));
    assert_eq!(parameter_in, &None);
    assert_eq!(status, &None);
    assert_eq!(pointer, "/properties/state/enum/\"ON\"/description");
    assert!(!resolved);

    let note_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Field,
        "/paths/~1items/post/results/200/properties/note",
    );
    let note = find_fact(&facts, &note_id, "/description");
    assert_before_after(note, presence("old note"), presence("new note"));
    let (method, path, parameter_in, status, pointer, resolved) = openapi_location(note);
    assert_eq!(method.as_deref(), Some("POST"));
    assert_eq!(path.as_deref(), Some("/items"));
    assert_eq!(parameter_in, &None);
    assert_eq!(status, &None);
    assert_eq!(pointer, "/properties/note/description");
    assert!(!resolved);

    let body_facts: Vec<_> = facts
        .iter()
        .filter(|change| match &change.native {
            NativeLocation::Openapi { path, .. } => path.as_deref() == Some("/multi"),
            _ => false,
        })
        .collect();
    assert_eq!(body_facts.len(), 2, "{body_facts:#?}");
    let mut subjects = std::collections::BTreeSet::new();
    for change in body_facts {
        assert_eq!(change.kind, ChangeKind::DescriptionChanged);
        assert_before_after(change, presence("old body"), presence("new body"));
        let (method, path, parameter_in, status, pointer, resolved) = openapi_location(change);
        assert_eq!(method.as_deref(), Some("POST"));
        assert_eq!(path.as_deref(), Some("/multi"));
        assert_eq!(parameter_in.as_deref(), Some("body"));
        assert_eq!(status, &None);
        assert_eq!(pointer, "/description");
        assert!(!resolved);
        subjects.insert(change.subject.clone());
    }
    assert_eq!(subjects.len(), 2);
    assert!(subjects.contains(&contract::entity_id(
        Format::Openapi,
        EntityKind::Argument,
        "/paths/~1multi/post/arguments/body/requestBody (application~1json)",
    )));
    assert!(subjects.contains(&contract::entity_id(
        Format::Openapi,
        EntityKind::Argument,
        "/paths/~1multi/post/arguments/body/requestBody (application~1xml)",
    )));
    assert!(
        facts.iter().all(|change| {
            change.details["pointer"] != "/properties/filter/description"
                && change.details["pointer"] != "/properties/state/description"
        }),
        "split enum must not emit a field blob fact: {facts:#?}"
    );
    let _ = op_root;
}

#[test]
fn openapi_description_non_surface_keywords_subjects_and_extension_rules() {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "Walk", "version": "1"},
        "paths": {},
        "components": {
            "schemas": {
                "Neg": {
                    "type": "object",
                    "not": {
                        "type": "object",
                        "description": "old not",
                        "properties": {
                            "inner": {"type": "string", "description": "old inner"},
                            "e": {"type": "string", "enum": ["A"], "description": " - A: old enum"}
                        }
                    }
                },
                "Pat": {
                    "patternProperties": {
                        "^x": {
                            "type": "object",
                            "description": "old pat",
                            "properties": {"p": {"type": "string", "description": "old p"}}
                        }
                    }
                },
                "Tuple": {
                    "prefixItems": [{
                        "type": "object",
                        "description": " - Z: old pre",
                        "enum": ["Z"],
                        "properties": {"k": {"type": "string", "description": "old k"}}
                    }]
                },
                "Untyped": {
                    "type": "object",
                    "definitions": {"D": {"type": "string", "description": "old def"}},
                    "$defs": {"F": {"type": "string", "description": "old defs"}},
                    "dependentSchemas": {"a": {"type": "string", "description": "old dep"}},
                    "contains": {"type": "string", "description": "old contains"},
                    "propertyNames": {"type": "string", "description": "old names"},
                    "contentSchema": {"type": "string", "description": "old content"},
                    "schema": {"type": "string", "description": "old schema"}
                },
                "Ignored": {
                    "type": "object",
                    "description": "old type",
                    "x-extra": {"description": "old x"},
                    "default": {"description": "old default"},
                    "const": {"description": "old const"},
                    "example": {"description": "old example"},
                    "examples": [{"description": "old examples"}],
                    "enum": [{"description": "old enum member"}]
                }
            }
        }
    });
    let new = {
        let text = serde_json::to_string(&old).unwrap().replace("old ", "new ");
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let old_doc = parse(&old);
    let new_doc = parse(&new);
    let all = openapi_all(&old, &new, opts());
    let facts = only_description_facts(all.clone());
    assert!(
        facts
            .iter()
            .all(|change| change.kind == ChangeKind::DescriptionChanged),
        "non-surface nodes never split enums per value: {facts:#?}"
    );
    assert!(
        facts.iter().all(|change| !matches!(
            change.native,
            NativeLocation::Openapi {
                method: Some(_),
                ..
            }
        )),
        "component schema walk stays component-scoped"
    );

    let old_ids: std::collections::HashSet<_> = openapi::adapt(&old_doc)
        .entities
        .into_iter()
        .map(|entity| entity.id)
        .collect();
    let new_ids: std::collections::HashSet<_> = openapi::adapt(&new_doc)
        .entities
        .into_iter()
        .map(|entity| entity.id)
        .collect();
    for change in &facts {
        assert!(
            old_ids.contains(&change.subject) && new_ids.contains(&change.subject),
            "dangling subject: {change:#?}"
        );
    }

    let neg_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Neg");
    let neg_facts: Vec<_> = facts
        .iter()
        .filter(|change| change.subject == neg_id)
        .collect();
    assert_eq!(neg_facts.len(), 3, "{neg_facts:#?}");
    let not = find_fact(&facts, &neg_id, "/not/description");
    assert_before_after(not, presence("old not"), presence("new not"));
    assert_eq!(openapi_location(not).4, "/types/Neg/not/description");
    let inner = find_fact(&facts, &neg_id, "/not/properties/inner/description");
    assert_before_after(inner, presence("old inner"), presence("new inner"));
    assert_eq!(
        openapi_location(inner).4,
        "/types/Neg/not/properties/inner/description"
    );
    let enum_blob = find_fact(&facts, &neg_id, "/not/properties/e/description");
    assert_before_after(
        enum_blob,
        presence(" - A: old enum"),
        presence(" - A: new enum"),
    );
    assert_eq!(
        openapi_location(enum_blob).4,
        "/types/Neg/not/properties/e/description"
    );

    let pat_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Pat");
    let pat_facts: Vec<_> = facts
        .iter()
        .filter(|change| change.subject == pat_id)
        .collect();
    assert_eq!(pat_facts.len(), 2, "{pat_facts:#?}");
    let pat = find_fact(&facts, &pat_id, "/patternProperties/^x/description");
    assert_before_after(pat, presence("old pat"), presence("new pat"));
    assert_eq!(
        openapi_location(pat).4,
        "/types/Pat/patternProperties/^x/description"
    );
    let pat_nested = find_fact(
        &facts,
        &pat_id,
        "/patternProperties/^x/properties/p/description",
    );
    assert_before_after(pat_nested, presence("old p"), presence("new p"));
    assert_eq!(
        openapi_location(pat_nested).4,
        "/types/Pat/patternProperties/^x/properties/p/description"
    );

    let tuple_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Tuple");
    let tuple_facts: Vec<_> = facts
        .iter()
        .filter(|change| change.subject == tuple_id)
        .collect();
    assert_eq!(tuple_facts.len(), 2, "{tuple_facts:#?}");
    let pre = find_fact(&facts, &tuple_id, "/prefixItems/0/description");
    assert_before_after(pre, presence(" - Z: old pre"), presence(" - Z: new pre"));
    assert_eq!(
        openapi_location(pre).4,
        "/types/Tuple/prefixItems/0/description"
    );
    let pre_nested = find_fact(&facts, &tuple_id, "/prefixItems/0/properties/k/description");
    assert_before_after(pre_nested, presence("old k"), presence("new k"));
    assert_eq!(
        openapi_location(pre_nested).4,
        "/types/Tuple/prefixItems/0/properties/k/description"
    );

    let untyped_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Untyped");
    let untyped_facts: Vec<_> = facts
        .iter()
        .filter(|change| change.subject == untyped_id)
        .collect();
    assert_eq!(untyped_facts.len(), 7, "{untyped_facts:#?}");
    for (pointer, before, after) in [
        ("/definitions/D/description", "old def", "new def"),
        ("/$defs/F/description", "old defs", "new defs"),
        ("/dependentSchemas/a/description", "old dep", "new dep"),
        ("/contains/description", "old contains", "new contains"),
        ("/propertyNames/description", "old names", "new names"),
        ("/contentSchema/description", "old content", "new content"),
        ("/schema/description", "old schema", "new schema"),
    ] {
        let change = find_fact(&facts, &untyped_id, pointer);
        assert_before_after(change, presence(before), presence(after));
        assert_eq!(
            openapi_location(change).4,
            format!("/types/Untyped{pointer}")
        );
    }

    let ignored_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Ignored");
    let ignored_facts: Vec<_> = facts
        .iter()
        .filter(|change| change.subject == ignored_id)
        .collect();
    assert_eq!(ignored_facts.len(), 1, "{ignored_facts:#?}");
    let root = find_fact(&facts, &ignored_id, "/description");
    assert_before_after(root, presence("old type"), presence("new type"));
    assert!(
        facts.iter().all(|change| {
            change.details["pointer"].as_str().is_none_or(|pointer| {
                !pointer.contains("/default")
                    && !pointer.contains("/const")
                    && !pointer.contains("/example")
                    && !pointer.contains("/examples")
                    && !pointer.contains("/enum/")
                    && !pointer.contains("x-extra")
            })
        }),
        "opaque keywords/extensions must not be walked: {facts:#?}"
    );
    // The description inside `default` remains an existing semantic constraint fact.
    assert!(
        all.iter().any(|change| {
            !description_kind(change.kind) && change.details["pointer"] == "/default/description"
        }),
        "default description should remain a semantic constraint fact"
    );
}

#[test]
fn openapi_description_boolean_and_null_schema_pairing() {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "Pairing", "version": "1"},
        "paths": {
            "/r": {"get": {"operationId": "r", "responses": {
                "200": {"description": "ok", "content": {"application/json": {"schema": {"type": "string", "description": "old result"}}}}
            }}}
        },
        "components": {"schemas": {
            "Arr": {"type": "array", "items": {"type": "string", "description": "old item"}},
            "Flag": {"type": "string", "description": "old flag"}
        }}
    });
    let new = json!({
        "openapi": "3.1.0",
        "info": {"title": "Pairing", "version": "1"},
        "paths": {
            "/r": {"get": {"operationId": "r", "responses": {"200": {"description": "ok"}}}}
        },
        "components": {"schemas": {
            "Arr": {"type": "array", "items": true},
            "Flag": true
        }}
    });
    let facts = openapi_desc(&old, &new);
    assert_eq!(facts.len(), 2, "{facts:#?}");
    let arr_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Arr");
    let arr = find_fact(&facts, &arr_id, "/items/description");
    assert_before_after(arr, presence("old item"), absent());
    assert_eq!(openapi_location(arr).4, "/types/Arr/items/description");
    let flag_id = contract::entity_id(Format::Openapi, EntityKind::Type, "/types/Flag");
    let flag = find_fact(&facts, &flag_id, "/description");
    assert_before_after(flag, presence("old flag"), absent());
    assert!(
        facts.iter().all(|change| !matches!(
            change.native,
            NativeLocation::Openapi {
                method: Some(_),
                ..
            }
        )),
        "a response with no schema on one side is skipped: {facts:#?}"
    );

    let reverse = openapi_desc(&new, &old);
    assert_eq!(reverse.len(), 2, "{reverse:#?}");
    let arr = find_fact(&reverse, &arr_id, "/items/description");
    assert_before_after(arr, absent(), presence("old item"));
    let flag = find_fact(&reverse, &flag_id, "/description");
    assert_before_after(flag, absent(), presence("old flag"));
    assert!(
        reverse.iter().all(|change| !matches!(
            change.native,
            NativeLocation::Openapi {
                method: Some(_),
                ..
            }
        )),
        "a response with no schema on one side is skipped: {reverse:#?}"
    );
}

#[test]
fn openapi_description_facts_are_review_and_summary_invariants() {
    let (old, new) = issue_openapi_pair();
    let old_doc = parse(&old);
    let new_doc = parse(&new);
    let document = json_contract::openapi_with_options(
        &old_doc,
        &new_doc,
        None,
        "oldsha",
        "newsha",
        EndpointMatching::Exact,
        &[],
        opts(),
    )
    .unwrap();
    assert_eq!(document.summary.operations_added, 0);
    assert_eq!(document.summary.operations_removed, 0);
    assert_eq!(document.summary.operations_changed, 1);
    assert_eq!(document.summary.breaking, 0);
    assert_eq!(document.summary.non_breaking, 0);
    assert_eq!(document.summary.review, 4);
    assert_eq!(
        document.summary.breaking + document.summary.non_breaking + document.summary.review,
        document.changes.len()
    );
    assert!(document.changes.iter().all(|change| {
        change.severity == Severity::Review && change.impacts == vec!["source".to_string()]
    }));

    // Operation-scoped description facts count their operation; unreferenced types do not.
    let old_op = json!({
        "openapi": "3.0.3",
        "info": {"title": "Ops", "version": "1"},
        "paths": {"/items": {"post": {
            "operationId": "create",
            "description": "old op",
            "parameters": [{"name": "q", "in": "query", "description": "old q", "schema": {"type": "string"}}],
            "responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"type": "object", "description": "old result"}}}}}
        }}},
        "components": {"schemas": {"Thing": {"type": "string", "description": "old type"}}}
    });
    let new_op = {
        let text = serde_json::to_string(&old_op)
            .unwrap()
            .replace("old ", "new ");
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let document = json_contract::openapi_with_options(
        &parse(&old_op),
        &parse(&new_op),
        None,
        "oldsha",
        "newsha",
        EndpointMatching::Exact,
        &[],
        opts(),
    )
    .unwrap();
    assert_eq!(document.summary.operations_changed, 1);
    assert_eq!(document.summary.review, 4);
    assert_eq!(
        document.summary.breaking + document.summary.non_breaking + document.summary.review,
        document.changes.len()
    );

    // Moved operations keep their new-side description fact and count as changed.
    let moved_old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Moved", "version": "1"},
        "paths": {"/v1/items": {"get": {"operationId": "list", "description": "old op", "responses": {"200": {"description": "ok"}}}}}
    });
    let moved_new = json!({
        "openapi": "3.0.3",
        "info": {"title": "Moved", "version": "2"},
        "paths": {"/v2/items": {"get": {"operationId": "list", "description": "new op", "responses": {"200": {"description": "ok"}}}}}
    });
    let document = json_contract::openapi_with_options(
        &parse(&moved_old),
        &parse(&moved_new),
        None,
        "oldsha",
        "newsha",
        EndpointMatching::Moves,
        &[],
        opts(),
    )
    .unwrap();
    assert_eq!(document.summary.operations_changed, 1);
    assert_eq!(document.summary.review, 1);
    assert_eq!(document.summary.breaking, 1);
    let description = document
        .changes
        .iter()
        .find(|change| change.kind == ChangeKind::DescriptionChanged)
        .unwrap();
    let (method, path, _, _, pointer, _) = openapi_location(description);
    assert_eq!(method.as_deref(), Some("GET"));
    assert_eq!(path.as_deref(), Some("/v2/items"));
    assert_eq!(pointer, "/description");
}

fn proto_doc(text: &str) -> protobuf::Document {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("api.proto");
    std::fs::write(&path, text).unwrap();
    protobuf::Document::read(&path, &[]).unwrap()
}

fn proto_facts(old: &str, new: &str) -> Vec<Change> {
    protobuf::diff_with_options(&proto_doc(old), &proto_doc(new), opts()).unwrap()
}

fn proto_description_facts(old: &str, new: &str) -> Vec<Change> {
    only_description_facts(proto_facts(old, new))
}

fn proto_native(change: &Change) -> (&str, Option<i32>) {
    match &change.native {
        NativeLocation::Protobuf { full_name, number } => (full_name, *number),
        other => panic!("expected protobuf native location, got {other:?}"),
    }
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

#[test]
fn protobuf_issue_247_reproduction_reports_enum_value_and_field_comments() {
    let (old, new) = issue_proto_pair();
    let old_doc = proto_doc(old);
    let new_doc = proto_doc(new);
    assert!(protobuf::diff(&old_doc, &new_doc).unwrap().is_empty());
    assert!(
        protobuf::diff_with_options(&old_doc, &new_doc, DiffOptions::default())
            .unwrap()
            .is_empty()
    );
    let facts = protobuf::diff_with_options(&old_doc, &new_doc, opts()).unwrap();
    assert_eq!(facts.len(), 4, "{facts:#?}");
    assert!(facts.iter().all(|change| {
        change.severity == Severity::Review
            && change.impacts == vec!["source".to_string()]
            && change.native_kind == "DESCRIPTION_CHANGED"
            && change.details["pointer"] == "/description"
    }));
    let expected = [
        (
            "demo.v1.SPEC_VERSION_UNSPECIFIED",
            Some(0),
            ChangeKind::EnumValueDescriptionChanged,
            "Unset. The export uses 1.5.",
            "Unset. The export uses 1.6.",
        ),
        (
            "demo.v1.SPEC_VERSION_1_5",
            Some(1),
            ChangeKind::EnumValueDescriptionChanged,
            "Version 1.5. The default when no version is requested.",
            "Version 1.5.",
        ),
        (
            "demo.v1.SPEC_VERSION_1_6",
            Some(2),
            ChangeKind::EnumValueDescriptionChanged,
            "Version 1.6.",
            "Version 1.6. The default when no version is requested.",
        ),
        (
            "demo.v1.ExportRequest.spec_version",
            Some(1),
            ChangeKind::DescriptionChanged,
            "Leave unset to take the default of 1.5.",
            "Leave unset to take the default of 1.6.",
        ),
    ];
    for (full_name, number, kind, before, after) in expected {
        let change = facts
            .iter()
            .find(|change| proto_native(change) == (full_name, number))
            .unwrap_or_else(|| panic!("missing fact for {full_name} in {facts:#?}"));
        assert_eq!(change.kind, kind);
        assert_before_after(change, presence(before), presence(after));
    }
    assert!(
        facts
            .iter()
            .all(|change| proto_native(change).0 != "demo.v1.SpecVersion"),
        "unchanged enum type comment must not emit a fact"
    );
}

fn descriptor_file(path: &Path, keep_source_info: bool) -> prost_types::FileDescriptorProto {
    let source = protobuf::Document::read(path, &[]).unwrap();
    let set = prost_types::FileDescriptorSet::decode(source.descriptor_bytes.as_slice()).unwrap();
    let mut file = set.file.into_iter().next().unwrap();
    if !keep_source_info {
        file.source_code_info = None;
    }
    file
}

fn decode_files(files: Vec<prost_types::FileDescriptorProto>) -> protobuf::Document {
    protobuf::Document::decode(&prost_types::FileDescriptorSet { file: files }.encode_to_vec())
        .unwrap()
}

fn write_temp(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

fn scope_proto(rpc_comment: &str) -> String {
    format!(
        r#"syntax = "proto2";
package demo;

// old service
service S {{
  // {rpc_comment}
  rpc Call (Req) returns (Resp);
}}

// old message
message Req {{
  // old field
  optional string a = 1;
  // old oneof
  oneof choice {{
    string b = 2;
  }}
  extensions 100 to max;
}}

// old enum
enum E {{
  // old value
  A = 0;
}}

message Resp {{}}

extend Req {{
  // old ext
  optional string ext = 100;
}}
"#
    )
}

fn proto_summary(
    old: &protobuf::Document,
    new: &protobuf::Document,
    changes: Vec<Change>,
) -> json_contract::Summary {
    json_contract::to_json(
        protobuf::adapt(old),
        protobuf::adapt(new),
        changes,
        "old",
        "new",
        None,
    )
    .summary
}

#[test]
fn protobuf_description_scope_source_info_guard_and_operations_changed() {
    let old = scope_proto("old rpc");
    let new = scope_proto("new rpc")
        .replace("old service", "new service")
        .replace("old message", "new message")
        .replace("old field", "new field")
        .replace("old oneof", "new oneof")
        .replace("old enum", "new enum")
        .replace("old value", "new value")
        .replace("old ext", "new ext");
    let old_doc = proto_doc(&old);
    let new_doc = proto_doc(&new);
    let facts = protobuf::diff_with_options(&old_doc, &new_doc, opts()).unwrap();
    assert_eq!(facts.len(), 8, "{facts:#?}");
    assert!(facts.iter().all(|change| description_kind(change.kind)));
    let expected = [
        ("demo.S", None, ChangeKind::DescriptionChanged),
        ("demo.S.Call", None, ChangeKind::DescriptionChanged),
        ("demo.Req", None, ChangeKind::DescriptionChanged),
        ("demo.Req.choice", None, ChangeKind::DescriptionChanged),
        ("demo.E", None, ChangeKind::DescriptionChanged),
        ("demo.Req.a", Some(1), ChangeKind::DescriptionChanged),
        ("demo.A", Some(0), ChangeKind::EnumValueDescriptionChanged),
        ("demo.ext", Some(100), ChangeKind::DescriptionChanged),
    ];
    for (name, number, kind) in expected {
        let change = facts
            .iter()
            .find(|change| proto_native(change) == (name, number))
            .unwrap_or_else(|| panic!("missing fact for {name}#{number:?} in {facts:#?}"));
        assert_eq!(change.kind, kind);
    }
    let summary = proto_summary(&old_doc, &new_doc, facts);
    assert_eq!(summary.operations_changed, 1);
    assert_eq!(summary.breaking, 0);
    assert_eq!(summary.non_breaking, 0);
    assert_eq!(summary.review, 8);

    // Other entity kinds never increment operations_changed when no RPC changes.
    let old_no_rpc = scope_proto("same rpc");
    let new_no_rpc = old_no_rpc
        .replace("old service", "new service")
        .replace("old message", "new message")
        .replace("old field", "new field")
        .replace("old oneof", "new oneof")
        .replace("old enum", "new enum")
        .replace("old value", "new value")
        .replace("old ext", "new ext");
    let old_doc = proto_doc(&old_no_rpc);
    let new_doc = proto_doc(&new_no_rpc);
    let facts = protobuf::diff_with_options(&old_doc, &new_doc, opts()).unwrap();
    let summary = proto_summary(&old_doc, &new_doc, facts);
    assert_eq!(summary.operations_changed, 0);
    assert_eq!(summary.review, 7);

    // Leading/trailing comment normalization (`\n\n`), addition and removal.
    let norm_old = r#"syntax = "proto3";
package demo;
message M {
  // old leading
  string a = 1;
  string b = 2;
}
"#;
    let norm_new = r#"syntax = "proto3";
package demo;
message M {
  // old leading
  string a = 1; // trailing
  // added
  string b = 2;
}
"#;
    let facts = proto_description_facts(norm_old, norm_new);
    assert_eq!(facts.len(), 2, "{facts:#?}");
    let a = facts
        .iter()
        .find(|change| proto_native(change) == ("demo.M.a", Some(1)))
        .unwrap();
    assert_before_after(
        a,
        presence("old leading"),
        presence("old leading\n\ntrailing"),
    );
    let b = facts
        .iter()
        .find(|change| proto_native(change) == ("demo.M.b", Some(2)))
        .unwrap();
    assert_before_after(b, absent(), presence("added"));
    let reverse = proto_description_facts(norm_new, norm_old);
    let b = reverse
        .iter()
        .find(|change| proto_native(change) == ("demo.M.b", Some(2)))
        .unwrap();
    assert_before_after(b, presence("added"), absent());
    let a = reverse
        .iter()
        .find(|change| proto_native(change) == ("demo.M.a", Some(1)))
        .unwrap();
    assert_before_after(
        a,
        presence("old leading\n\ntrailing"),
        presence("old leading"),
    );

    // health proto vs descriptor without source info -> no description facts.
    let health_proto = protobuf::Document::read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/protobuf/health-v1.20.0.proto"),
        &[],
    )
    .unwrap();
    let health_pb = protobuf::Document::read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/protobuf/health-v1.20.0.pb"),
        &[],
    )
    .unwrap();
    assert!(
        only_description_facts(
            protobuf::diff_with_options(&health_proto, &health_pb, opts()).unwrap()
        )
        .is_empty()
    );
    let old_health_pb = protobuf::Document::read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/protobuf/health-v1.0.0.pb"),
        &[],
    )
    .unwrap();
    let new_health_pb = protobuf::Document::read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/protobuf/health-v1.20.0.pb"),
        &[],
    )
    .unwrap();
    assert!(
        only_description_facts(
            protobuf::diff_with_options(&old_health_pb, &new_health_pb, opts()).unwrap()
        )
        .is_empty(),
        "both sides without source info must skip description facts"
    );

    // Descriptor WITH source info vs .proto source still compares descriptions.
    let dir = tempfile::tempdir().unwrap();
    let old_path = write_temp(
        dir.path(),
        "old.proto",
        r#"syntax = "proto3";
package demo;
message M {
  // old doc
  string a = 1;
}
"#,
    );
    let new_path = write_temp(
        dir.path(),
        "new.proto",
        r#"syntax = "proto3";
package demo;
message M {
  // new doc
  string a = 1;
}
"#,
    );
    let old_source = protobuf::Document::read(&old_path, &[]).unwrap();
    let new_descriptor = decode_files(vec![descriptor_file(&new_path, true)]);
    let facts = protobuf::diff_with_options(&old_source, &new_descriptor, opts()).unwrap();
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_eq!(proto_native(&facts[0]), ("demo.M.a", Some(1)));

    // Mixed descriptor sets: only entities whose defining file has source-info
    // locations on both sides compare; the file lacking it emits no false removals.
    let old_with = write_temp(
        dir.path(),
        "with_old.proto",
        r#"syntax = "proto3";
package demo.with;
// old with message
message With {
  // old with
  string a = 1;
}
"#,
    );
    let new_with = write_temp(
        dir.path(),
        "with_new.proto",
        r#"syntax = "proto3";
package demo.with;
// new with message
message With {
  // new with
  string a = 1;
}
"#,
    );
    let old_without = write_temp(
        dir.path(),
        "without_old.proto",
        r#"syntax = "proto3";
package demo.without;
message Without {
  // old without
  string b = 1;
}
"#,
    );
    let new_without = write_temp(
        dir.path(),
        "without_new.proto",
        r#"syntax = "proto3";
package demo.without;
message Without {
  // new without
  string b = 1;
}
"#,
    );
    let old_mixed = decode_files(vec![
        descriptor_file(&old_with, true),
        descriptor_file(&old_without, true),
    ]);
    let new_mixed = decode_files(vec![
        descriptor_file(&new_with, true),
        descriptor_file(&new_without, false),
    ]);
    let facts = only_description_facts(
        protobuf::diff_with_options(&old_mixed, &new_mixed, opts()).unwrap(),
    );
    assert_eq!(facts.len(), 2, "{facts:#?}");
    assert!(
        facts
            .iter()
            .all(|change| proto_native(change).0.starts_with("demo.with.")),
        "file lacking source info must be skipped: {facts:#?}"
    );
    let reverse = only_description_facts(
        protobuf::diff_with_options(&new_mixed, &old_mixed, opts()).unwrap(),
    );
    assert!(
        reverse
            .iter()
            .all(|change| proto_native(change).0.starts_with("demo.with.")),
        "{reverse:#?}"
    );

    // Bundled-file description facts are filtered when user files are present.
    let user_old = write_temp(
        dir.path(),
        "user_old.proto",
        r#"syntax = "proto3";
package demo.user;
// old user message
message User {
  // old user
  string a = 1;
}
"#,
    );
    let user_new = write_temp(
        dir.path(),
        "user_new.proto",
        r#"syntax = "proto3";
package demo.user;
// new user message
message User {
  // new user
  string a = 1;
}
"#,
    );
    let bundled_old = write_temp(
        dir.path(),
        "bundled_old.proto",
        r#"syntax = "proto3";
package demo.bundled;
// old bundled message
message Bundled {
  // old bundled
  string b = 1;
}
"#,
    );
    let bundled_new = write_temp(
        dir.path(),
        "bundled_new.proto",
        r#"syntax = "proto3";
package demo.bundled;
// new bundled message
message Bundled {
  // new bundled
  string b = 1;
}
"#,
    );
    let mut bundled_old_file = descriptor_file(&bundled_old, true);
    bundled_old_file.name = Some("google/protobuf/bundled.proto".into());
    let mut bundled_new_file = descriptor_file(&bundled_new, true);
    bundled_new_file.name = Some("google/protobuf/bundled.proto".into());
    let old_bundled = decode_files(vec![descriptor_file(&user_old, true), bundled_old_file]);
    let new_bundled = decode_files(vec![descriptor_file(&user_new, true), bundled_new_file]);
    let facts = only_description_facts(
        protobuf::diff_with_options(&old_bundled, &new_bundled, opts()).unwrap(),
    );
    assert_eq!(facts.len(), 2, "{facts:#?}");
    assert!(
        facts
            .iter()
            .all(|change| proto_native(change).0.starts_with("demo.user.")),
        "bundled description facts must be filtered: {facts:#?}"
    );
}

fn gql_doc(text: &str) -> graphql::Document {
    graphql::Document::from_sdl(&[("inline.graphql".into(), text.into())]).unwrap()
}

fn gql_coordinate(change: &Change) -> &str {
    match &change.native {
        NativeLocation::Graphql { coordinate } => coordinate,
        other => panic!("expected GraphQL native location, got {other:?}"),
    }
}

fn gql_summary(
    old: &graphql::Document,
    new: &graphql::Document,
    changes: Vec<Change>,
) -> json_contract::Summary {
    json_contract::to_json(
        graphql::adapt(old),
        graphql::adapt(new),
        changes,
        "old",
        "new",
        None,
    )
    .summary
}

#[test]
fn graphql_description_facts_cover_entities_dedup_root_type_and_operations_changed() {
    let old = r#""""old query docs"""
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

"""old filter docs"""
input Filter {
  """old filter field docs"""
  term: String
}

"""old color docs"""
enum Color {
  """old red docs"""
  RED
  BLUE
}

"""old directive docs"""
directive @tag(
  """old tag name docs"""
  name: String
) on FIELD_DEFINITION
"#;
    let new = old.replace("old ", "new ");
    let old_doc = gql_doc(old);
    let new_doc = gql_doc(&new);
    assert!(graphql::diff(&old_doc, &new_doc).unwrap().is_empty());
    assert!(
        graphql::diff_with_options(&old_doc, &new_doc, DiffOptions::default())
            .unwrap()
            .is_empty()
    );
    let facts = graphql::diff_with_options(&old_doc, &new_doc, opts()).unwrap();
    assert_eq!(facts.len(), 11, "{facts:#?}");
    assert!(facts.iter().all(|change| {
        change.severity == Severity::Review
            && change.impacts == vec!["source".to_string()]
            && change.native_kind == "DESCRIPTION_CHANGED"
            && change.details["pointer"] == "/description"
    }));
    let expected = [
        ("Query", ChangeKind::DescriptionChanged),
        ("Query.item", ChangeKind::DescriptionChanged),
        ("Query.item(id:)", ChangeKind::DescriptionChanged),
        ("Item", ChangeKind::DescriptionChanged),
        ("Item.name", ChangeKind::DescriptionChanged),
        ("Filter", ChangeKind::DescriptionChanged),
        ("Filter.term", ChangeKind::DescriptionChanged),
        ("Color", ChangeKind::DescriptionChanged),
        ("Color.RED", ChangeKind::EnumValueDescriptionChanged),
        ("@tag", ChangeKind::DescriptionChanged),
        ("@tag(name:)", ChangeKind::DescriptionChanged),
    ];
    for (coordinate, kind) in expected {
        let change = facts
            .iter()
            .find(|change| gql_coordinate(change) == coordinate)
            .unwrap_or_else(|| panic!("missing fact for {coordinate} in {facts:#?}"));
        assert_eq!(change.kind, kind);
        let before = format!("old {}", coordinate_suffix(coordinate));
        let after = format!("new {}", coordinate_suffix(coordinate));
        assert_before_after(change, presence(&before), presence(&after));
    }
    let service_id = contract::entity_id(Format::Graphql, EntityKind::Service, "Query");
    assert!(
        facts.iter().all(|change| change.subject != service_id),
        "root type description must not also be reported on Service"
    );
    let type_query_id = contract::entity_id(Format::Graphql, EntityKind::Type, "Query");
    assert_eq!(
        facts
            .iter()
            .filter(|change| change.subject == type_query_id)
            .count(),
        1
    );

    let summary = gql_summary(&old_doc, &new_doc, facts);
    assert_eq!(summary.review, 11);
    assert_eq!(summary.breaking, 0);
    assert_eq!(summary.non_breaking, 0);
    assert_eq!(summary.operations_changed, 1);
    assert_eq!(summary.breaking + summary.non_breaking + summary.review, 11);

    // Focused ancestry checks.
    let focused = |old: &str, new: &str| {
        let old_doc = gql_doc(old);
        let new_doc = gql_doc(new);
        let facts = graphql::diff_with_options(&old_doc, &new_doc, opts()).unwrap();
        let summary = gql_summary(&old_doc, &new_doc, facts.clone());
        (facts, summary)
    };
    let (facts, summary) = focused(
        r#""""old root""" type Query { ok: Boolean }"#,
        r#""""new root""" type Query { ok: Boolean }"#,
    );
    assert_eq!(facts.len(), 1);
    assert_eq!(gql_coordinate(&facts[0]), "Query");
    assert_eq!(summary.operations_changed, 0);
    let (facts, summary) = focused(
        r#"type Query { """old field""" ok: Boolean }"#,
        r#"type Query { """new field""" ok: Boolean }"#,
    );
    assert_eq!(facts.len(), 1);
    assert_eq!(gql_coordinate(&facts[0]), "Query.ok");
    assert_eq!(summary.operations_changed, 1);
    let (facts, summary) = focused(
        r#"type Query { ok("""old arg""" id: ID!): Boolean }"#,
        r#"type Query { ok("""new arg""" id: ID!): Boolean }"#,
    );
    assert_eq!(facts.len(), 1);
    assert_eq!(gql_coordinate(&facts[0]), "Query.ok(id:)");
    assert_eq!(summary.operations_changed, 1);
    let (facts, summary) = focused(
        r#"type Query { ok: Boolean } """old type""" type Item { """old f""" name: String } """old dir""" directive @d("""old a""" x: String) on FIELD_DEFINITION"#,
        r#"type Query { ok: Boolean } """new type""" type Item { """new f""" name: String } """new dir""" directive @d("""new a""" x: String) on FIELD_DEFINITION"#,
    );
    assert_eq!(facts.len(), 4);
    assert_eq!(summary.operations_changed, 0);

    // Presence envelope: absent vs present and present empty string.
    let (facts, _) = focused(
        "type Query { ok: Boolean } type Item { name: String }",
        "type Query { ok: Boolean } \"\"\"added\"\"\" type Item { name: String }",
    );
    assert_eq!(facts.len(), 1);
    assert_before_after(&facts[0], absent(), presence("added"));
    let (facts, _) = focused(
        "type Query { ok: Boolean } type Item { name: String }",
        "type Query { ok: Boolean } \"\"\"\"\"\" type Item { name: String }",
    );
    assert_eq!(facts.len(), 1);
    assert_before_after(&facts[0], absent(), presence(""));

    // Non-vacuous SDL vs introspection description diff.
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
    let intro = graphql::Document::from_introspection(&serde_json::to_vec(&introspection).unwrap())
        .unwrap();
    let sdl = gql_doc(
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
    assert!(
        graphql::diff(&sdl, &intro).unwrap().is_empty(),
        "default diff must ignore SDL/introspection description differences"
    );
    let facts = graphql::diff_with_options(&sdl, &intro, opts()).unwrap();
    assert_eq!(facts.len(), 9, "{facts:#?}");
    let coordinates: std::collections::BTreeSet<_> = facts
        .iter()
        .map(|change| gql_coordinate(change).to_owned())
        .collect();
    for coordinate in [
        "Query",
        "Query.item",
        "Query.item(id:)",
        "Item",
        "Item.name",
        "Color",
        "Color.RED",
        "@tag",
        "@tag(name:)",
    ] {
        assert!(coordinates.contains(coordinate), "missing {coordinate}");
    }
    let red = facts
        .iter()
        .find(|change| gql_coordinate(change) == "Color.RED")
        .unwrap();
    assert_eq!(red.kind, ChangeKind::EnumValueDescriptionChanged);
}

fn coordinate_suffix(coordinate: &str) -> &'static str {
    match coordinate {
        "Query" => "query docs",
        "Query.item" => "item docs",
        "Query.item(id:)" => "id docs",
        "Item" => "item type docs",
        "Item.name" => "name docs",
        "Filter" => "filter docs",
        "Filter.term" => "filter field docs",
        "Color" => "color docs",
        "Color.RED" => "red docs",
        "@tag" => "directive docs",
        "@tag(name:)" => "tag name docs",
        other => panic!("unexpected coordinate {other}"),
    }
}

#[test]
fn description_facts_keep_existing_ids_and_default_output_identical() {
    // OpenAPI: mixed structural + description change.
    let (old_issue, new_issue) = issue_openapi_pair();
    let mut old = old_issue;
    let mut new = new_issue;
    new["definitions"]["v1ExportRequest"]["properties"]["extra"] = json!({"type": "string"});
    let old_doc = parse(&old);
    let new_doc = parse(&new);
    let default = openapi::diff(&old_doc, &new_doc).unwrap();
    let default_opts = openapi::diff_with_options(
        &old_doc,
        &new_doc,
        EndpointMatching::Exact,
        &[],
        DiffOptions::default(),
    )
    .unwrap();
    assert_eq!(default, default_opts);
    assert!(!default.is_empty());
    let with_desc =
        openapi::diff_with_options(&old_doc, &new_doc, EndpointMatching::Exact, &[], opts())
            .unwrap();
    assert_eq!(&with_desc[..default.len()], default.as_slice());
    let new_facts: Vec<_> = with_desc[default.len()..].to_vec();
    assert_eq!(new_facts.len(), 4);
    let again =
        openapi::diff_with_options(&old_doc, &new_doc, EndpointMatching::Exact, &[], opts())
            .unwrap();
    assert_eq!(with_desc, again);
    assert_eq!(openapi::adapt(&old_doc), openapi::adapt(&parse(&old)));
    let _ = &mut old;
    let _ = &mut new;

    // Protobuf: structural + comment change.
    let old_proto = r#"syntax = "proto3"; package demo;
message M {
  // old field
  int32 a = 1;
}
"#;
    let new_proto = r#"syntax = "proto3"; package demo;
message M {
  // new field
  string a = 1;
}
"#;
    let old_doc = proto_doc(old_proto);
    let new_doc = proto_doc(new_proto);
    let default = protobuf::diff(&old_doc, &new_doc).unwrap();
    assert_eq!(
        default,
        protobuf::diff_with_options(&old_doc, &new_doc, DiffOptions::default()).unwrap()
    );
    let with_desc = protobuf::diff_with_options(&old_doc, &new_doc, opts()).unwrap();
    for existing in &default {
        let same = with_desc
            .iter()
            .find(|change| change.id == existing.id)
            .expect("existing fact ID preserved");
        assert_eq!(same, existing);
    }
    assert_eq!(with_desc.len(), default.len() + 1, "{with_desc:#?}");
    assert_eq!(
        with_desc,
        protobuf::diff_with_options(&old_doc, &new_doc, opts()).unwrap()
    );

    // GraphQL: structural + description change.
    let old_gql = r#"type Query { """old field""" ok: Boolean }"#;
    let new_gql = r#"type Query { """new field""" ok: String }"#;
    let old_doc = gql_doc(old_gql);
    let new_doc = gql_doc(new_gql);
    let default = graphql::diff(&old_doc, &new_doc).unwrap();
    assert_eq!(
        default,
        graphql::diff_with_options(&old_doc, &new_doc, DiffOptions::default()).unwrap()
    );
    let with_desc = graphql::diff_with_options(&old_doc, &new_doc, opts()).unwrap();
    for existing in &default {
        let same = with_desc
            .iter()
            .find(|change| change.id == existing.id)
            .expect("existing fact ID preserved");
        assert_eq!(same, existing);
    }
    assert_eq!(with_desc.len(), default.len() + 1);
    assert_eq!(
        with_desc,
        graphql::diff_with_options(&old_doc, &new_doc, opts()).unwrap()
    );
}

#[test]
fn description_facts_full_and_without_surfaces_parity() {
    let (old, new) = issue_openapi_pair();
    let old_doc = parse(&old);
    let new_doc = parse(&new);
    let full = json_contract::openapi_with_options(
        &old_doc,
        &new_doc,
        None,
        "oldsha",
        "newsha",
        EndpointMatching::Exact,
        &[],
        opts(),
    )
    .unwrap();
    let old_contract = full.old.contract.clone();
    let new_contract = full.new.contract.clone();
    let full_changes = full.changes.clone();
    let full_summary = json_contract::Summary {
        operations_added: full.summary.operations_added,
        operations_removed: full.summary.operations_removed,
        operations_changed: full.summary.operations_changed,
        breaking: full.summary.breaking,
        non_breaking: full.summary.non_breaking,
        review: full.summary.review,
        accepted: full.summary.accepted,
    };
    let without = full.without_surfaces();
    assert_eq!(without.changes, full_changes);
    assert_eq!(without.summary.review, full_summary.review);
    assert_eq!(
        without.summary.operations_changed,
        full_summary.operations_changed
    );
    assert_eq!(
        without.changes.iter().map(|c| &c.id).collect::<Vec<_>>(),
        full_changes.iter().map(|c| &c.id).collect::<Vec<_>>()
    );
    assert_eq!(old_contract, openapi::adapt(&old_doc));
    assert_eq!(new_contract, openapi::adapt(&new_doc));

    let old_proto = proto_doc(issue_proto_pair().0);
    let new_proto = proto_doc(issue_proto_pair().1);
    let changes = protobuf::diff_with_options(&old_proto, &new_proto, opts()).unwrap();
    let old_contract = protobuf::adapt(&old_proto);
    let new_contract = protobuf::adapt(&new_proto);
    let document = json_contract::to_json(
        old_contract.clone(),
        new_contract.clone(),
        changes.clone(),
        "old",
        "new",
        None,
    );
    let summary_review = document.summary.review;
    let summary_changed = document.summary.operations_changed;
    let without = document.without_surfaces();
    assert_eq!(without.changes, changes);
    assert_eq!(without.summary.review, summary_review);
    assert_eq!(without.summary.operations_changed, summary_changed);
    assert_eq!(old_contract, protobuf::adapt(&old_proto));

    let old_gql = gql_doc(r#"type Query { """old field""" ok: Boolean }"#);
    let new_gql = gql_doc(r#"type Query { """new field""" ok: Boolean }"#);
    let changes = graphql::diff_with_options(&old_gql, &new_gql, opts()).unwrap();
    let old_contract = graphql::adapt(&old_gql);
    let new_contract = graphql::adapt(&new_gql);
    let document = json_contract::to_json(
        old_contract.clone(),
        new_contract.clone(),
        changes.clone(),
        "old",
        "new",
        None,
    );
    let summary_review = document.summary.review;
    let summary_changed = document.summary.operations_changed;
    let without = document.without_surfaces();
    assert_eq!(without.changes, changes);
    assert_eq!(without.summary.review, summary_review);
    assert_eq!(without.summary.operations_changed, summary_changed);
    assert_eq!(old_contract, graphql::adapt(&old_gql));
}

#[test]
fn description_options_api_defaults_off() {
    assert_eq!(
        DiffOptions::default(),
        DiffOptions {
            report_descriptions: false
        }
    );

    let (old, new) = issue_openapi_pair();
    let old_doc = parse(&old);
    let new_doc = parse(&new);
    assert!(openapi::diff(&old_doc, &new_doc).unwrap().is_empty());
    assert!(
        openapi::diff_with(&old_doc, &new_doc, EndpointMatching::Exact)
            .unwrap()
            .is_empty()
    );
    assert!(
        openapi::diff_with_extensions(&old_doc, &new_doc, EndpointMatching::Exact, &[])
            .unwrap()
            .is_empty()
    );
    assert!(
        openapi::diff_with_options(
            &old_doc,
            &new_doc,
            EndpointMatching::Exact,
            &[],
            DiffOptions::default()
        )
        .unwrap()
        .is_empty()
    );
    assert_eq!(
        openapi::diff_with_options(&old_doc, &new_doc, EndpointMatching::Exact, &[], opts())
            .unwrap()
            .len(),
        4
    );
    assert!(
        json_contract::openapi(&old_doc, &new_doc, None, "a", "b")
            .unwrap()
            .changes
            .is_empty()
    );
    assert!(
        json_contract::openapi_with(&old_doc, &new_doc, None, "a", "b", EndpointMatching::Exact)
            .unwrap()
            .changes
            .is_empty()
    );
    assert!(
        json_contract::openapi_with_extensions(
            &old_doc,
            &new_doc,
            None,
            "a",
            "b",
            EndpointMatching::Exact,
            &[]
        )
        .unwrap()
        .changes
        .is_empty()
    );
    assert!(
        json_contract::openapi_with_options(
            &old_doc,
            &new_doc,
            None,
            "a",
            "b",
            EndpointMatching::Exact,
            &[],
            DiffOptions::default()
        )
        .unwrap()
        .changes
        .is_empty()
    );
    assert_eq!(
        json_contract::openapi_with_options(
            &old_doc,
            &new_doc,
            None,
            "a",
            "b",
            EndpointMatching::Exact,
            &[],
            opts()
        )
        .unwrap()
        .changes
        .len(),
        4
    );

    let (old_proto_text, new_proto_text) = issue_proto_pair();
    let old_proto = proto_doc(old_proto_text);
    let new_proto = proto_doc(new_proto_text);
    assert!(protobuf::diff(&old_proto, &new_proto).unwrap().is_empty());
    assert!(
        protobuf::diff_with_options(&old_proto, &new_proto, DiffOptions::default())
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        protobuf::diff_with_options(&old_proto, &new_proto, opts())
            .unwrap()
            .len(),
        4
    );

    let old_gql = gql_doc(r#"type Query { """old field""" ok: Boolean }"#);
    let new_gql = gql_doc(r#"type Query { """new field""" ok: Boolean }"#);
    assert!(graphql::diff(&old_gql, &new_gql).unwrap().is_empty());
    assert!(
        graphql::diff_with_options(&old_gql, &new_gql, DiffOptions::default())
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        graphql::diff_with_options(&old_gql, &new_gql, opts())
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn graphql_same_named_type_kind_change_also_reports_description_change() {
    let old = gql_doc("\"\"\"old docs\"\"\"\ntype X { a: String }\n");
    let new = gql_doc("\"\"\"new docs\"\"\"\nscalar X\n");
    let changes = graphql::diff_with_options(&old, &new, opts()).unwrap();
    assert!(
        changes
            .iter()
            .any(|c| c.kind == ChangeKind::TypeKindChanged)
    );
    let desc: Vec<_> = changes
        .iter()
        .filter(|c| c.kind == ChangeKind::DescriptionChanged)
        .collect();
    assert_eq!(desc.len(), 1);
    assert_eq!(desc[0].severity, Severity::Review);
}
