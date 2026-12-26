use super::count::*;
use super::labels::*;
use super::rows::*;
#[cfg(feature = "openapi")]
use super::{INLINE_ROW_BUDGET, SchemaContext};
use crate::models::{ApiDocumentation, Schema};
use indexmap::IndexMap;

// ── helpers ──────────────────────────────────────────────────────────────

/// Convenience: materialise any `Display` as a `String`.
fn display(d: impl std::fmt::Display) -> String {
    d.to_string()
}

fn schema_with_type(t: &str) -> Schema {
    Schema {
        schema_type: Some(t.to_string()),
        ..Schema::default()
    }
}

fn schema_with_type_and_format(t: &str, fmt: &str) -> Schema {
    Schema {
        schema_type: Some(t.to_string()),
        format: Some(fmt.to_string()),
        ..Schema::default()
    }
}

// ── escape_table_cell (#74) ───────────────────────────────────────────

#[test]
fn escape_table_cell_plain_passthrough() {
    assert_eq!(display(escape_table_cell("hello world")), "hello world");
}

#[test]
fn escape_table_cell_escapes_pipe() {
    assert_eq!(display(escape_table_cell("a|b")), r"a\|b");
}

#[test]
fn escape_table_cell_replaces_newline_with_br() {
    assert_eq!(display(escape_table_cell("a\nb")), "a<br/>b");
}

#[test]
fn escape_table_cell_multiple_specials() {
    assert_eq!(display(escape_table_cell("x|y\nz")), r"x\|y<br/>z");
}

#[test]
fn escape_table_cell_empty_string() {
    assert_eq!(display(escape_table_cell("")), "");
}

// ── schema_type_hint (#74) ────────────────────────────────────────────

#[test]
fn schema_type_hint_with_reference() {
    let schema = Schema {
        reference: Some("#/components/schemas/Pet".to_string()),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_hint(&schema)), "ref Pet");
}

#[test]
fn schema_type_hint_with_type() {
    assert_eq!(
        display(schema_type_hint(&schema_with_type("integer"))),
        "integer"
    );
}

#[test]
fn schema_type_hint_properties_returns_object() {
    let schema = Schema {
        properties: Some(indexmap::IndexMap::new()),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_hint(&schema)), "object");
}

#[test]
fn schema_type_hint_items_returns_array() {
    let schema = Schema {
        items: Some(Box::new(schema_with_type("string"))),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_hint(&schema)), "array");
}

#[test]
fn schema_type_hint_unknown_fallback() {
    assert_eq!(display(schema_type_hint(&Schema::default())), "unknown");
}

// ── schema_type_label (#74) ───────────────────────────────────────────

#[test]
fn schema_type_label_plain_string() {
    assert_eq!(
        display(schema_type_label(&schema_with_type("string"))),
        "string"
    );
}

#[test]
fn schema_type_label_type_with_format() {
    assert_eq!(
        display(schema_type_label(&schema_with_type_and_format(
            "integer", "int64"
        ))),
        "integer(int64)"
    );
}

#[test]
fn schema_type_label_array_with_item_type() {
    let schema = Schema {
        schema_type: Some("array".to_string()),
        items: Some(Box::new(schema_with_type("string"))),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "array<string>");
}

#[test]
fn schema_type_label_array_without_items_is_unknown() {
    let schema = Schema {
        schema_type: Some("array".to_string()),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "array<unknown>");
}

#[test]
fn schema_type_label_object_from_properties() {
    let schema = Schema {
        properties: Some(indexmap::IndexMap::new()),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "object");
}

#[test]
fn schema_type_label_inferred_array_from_items() {
    let schema = Schema {
        items: Some(Box::new(schema_with_type("integer"))),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "array<integer>");
}

#[test]
fn schema_type_label_all_of() {
    let schema = Schema {
        all_of: Some(vec![schema_with_type("object")]),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "allOf");
}

#[test]
fn schema_type_label_one_of() {
    let schema = Schema {
        one_of: Some(vec![schema_with_type("string")]),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "oneOf");
}

#[test]
fn schema_type_label_any_of() {
    let schema = Schema {
        any_of: Some(vec![schema_with_type("string")]),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "anyOf");
}

#[test]
fn schema_type_label_enum() {
    let schema = Schema {
        enum_values: Some(vec![
            serde_json::json!("a"),
            serde_json::json!("b"),
            serde_json::json!("c"),
        ]),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "enum[3]");
}

#[test]
fn schema_type_label_unknown_fallback() {
    assert_eq!(display(schema_type_label(&Schema::default())), "unknown");
}

#[test]
fn schema_type_label_nullable_appends_suffix() {
    let schema = Schema {
        schema_type: Some("string".to_string()),
        nullable: Some(true),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "string | null");
}

#[test]
fn schema_type_label_non_nullable_no_suffix() {
    let schema = Schema {
        schema_type: Some("boolean".to_string()),
        nullable: Some(false),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "boolean");
}

#[test]
fn schema_type_label_array_with_ref_item() {
    let schema = Schema {
        schema_type: Some("array".to_string()),
        items: Some(Box::new(Schema {
            reference: Some("#/components/schemas/Pet".to_string()),
            ..Schema::default()
        })),
        ..Schema::default()
    };
    assert_eq!(display(schema_type_label(&schema)), "array<ref Pet>");
}

// ── omission summaries (#161) ────────────────────────────────────────────

fn omission(depth: usize, field: &str, command: &str) -> Omission {
    Omission {
        depth,
        field: field.into(),
        command: command.into(),
        operation: None,
    }
}

fn op_omission(operation: &str, field: &str, command: &str) -> Omission {
    Omission {
        operation: Some(operation.into()),
        ..omission(2, field, command)
    }
}

#[test]
fn field_cut_at_two_depths_counts_once() {
    assert_eq!(
        summarize_omissions(vec![omission(2, "a", "c"), omission(3, "a", "c")], true),
        ["vimanam: omitted nested schema expansion at depths 2-3 for a; retrieve full detail: c"]
    );
    assert_eq!(
        summarize_omissions(
            vec![
                omission(2, "a", "c"),
                omission(3, "a", "c"),
                omission(2, "b", "c"),
            ],
            true,
        ),
        [
            "vimanam: omitted nested schema expansion at depths 2-3 for 2 fields (a, b); retrieve full detail: c"
        ]
    );
}

#[test]
fn same_path_in_different_operations_counts_per_operation() {
    assert_eq!(
        summarize_omissions(
            vec![
                op_omission("POST /a", "node", "c"),
                op_omission("POST /b", "node", "c"),
                op_omission("POST /b", "other", "c"),
            ],
            true,
        ),
        [
            "vimanam: omitted nested schema expansion at depth 2 for 3 fields across 2 operations (node, other); retrieve full detail: c"
        ]
    );
}

#[test]
fn single_omission_keeps_one_line_form() {
    assert_eq!(
        summarize_omissions(vec![omission(2, "a.b", "cmd")], true),
        ["vimanam: omitted nested schema expansion at depth 2 for a.b; retrieve full detail: cmd"]
    );
}

#[test]
fn omissions_group_by_command_in_first_seen_order() {
    let lines = summarize_omissions(
        vec![
            omission(2, "a", "one"),
            omission(3, "b", "two"),
            omission(2, "c", "one"),
            omission(4, "d", "one"),
            omission(2, "a", "one"),
            omission(2, "e", "one"),
        ],
        true,
    );
    assert_eq!(
        lines,
        [
            "vimanam: omitted nested schema expansion at depths 2-4 for 4 fields (a, c, d, ...); retrieve full detail: one",
            "vimanam: omitted nested schema expansion at depth 3 for b; retrieve full detail: two",
        ]
    );
}

#[test]
fn no_hints_summaries_drop_command_but_keep_grouping() {
    assert_eq!(
        summarize_omissions(
            vec![
                omission(2, "a", "c"),
                omission(3, "a", "c"),
                omission(2, "b", "c"),
            ],
            false,
        ),
        ["vimanam: omitted nested schema expansion at depths 2-3 for 2 fields (a, b)"]
    );
    assert_eq!(
        summarize_omissions(vec![omission(2, "a.b", "cmd")], false),
        ["vimanam: omitted nested schema expansion at depth 2 for a.b"]
    );
    assert_eq!(
        summarize_omissions(
            vec![
                op_omission("POST /a", "node", "one"),
                op_omission("POST /b", "node", "one"),
                omission(3, "other", "two"),
            ],
            false,
        ),
        [
            "vimanam: omitted nested schema expansion at depth 2 for 2 fields across 2 operations (node)",
            "vimanam: omitted nested schema expansion at depth 3 for other",
        ]
    );
}

#[test]
fn reachable_component_count_stops_past_cap() {
    let mut doc = ApiDocumentation {
        title: String::new(),
        version: String::new(),
        description: None,
        summary: None,
        license: None,
        json_schema_dialect: None,
        services: Vec::new(),
        endpoints: Vec::new(),
        servers: Vec::new(),
        security_schemes: IndexMap::new(),
        security_definitions: IndexMap::new(),
        security: None,
        schemas: IndexMap::new(),
        unparsed_schemas: IndexMap::new(),
        pointer_targets: IndexMap::new(),
        examples: IndexMap::new(),
        declared_services: indexmap::IndexSet::new(),
        source: Default::default(),
    };
    for i in 0..10 {
        doc.schemas.insert(
            format!("N{i}"),
            Schema {
                reference: Some(format!("#/components/schemas/N{}", (i + 1) % 10)),
                ..Schema::default()
            },
        );
    }
    let root = Schema {
        reference: Some("#/components/schemas/N0".into()),
        ..Schema::default()
    };
    assert_eq!(reachable_component_count(&doc, [&root], 100), 10);
    assert_eq!(reachable_component_count(&doc, [&root], 4), 5);
}

/// Mutually recursive components `C0..Cn`, each with `k` references to the
/// next components plus a scalar, an array of refs and a composition.
#[cfg(feature = "openapi")]
fn cyclic_doc(n: usize, k: usize) -> ApiDocumentation {
    let mut schemas = serde_json::Map::new();
    for i in 0..n {
        let mut properties = serde_json::Map::new();
        properties.insert("id".into(), serde_json::json!({"type": "string"}));
        for j in 1..=k {
            properties.insert(
                format!("r{j}"),
                serde_json::json!({"$ref": format!("#/components/schemas/C{}", (i + j) % n)}),
            );
        }
        properties.insert(
                "list".into(),
                serde_json::json!({"type": "array", "items": {"$ref": format!("#/components/schemas/C{}", (i + 1) % n)}}),
            );
        properties.insert(
                "either".into(),
                serde_json::json!({"oneOf": [{"$ref": "#/components/schemas/Missing"}, {"type": "integer"}]}),
            );
        properties.insert(
                "extra".into(),
                serde_json::json!({"type": "object", "additionalProperties": {"$ref": format!("#/components/schemas/C{}", (i + 2) % n)}}),
            );
        schemas.insert(
            format!("C{i}"),
            serde_json::json!({"type": "object", "properties": properties}),
        );
    }
    let spec = serde_json::json!({
        "openapi": "3.0.0",
        "info": {"title": "Cyclic", "version": "1"},
        "paths": {},
        "components": {"schemas": schemas},
    });
    crate::parser::parse_openapi_bytes(spec.to_string().as_bytes(), "json", None)
        .expect("cyclic spec parses")
}

#[cfg(feature = "openapi")]
fn rendered_rows(doc: &ApiDocumentation, schema: &Schema, selected: bool) -> usize {
    let mut ctx = SchemaContext::new(doc, true);
    ctx.selected = selected;
    let mut rows = Vec::new();
    collect_schema_rows(
        schema,
        "root",
        None,
        &mut rows,
        &mut Vec::new(),
        0,
        &mut ctx,
    );
    rows.len()
}

#[cfg(feature = "openapi")]
#[test]
fn inline_row_count_matches_the_inline_render() {
    for (n, k) in [(1, 1), (3, 2), (5, 2), (4, 3)] {
        let doc = cyclic_doc(n, k);
        for schema in doc.schemas.values() {
            for selected in [false, true] {
                let rows = rendered_rows(&doc, schema, selected);
                assert_eq!(
                    inline_row_count(&doc, [schema], selected, usize::MAX - 1),
                    rows,
                    "n={n} k={k} selected={selected}"
                );
            }
        }
    }
}

#[cfg(feature = "openapi")]
#[test]
fn inline_row_count_stops_past_cap() {
    let doc = cyclic_doc(40, 4);
    let root = &doc.schemas["C0"];
    assert_eq!(inline_row_count(&doc, [root], false, 1_000), 1_001);
    assert_eq!(
        inline_row_count(&doc, [root, root], false, INLINE_ROW_BUDGET),
        INLINE_ROW_BUDGET + 1
    );
}

#[test]
fn keyword_details_render_const_examples_and_3_1_constraints() {
    let schema: Schema = serde_json::from_value(serde_json::json!({
        "type": "string",
        "const": false,
        "examples": ["a"],
        "contentEncoding": "base64",
        "contentMediaType": "application/json",
        "exclusiveMinimum": 1.1,
        "exclusiveMaximum": 3.0,
        "unevaluatedProperties": false,
        "dependentRequired": {"a": ["b"]},
        "if": {"type": "object"},
        "then": {"required": ["a"]},
        "not": {"type": "number"}
    }))
    .unwrap();
    let mut description = "-".to_string();
    append_keyword_details(&mut description, &schema);
    assert!(description.contains("Always `false`"), "{description}");
    assert!(description.contains("Examples: [\"a\"]"), "{description}");
    assert!(
        description.contains("Content: base64 of application/json"),
        "{description}"
    );
    assert!(description.contains("> 1.1"), "{description}");
    assert!(description.contains("< 3.0"), "{description}");
    assert!(
        description.contains("No other properties (including through allOf)"),
        "{description}"
    );
    assert!(
        description.contains("If `a` then `b` is required"),
        "{description}"
    );
    assert!(
        description.contains("Conditional: if object, then unknown"),
        "{description}"
    );
    assert!(
        description.contains("Must not match number"),
        "{description}"
    );
}

#[test]
fn schema_type_label_and_keyword_details_for_tuple() {
    let schema: Schema = serde_json::from_value(serde_json::json!({
        "type": "array",
        "prefixItems": [{"type": "string"}],
        "unevaluatedItems": false
    }))
    .unwrap();
    assert_eq!(display(schema_type_label(&schema)), "array<tuple>");
    let mut description = "tuple".to_string();
    append_keyword_details(&mut description, &schema);
    assert!(description.contains("No other items (including through allOf)"));
}
