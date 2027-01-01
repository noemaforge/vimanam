use serde_json::Value;

use super::media_key;

#[test]
fn media_key_folds_only_what_rfc_9110_makes_case_insensitive() {
    assert_eq!(media_key("Application/JSON"), "application/json");
    assert_eq!(
        media_key("TEXT/Plain ; Charset=UTF-8;q=1"),
        "text/plain;charset=UTF-8;q=1"
    );
    assert_eq!(media_key("*/*"), "*/*");
    assert_eq!(media_key("a/b;"), "a/b;");
    assert_ne!(
        media_key("a/b;charset=utf-8"),
        media_key("a/b;charset=UTF-8")
    );
    assert_ne!(media_key("application/*"), media_key("application/json"));
}

use super::*;
use crate::diff::test_support::{
    added, change, changed, component, parameter, removed, request, response,
};
use serde_json::json;

// ── diff_values ──────────────────────────────────────────────────────

#[test]
fn diff_values_treats_property_named_properties_as_a_field() {
    // A GeoJSON-style `properties` field is a property, not the keyword:
    // adding it is one property added, not a descent into its schema.
    let old = json!({"type": "object", "properties": {"id": {"type": "string"}}});
    let new = json!({
        "type": "object",
        "properties": {
            "id": {"type": "string"},
            "properties": {"type": "object", "additionalProperties": true}
        }
    });
    let changes = value_changes(&old, &new);
    assert_eq!(
        changes,
        vec![added(
            "/properties/properties",
            json!({"type": "object", "additionalProperties": true})
        )]
    );
    assert_eq!(response(changes[0].clone()), Severity::NonBreaking);
    assert_eq!(request(changes[0].clone()), Severity::NonBreaking);

    // Removing it is likewise one row, and removing a field called
    // `required` or `enum` does not turn into set arithmetic.
    let old = json!({"properties": {
        "properties": {"type": "object"},
        "required": {"type": "array", "items": {"type": "string"}},
        "enum": {"type": "array"}
    }});
    let new = json!({"properties": {}});
    assert_eq!(
        value_changes(&old, &new),
        vec![
            removed("/properties/properties", json!({"type": "object"})),
            removed(
                "/properties/required",
                json!({"type": "array", "items": {"type": "string"}})
            ),
            removed("/properties/enum", json!({"type": "array"})),
        ]
    );
}

#[test]
fn diff_values_treats_property_named_required_as_a_field() {
    let old = json!({"type": "object", "properties": {"required": {"type": "boolean"}}});
    let new = json!({"type": "object", "properties": {"required": {"type": "string"}}});
    let changes = value_changes(&old, &new);
    assert_eq!(
        changes,
        vec![changed(
            "/properties/required/type",
            json!("boolean"),
            json!("string")
        )]
    );
    assert_eq!(request(changes[0].clone()), Severity::Breaking);
    assert_eq!(response(changes[0].clone()), Severity::Breaking);
}

#[test]
fn value_changes_suppresses_required_removal_of_a_removed_property() {
    let old = json!({
        "type": "object",
        "required": ["a", "b"],
        "properties": {"a": {"type": "string"}, "b": {"type": "string"}}
    });
    let new = json!({
        "type": "object",
        "required": ["b"],
        "properties": {"b": {"type": "string"}}
    });
    assert_eq!(
        value_changes(&old, &new),
        vec![removed("/properties/a", json!({"type": "string"}))]
    );

    // Nested schemas get the same treatment, scoped to their own level.
    let old = json!({"items": {
        "required": ["id"],
        "properties": {"id": {"type": "string"}}
    }});
    let new = json!({"items": {"properties": {}}});
    assert_eq!(
        value_changes(&old, &new),
        vec![removed("/items/properties/id", json!({"type": "string"}))]
    );
}

#[test]
fn value_changes_keeps_required_removal_when_the_property_stays() {
    let old = json!({"required": ["a"], "properties": {"a": {"type": "string"}}});
    let new = json!({"properties": {"a": {"type": "string"}}});
    assert_eq!(
        value_changes(&old, &new),
        vec![removed("/required/a", json!("a"))]
    );
}

// ── severity: structural rows ────────────────────────────────────────

#[test]
fn severity_endpoint_rows() {
    assert_eq!(
        severity(&change(ChangeKind::EndpointAdded)),
        Severity::NonBreaking
    );
    assert_eq!(
        severity(&change(ChangeKind::EndpointRemoved {
            was_deprecated: true
        })),
        Severity::Breaking
    );
    assert_eq!(
        severity(&change(ChangeKind::EndpointRemoved {
            was_deprecated: false
        })),
        Severity::Breaking
    );
}

#[test]
fn severity_endpoint_moved_is_breaking() {
    assert_eq!(
        severity(&change(ChangeKind::EndpointMoved {
            from: EndpointRef {
                method: "GET".into(),
                path: "/v1/widgets".into(),
                surface: crate::models::OperationSurface::Path,
            },
            matched_by: MoveRule::VersionSegment,
            old_operation_id: None,
            new_operation_id: None,
        })),
        Severity::Breaking
    );
}

#[test]
fn version_segments_are_whole_v_digit_segments() {
    assert_eq!(
        version_normalized_path("/api/v1/items").as_deref(),
        Some("/api/v*/items")
    );
    assert_eq!(
        version_normalized_path("/V12/items/{id}").as_deref(),
        Some("/v*/items/{id}")
    );
    for unversioned in [
        "/items",
        "/v1beta/items",
        "/v/items",
        "/items/v1x",
        "/av1/x",
    ] {
        assert_eq!(version_normalized_path(unversioned), None, "{unversioned}");
    }
}

#[test]
fn severity_parameter_rows() {
    let name = || "limit".to_string();
    let location = || "query".to_string();
    assert_eq!(
        severity(&change(ChangeKind::ParameterAdded {
            name: name(),
            location: location(),
            required: false
        })),
        Severity::NonBreaking
    );
    assert_eq!(
        severity(&change(ChangeKind::ParameterAdded {
            name: name(),
            location: location(),
            required: true
        })),
        Severity::Breaking
    );
    assert_eq!(
        severity(&change(ChangeKind::ParameterRemoved {
            name: name(),
            location: location()
        })),
        Severity::Breaking
    );
    assert_eq!(
        severity(&change(ChangeKind::ParameterRequiredChanged {
            name: name(),
            location: location(),
            now_required: true
        })),
        Severity::Breaking
    );
    assert_eq!(
        severity(&change(ChangeKind::ParameterRequiredChanged {
            name: name(),
            location: location(),
            now_required: false
        })),
        Severity::NonBreaking
    );
    assert_eq!(
        severity(&change(ChangeKind::ParameterLocationChanged {
            name: name(),
            old_location: location(),
            new_location: "header".into()
        })),
        Severity::Breaking
    );
}

#[test]
fn severity_response_code_rows() {
    assert_eq!(
        severity(&change(ChangeKind::ResponseAdded {
            status: "404".into()
        })),
        Severity::NonBreaking
    );
    assert_eq!(
        severity(&change(ChangeKind::ResponseRemoved {
            status: "404".into()
        })),
        Severity::Breaking
    );
}

#[test]
fn severity_operation_id_rows() {
    let id = |s: &str| Some(s.to_string());
    assert_eq!(
        severity(&change(ChangeKind::OperationIdChanged {
            old: id("a"),
            new: id("b")
        })),
        Severity::Breaking
    );
    assert_eq!(
        severity(&change(ChangeKind::OperationIdChanged {
            old: id("a"),
            new: None
        })),
        Severity::Breaking
    );
    assert_eq!(
        severity(&change(ChangeKind::OperationIdChanged {
            old: None,
            new: id("b")
        })),
        Severity::NonBreaking
    );
}

#[test]
fn severity_deprecated_rows() {
    assert_eq!(
        severity(&change(ChangeKind::DeprecatedChanged { now: true })),
        Severity::NonBreaking
    );
    assert_eq!(
        severity(&change(ChangeKind::DeprecatedChanged { now: false })),
        Severity::NonBreaking
    );
}

// ── severity: parameter schema rows ──────────────────────────────────

#[test]
fn severity_parameter_schema_rows() {
    assert_eq!(
        parameter(changed("/type", json!("string"), json!("integer"))),
        Severity::Breaking
    );
    assert_eq!(
        parameter(removed("/enum/a", json!("a"))),
        Severity::Breaking
    );
    assert_eq!(
        parameter(added("/enum/z", json!("z"))),
        Severity::NonBreaking
    );
    assert_eq!(
        parameter(changed("/format", json!("int32"), json!("int64"))),
        Severity::Review
    );
}

// ── severity: request schema rows ────────────────────────────────────

#[test]
fn severity_request_schema_breaking_rows() {
    // An `enum` restriction appeared: values accepted before now fail.
    assert_eq!(
        request(added("/properties/s/enum", json!(["a"]))),
        Severity::Breaking
    );
    assert_eq!(
        request(added("/required/x", json!("x"))),
        Severity::Breaking
    );
    assert_eq!(
        request(changed("/type", json!("string"), json!("integer"))),
        Severity::Breaking
    );
    assert_eq!(
        request(changed(
            "/properties/a/items/type",
            json!("string"),
            json!("number")
        )),
        Severity::Breaking
    );
    assert_eq!(request(added("/type", json!("string"))), Severity::Breaking);
    assert_eq!(
        request(removed("/properties/x", json!({"type": "string"}))),
        Severity::Breaking
    );
    assert_eq!(
        request(removed("/properties/a/properties/b", json!({}))),
        Severity::Breaking
    );
    assert_eq!(request(removed("/enum/a", json!("a"))), Severity::Breaking);
    assert_eq!(
        request(changed("/additionalProperties", json!(true), json!(false))),
        Severity::Breaking
    );
    assert_eq!(
        request(added("/additionalProperties", json!(false))),
        Severity::Breaking
    );
    // Clients that were sending `null` now get rejected.
    assert_eq!(
        request(changed("/nullable", json!(true), json!(false))),
        Severity::Breaking
    );
    assert_eq!(
        request(removed("/nullable", json!(true))),
        Severity::Breaking
    );
    // Dropping the default `true` is no change; dropping `false` is no
    // narrowing either (absent means `true`), see the no-op test.
    assert_eq!(
        request(changed("/properties/a/nullable", json!(true), json!(false))),
        Severity::Breaking
    );
}

/// #184: writing or dropping `nullable: false` or
/// `additionalProperties: true` leaves the keyword at its default, so it
/// is no change in either table (and not Breaking, as it was).
#[test]
fn severity_keyword_at_default_is_a_no_op() {
    for pointer in ["/nullable", "/properties/a/nullable", "/items/nullable"] {
        assert_eq!(request(added(pointer, json!(false))), Severity::NonBreaking);
        assert_eq!(
            request(removed(pointer, json!(false))),
            Severity::NonBreaking
        );
        assert_eq!(
            response(added(pointer, json!(false))),
            Severity::NonBreaking
        );
        assert_eq!(
            response(removed(pointer, json!(false))),
            Severity::NonBreaking
        );
    }
    for pointer in [
        "/additionalProperties",
        "/properties/a/additionalProperties",
    ] {
        assert_eq!(request(added(pointer, json!(true))), Severity::NonBreaking);
        assert_eq!(
            request(removed(pointer, json!(true))),
            Severity::NonBreaking
        );
        assert_eq!(response(added(pointer, json!(true))), Severity::NonBreaking);
        assert_eq!(
            response(removed(pointer, json!(true))),
            Severity::NonBreaking
        );
    }
    // Under `not` everything stays Review.
    assert_eq!(
        request(added("/not/nullable", json!(false))),
        Severity::Review
    );
    // Moving off the default still has its direction.
    assert_eq!(
        request(added("/nullable", json!(true))),
        Severity::NonBreaking
    );
    assert_eq!(
        response(added("/nullable", json!(true))),
        Severity::Breaking
    );
    assert_eq!(
        request(removed("/nullable", json!(true))),
        Severity::Breaking
    );
    assert_eq!(
        response(removed("/nullable", json!(true))),
        Severity::NonBreaking
    );
    assert_eq!(
        request(added("/additionalProperties", json!(false))),
        Severity::Breaking
    );
    assert_eq!(
        request(removed("/additionalProperties", json!(false))),
        Severity::Review
    );
}

#[test]
fn severity_request_schema_non_breaking_rows() {
    // The `enum` restriction went away: every value is accepted.
    assert_eq!(
        request(removed("/properties/s/enum", json!(["a", "b"]))),
        Severity::NonBreaking
    );
    assert_eq!(
        request(added("/properties/x", json!({"type": "string"}))),
        Severity::NonBreaking
    );
    assert_eq!(
        request(removed("/required/x", json!("x"))),
        Severity::NonBreaking
    );
    assert_eq!(request(added("/enum/z", json!("z"))), Severity::NonBreaking);
    assert_eq!(
        request(added("/nullable", json!(true))),
        Severity::NonBreaking
    );
    assert_eq!(
        request(changed("/properties/a/nullable", json!(false), json!(true))),
        Severity::NonBreaking
    );
}

#[test]
fn severity_const_rows() {
    assert_eq!(request(added("/const", json!("a"))), Severity::Breaking);
    assert_eq!(response(added("/const", json!("a"))), Severity::NonBreaking);
    assert_eq!(
        request(removed("/const", json!("a"))),
        Severity::NonBreaking
    );
    assert_eq!(response(removed("/const", json!("a"))), Severity::Review);
    assert_eq!(
        request(changed("/const", json!("a"), json!("b"))),
        Severity::Breaking
    );
    assert_eq!(
        response(changed("/const", json!("a"), json!("b"))),
        Severity::Review
    );
}

#[test]
fn additional_properties_true_to_type_is_breaking() {
    let from_true = value_changes(
        &json!({"additionalProperties": true}),
        &json!({"additionalProperties": {"type": "string"}}),
    );
    let from_empty = value_changes(
        &json!({"additionalProperties": {}}),
        &json!({"additionalProperties": {"type": "string"}}),
    );
    assert_eq!(from_true, from_empty);
    assert_eq!(from_true.len(), 1);
    assert_eq!(from_true[0].pointer, "/additionalProperties/type");
    assert_eq!(request(from_true[0].clone()), Severity::Breaking);
    assert_eq!(response(from_true[0].clone()), Severity::Breaking);
}

#[test]
fn additional_properties_true_to_format_is_review() {
    let changes = value_changes(
        &json!({"additionalProperties": true}),
        &json!({"additionalProperties": {"format": "date"}}),
    );
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].pointer, "/additionalProperties/format");
    assert_eq!(request(changes[0].clone()), Severity::Review);
    assert_eq!(response(changes[0].clone()), Severity::Review);
}

#[test]
fn additional_properties_empty_to_default_is_review() {
    let changes = value_changes(
        &json!({"additionalProperties": {}}),
        &json!({"additionalProperties": {"default": 5}}),
    );
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].pointer, "/additionalProperties/default");
    assert_eq!(request(changes[0].clone()), Severity::Review);
    assert_eq!(response(changes[0].clone()), Severity::Review);
}

#[test]
fn additional_properties_absent_to_true_is_non_breaking() {
    for change in [
        added("/additionalProperties", json!(true)),
        removed("/additionalProperties", json!(true)),
        added("/additionalProperties", json!({})),
        removed("/additionalProperties", json!({})),
    ] {
        assert_eq!(request(change.clone()), Severity::NonBreaking, "{change:?}");
        assert_eq!(
            response(change.clone()),
            Severity::NonBreaking,
            "{change:?}"
        );
    }
}

#[test]
fn schema_position_only() {
    use crate::diff::value::schema_position;

    assert!(!schema_position("/properties/a/default"));
    assert!(!schema_position("/enum/true"));
    // The class step never rates a value pointer: a boolean change in data is
    // Review in both columns, never Breaking.
    let data = changed("/properties/a/default", json!(true), json!(false));
    assert_eq!(request(data.clone()), Severity::Review);
    assert_eq!(response(data), Severity::Review);
    let enum_member = changed("/enum/true", json!(true), json!(false));
    assert_eq!(request(enum_member.clone()), Severity::Review);
    assert_eq!(response(enum_member), Severity::Review);
    // A schema position does take the class rows.
    assert!(schema_position("/properties/a"));
    let schema = changed("/properties/a", json!({}), json!({"not": {}}));
    assert_eq!(request(schema.clone()), Severity::Breaking);
    assert_eq!(response(schema), Severity::Review);
}

#[test]
fn boolean_class_pairs() {
    let pairs = [
        // (old, new): became never for the first two, left never for the last.
        (json!({}), json!({"not": {}})),
        (json!({"not": {"type": "string"}}), json!({"not": {}})),
        (json!({"not": {}}), json!({"type": "string"})),
        (json!(false), json!({"type": "string"})),
    ];
    for pointer in [
        "/properties/a",
        "/additionalProperties",
        "",
        "/not/properties/a",
    ] {
        let under_not = pointer.starts_with("/not");
        for (old, new) in &pairs {
            let record = changed(pointer, old.clone(), new.clone());
            let from = crate::diff::value::assertion(old);
            let to = crate::diff::value::assertion(new);
            let became_never = to == crate::diff::value::Assertion::Never
                && from != crate::diff::value::Assertion::Never;
            let expected_request = if under_not {
                Severity::Review
            } else if became_never {
                Severity::Breaking
            } else if pointer == "/additionalProperties" {
                Severity::Review
            } else {
                Severity::NonBreaking
            };
            assert_eq!(
                request(record.clone()),
                expected_request,
                "{pointer} {old} -> {new}"
            );
            assert_eq!(
                response(record),
                Severity::Review,
                "{pointer} {old} -> {new}"
            );
        }
    }
    // `{}` -> `{"type": "string"}` at additionalProperties takes the type row
    // (Breaking), not a class row.
    let type_row = value_changes(
        &json!({"additionalProperties": {}}),
        &json!({"additionalProperties": {"type": "string"}}),
    );
    assert_eq!(type_row.len(), 1);
    assert_eq!(type_row[0].pointer, "/additionalProperties/type");
    assert_eq!(request(type_row[0].clone()), Severity::Breaking);
    assert_eq!(response(type_row[0].clone()), Severity::Breaking);
}

#[test]
fn additional_properties_written_at_any() {
    for record in [
        added("/additionalProperties", json!(true)),
        added("/additionalProperties", json!({})),
        removed("/additionalProperties", json!(true)),
        removed("/additionalProperties", json!({})),
    ] {
        assert_eq!(request(record.clone()), Severity::NonBreaking, "{record:?}");
        assert_eq!(
            response(record.clone()),
            Severity::NonBreaking,
            "{record:?}"
        );
    }
    assert_eq!(
        request(added("/additionalProperties", json!(false))),
        Severity::Breaking
    );
    assert_eq!(
        response(added("/additionalProperties", json!(false))),
        Severity::Review
    );
    for record in [
        removed("/additionalProperties", json!(false)),
        changed(
            "/additionalProperties",
            json!({"not": {}}),
            json!({"type": "string"}),
        ),
        added("/additionalProperties", json!({"type": "string"})),
        removed("/additionalProperties", json!({"type": "string"})),
    ] {
        assert_eq!(request(record.clone()), Severity::Review, "{record:?}");
        assert_eq!(response(record.clone()), Severity::Review, "{record:?}");
    }
    // Other positions keep their keyword rows.
    assert_eq!(request(added("/items", json!(true))), Severity::Review);
    assert_eq!(response(added("/items", json!(true))), Severity::Review);
    assert_eq!(
        request(removed("/properties/a", json!(true))),
        Severity::Breaking
    );
    assert_eq!(
        response(removed("/properties/a", json!(true))),
        Severity::Breaking
    );
}

#[test]
fn boolean_schema_rows() {
    let never = value_changes(
        &json!({"properties": {"a": true}}),
        &json!({"properties": {"a": false}}),
    );
    assert_eq!(
        never,
        vec![changed("/properties/a", json!(true), json!(false))]
    );
    assert_eq!(request(never[0].clone()), Severity::Breaking);
    assert_eq!(response(never[0].clone()), Severity::Review);

    let any = value_changes(
        &json!({"properties": {"a": false}}),
        &json!({"properties": {"a": true}}),
    );
    assert_eq!(
        any,
        vec![changed("/properties/a", json!(false), json!(true))]
    );
    assert_eq!(request(any[0].clone()), Severity::NonBreaking);
    assert_eq!(response(any[0].clone()), Severity::Review);

    // Respellings report nothing.
    assert!(
        value_changes(
            &json!({"properties": {"a": true}}),
            &json!({"properties": {"a": {}}})
        )
        .is_empty()
    );
    assert!(
        value_changes(
            &json!({"properties": {"a": false}}),
            &json!({"properties": {"a": {"not": {}}}})
        )
        .is_empty()
    );
}

#[test]
fn webhook_direction_swaps_schema_tables() {
    use crate::models::OperationSurface;
    let webhook_change = |kind: ChangeKind| Change {
        endpoint: EndpointRef {
            method: "POST".into(),
            path: "webhooks/ev".into(),
            surface: OperationSurface::Webhook,
        },
        kind,
    };
    let request_schema = |change: ValueChange| {
        webhook_change(ChangeKind::RequestSchemaChanged {
            media_type: None,
            change,
            fail_closed: None,
        })
    };
    let response_schema = |change: ValueChange| {
        webhook_change(ChangeKind::ResponseSchemaChanged {
            status: "200".into(),
            media_type: None,
            change,
            fail_closed: None,
        })
    };
    let parameter_schema = |change: ValueChange| {
        webhook_change(ChangeKind::ParameterSchemaChanged {
            name: "q".into(),
            location: "query".into(),
            change,
            fail_closed: None,
        })
    };
    // A webhook body/parameter uses the response table; a webhook response
    // uses the request table.
    let required_added = added("/required/id", json!("id"));
    assert_eq!(
        severity(&request_schema(required_added.clone())),
        Severity::NonBreaking
    );
    assert_eq!(
        severity(&response_schema(removed("/required/id", json!("id")))),
        Severity::NonBreaking
    );
    let enum_added = added("/enum/b", json!("b"));
    assert_eq!(
        severity(&parameter_schema(enum_added.clone())),
        Severity::Review
    );
    assert_eq!(severity(&request_schema(enum_added)), Severity::Review);
    // Parameter requiredness rows invert; structural rows do not.
    let now_required = |now_required| {
        webhook_change(ChangeKind::ParameterRequiredChanged {
            name: "q".into(),
            location: "query".into(),
            now_required,
        })
    };
    assert_eq!(severity(&now_required(true)), Severity::NonBreaking);
    assert_eq!(severity(&now_required(false)), Severity::Breaking);
    assert_eq!(
        severity(&webhook_change(ChangeKind::ParameterAdded {
            name: "q".into(),
            location: "query".into(),
            required: true,
        })),
        Severity::NonBreaking
    );
    assert_eq!(
        severity(&webhook_change(ChangeKind::EndpointRemoved {
            was_deprecated: false,
        })),
        Severity::Breaking
    );
    assert_eq!(
        severity(&webhook_change(ChangeKind::EndpointAdded)),
        Severity::NonBreaking
    );
}

#[test]
fn additional_properties_keyword_arms_match_lean_at_non_schema_positions() {
    // `/allOf/not/additionalProperties` is not a schema position (the `not`
    // under the list is not an index), yet `locate` still reports
    // AdditionalProperties. The restored keyword arms match Severity.lean's
    // requestRule/responseRule (Q-4).
    let pointer = "/allOf/not/additionalProperties";
    assert!(!crate::diff::value::schema_position(pointer));
    assert_eq!(request(added(pointer, json!(true))), Severity::NonBreaking);
    assert_eq!(response(added(pointer, json!(true))), Severity::NonBreaking);
    assert_eq!(request(added(pointer, json!(false))), Severity::Breaking);
    assert_eq!(response(added(pointer, json!(false))), Severity::Review);
    assert_eq!(
        request(removed(pointer, json!(true))),
        Severity::NonBreaking
    );
    assert_eq!(
        response(removed(pointer, json!(true))),
        Severity::NonBreaking
    );
}

#[test]
fn severity_request_schema_review_rows() {
    // `not` reverses direction: dropping an excluded enum forbids more.
    assert_eq!(
        request(removed("/properties/s/not/enum", json!(["a"]))),
        Severity::Review
    );
    assert_eq!(
        request(added("/not", json!({"type": "string"}))),
        Severity::Review
    );
    assert_eq!(
        request(changed("/format", json!("float"), json!("double"))),
        Severity::Review
    );
    assert_eq!(
        request(changed("/pattern", json!("a"), json!("b"))),
        Severity::Review
    );
    assert_eq!(
        request(changed("/items/format", json!("a"), json!("b"))),
        Severity::Review
    );
    for whole in ["/allOf", "/anyOf", "/oneOf"] {
        let list = json!([{"type": "string"}]);
        assert_eq!(request(added(whole, list.clone())), Severity::Review);
        assert_eq!(request(removed(whole, list)), Severity::Review);
    }
    assert_eq!(
        request(changed("/additionalProperties", json!(false), json!(true))),
        Severity::Review
    );
    assert_eq!(
        request(added("/additionalProperties", json!({"type": "string"}))),
        Severity::Review
    );
    assert_eq!(
        request(changed("", Value::Null, json!({"type": "object"}))),
        Severity::Review
    );
}

// ── severity: response schema rows ───────────────────────────────────

#[test]
fn severity_response_schema_breaking_rows() {
    assert_eq!(
        response(removed("/properties/x", json!({}))),
        Severity::Breaking
    );
    assert_eq!(
        response(changed("/type", json!("object"), json!("array"))),
        Severity::Breaking
    );
    assert_eq!(
        response(changed(
            "/properties/a/type",
            json!("string"),
            json!("integer")
        )),
        Severity::Breaking
    );
    assert_eq!(
        response(removed("/required/x", json!("x"))),
        Severity::Breaking
    );
    assert_eq!(
        response(added("/nullable", json!(true))),
        Severity::Breaking
    );
    assert_eq!(
        response(changed("/properties/a/nullable", json!(false), json!(true))),
        Severity::Breaking
    );
    // The response schema went away entirely.
    assert_eq!(
        response(changed("", json!({"type": "object"}), Value::Null)),
        Severity::Breaking
    );
}

#[test]
fn severity_response_schema_non_breaking_rows() {
    // A new `enum` restriction narrows what the server returns.
    assert_eq!(
        response(added("/properties/s/enum", json!(["a"]))),
        Severity::NonBreaking
    );
    assert_eq!(
        response(added("/properties/pricing", json!({"type": "object"}))),
        Severity::NonBreaking
    );
    assert_eq!(
        response(added("/required/x", json!("x"))),
        Severity::NonBreaking
    );
    assert_eq!(
        response(changed("/nullable", json!(true), json!(false))),
        Severity::NonBreaking
    );
    assert_eq!(
        response(removed("/nullable", json!(true))),
        Severity::NonBreaking
    );
    // #169: the server stops returning a value; every value clients still
    // receive was valid before.
    assert_eq!(
        response(removed("/enum/a", json!("a"))),
        Severity::NonBreaking
    );
    assert_eq!(
        response(removed("/properties/status/enum/0", json!("retired"))),
        Severity::NonBreaking
    );
}

#[test]
fn severity_response_schema_review_rows() {
    // `not` reverses direction: a smaller excluded set widens the output.
    assert_eq!(
        response(removed("/not/enum/a", json!("a"))),
        Severity::Review
    );
    assert_eq!(
        response(removed("/properties/s/not/properties/x", json!({}))),
        Severity::Review
    );
    // Dropping the restriction widens the response like a new member.
    assert_eq!(
        response(removed("/properties/s/enum", json!(["a", "b"]))),
        Severity::Review
    );
    assert_eq!(
        response(changed("/format", json!("float"), json!("double"))),
        Severity::Review
    );
    // Strictly typed clients reject values they do not know.
    assert_eq!(response(added("/enum/z", json!("z"))), Severity::Review);
    assert_eq!(
        response(added("/properties/status/enum/archived", json!("archived"))),
        Severity::Review
    );
    // A response that gained a body: nothing existing clients parse broke.
    assert_eq!(
        response(changed("", Value::Null, json!({"type": "object"}))),
        Severity::Review
    );
    assert_eq!(
        response(changed("/additionalProperties", json!(true), json!(false))),
        Severity::Review
    );
}

// ── severity: bounds (#284) ──────────────────────────────────────────

/// Every row for every keyword: tightened, loosened, and what neither says.
#[test]
fn severity_bounds_row_by_row() {
    // A keyword, a looser value and a stricter one.
    let rows = [
        ("minimum", json!(1), json!(2)),
        ("exclusiveMinimum", json!(1), json!(1.5)),
        ("exclusiveMinimum", json!(false), json!(true)),
        ("maximum", json!(2), json!(-1)),
        ("exclusiveMaximum", json!(0), json!(-1)),
        ("exclusiveMaximum", json!(false), json!(true)),
        ("minLength", json!(1), json!(2)),
        ("maxLength", json!(2), json!(1)),
        ("minItems", json!(1), json!(2)),
        ("maxItems", json!(2), json!(1)),
        ("minProperties", json!(1), json!(2)),
        ("maxProperties", json!(2), json!(0)),
        ("uniqueItems", json!(false), json!(true)),
        ("multipleOf", json!(2), json!(4)),
        ("multipleOf", json!(0.1), json!(0.3)),
    ];
    for (key, loose, strict) in rows {
        for at in ["", "/properties/a", "/items", "/allOf/0"] {
            let pointer = format!("{at}/{key}");
            let tightened = changed(&pointer, loose.clone(), strict.clone());
            let loosened = changed(&pointer, strict.clone(), loose.clone());
            assert_eq!(both(tightened), (BREAKS, SAFE), "{pointer}");
            assert_eq!(both(loosened), (SAFE, OPEN), "{pointer}");
            let set = both(added(&pointer, strict.clone()));
            assert_eq!(set, (BREAKS, SAFE), "{pointer}");
            let dropped = both(removed(&pointer, strict.clone()));
            assert_eq!(dropped, (SAFE, OPEN), "{pointer}");
        }
        // Not a bound there, and reversed there.
        for pointer in [format!("/not/{key}"), format!("/default/{key}")] {
            let change = changed(&pointer, loose.clone(), strict.clone());
            assert_eq!(both(change), (OPEN, OPEN), "{pointer}");
        }
    }
    assert_eq!(both(added("/pattern", json!("^a$"))), (BREAKS, SAFE));
    assert_eq!(both(removed("/pattern", json!("^a$"))), (SAFE, OPEN));
    let other = changed("/pattern", json!("^a$"), json!("^b$"));
    assert_eq!(both(other), (OPEN, OPEN));
    // Neither divides the other.
    let crossed = changed("/multipleOf", json!(2), json!(3));
    assert_eq!(both(crossed), (BREAKS, OPEN));
    // Nothing to compare: no bound, or a number that lost digits when it was read.
    for (key, old, new) in [
        ("minimum", json!(1), json!("2")),
        ("minLength", json!(1), Value::Null),
        ("uniqueItems", json!(true), json!(1)),
        ("pattern", json!("a"), json!(1)),
        ("multipleOf", json!(2), json!(0)),
        ("multipleOf", json!(2), json!(1e300)),
        ("multipleOf", json!(0.1), json!(0.12345678901234568)),
        ("exclusiveMinimum", json!(true), json!(5)),
    ] {
        let pointer = format!("/{key}");
        assert_eq!(both(changed(&pointer, old, new)), (OPEN, OPEN), "{key}");
    }
}

/// What the rest of the schema says about a bound decides instead of its values.
#[test]
fn severity_bounds_read_the_evidence() {
    let with = |change: ValueChange, set: fn(&mut super::Evidence)| {
        let mut change = change;
        set(&mut change.evidence);
        both(change)
    };
    let swapped = || changed("/exclusiveMinimum", json!(true), json!(5));
    assert_eq!(with(swapped(), |e| e.tightens_bound = true), (BREAKS, SAFE));
    assert_eq!(with(swapped(), |e| e.loosens_bound = true), (SAFE, OPEN));
    let stricter = added("/minLength", json!(3));
    assert_eq!(with(stricter, |e| e.refuses_nothing = true), (OPEN, OPEN));
    // In a member of a `oneOf` that may overlap another one.
    let stricter = added("/oneOf/0/minLength", json!(3));
    assert_eq!(with(stricter, |e| e.may_overlap = true), (BREAKS, OPEN));
    let looser = removed("/oneOf/0/minLength", json!(3));
    assert_eq!(with(looser, |e| e.may_overlap = true), (OPEN, OPEN));
}

// ── severity: sets of types and members of compositions (#281–#283) ──

/// `(request, response)` for one change.
fn both(change: ValueChange) -> (Severity, Severity) {
    (request(change.clone()), response(change))
}

const BREAKS: Severity = Severity::Breaking;
const SAFE: Severity = Severity::NonBreaking;
const OPEN: Severity = Severity::Review;

#[test]
fn severity_types_are_compared_as_sets() {
    for (old, new, expected) in [
        ("integer", "number", (SAFE, BREAKS)),
        ("number", "integer", (BREAKS, SAFE)),
        ("integer", "integer | string", (SAFE, BREAKS)),
        ("integer | string", "integer", (BREAKS, SAFE)),
        ("integer | string", "number | string", (SAFE, BREAKS)),
        ("string", "null | string", (SAFE, BREAKS)),
        ("null", "null | string", (SAFE, BREAKS)),
        // The same set, written differently.
        ("integer | number", "number", (SAFE, SAFE)),
        // Neither holds the other.
        ("string", "integer", (BREAKS, BREAKS)),
        ("integer | string", "number", (BREAKS, BREAKS)),
        ("object", "array", (BREAKS, BREAKS)),
        // Not a JSON Schema type.
        ("file", "string", (BREAKS, BREAKS)),
        ("string", "string | file", (BREAKS, BREAKS)),
    ] {
        for pointer in [
            "/type",
            "/properties/a/type",
            "/items/type",
            "/anyOf/0/type",
        ] {
            let change = changed(pointer, json!(old), json!(new));
            assert_eq!(both(change), expected, "{pointer}: {old} -> {new}");
        }
        let change = changed("/not/type", json!(old), json!(new));
        assert_eq!(both(change), (OPEN, OPEN), "not: {old} -> {new}");
    }
    // The whole keyword has a rule of its own.
    assert_eq!(both(added("/type", json!("string"))), (BREAKS, BREAKS));
    assert_eq!(both(removed("/type", json!("string"))), (BREAKS, BREAKS));
}

#[test]
fn severity_members_of_compositions() {
    let member = || json!({"type": "string"});
    let null = || json!({"type": "null"});
    for union in ["/anyOf/1", "/oneOf/1", "/properties/a/anyOf/1"] {
        assert_eq!(both(added(union, member())), (SAFE, OPEN), "{union}");
        assert_eq!(both(removed(union, member())), (BREAKS, SAFE), "{union}");
        // `null` where it was not returned, or no longer accepted.
        assert_eq!(both(added(union, null())), (SAFE, BREAKS), "{union}");
        assert_eq!(both(removed(union, null())), (BREAKS, SAFE), "{union}");
        let nullable = json!({"type": "string", "nullable": true});
        assert_eq!(both(added(union, nullable)), (SAFE, BREAKS), "{union}");
    }
    assert_eq!(both(added("/allOf/1", member())), (BREAKS, SAFE));
    assert_eq!(both(removed("/allOf/1", member())), (SAFE, BREAKS));
    for any in [json!({}), json!(true), json!({"description": "d"})] {
        assert_eq!(both(added("/allOf/1", any.clone())), (SAFE, SAFE));
        assert_eq!(both(removed("/allOf/1", any)), (SAFE, SAFE));
    }
    for list in ["/allOf/1", "/anyOf/1", "/oneOf/1"] {
        let change = added(&format!("/not{list}"), member());
        assert_eq!(both(change), (OPEN, OPEN), "{list}");
    }
    // A position in a tuple is no member of a set.
    assert_eq!(both(added("/prefixItems/1", member())), (OPEN, OPEN));
}

/// What a member overlaps, and what the other side accepts, only ever turns a
/// verdict into Review.
#[test]
fn severity_reads_the_evidence_of_a_change() {
    let with = |mut change: ValueChange, set: fn(&mut Evidence)| {
        set(&mut change.evidence);
        both(change)
    };
    let unclear = |change| with(change, |evidence| evidence.siblings_unclear = true);
    assert_eq!(unclear(added("/minimum", json!(1))), (BREAKS, OPEN));
    assert_eq!(unclear(removed("/minimum", json!(1))), (OPEN, OPEN));
    let member = || json!({"type": "string"});
    let null = || json!({"type": "null"});
    let overlap = |change| with(change, |evidence| evidence.may_overlap = true);
    assert_eq!(overlap(added("/oneOf/1", member())), (OPEN, OPEN));
    assert_eq!(overlap(removed("/oneOf/1", member())), (BREAKS, OPEN));
    assert_eq!(overlap(added("/oneOf/1", null())), (OPEN, BREAKS));
    let wider = |pointer: &str| changed(pointer, json!("integer"), json!("number"));
    assert_eq!(overlap(wider("/oneOf/0/type")), (OPEN, BREAKS));
    let narrower = changed("/oneOf/0/type", json!("number"), json!("integer"));
    assert_eq!(overlap(narrower), (BREAKS, OPEN));
    assert_eq!(overlap(added("/oneOf/0/allOf/1", member())), (BREAKS, OPEN));
    assert_eq!(
        overlap(removed("/oneOf/0/allOf/1", member())),
        (OPEN, BREAKS)
    );
    let required = |pointer: &str| removed(pointer, json!("a"));
    assert_eq!(overlap(required("/oneOf/0/required/a")), (OPEN, BREAKS));
    assert_eq!(overlap(added("/oneOf/0/enum/a", json!("a"))), (OPEN, OPEN));
    assert_eq!(
        overlap(removed("/oneOf/0/enum/a", json!("a"))),
        (BREAKS, OPEN)
    );
    // Declaring a property is Non-breaking whatever values it refuses.
    assert_eq!(
        overlap(added("/oneOf/0/properties/a", member())),
        (SAFE, SAFE)
    );
    // It does not matter what a member without a constraint overlaps.
    assert_eq!(overlap(added("/oneOf/0/allOf/1", json!({}))), (SAFE, SAFE));

    let accepted = |change| with(change, |evidence| evidence.null_on_both_sides = true);
    assert_eq!(accepted(added("/anyOf/1", null())), (SAFE, OPEN));
    assert_eq!(accepted(removed("/anyOf/1", null())), (OPEN, SAFE));

    let declares = |change| with(change, |evidence| evidence.declares_properties = true);
    assert_eq!(declares(added("/allOf/1", member())), (OPEN, SAFE));
    assert_eq!(declares(removed("/allOf/1", member())), (OPEN, BREAKS));
}

/// The flag is on a change only where it decides something, so the ID of any
/// other change does not say that there was an overlap.
#[test]
fn overlap_is_recorded_only_where_it_matters() {
    let matters = |change: ValueChange| super::overlap_matters(&change);
    let member = || json!({"type": "string"});
    assert!(matters(added("/oneOf/1", member())));
    assert!(matters(removed("/oneOf/1", member())));
    assert!(matters(added("/oneOf/0/allOf/1", member())));
    assert!(matters(changed(
        "/oneOf/0/type",
        json!("integer"),
        json!("number")
    )));
    assert!(!matters(changed(
        "/oneOf/0/type",
        json!("string"),
        json!("integer")
    )));
    assert!(!matters(added("/oneOf/0/type", json!("string"))));
    assert!(!matters(added("/oneOf/0/allOf/1", json!({}))));
    assert!(matters(added("/oneOf/0/required/a", json!("a"))));
    assert!(matters(removed("/oneOf/0/required/a", json!("a"))));
    assert!(matters(added("/oneOf/0/enum/a", json!("a"))));
    assert!(matters(removed("/oneOf/0/enum/a", json!("a"))));
    assert!(matters(added("/oneOf/0/nullable", json!(true))));
    assert!(matters(changed("/oneOf/0", json!({"not": {}}), json!({}))));
    assert!(!matters(added("/oneOf/0/nullable", json!(false))));
    assert!(!matters(added("/oneOf/0/properties/a", json!({}))));
    assert!(!matters(removed("/oneOf/0/properties/a", json!({}))));
    assert!(!matters(added("/not/oneOf/1", member())));
    assert!(matters(added("/oneOf/0/minimum", json!(1))));
    assert!(matters(removed("/oneOf/0/minimum", json!(1))));
    assert!(!matters(changed("/oneOf/0/multipleOf", json!(2), json!(3))));
    // What the siblings of a `$ref` leave open is recorded on a bound alone.
    let siblings = |change: ValueChange| super::siblings_matter(&change);
    assert!(siblings(added("/properties/a/minimum", json!(1))));
    assert!(siblings(removed("/maxLength", json!(1))));
    assert!(!siblings(changed("/multipleOf", json!(2), json!(3))));
    assert!(!siblings(changed(
        "/type",
        json!("integer"),
        json!("number")
    )));
    assert!(!siblings(added("/enum/a", json!("a"))));
}

// ── severity: shared component rows (#181) ───────────────────────────

#[test]
fn severity_component_rows_follow_the_usage_direction() {
    use Direction::{Request, Response};
    let rows = [
        // (change, request verdict, response verdict)
        (
            removed("/properties/s/enum/a", json!("a")),
            Severity::Breaking,
            Severity::NonBreaking,
        ),
        (
            added("/properties/s/enum/z", json!("z")),
            Severity::NonBreaking,
            Severity::Review,
        ),
        // Whole `enum` keyword, by direction.
        (
            removed("/properties/s/enum", json!(["a"])),
            Severity::NonBreaking,
            Severity::Review,
        ),
        (
            added("/properties/s/enum", json!(["a"])),
            Severity::Breaking,
            Severity::NonBreaking,
        ),
        // `not` reverses direction: review either way.
        (
            removed("/properties/s/not/enum/a", json!("a")),
            Severity::Review,
            Severity::Review,
        ),
        (
            added("/properties/a/nullable", json!(true)),
            Severity::NonBreaking,
            Severity::Breaking,
        ),
        (
            added("/required/x", json!("x")),
            Severity::Breaking,
            Severity::NonBreaking,
        ),
        (
            removed("/properties/x", json!({})),
            Severity::Breaking,
            Severity::Breaking,
        ),
        (
            changed("/format", json!("int32"), json!("int64")),
            Severity::Review,
            Severity::Review,
        ),
        // A schema that went away entirely.
        (
            changed("", json!({"type": "object"}), Value::Null),
            Severity::Review,
            Severity::Breaking,
        ),
    ];
    for (value, on_request, on_response) in rows {
        assert_eq!(component(Request, value.clone()), on_request, "{value:?}");
        assert_eq!(component(Response, value.clone()), on_response, "{value:?}");
        // Exactly the tables an operation's own schema uses.
        assert_eq!(component(Request, value.clone()), request(value.clone()));
        assert_eq!(component(Response, value.clone()), response(value));
    }
}

#[cfg(feature = "openapi")]
mod component_tests {
    use super::*;

    fn component_doc(schemas: Value, paths: Value) -> ApiDocumentation {
        let spec = json!({
            "openapi": "3.0.3",
            "info": {"title": "T", "version": "1"},
            "paths": paths,
            "components": {"schemas": schemas}
        });
        crate::parse_openapi_bytes(&serde_json::to_vec(&spec).unwrap(), "json", None).unwrap()
    }

    fn body(schema: Value) -> Value {
        json!({"content": {"application/json": {"schema": schema}}})
    }

    fn ok(schema: Value) -> Value {
        json!({"200": {"description": "ok", "content": {"application/json": {"schema": schema}}}})
    }

    #[test]
    fn a_component_shared_by_request_and_response_reports_each_direction_once() {
        let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let paths = json!({
            "/a": {"post": {"requestBody": body(r("Wrap")), "responses": ok(r("Status"))}},
            "/b": {"get": {"responses": ok(json!({"type": "array", "items": r("Wrap")}))}},
            "/c": {"get": {"parameters": [{"name": "s", "in": "query", "schema": r("Status")}],
                           "responses": ok(json!({"type": "string"}))}}
        });
        let schemas = |values: Value| {
            json!({
                "Wrap": {"type": "object", "properties": {"status": r("Status"), "self": r("Wrap")}},
                "Status": {"type": "string", "enum": values}
            })
        };
        let old = component_doc(schemas(json!(["a", "b"])), paths.clone());
        let new = component_doc(schemas(json!(["a"])), paths);
        let result = diff(&old, &new);
        let rows: Vec<(Direction, Severity, usize)> = result
            .changes
            .iter()
            .map(|change| match &change.kind {
                ChangeKind::ComponentSchemaChanged {
                    component,
                    direction,
                    change: value,
                    uses,
                    ..
                } => {
                    assert_eq!(component.old, "Status");
                    assert!(!component.renamed());
                    assert_eq!(value.pointer, "/enum/b");
                    assert_eq!(change.endpoint, uses[0].endpoint);
                    (*direction, severity(change), uses.len())
                }
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        // Request uses: POST /a body (via Wrap) and GET /c's parameter;
        // response uses: POST /a 200 and GET /b 200 (via Wrap, a cycle).
        assert_eq!(
            rows,
            vec![
                (Direction::Request, Severity::Breaking, 2),
                (Direction::Response, Severity::NonBreaking, 2),
            ]
        );
        assert!(result.has_breaking());
        assert_eq!(result.endpoints_changed(), 3);
    }

    #[test]
    fn a_retargeted_reference_compares_the_two_components() {
        let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let doc = |schemas: &Value, target: &str| {
            component_doc(
                schemas.clone(),
                json!({"/p": {"get": {"responses": ok(r(target))}}}),
            )
        };
        let schemas = json!({
            "Pet": {"type": "object", "properties": {"name": {"type": "string"}}},
            "Dog": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}}
        });
        // The retarget itself (review: typed clients depend on the name),
        // then the structural difference between the two components.
        assert_eq!(
            rows(&diff(&doc(&schemas, "Pet"), &doc(&schemas, "Dog"))),
            vec![
                (
                    "/p".into(),
                    "component",
                    "Pet->Dog/$ref".into(),
                    Severity::Review
                ),
                (
                    "/p".into(),
                    "component",
                    "Pet->Dog/required/name".into(),
                    Severity::NonBreaking
                ),
            ]
        );

        // Two names for the same shape: only the retarget.
        let same = json!({
            "Pet": {"type": "object"},
            "Dog": {"type": "object", "description": "a dog"}
        });
        let result = diff(&doc(&same, "Pet"), &doc(&same, "Dog"));
        assert_eq!(
            rows(&result),
            vec![(
                "/p".into(),
                "component",
                "Pet->Dog/$ref".into(),
                Severity::Review
            )]
        );
        let ChangeKind::ComponentSchemaChanged { change, .. } = &result.changes[0].kind else {
            panic!("{result:#?}");
        };
        assert_eq!(
            change.kind,
            ValueChangeKind::Changed {
                old: json!("Pet"),
                new: json!("Dog")
            }
        );
    }

    #[test]
    fn inline_and_inline_to_ref_changes_stay_at_the_use_site() {
        let paths = |schema: Value| json!({"/p": {"get": {"responses": ok(schema)}}});
        let schemas = json!({"Pet": {"type": "object", "properties": {"name": {"type": "string"}, "age": {"type": "integer"}}}});
        let old = component_doc(
            schemas.clone(),
            paths(json!({"type": "object", "properties": {"name": {"type": "string"}}})),
        );
        let new = component_doc(schemas, paths(json!({"$ref": "#/components/schemas/Pet"})));
        let result = diff(&old, &new);
        assert_eq!(
            result.changes,
            vec![Change {
                endpoint: EndpointRef {
                    method: "GET".into(),
                    path: "/p".into(),
                    surface: crate::models::OperationSurface::Path,
                },
                kind: ChangeKind::ResponseSchemaChanged {
                    media_type: None,
                    status: "200".into(),
                    change: added("/properties/age", json!({"type": "integer"})),
                    fail_closed: None,
                },
            }]
        );
    }

    /// `(endpoint path, kind label, pointer, severity)` of every change.
    fn rows(result: &SpecDiff) -> Vec<(String, &'static str, String, Severity)> {
        result
            .changes
            .iter()
            .map(|change| {
                let (label, pointer) = match &change.kind {
                    ChangeKind::ResponseSchemaChanged { change: value, .. } => {
                        ("response", value.pointer.clone())
                    }
                    ChangeKind::ComponentSchemaChanged {
                        component,
                        change: value,
                        ..
                    } => (
                        "component",
                        format!("{}->{}{}", component.old, component.new, value.pointer),
                    ),
                    other => panic!("unexpected {other:?}"),
                };
                (
                    change.endpoint.path.clone(),
                    label,
                    pointer,
                    severity(change),
                )
            })
            .collect()
    }

    #[test]
    fn a_component_declared_on_one_side_is_compared_at_the_use_site() {
        // Resolution leaves an undeclared target as the literal
        // `{"$ref": ...}`; that comparison stays at the use, as before 2.3.
        let r = json!({"$ref": "#/components/schemas/Pet"});
        let old = component_doc(
            json!({}),
            json!({"/p": {"get": {"responses": ok(r.clone())}}}),
        );
        let new = component_doc(
            json!({"Pet": {"type": "object"}}),
            json!({"/p": {"get": {"responses": ok(r)}}}),
        );
        assert_eq!(
            rows(&diff(&old, &new)),
            vec![
                ("/p".into(), "response", "/$ref".into(), Severity::Review),
                ("/p".into(), "response", "/type".into(), Severity::Breaking),
            ]
        );
    }

    #[test]
    fn a_removed_alias_is_not_a_retarget_of_its_target() {
        // #182 review: `Alias` (a bare `$ref` to the unchanged `Base`) is
        // deleted while `GET /a` still references it.
        let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let base = json!({"type": "object", "properties": {"a": {"type": "string"}}});
        let paths = json!({"/a": {"get": {"responses": ok(r("Alias"))}}});
        let old = component_doc(
            json!({"Alias": r("Base"), "Base": base.clone()}),
            paths.clone(),
        );
        let new = component_doc(json!({"Base": base}), paths);
        let result = diff(&old, &new);
        assert_eq!(
            rows(&result),
            vec![
                (
                    "/a".into(),
                    "response",
                    "/properties/a".into(),
                    Severity::Breaking
                ),
                ("/a".into(), "response", "/type".into(), Severity::Breaking),
                ("/a".into(), "response", "/$ref".into(), Severity::Review),
            ]
        );

        // The same along a chain: L0 -> L1 -> L2 -> Leaf, and L1 is deleted.
        let chain = |with_l1: bool| {
            let mut schemas = json!({
                "L0": r("L1"), "L1": r("L2"), "L2": r("Leaf"), "Leaf": {"type": "string"}
            });
            if !with_l1 {
                schemas.as_object_mut().unwrap().remove("L1");
            }
            component_doc(schemas, json!({"/c": {"get": {"responses": ok(r("L0"))}}}))
        };
        // L0 itself is declared on both sides and its reference now dangles:
        // a real change inside L0, never a retarget along the chain.
        let result = diff(&chain(true), &chain(false));
        assert_eq!(
            rows(&result),
            vec![
                (
                    "/c".into(),
                    "component",
                    "L0->L0/type".into(),
                    Severity::Breaking
                ),
                (
                    "/c".into(),
                    "component",
                    "L0->L0/$ref".into(),
                    Severity::Review
                ),
            ]
        );
    }

    #[test]
    fn a_recursive_component_behind_an_overriding_sibling_is_reported_once() {
        // #182 review: the use overlays `nullable` on X, and X references
        // itself. With refs as edges the cycle is an ordinary graph cycle:
        // X's change is reported once, at X.
        let x = |v: &str| {
            json!({"type": "object", "properties": {
                "self": {"$ref": "#/components/schemas/X"}, "v": {"type": v}
            }})
        };
        let paths = json!({"/x": {"get": {"responses": ok(
            json!({"$ref": "#/components/schemas/X", "nullable": true})
        )}}});
        let old = component_doc(json!({"X": x("string")}), paths.clone());
        let new = component_doc(json!({"X": x("integer")}), paths);
        assert_eq!(
            rows(&diff(&old, &new)),
            vec![(
                "/x".into(),
                "component",
                "X->X/properties/v/type".into(),
                Severity::Breaking
            )]
        );
    }

    #[test]
    fn a_sibling_that_pins_a_keyword_masks_that_change_at_its_use() {
        let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let paths = json!({"/p": {"get": {"responses": ok(
            json!({"$ref": "#/components/schemas/Leaf", "type": "string"})
        )}}, "/q": {"get": {"responses": ok(r("Leaf"))}}});
        let old = component_doc(json!({"Leaf": {"type": "string"}}), paths.clone());
        let new = component_doc(json!({"Leaf": {"type": "integer"}}), paths);
        let result = diff(&old, &new);
        assert_eq!(result.changes.len(), 1, "{result:#?}");
        let ChangeKind::ComponentSchemaChanged { uses, .. } = &result.changes[0].kind else {
            panic!("{result:#?}");
        };
        // Only the unpinned use reaches the change.
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0].endpoint.path, "/q");
    }

    #[test]
    fn an_indirect_cycle_behind_an_overriding_sibling_is_reported_once() {
        // #182 rounds 2-3: X -> Y -> X behind an overlay, the self-reference
        // spelled either way, and a self-reference that itself overlays a key.
        let x = |s: &str, self_ref: &str| {
            json!({
                "X": {"type": "object", "properties": {"y": {"$ref": "#/components/schemas/Y"}, "s": {"type": s}}},
                "Y": {"type": "object", "properties": {"x": {"$ref": self_ref, "type": "object"}}}
            })
        };
        let paths = json!({"/a": {"get": {"responses": ok(
            json!({"$ref": "#/components/schemas/X", "nullable": true})
        )}}});
        let expected = vec![(
            "/a".into(),
            "component",
            "X->X/properties/s/type".into(),
            Severity::Breaking,
        )];
        for self_ref in ["#/components/schemas/X", "#/definitions/X"] {
            let old = component_doc(x("string", self_ref), paths.clone());
            let new = component_doc(x("integer", self_ref), paths.clone());
            assert_eq!(rows(&diff(&old, &new)), expected, "{self_ref}");
        }
        // #182 round 3: a direct self-reference with an overlay, reached
        // through a plain reference.
        let page = |x: &str| {
            json!({"Page": {"type": "object", "properties": {
                "self": {"$ref": "#/components/schemas/Page", "type": "object"},
                "x": {"type": x}
            }}})
        };
        let plain =
            json!({"/a": {"get": {"responses": ok(json!({"$ref": "#/components/schemas/Page"}))}}});
        let old = component_doc(page("object"), plain.clone());
        let new = component_doc(page("boolean"), plain);
        assert_eq!(
            rows(&diff(&old, &new)),
            vec![(
                "/a".into(),
                "component",
                "Page->Page/properties/x/type".into(),
                Severity::Breaking
            )]
        );
    }

    #[test]
    fn a_retarget_behind_an_overlay_compares_the_two_components() {
        // #182 rounds 2-3: X and Y reference themselves; the use moves from an
        // overlaid X to an overlaid Y.
        let schemas = |y_type: &str| {
            json!({
                "X": {"type": "object", "properties": {"p": {"$ref": "#/components/schemas/X"}, "s": {"type": "string"}}},
                "Y": {"type": "object", "properties": {"p": {"$ref": "#/components/schemas/Y"}, "s": {"type": y_type}}}
            })
        };
        let path = |name: &str| {
            json!({"/a": {"get": {"responses": ok(
                json!({"$ref": format!("#/components/schemas/{name}"), "nullable": true})
            )}}})
        };
        let old = component_doc(schemas("string"), path("X"));
        // Same shape: only the retarget, once, although the pair is reached
        // again through its own self-reference.
        let new = component_doc(schemas("string"), path("Y"));
        assert_eq!(
            rows(&diff(&old, &new)),
            vec![(
                "/a".into(),
                "component",
                "X->Y/$ref".into(),
                Severity::Review
            )]
        );
        let new = component_doc(schemas("integer"), path("Y"));
        assert_eq!(
            rows(&diff(&old, &new)),
            vec![
                (
                    "/a".into(),
                    "component",
                    "X->Y/$ref".into(),
                    Severity::Review
                ),
                (
                    "/a".into(),
                    "component",
                    "X->Y/properties/s/type".into(),
                    Severity::Breaking
                ),
            ]
        );
    }

    #[test]
    fn an_overlay_masks_the_targets_change_under_the_overridden_key() {
        // The use pins `properties` wholesale: X's change under it (and the
        // reference to Z it holds) is invisible there, but not at a plain use.
        let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let x = |t: &str| json!({"type": "object", "properties": {"z": r("Z"), "t": {"type": t}}});
        let paths = json!({
            "/pinned": {"get": {"responses": ok(json!({"$ref": "#/components/schemas/X", "properties": {}}))}},
            "/plain": {"get": {"responses": ok(r("X"))}}
        });
        let z = |t: &str| json!({"type": t});
        let old = component_doc(json!({"X": x("string"), "Z": z("string")}), paths.clone());
        let new = component_doc(json!({"X": x("integer"), "Z": z("integer")}), paths);
        assert_eq!(
            rows(&diff(&old, &new)),
            vec![
                (
                    "/plain".into(),
                    "component",
                    "X->X/properties/t/type".into(),
                    Severity::Breaking
                ),
                (
                    "/plain".into(),
                    "component",
                    "Z->Z/type".into(),
                    Severity::Breaking
                ),
            ]
        );
    }

    #[test]
    fn an_overlay_reads_the_target_through_alias_chains() {
        // #182 round 4: a sibling on one side only is compared against the
        // other side's effective value, which resolution finds by following
        // the alias chain.
        let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let with = |name: &str, ty: &str| json!({"$ref": format!("#/components/schemas/{name}"), "type": ty});
        let doc = |schemas: &Value, use_: Value| {
            component_doc(
                schemas.clone(),
                json!({"/x": {"post": {"requestBody": body(use_.clone()), "responses": ok(use_)}}}),
            )
        };
        let one_hop = json!({"A": r("B"), "B": {"type": "integer"}});
        // al1: the sibling restates what the alias resolves to.
        assert!(
            diff(&doc(&one_hop, with("A", "integer")), &doc(&one_hop, r("A")))
                .changes
                .is_empty()
        );
        // al2: the sibling appears on the new side only.
        let type_rows = |result: SpecDiff| -> Vec<String> {
            result
                .changes
                .iter()
                .map(|change| match &change.kind {
                    ChangeKind::RequestSchemaChanged { change: value, .. }
                    | ChangeKind::ResponseSchemaChanged { change: value, .. } => {
                        format!("{} {:?}", value.pointer, value.kind)
                    }
                    other => panic!("unexpected {other:?}"),
                })
                .collect()
        };
        let changed =
            "/type Changed { old: String(\"integer\"), new: String(\"string\") }".to_string();
        assert_eq!(
            type_rows(diff(
                &doc(&one_hop, r("A")),
                &doc(&one_hop, with("A", "string"))
            )),
            vec![changed.clone(), changed.clone()]
        );
        // Two hops.
        let two_hops = json!({"A": r("M"), "M": r("B"), "B": {"type": "integer"}});
        assert!(
            diff(
                &doc(&two_hops, with("A", "integer")),
                &doc(&two_hops, r("A"))
            )
            .changes
            .is_empty()
        );
        assert_eq!(
            type_rows(diff(
                &doc(&two_hops, r("A")),
                &doc(&two_hops, with("A", "string"))
            )),
            vec![changed.clone(), changed]
        );
        // An alias cycle resolves to nothing: the sibling is all there is.
        let cycle = json!({"A": r("B"), "B": r("A")});
        assert_eq!(
            type_rows(diff(
                &doc(&cycle, r("A")),
                &doc(&cycle, with("A", "string"))
            )),
            vec![
                "/type Added(String(\"string\"))".to_string(),
                "/type Added(String(\"string\"))".to_string()
            ]
        );
    }

    /// `(negated, severity, pointer)` of every component record.
    fn negation_rows(result: &SpecDiff) -> Vec<(bool, Severity, String)> {
        result
            .changes
            .iter()
            .map(|change| match &change.kind {
                ChangeKind::ComponentSchemaChanged {
                    negated,
                    change: value,
                    ..
                } => (*negated, severity(change), value.pointer.clone()),
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_component_reached_through_not_is_review() {
        // #182 reference-model F1: `not` sits above the hop, so the relative
        // component pointer cannot show it; the reach carries it instead.
        let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let e = |values: Value| json!({"type": "string", "enum": values});
        let doc = |schemas: Value, body_schema: Value| {
            component_doc(
                schemas,
                json!({"/x": {"post": {"requestBody": body(body_schema), "responses": ok(json!({"type": "string"}))}}}),
            )
        };
        let narrowed = |body_schema: Value, extra: Value| {
            let mut old = json!({"E": e(json!(["a", "b"]))});
            let mut new = json!({"E": e(json!(["a"]))});
            for (name, schema) in extra.as_object().unwrap() {
                old[name] = schema.clone();
                new[name] = schema.clone();
            }
            diff(&doc(old, body_schema.clone()), &doc(new, body_schema))
        };
        let review = vec![(true, Severity::Review, "/enum/b".to_string())];

        // The F1 pair, and its inline twin for comparison.
        let result = narrowed(json!({"not": r("E")}), json!({}));
        assert_eq!(negation_rows(&result), review);
        assert!(!result.has_breaking());
        let inline = |values: Value| doc(json!({}), json!({"not": e(values)}));
        let inline_result = diff(&inline(json!(["a", "b"])), &inline(json!(["a"])));
        assert_eq!(inline_result.count(Severity::Review), 1);
        assert!(!inline_result.has_breaking());

        // The same component reached plainly and through `not` by one body:
        // a breaking plain record and a review negated one.
        let both = narrowed(
            json!({"type": "object", "properties": {"p": r("E"), "q": {"not": r("E")}}}),
            json!({}),
        );
        assert_eq!(
            negation_rows(&both),
            vec![
                (false, Severity::Breaking, "/enum/b".to_string()),
                (true, Severity::Review, "/enum/b".to_string()),
            ]
        );
        assert!(both.has_breaking());

        // `not` -> alias -> target.
        assert_eq!(
            negation_rows(&narrowed(json!({"not": r("A")}), json!({"A": r("E")}))),
            review
        );
        // `not` inside a component the body reaches through a `$ref`.
        assert_eq!(
            negation_rows(&narrowed(r("W"), json!({"W": {"not": r("E")}}))),
            review
        );
        // A property named `not` is not the keyword.
        assert_eq!(
            negation_rows(&narrowed(
                json!({"type": "object", "properties": {"not": r("E")}}),
                json!({})
            )),
            vec![(false, Severity::Breaking, "/enum/b".to_string())]
        );
    }
}

/// `severity_on(Path, c)` is today's `severity` arm for arm (#167), so no
/// existing change's verdict moves; a webhook is the only surface that differs,
/// and only for the three schema tables, the two parameter requiredness rows
/// and the security rows.
#[test]
fn severity_on_path_is_severity_for_every_kind() {
    use super::test_support::{added, change, removed};
    use crate::models::OperationSurface;

    let kinds = vec![
        ChangeKind::EndpointAdded,
        ChangeKind::EndpointRemoved {
            was_deprecated: false,
        },
        ChangeKind::ParameterAdded {
            name: "q".into(),
            location: "query".into(),
            required: true,
        },
        ChangeKind::ParameterAdded {
            name: "q".into(),
            location: "query".into(),
            required: false,
        },
        ChangeKind::ParameterRemoved {
            name: "q".into(),
            location: "query".into(),
        },
        ChangeKind::ParameterRequiredChanged {
            name: "q".into(),
            location: "query".into(),
            now_required: true,
        },
        ChangeKind::ParameterRequiredChanged {
            name: "q".into(),
            location: "query".into(),
            now_required: false,
        },
        ChangeKind::ParameterLocationChanged {
            name: "q".into(),
            old_location: "query".into(),
            new_location: "header".into(),
        },
        ChangeKind::ParameterSchemaChanged {
            name: "q".into(),
            location: "query".into(),
            change: added("/required/id", json!("id")),
            fail_closed: None,
        },
        ChangeKind::RequestSchemaChanged {
            media_type: None,
            change: added("/required/id", json!("id")),
            fail_closed: None,
        },
        ChangeKind::ResponseSchemaChanged {
            status: "200".into(),
            media_type: None,
            change: removed("/required/id", json!("id")),
            fail_closed: None,
        },
        ChangeKind::RequestMediaTypeAdded {
            media_type: "application/json".into(),
        },
        ChangeKind::ResponseMediaTypeRemoved {
            status: "200".into(),
            media_type: "application/json".into(),
        },
        ChangeKind::ResponseAdded {
            status: "201".into(),
        },
        ChangeKind::ResponseRemoved {
            status: "404".into(),
        },
        ChangeKind::OperationIdChanged {
            old: None,
            new: Some("op".into()),
        },
        ChangeKind::DeprecatedChanged { now: true },
        ChangeKind::SecurityChanged {
            change: SecurityChange::rated(Acceptance::Refused, Acceptance::Accepted),
            inherited: false,
        },
        ChangeKind::ComponentSchemaChanged {
            component: ComponentRef {
                old: "P".into(),
                new: "P".into(),
            },
            direction: Direction::Response,
            change: added("/type", json!("string")),
            negated: false,
            fail_closed: None,
            uses: Vec::new(),
        },
    ];
    for kind in kinds {
        let change = change(kind.clone());
        assert_eq!(
            crate::diff::severity::severity_on(OperationSurface::Path, &change),
            crate::diff::severity(&change),
            "{kind:?}"
        );
        // A webhook differs exactly where the surface says so: the two
        // requiredness rows, the three schema tables and the security rows.
        let webhook = crate::diff::severity::severity_on(OperationSurface::Webhook, &change);
        let differs = matches!(
            kind,
            ChangeKind::ParameterRequiredChanged { .. }
                | ChangeKind::ParameterAdded { required: true, .. }
                | ChangeKind::ParameterSchemaChanged { .. }
                | ChangeKind::RequestSchemaChanged { .. }
                | ChangeKind::ResponseSchemaChanged { .. }
                | ChangeKind::SecurityChanged { .. }
        );
        assert_eq!(
            webhook != crate::diff::severity(&change),
            differs,
            "webhook verdict for {kind:?}"
        );
    }
}
