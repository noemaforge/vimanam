use serde_json::{Value, json};
use vimanam::contract::{self, ChangeKind, EntityKind, Format, NativeLocation, Severity};
fn parse(value: &Value) -> vimanam::ApiDocumentation {
    vimanam::parse_openapi_bytes(&serde_json::to_vec(value).unwrap(), "json", None).unwrap()
}
fn openapi_diff(
    old: &vimanam::ApiDocumentation,
    new: &vimanam::ApiDocumentation,
) -> Vec<contract::Change> {
    contract::openapi::diff(old, new).unwrap()
}
fn spec() -> Value {
    json!({"openapi":"3.0.3","info":{"title":"Test","version":"1"},"paths":{"/widgets":{"get":{"operationId":"list","parameters":[],"responses":{"200":{"description":"ok","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Page"}}}}}}}},"components":{"schemas":{"Page":{"type":"object","properties":{"items":{"type":"array","items":{"$ref":"#/components/schemas/Widget"}}}},"Widget":{"type":"object","properties":{"a/b":{"type":"string"},"self":{"$ref":"#/components/schemas/Widget"}},"enum":[null,"x"]},"Unused":{"type":"object","properties":{"id":{"type":"string"}}}}}})
}
#[test]
fn surface_has_all_entities_recursive_edges_and_stable_identities() {
    let api = parse(&spec());
    let surface = contract::openapi::adapt(&api);
    assert_eq!(surface.format, Format::Openapi);
    for kind in [
        EntityKind::Service,
        EntityKind::Operation,
        EntityKind::Type,
        EntityKind::Field,
        EntityKind::Result,
        EntityKind::Value,
    ] {
        assert!(surface.entities.iter().any(|e| e.kind == kind));
    }
    let widget = surface
        .entities
        .iter()
        .find(|e| e.kind == EntityKind::Type && e.name == "Widget")
        .unwrap();
    assert!(widget.references.contains(&widget.id));
    let field = surface.entities.iter().find(|e| e.name == "a/b").unwrap();
    assert!(
        matches!(&field.native,NativeLocation::Openapi{pointer,..} if pointer=="/properties/a~1b")
    );
    let mut changed = spec();
    changed["info"]["version"] = json!("2");
    changed["components"]["schemas"]["Widget"]["description"] = json!("new docs");
    let other = contract::openapi::adapt(&parse(&changed));
    assert_eq!(
        surface.entities.iter().map(|e| &e.id).collect::<Vec<_>>(),
        other.entities.iter().map(|e| &e.id).collect::<Vec<_>>()
    );
    let encoded = serde_json::to_vec(&surface).unwrap();
    assert_eq!(surface, serde_json::from_slice(&encoded).unwrap());
}
#[test]
fn independent_types_fields_defaults_deprecation_and_enum_are_neutral_facts() {
    let old = spec();
    let mut new = old.clone();
    new["components"]["schemas"]["Unused"]["properties"]["id"] =
        json!({"type":"integer","default":null,"deprecated":true});
    new["components"]["schemas"]["Widget"]["enum"] = json!([null, "x", "y"]);
    let changes = openapi_diff(&parse(&old), &parse(&new));
    for kind in [
        ChangeKind::FieldTypeChanged,
        ChangeKind::DefaultChanged,
        ChangeKind::DeprecatedChanged,
        ChangeKind::EnumValueAdded,
    ] {
        assert!(changes.iter().any(|c| c.kind == kind), "missing {kind:?}");
    }
    assert!(
        changes
            .iter()
            .filter(|c| matches!(&c.native, NativeLocation::Openapi { method: None, .. }))
            .all(|c| c.severity == Severity::Review)
    );
    assert!(
        changes
            .iter()
            .any(|c| c.details["after"] == json!({"present":true,"value":null}))
    );
    let mut annotations = old.clone();
    annotations["components"]["schemas"]["Unused"]["description"] = json!("docs");
    assert!(openapi_diff(&parse(&old), &parse(&annotations)).is_empty());
}
#[test]
fn pagination_requires_joint_evidence_and_remains_review() {
    let old = spec();
    let mut new = old.clone();
    new["paths"]["/widgets"]["get"]["parameters"] =
        json!([{"name":"pageToken","in":"query","schema":{"type":"string"}}]);
    assert!(
        !openapi_diff(&parse(&old), &parse(&new))
            .iter()
            .any(|c| c.kind == ChangeKind::PaginationChanged)
    );
    new["components"]["schemas"]["Page"]["properties"]["nextPageToken"] = json!({"type":"string"});
    let changes = openapi_diff(&parse(&old), &parse(&new));
    let pagination = changes
        .iter()
        .find(|c| c.kind == ChangeKind::PaginationChanged)
        .unwrap();
    assert_eq!(pagination.severity, Severity::Review);
    let mut docs = new.clone();
    docs["paths"]["/widgets"]["get"]["parameters"][0]["schema"]["description"] = json!("docs");
    assert!(
        !openapi_diff(&parse(&new), &parse(&docs))
            .iter()
            .any(|c| c.kind == ChangeKind::PaginationChanged)
    );
    let mut default = new.clone();
    default["paths"]["/widgets"]["get"]["parameters"][0]["schema"]["default"] = json!("first");
    assert!(
        openapi_diff(&parse(&new), &parse(&default))
            .iter()
            .any(|c| c.kind == ChangeKind::PaginationChanged)
    );
}
#[test]
fn vc2_ids_are_reproducible_and_ignore_verdicts() {
    let old = spec();
    let mut new = old.clone();
    new["paths"]["/widgets"]["get"]["operationId"] = json!("renamed");
    let mut changes = openapi_diff(&parse(&old), &parse(&new));
    let c = changes.first_mut().unwrap();
    assert!(c.id.starts_with("vc2_"));
    let id = c.id.clone();
    c.severity = Severity::Breaking;
    c.impacts = vec!["wire".into()];
    assert_eq!(id, contract::change_id(c));
    c.details["new"] = json!("different");
    assert_ne!(id, contract::change_id(c));
}
#[test]
fn generic_adapter_has_no_http_requirement_and_owns_directional_verdict() {
    struct Graphql;
    impl contract::Adapter for Graphql {
        fn attribute_kind(
            &self,
            _: &contract::Entity,
            pointer: &str,
            _: &vimanam::diff::ValueChangeKind,
        ) -> ChangeKind {
            assert_eq!(pointer, "/nullable");
            ChangeKind::NullabilityChanged
        }
        fn classify(
            &self,
            _: &contract::Entity,
            kind: ChangeKind,
            _: &Value,
        ) -> (Severity, Vec<String>) {
            assert_eq!(kind, ChangeKind::NullabilityChanged);
            (Severity::Breaking, vec!["source".into()])
        }
    }
    let entity = contract::Entity {
        id: contract::entity_id(Format::Graphql, EntityKind::Field, "Widget.name"),
        kind: EntityKind::Field,
        name: "name".into(),
        parent: None,
        services: vec![],
        native: NativeLocation::Graphql {
            coordinate: "Widget.name".into(),
        },
        attributes: json!({"nullable":false}),
        references: vec![],
        extensions: Default::default(),
    };
    let old = contract::Contract {
        format: Format::Graphql,
        title: "Test".into(),
        version: "1".into(),
        entities: vec![entity],
    };
    let mut new = old.clone();
    new.entities[0].attributes["nullable"] = json!(true);
    let changes = contract::compare(&old, &new, &Graphql).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].severity, Severity::Breaking);
    new.format = Format::Protobuf;
    assert!(contract::compare(&old, &new, &Graphql).is_err());
}

#[test]
fn escaped_named_refs_compositions_and_mixed_usage_keep_coherent_ids() {
    let mut value = spec();
    value["components"]["schemas"]["A/B~C"] = json!({"type":"object","properties":{"~field/":{"type":"string"}},"allOf":[{"properties":{"a":{"type":"string"}}}],"oneOf":[{"properties":{"b":{"type":"integer"}}}],"additionalProperties":{"properties":{"c":{"type":"boolean"}}}});
    value["components"]["schemas"]["Widget"]["properties"]["escaped"] =
        json!({"$ref":"#/components/schemas/A~1B~0C"});
    value["paths"]["/widgets"]["get"]["parameters"] =
        json!([{"name":"filter","in":"query","schema":{"$ref":"#/components/schemas/A~1B~0C"}}]);
    let old = parse(&value);
    let surface = contract::openapi::adapt(&old);
    let ty = surface
        .entities
        .iter()
        .find(|e| e.kind == EntityKind::Type && e.name == "A/B~C")
        .unwrap();
    assert!(
        surface
            .entities
            .iter()
            .filter(|e| e.references.contains(&ty.id))
            .count()
            >= 2
    );
    for name in ["~field/", "a", "b", "c"] {
        assert!(
            surface
                .entities
                .iter()
                .any(|e| e.kind == EntityKind::Field && e.name == name)
        );
    }
    assert!(surface.entities.iter().any(|e|matches!(&e.native,NativeLocation::Openapi{pointer,..} if pointer=="/properties/~0field~1")));
    let mut new = value.clone();
    new["components"]["schemas"]["A/B~C"]["properties"]["~field/"]["type"] = json!("integer");
    let facts = openapi_diff(&old, &parse(&new));
    // The shared type is reached from a request (the `filter` parameter) and a
    // response (through `Widget`): one directional fact per usage direction at
    // the type, with the reaching uses as context (#181).
    let directional: Vec<_> = facts
        .iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    assert_eq!(directional.len(), 2, "{directional:#?}");
    for fact in &directional {
        assert_eq!(fact.subject, ty.id);
        assert_eq!(fact.kind, ChangeKind::FieldTypeChanged);
        assert_eq!(fact.severity, Severity::Breaking);
        assert_eq!(fact.details["component"], "A/B~C");
        assert_eq!(
            fact.details["schema_change"]["pointer"],
            "/properties/~0field~1/type"
        );
        assert_eq!(fact.uses.len(), 1, "{fact:#?}");
        assert!(
            matches!(&fact.native, NativeLocation::Openapi { method: None, pointer, resolved: false, .. }
            if pointer == "/types/A~1B~0C/properties/~0field~1/type")
        );
    }
    assert_eq!(directional[0].details["direction"], "request");
    assert_eq!(directional[1].details["direction"], "response");
    assert_ne!(directional[0].uses, directional[1].uses);
    // The matching named-type edit inherits the strictest directional verdict.
    assert!(facts.iter().any(|c| c.subject == ty.id
        && c.native_kind == "surface_changed"
        && c.details["pointer"] == "/properties/~0field~1/type"
        && c.severity == Severity::Breaking));
    let ids: std::collections::BTreeSet<_> = facts.iter().map(|c| &c.id).collect();
    assert_eq!(ids.len(), facts.len());
}

#[test]
fn duplicate_surface_id_is_rejected_instead_of_ambiguous_matching() {
    let surface = contract::openapi::adapt(&parse(&spec()));
    let mut duplicate = surface.clone();
    duplicate.entities.push(duplicate.entities[0].clone());
    assert!(
        contract::compare(&surface, &duplicate, &contract::openapi::OpenApiAdapter)
            .unwrap_err()
            .to_string()
            .contains("Duplicate contract entity ID")
    );
    assert!(contract::compare(&duplicate, &surface, &contract::openapi::OpenApiAdapter).is_err());
}

#[test]
fn defaults_preserve_arbitrary_object_keys_and_v2_roundtrips() {
    let old = spec();
    let mut new = old.clone();
    new["components"]["schemas"]["Unused"]["properties"]["id"]["default"] =
        json!({"description":"a","enum":["x","y"]});
    let first = parse(&new);
    new["components"]["schemas"]["Unused"]["properties"]["id"]["default"]["description"] =
        json!("b");
    assert!(
        openapi_diff(&first, &parse(&new))
            .iter()
            .any(|c| c.details["pointer"] == "/properties/id/default/description")
    );
    let document = contract::json::openapi(&parse(&old), &parse(&new), None, "old", "new").unwrap();
    let bytes = serde_json::to_vec(&document).unwrap();
    let decoded: contract::json::JsonDiff = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(bytes, serde_json::to_vec(&decoded).unwrap());
}

#[test]
fn generic_comparison_reports_reference_and_native_wire_changes() {
    struct Proto;
    impl contract::Adapter for Proto {
        fn structural_kind(&self, _: &contract::Entity, field: &str) -> Option<ChangeKind> {
            Some(if field == "native" {
                ChangeKind::WireIdentityChanged
            } else {
                ChangeKind::ConstraintChanged
            })
        }
        fn classify(
            &self,
            _: &contract::Entity,
            _: ChangeKind,
            _: &Value,
        ) -> (Severity, Vec<String>) {
            (Severity::Review, vec!["wire".into()])
        }
    }
    let id = contract::entity_id(Format::Protobuf, EntityKind::Field, "pkg.Message.id");
    let entity = contract::Entity {
        id,
        kind: EntityKind::Field,
        name: "id".into(),
        parent: None,
        services: vec![],
        native: NativeLocation::Protobuf {
            full_name: "pkg.Message.id".into(),
            number: Some(1),
        },
        attributes: json!({"type":"int32"}),
        references: vec!["ve2_type_a".into()],
        extensions: Default::default(),
    };
    let old = contract::Contract {
        format: Format::Protobuf,
        title: "T".into(),
        version: "1".into(),
        entities: vec![entity.clone()],
    };
    let mut new = old.clone();
    new.entities[0].native = NativeLocation::Protobuf {
        full_name: "pkg.Message.id".into(),
        number: Some(2),
    };
    new.entities[0].references = vec!["ve2_type_b".into()];
    let changes = contract::compare(&old, &new, &Proto).unwrap();
    assert_eq!(changes.len(), 2);
    assert!(
        changes
            .iter()
            .any(|c| c.kind == ChangeKind::WireIdentityChanged
                && c.details["structural"] == "native")
    );
    assert!(
        changes
            .iter()
            .any(|c| c.details["structural"] == "references"
                && c.details["before"] == json!(["ve2_type_a"]))
    );
}

#[test]
fn inline_deprecation_and_swagger_query_defaults_and_constraints_are_v2_facts() {
    let mut old = spec();
    old["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
        ["properties"] = json!({"legacy":{"type":"string","deprecated":false}});
    let mut new = old.clone();
    new["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
        ["properties"]["legacy"]["deprecated"] = json!(true);
    let deprecated = openapi_diff(&parse(&old), &parse(&new));
    let deprecated: Vec<_> = deprecated
        .iter()
        .filter(|c| c.kind == ChangeKind::DeprecatedChanged)
        .collect();
    assert_eq!(
        deprecated.len(),
        1,
        "one inline schema change has one operation use fact"
    );
    assert_eq!(deprecated[0].severity, Severity::Review);
    assert!(
        matches!(&deprecated[0].native, NativeLocation::Openapi { status:Some(_), pointer, .. } if pointer == "/properties/legacy/deprecated")
    );

    let mut ref_old = spec();
    ref_old["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
        json!({"$ref":"#/components/schemas/Shared"});
    ref_old["components"]["schemas"]["Shared"] =
        json!({"type":"object","properties":{"legacy":{"type":"string","deprecated":false}}});
    let mut ref_new = ref_old.clone();
    ref_new["components"]["schemas"]["Shared"]["properties"]["legacy"]["deprecated"] = json!(true);
    let ref_changes = openapi_diff(&parse(&ref_old), &parse(&ref_new));
    let ref_deprecations: Vec<_> = ref_changes
        .iter()
        .filter(|c| c.kind == ChangeKind::DeprecatedChanged)
        .collect();
    // References are edges (#181): a deprecation inside a shared component is
    // the named type's own fact, reported once rather than once per use.
    assert_eq!(
        ref_deprecations.len(),
        1,
        "one independent named-type fact: {ref_deprecations:#?}"
    );
    assert!(ref_deprecations.iter().any(|c| matches!(&c.native, NativeLocation::Openapi { method:None, pointer, .. } if pointer.starts_with("/types/Shared"))));
    // A deprecation beside the `$ref` at the use site is still the use's.
    let mut sibling = ref_old.clone();
    sibling["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
        ["deprecated"] = json!(true);
    let sibling_changes = openapi_diff(&parse(&ref_old), &parse(&sibling));
    assert!(sibling_changes.iter().any(|c| c.kind == ChangeKind::DeprecatedChanged
        && matches!(&c.native, NativeLocation::Openapi { method: Some(_), status: Some(_), pointer, .. } if pointer == "/deprecated")),
        "{sibling_changes:#?}");

    let swagger = |default: i64, maximum: i64| {
        json!({
            "swagger":"2.0","info":{"title":"T","version":"1"},"paths":{"/items":{"get":{
                "parameters":[{"name":"limit","in":"query","type":"integer","default":default,"maximum":maximum},{"name":"X-Limit","in":"header","type":"integer","default":default,"maximum":maximum}],
                "responses":{"200":{"description":"ok"}}
            }}},"definitions":{}
        })
    };
    let old = parse(&swagger(10, 100));
    let new = parse(&swagger(20, 50));
    let changes = openapi_diff(&old, &new);
    assert!(
        changes
            .iter()
            .any(|c| c.kind == ChangeKind::DefaultChanged && c.details["after"]["value"] == 20)
    );
    // A bound of a parameter is a change of its schema, once (#284).
    let bounds: Vec<_> = changes
        .iter()
        .filter(|c| c.kind == ChangeKind::ConstraintChanged)
        .collect();
    assert_eq!(bounds.len(), 2, "one for each parameter: {bounds:#?}");
    assert!(bounds.iter().all(|c| {
        c.severity == Severity::Breaking
            && c.native_kind == "parameter_schema_changed"
            && c.details["schema_change"]["pointer"] == "/maximum"
    }));
    assert!(changes.iter().any(|c| c.kind == ChangeKind::DefaultChanged && matches!(&c.native, NativeLocation::Openapi { parameter_in:Some(p), .. } if p == "header")));
}

#[test]
fn schema_keyword_detection_and_not_annotations_follow_schema_grammar() {
    let old = spec();
    let mut new = old.clone();
    new["components"]["schemas"]["Unused"]["properties"]["deprecated"] = json!({"type":"string"});
    let changes = openapi_diff(&parse(&old), &parse(&new));
    assert!(changes.iter().any(|c| c.kind == ChangeKind::FieldAdded));
    assert!(
        !changes
            .iter()
            .any(|c| c.kind == ChangeKind::DeprecatedChanged)
    );

    let mut before = old.clone();
    before["components"]["schemas"]["Unused"]["not"] =
        json!({"type":"string","description":"before"});
    let mut after = before.clone();
    after["components"]["schemas"]["Unused"]["not"]["description"] = json!("after");
    assert!(openapi_diff(&parse(&before), &parse(&after)).is_empty());
}

#[test]
fn operation_service_membership_changes_but_membership_order_does_not() {
    let document = |move_tags: Value| {
        json!({
            "openapi":"3.0.3","info":{"title":"T","version":"1"},"paths":{
                "/move":{"get":{"tags":move_tags,"responses":{"200":{"description":"ok"}}}},
                "/alpha":{"get":{"tags":["Alpha"],"responses":{"200":{"description":"ok"}}}},
                "/beta":{"get":{"tags":["Beta"],"responses":{"200":{"description":"ok"}}}}
            }
        })
    };
    let old = parse(&document(json!(["Alpha"])));
    let new = parse(&document(json!(["Beta"])));
    let changes = openapi_diff(&old, &new);
    let moved: Vec<_> = changes
        .iter()
        .filter(|c| c.details.get("structural") == Some(&json!("services")))
        .collect();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].kind, ChangeKind::ConstraintChanged);
    assert_eq!(
        moved[0].details["before"],
        json!([contract::entity_id(
            Format::Openapi,
            EntityKind::Service,
            "/services/Alpha"
        )])
    );
    assert!(
        matches!(&moved[0].native, NativeLocation::Openapi { method:Some(_), path:Some(path), .. } if path == "/move")
    );

    let old = parse(&document(json!(["Alpha", "Beta"])));
    let reordered = parse(&document(json!(["Beta", "Alpha"])));
    assert!(
        !openapi_diff(&old, &reordered)
            .iter()
            .any(|c| c.details.get("structural") == Some(&json!("services")))
    );
}

#[test]
fn nested_request_and_response_deprecations_emit_one_fact_per_use() {
    let mut old = spec();
    old["paths"]["/widgets"]["get"]["requestBody"] = json!({"content":{"application/json":{"schema":{"type":"object","properties":{"input":{"type":"object","properties":{"nested":{"type":"string","deprecated":false}}}}}}}});
    old["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] = json!({"type":"object","properties":{"output":{"type":"object","properties":{"nested":{"type":"string","deprecated":false}}}}});
    let mut new = old.clone();
    new["paths"]["/widgets"]["get"]["requestBody"]["content"]["application/json"]["schema"]["properties"]
        ["input"]["properties"]["nested"]["deprecated"] = json!(true);
    new["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
        ["properties"]["output"]["properties"]["nested"]["deprecated"] = json!(true);
    let changes = openapi_diff(&parse(&old), &parse(&new));
    let facts: Vec<_> = changes
        .iter()
        .filter(|c| c.kind == ChangeKind::DeprecatedChanged)
        .collect();
    assert_eq!(facts.len(), 2, "one request use and one response use");
    assert_eq!(facts.iter().filter(|c| matches!(&c.native, NativeLocation::Openapi { parameter_in:Some(p), .. } if p == "body")).count(), 1);
    assert_eq!(
        facts
            .iter()
            .filter(|c| matches!(
                &c.native,
                NativeLocation::Openapi {
                    status: Some(_),
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(facts.iter().all(|c| {
        c.details["pointer"]
            .as_str()
            .unwrap()
            .ends_with("/nested/deprecated")
    }));
}

fn response_schema(document: &mut Value) -> &mut Value {
    &mut document["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
}

#[test]
fn single_schema_keyword_deprecation_follows_schema_grammar() {
    let mut old = spec();
    *response_schema(&mut old) =
        json!({"type":"array","items":{"type":"string","deprecated":false}});
    let mut new = old.clone();
    response_schema(&mut new)["items"]["deprecated"] = json!(true);
    let deprecated: Vec<_> = openapi_diff(&parse(&old), &parse(&new))
        .iter()
        .filter(|change| change.kind == ChangeKind::DeprecatedChanged)
        .cloned()
        .collect();
    assert_eq!(deprecated.len(), 1);
    assert_eq!(deprecated[0].severity, Severity::Review);
    assert!(
        deprecated[0].details["pointer"]
            .as_str()
            .unwrap()
            .contains("/items/deprecated")
    );

    let mut old = spec();
    *response_schema(&mut old) =
        json!({"type":"array","items":{"type":"object","properties":{"id":{"type":"string"}}}});
    let mut new = old.clone();
    response_schema(&mut new)["items"]["properties"]["deprecated"] = json!({"type":"string"});
    let changes = openapi_diff(&parse(&old), &parse(&new));
    assert!(
        changes
            .iter()
            .any(|change| change.kind == ChangeKind::FieldAdded)
    );
    assert!(
        !changes
            .iter()
            .any(|change| change.kind == ChangeKind::DeprecatedChanged)
    );

    let mut old = spec();
    *response_schema(&mut old) =
        json!({"type":"object","properties":{"foo":{"type":"string","deprecated":false}}});
    let mut new = old.clone();
    response_schema(&mut new)["properties"]["foo"]["deprecated"] = json!(true);
    let deprecated: Vec<_> = openapi_diff(&parse(&old), &parse(&new))
        .iter()
        .filter(|change| change.kind == ChangeKind::DeprecatedChanged)
        .cloned()
        .collect();
    assert_eq!(deprecated.len(), 1);
    assert_eq!(deprecated[0].severity, Severity::Review);
    assert!(
        deprecated[0].details["pointer"]
            .as_str()
            .unwrap()
            .contains("/properties/foo/deprecated")
    );

    let mut old = spec();
    *response_schema(&mut old) = json!({"if":{"type":"string","deprecated":false}});
    let mut new = old.clone();
    response_schema(&mut new)["if"]["deprecated"] = json!(true);
    let changes = openapi_diff(&parse(&old), &parse(&new));
    let deprecated: Vec<_> = changes
        .iter()
        .filter(|change| change.kind == ChangeKind::DeprecatedChanged)
        .collect();
    assert_eq!(deprecated.len(), 1);
    assert!(
        deprecated[0].details["pointer"]
            .as_str()
            .unwrap()
            .contains("/if/deprecated")
    );
    assert!(
        !changes
            .iter()
            .any(|change| change.kind == ChangeKind::ConstraintChanged)
    );
}

#[test]
fn request_body_type_change_is_the_first_body_argument() {
    let mut old = spec();
    old["paths"]["/widgets"]["get"]["requestBody"] =
        json!({"content":{"application/json":{"schema":{"type":"string"}}}});
    let mut new = old.clone();
    new["paths"]["/widgets"]["get"]["requestBody"]["content"]["application/json"]["schema"]["type"] =
        json!("integer");
    let changes = openapi_diff(&parse(&old), &parse(&new));
    let facts: Vec<_> = changes
        .iter()
        .filter(|change| change.kind == ChangeKind::ArgumentTypeChanged)
        .collect();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].severity, Severity::Breaking);
    assert_eq!(facts[0].native_kind, "request_schema_changed");
    assert_eq!(
        facts[0].subject,
        contract::entity_id(
            Format::Openapi,
            EntityKind::Argument,
            "/paths/~1widgets/get/arguments/body/requestBody"
        )
    );
    assert!(matches!(
        &facts[0].native,
        NativeLocation::Openapi {
            parameter_in: Some(location),
            pointer,
            ..
        } if location == "body" && pointer == "/type"
    ));
}

#[test]
fn every_request_media_type_reports_its_deprecation() {
    let request_body = |first: bool, second: bool| {
        json!({
            "content": {
                "application/json": {"schema": {"type": "object", "deprecated": first}},
                "text/plain": {"schema": {"type": "string", "deprecated": second}}
            }
        })
    };
    let mut old = spec();
    old["paths"]["/widgets"]["get"]["requestBody"] = request_body(false, false);
    // Since #154 every media type is compared, so a deprecation in the
    // second one is reported on that media type's body argument.
    let mut second = old.clone();
    second["paths"]["/widgets"]["get"]["requestBody"] = request_body(false, true);
    let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&second))
        .into_iter()
        .filter(|change| change.kind == ChangeKind::DeprecatedChanged)
        .collect();
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_eq!(
        facts[0].subject,
        contract::entity_id(
            Format::Openapi,
            EntityKind::Argument,
            "/paths/~1widgets/get/arguments/body/requestBody (text~1plain)"
        )
    );
    let mut first = old.clone();
    first["paths"]["/widgets"]["get"]["requestBody"] = request_body(true, false);
    let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&first))
        .iter()
        .filter(|change| change.kind == ChangeKind::DeprecatedChanged)
        .cloned()
        .collect();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].severity, Severity::Review);
    assert!(matches!(
        &facts[0].native,
        NativeLocation::Openapi {
            method: Some(_),
            parameter_in: Some(location),
            ..
        } if location == "body"
    ));

    let mut ref_old = spec();
    ref_old["components"]["schemas"]["FirstBody"] = json!({"type":"object","deprecated":false});
    ref_old["components"]["schemas"]["SecondBody"] = json!({"type":"string","deprecated":false});
    ref_old["paths"]["/widgets"]["get"]["requestBody"] = json!({
        "content": {
            "application/json": {"schema": {"$ref": "#/components/schemas/FirstBody"}},
            "text/plain": {"schema": {"$ref": "#/components/schemas/SecondBody"}}
        }
    });
    let mut ref_second = ref_old.clone();
    ref_second["components"]["schemas"]["SecondBody"]["deprecated"] = json!(true);
    assert!(
        !openapi_diff(&parse(&ref_old), &parse(&ref_second))
            .iter()
            .any(|change| {
                change.kind == ChangeKind::DeprecatedChanged
                    && matches!(
                        &change.native,
                        NativeLocation::Openapi {
                            method: Some(_),
                            ..
                        }
                    )
            })
    );
    // A deprecated first-media-type component is the named type's fact
    // (#181), reported once like any other change inside a shared component.
    let mut ref_first = ref_old.clone();
    ref_first["components"]["schemas"]["FirstBody"]["deprecated"] = json!(true);
    let facts: Vec<_> = openapi_diff(&parse(&ref_old), &parse(&ref_first))
        .into_iter()
        .filter(|change| change.kind == ChangeKind::DeprecatedChanged)
        .collect();
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert!(matches!(
        &facts[0].native,
        NativeLocation::Openapi { method: None, pointer, .. } if pointer.starts_with("/types/FirstBody")
    ));
}

#[test]
fn continuation_property_order_is_not_a_pagination_change() {
    let page = |next_page_token_first: bool| {
        let next_page_token = json!({"type": "string"});
        let next_cursor = json!({"type": "string"});
        let items = json!({"type": "array", "items": {"$ref": "#/components/schemas/Widget"}});
        if next_page_token_first {
            json!({
                "items": items,
                "nextPageToken": next_page_token,
                "nextCursor": next_cursor
            })
        } else {
            json!({
                "items": items,
                "nextCursor": next_cursor,
                "nextPageToken": next_page_token
            })
        }
    };
    let mut old = spec();
    old["paths"]["/widgets"]["get"]["parameters"] =
        json!([{"name":"pageToken","in":"query","schema":{"type":"string"}}]);
    old["components"]["schemas"]["Page"]["properties"] = page(true);
    let mut swapped = old.clone();
    swapped["components"]["schemas"]["Page"]["properties"] = page(false);
    assert!(
        !openapi_diff(&parse(&old), &parse(&swapped))
            .iter()
            .any(|change| change.kind == ChangeKind::PaginationChanged)
    );
}

#[test]
fn retargeted_refs_keep_deprecation_facts() {
    // #182 review: the response moves from `$ref A` to `$ref B`, where B marks
    // a field (or itself) deprecated. A against B is no type's own change.
    for (b, pointer) in [
        (
            json!({"type":"object","properties":{"n":{"type":"string","deprecated":true}}}),
            "/properties/n/deprecated",
        ),
        (json!({"type":"object","deprecated":true}), "/deprecated"),
    ] {
        let a = if pointer == "/deprecated" {
            json!({"type":"object"})
        } else {
            json!({"type":"object","properties":{"n":{"type":"string"}}})
        };
        let mut old = spec();
        old["components"]["schemas"]["A"] = a;
        old["components"]["schemas"]["B"] = b;
        old["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
            json!({"$ref":"#/components/schemas/A"});
        let mut new = old.clone();
        new["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
            json!({"$ref":"#/components/schemas/B"});
        let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&new))
            .into_iter()
            .filter(|c| c.kind == ChangeKind::DeprecatedChanged)
            .collect();
        assert_eq!(facts.len(), 1, "{pointer}: {facts:#?}");
        let fact = &facts[0];
        assert_eq!(fact.native_kind, "schema_deprecation");
        assert_eq!(fact.severity, Severity::Review);
        assert_eq!(fact.details["component"], "B");
        assert_eq!(fact.details["old_component"], "A");
        assert_eq!(fact.details["pointer"], pointer);
        assert_eq!(
            fact.details["after"],
            json!({"present": true, "value": true})
        );
        assert_eq!(fact.uses.len(), 1);
        assert!(
            matches!(&fact.native, NativeLocation::Openapi { method: None, pointer: p, resolved: false, .. }
            if p == &format!("/types/B{pointer}"))
        );
    }
}

#[test]
fn retargets_nested_in_same_named_components_keep_deprecation_facts() {
    // #182 round 2: the use's only direct edge is (Wrap, Wrap) — or
    // (Top, Top) one level further out — and the retarget sits inside it.
    let a = json!({"type":"object","properties":{"s":{"type":"string"}}});
    let mut b = a.clone();
    b["deprecated"] = json!(true);
    for (depth, extra_change) in [(1, false), (2, false), (1, true)] {
        let wrap = |target: &str| {
            let mut wrap = json!({"type":"object","properties":{"w":{"$ref":format!("#/components/schemas/{target}")}}});
            if extra_change && target == "B" {
                wrap["properties"]["z"] = json!({"type":"integer"});
            }
            wrap
        };
        let mut old = spec();
        old["components"]["schemas"]["A"] = a.clone();
        old["components"]["schemas"]["B"] = b.clone();
        old["components"]["schemas"]["Wrap"] = wrap("A");
        old["components"]["schemas"]["Top"] =
            json!({"type":"object","properties":{"t":{"$ref":"#/components/schemas/Wrap"}}});
        let root = if depth == 1 { "Wrap" } else { "Top" };
        old["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
            json!({"$ref":format!("#/components/schemas/{root}")});
        let mut new = old.clone();
        new["components"]["schemas"]["Wrap"] = wrap("B");
        let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&new))
            .into_iter()
            .filter(|c| {
                c.kind == ChangeKind::DeprecatedChanged && c.native_kind == "schema_deprecation"
            })
            .collect();
        assert_eq!(facts.len(), 1, "depth {depth}: {facts:#?}");
        assert_eq!(facts[0].details["old_component"], "A");
        assert_eq!(facts[0].details["component"], "B");
        assert_eq!(facts[0].details["pointer"], "/deprecated");
        assert_eq!(facts[0].uses.len(), 1);
    }
}

#[test]
fn a_retarget_to_a_newly_deprecated_type_is_reported_once() {
    // #182 round 2: B gains `deprecated` itself while a use moves from A to
    // B; B's own type fact already says it.
    let mut old = spec();
    old["components"]["schemas"]["A"] = json!({"type":"object"});
    old["components"]["schemas"]["B"] = json!({"type":"object"});
    old["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
        json!({"$ref":"#/components/schemas/A"});
    let mut new = old.clone();
    new["components"]["schemas"]["B"]["deprecated"] = json!(true);
    new["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
        json!({"$ref":"#/components/schemas/B"});
    let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&new))
        .into_iter()
        .filter(|c| c.kind == ChangeKind::DeprecatedChanged)
        .collect();
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_eq!(facts[0].native_kind, "surface_changed");
    assert!(
        matches!(&facts[0].native, NativeLocation::Openapi { pointer, .. } if pointer == "/types/B/deprecated")
    );
}

#[test]
fn deprecations_seen_only_by_in_place_expansion_inside_a_component_are_kept() {
    // #182 round 3: W.f moves from `$ref D` (deprecated) to an inline schema.
    // W's declared schema has no `deprecated` change, but its effective one
    // does.
    let mut old = spec();
    old["components"]["schemas"]["D"] = json!({"type":"string","deprecated":true});
    old["components"]["schemas"]["W"] =
        json!({"type":"object","properties":{"f":{"$ref":"#/components/schemas/D"}}});
    old["paths"]["/widgets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
        json!({"$ref":"#/components/schemas/W"});
    let mut new = old.clone();
    new["components"]["schemas"]["W"]["properties"]["f"] = json!({"type":"string"});
    let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&new))
        .into_iter()
        .filter(|c| {
            c.kind == ChangeKind::DeprecatedChanged && c.native_kind == "schema_deprecation"
        })
        .collect();
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_eq!(facts[0].details["component"], "W");
    assert!(facts[0].details.get("old_component").is_none());
    assert_eq!(facts[0].details["pointer"], "/properties/f/deprecated");
    assert_eq!(facts[0].uses.len(), 1);
}

/// `diff --omit-surfaces` (#159) in the library, without the CLI feature:
/// the surface-free document is the full one minus `old/new.contract`, plus
/// the marker, and round-trips through its own type.
#[test]
fn without_surfaces_keeps_everything_else() {
    use vimanam::contract::json::{JsonDiffWithoutSurfaces, openapi};
    let fixture = |name: &str| format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let old = vimanam::parse_openapi(fixture("diff_old_oas3.json")).unwrap();
    let new = vimanam::parse_openapi(fixture("diff_new_oas3.json")).unwrap();
    let deltas = vimanam::diff::compute_deltas(&old, &new).unwrap();
    let full = openapi(&old, &new, Some(&deltas), "a", "b").unwrap();
    let mut expected = serde_json::to_value(&full).unwrap();
    for side in ["old", "new"] {
        expected[side].as_object_mut().unwrap().remove("contract");
    }
    expected["surfaces_omitted"] = Value::Bool(true);
    let breaking = full.has_breaking();
    let expected_links: Vec<(String, Vec<String>)> = full
        .changes
        .iter()
        .filter(|c| !c.same_edit_as.is_empty())
        .map(|c| (c.id.clone(), c.same_edit_as.clone()))
        .collect();
    assert!(!expected_links.is_empty());
    let omitted = full.without_surfaces();
    assert_eq!(omitted.has_breaking(), breaking);
    assert_eq!(
        omitted
            .changes
            .iter()
            .filter(|c| !c.same_edit_as.is_empty())
            .map(|c| (c.id.clone(), c.same_edit_as.clone()))
            .collect::<Vec<_>>(),
        expected_links
    );
    let value = serde_json::to_value(&omitted).unwrap();
    assert_eq!(value, expected);
    // The surface-free shape round-trips through its own type.
    let parsed: JsonDiffWithoutSurfaces = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(parsed).unwrap(), value);
}

/// Standalone single-spec `JsonSurface` envelope (#238): key order, optional
/// warnings, `spec: "input"` warning shape, and serde round-trip.
#[test]
fn json_surface_envelope_serializes_key_order_and_roundtrips() {
    use vimanam::contract::json::{JsonSurface, JsonWarning};
    use vimanam::contract::{Contract, Format};

    let contract = Contract {
        format: Format::Openapi,
        title: "Standalone".into(),
        version: "1.0.0".into(),
        entities: Vec::new(),
    };
    let surface = JsonSurface::new(contract.clone(), "abc123", Vec::new());
    assert_eq!(surface.schema_version, 2);
    assert_eq!(surface.generator.name, "vimanam");
    assert_eq!(surface.generator.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(surface.file_sha256, "abc123");
    assert_eq!(surface.contract, contract);
    let value = serde_json::to_value(&surface).unwrap();
    let keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        ["schema_version", "generator", "file_sha256", "contract"]
    );
    let parsed: JsonSurface = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), value);

    let warning = JsonWarning {
        code: "unparsed_definition".into(),
        spec: "input".into(),
        pointer: "/definitions/Bad".into(),
        message: "message".into(),
    };
    let surface = JsonSurface::new(contract, "abc123", vec![warning.clone()]);
    let value = serde_json::to_value(&surface).unwrap();
    let keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "schema_version",
            "generator",
            "file_sha256",
            "contract",
            "warnings"
        ]
    );
    assert_eq!(
        value["warnings"][0],
        serde_json::json!({
            "code": "unparsed_definition",
            "spec": "input",
            "pointer": "/definitions/Bad",
            "message": "message"
        })
    );
    let parsed: JsonSurface = serde_json::from_value(value).unwrap();
    assert_eq!(parsed.warnings, vec![warning]);
}

// --- media types (#154) ---

fn media_doc(request: Value, response: Value) -> Value {
    json!({"openapi":"3.0.3","info":{"title":"t","version":"1"},"paths":{"/a":{"post":{
        "requestBody":{"content":request},
        "responses":{"200":{"description":"ok","content":response}}}}},
        "components":{"schemas":{"W":{"type":"object","properties":{"id":{"type":"string"}}}}}})
}

#[test]
fn media_types_are_argument_and_result_facts() {
    let s = |id: &str| json!({"schema":{"type":"object","properties":{"id":{"type":id}}}});
    let old = media_doc(
        json!({"application/json": s("string"), "application/xml": s("string")}),
        json!({"application/json": s("string"), "application/xml": s("string")}),
    );
    let new = media_doc(
        json!({"application/json": s("string"), "text/plain": s("string")}),
        json!({"application/json": s("string"), "application/xml": s("integer")}),
    );
    let changes = openapi_diff(&parse(&old), &parse(&new));
    let find = |native_kind: &str| {
        changes
            .iter()
            .find(|c| c.native_kind == native_kind)
            .unwrap_or_else(|| panic!("no {native_kind} in {changes:#?}"))
    };
    let argument = |name: &str| {
        contract::entity_id(
            Format::Openapi,
            EntityKind::Argument,
            &format!("/paths/~1a/post/arguments/body/{}", name.replace('/', "~1")),
        )
    };
    // A request media type is the body argument the parser made for it: the
    // old one for a removal, the new one for an addition.
    let removed = find("request_media_type_removed");
    assert_eq!(removed.kind, ChangeKind::ArgumentRemoved);
    assert_eq!(removed.severity, Severity::Breaking);
    assert_eq!(removed.subject, argument("requestBody (application/xml)"));
    assert_eq!(removed.details["media_type"], "application/xml");
    let added = find("request_media_type_added");
    assert_eq!(added.kind, ChangeKind::ArgumentAdded);
    assert_eq!(added.severity, Severity::NonBreaking);
    assert_eq!(added.subject, argument("requestBody (text/plain)"));
    // A response media type is a variant of the status's result; the schema
    // change of the second media type names it.
    let result = contract::entity_id(
        Format::Openapi,
        EntityKind::Result,
        "/paths/~1a/post/results/200",
    );
    let changed = find("response_schema_changed");
    assert_eq!(changed.subject, result);
    assert_eq!(changed.details["media_type"], "application/xml");
    assert_eq!(changed.severity, Severity::Breaking);
    // The surface itself is unchanged by #154: the result holds the first
    // schema, and each request media type is its own argument.
    let surface = contract::openapi::adapt(&parse(&new));
    assert!(
        surface
            .entities
            .iter()
            .any(|e| e.id == argument("requestBody (text/plain)"))
    );
    let fewer = media_doc(
        json!({"application/json": s("string"), "application/xml": s("string")}),
        json!({"application/json": s("string")}),
    );
    let gone = openapi_diff(&parse(&old), &parse(&fewer));
    let gone = gone
        .iter()
        .find(|c| c.native_kind == "response_media_type_removed")
        .expect("response media type removed");
    assert_eq!(gone.kind, ChangeKind::ResultRemoved);
    assert_eq!(gone.subject, result);
    assert_eq!(gone.details["status"], "200");
    assert_eq!(gone.details["media_type"], "application/xml");
    assert_eq!(gone.severity, Severity::Breaking);
}

#[test]
fn a_component_behind_two_media_types_is_one_fact() {
    let r = json!({"schema":{"$ref":"#/components/schemas/W"}});
    let old = media_doc(
        json!({"application/json": r.clone()}),
        json!({"application/json": r.clone(), "application/xml": r.clone()}),
    );
    let mut new = old.clone();
    new["components"]["schemas"]["W"]["properties"]["id"]["type"] = json!("integer");
    let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&new))
        .into_iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    // One request fact and one response fact (a direction each); the two
    // response media types are one use of the 200 result.
    assert_eq!(facts.len(), 2, "{facts:#?}");
    let response = facts
        .iter()
        .find(|c| c.details["direction"] == "response")
        .unwrap();
    assert_eq!(
        response.uses,
        [contract::entity_id(
            Format::Openapi,
            EntityKind::Result,
            "/paths/~1a/post/results/200"
        )]
    );
}

#[test]
fn single_media_type_facts_have_no_media_type() {
    let s = |id: &str| json!({"schema":{"type":"object","properties":{"id":{"type":id}}}});
    let old = media_doc(
        json!({"application/json": s("string")}),
        json!({"application/json": s("string")}),
    );
    let new = media_doc(
        json!({"application/json": s("integer")}),
        json!({"application/json": s("integer")}),
    );
    let changes = openapi_diff(&parse(&old), &parse(&new));
    assert!(!changes.is_empty());
    assert!(
        changes
            .iter()
            .all(|c| c.details.get("media_type").is_none()),
        "{changes:#?}"
    );
}

#[test]
fn deprecation_in_a_later_response_media_type_is_reported_once() {
    let s = |deprecated: bool| json!({"schema":{"type":"object","properties":{"id":{"type":"string","deprecated":deprecated}}}});
    let old = media_doc(
        json!({"application/json": s(false)}),
        json!({"application/json": s(false), "application/xml": s(false)}),
    );
    let new = media_doc(
        json!({"application/json": s(false)}),
        json!({"application/json": s(false), "application/xml": s(true)}),
    );
    let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&new))
        .into_iter()
        .filter(|c| c.kind == ChangeKind::DeprecatedChanged)
        .collect();
    assert_eq!(facts.len(), 1, "{facts:#?}");
    assert_eq!(facts[0].details["media_type"], "application/xml");
    // Both media types deprecating the same field: the first media type's
    // fact (from the surface's result) covers the place, once.
    let both = media_doc(
        json!({"application/json": s(false)}),
        json!({"application/json": s(true), "application/xml": s(true)}),
    );
    let facts: Vec<_> = openapi_diff(&parse(&old), &parse(&both))
        .into_iter()
        .filter(|c| c.kind == ChangeKind::DeprecatedChanged)
        .collect();
    assert_eq!(facts.len(), 1, "{facts:#?}");
}

#[test]
fn operation_extensions_filter_and_passthrough_keep_ids_and_verdicts_unchanged() {
    use vimanam::diff::{EndpointMatching, ExtensionFilter, exclude_extensions};

    assert_eq!(
        ExtensionFilter::parse("x-internal=true").unwrap(),
        ExtensionFilter::new("x-internal", json!(true))
    );
    assert_eq!(
        ExtensionFilter::parse("x-tier=2").unwrap(),
        ExtensionFilter::new("x-tier", json!(2))
    );
    assert_eq!(
        ExtensionFilter::parse("x-stage=beta").unwrap(),
        ExtensionFilter::new("x-stage", json!("beta"))
    );
    assert_eq!(
        ExtensionFilter::parse("x-flag=\"true\"").unwrap(),
        ExtensionFilter::new("x-flag", json!("true"))
    );
    assert!(ExtensionFilter::parse("x-internal").is_err());
    assert!(ExtensionFilter::parse("=true").is_err());
    for invalid in ["internal=true", "x-=true", "deprecated=true", "x-a b=true"] {
        assert!(
            ExtensionFilter::parse(invalid).is_err(),
            "expected non-x-* or malformed --exclude-extension {invalid:?} to fail"
        );
    }

    assert_eq!(
        contract::parse_extension_names(["x-z,x-a", "x-a"]).unwrap(),
        vec!["x-a".to_string(), "x-z".to_string()]
    );
    for invalid in ["", "x-", "internal", "x-a,,x-b", "x-a b"] {
        assert!(
            contract::parse_extension_names([invalid]).is_err(),
            "{invalid:?}"
        );
    }

    let old_json = json!({
        "openapi": "3.0.3",
        "info": {"title": "Ext", "version": "1"},
        "paths": {
            "/v1/items": {"get": {
                "operationId": "listItems",
                "x-zeta": "old-z",
                "x-alpha": 1,
                "x-internal": false,
                "parameters": [{"name": "dropped", "in": "query", "schema": {"type": "string"}}],
                "responses": {"200": {"description": "ok"}}
            }},
            "/secret": {"delete": {
                "operationId": "deleteSecret",
                "x-internal": true,
                "responses": {"204": {"description": "ok"}}
            }},
            "/becoming-public": {"get": {
                "operationId": "becomingPublic",
                "x-internal": true,
                "responses": {"200": {"description": "ok"}}
            }},
            "/becoming-internal": {"get": {
                "operationId": "becomingInternal",
                "x-internal": false,
                "responses": {"200": {"description": "ok"}}
            }}
        }
    });
    let new_json = json!({
        "openapi": "3.0.3",
        "info": {"title": "Ext", "version": "2"},
        "paths": {
            "/v2/items": {"get": {
                "operationId": "listItems",
                "x-alpha": 2,
                "x-zeta": "new-z",
                "x-internal": false,
                "parameters": [{"name": "added", "in": "query", "schema": {"type": "string"}}],
                "responses": {"200": {"description": "ok"}}
            }},
            "/becoming-public": {"get": {
                "operationId": "becomingPublic",
                "x-internal": false,
                "responses": {"200": {"description": "ok"}}
            }},
            "/becoming-internal": {"get": {
                "operationId": "becomingInternal",
                "x-internal": true,
                "responses": {"200": {"description": "ok"}}
            }}
        }
    });

    let old_doc = parse(&old_json);
    let new_doc = parse(&new_json);

    // Endpoint extensions preserve deterministic sorted key order.
    let keys: Vec<_> = old_doc.endpoints[0].extensions.keys().cloned().collect();
    assert_eq!(keys, vec!["x-alpha", "x-internal", "x-zeta"]);

    // Default v2 JSON has zero `extensions` keys on entities or changes.
    let baseline = contract::json::openapi_with(
        &old_doc,
        &new_doc,
        None,
        "00",
        "11",
        EndpointMatching::Moves,
    )
    .unwrap();
    let baseline_val = serde_json::to_value(&baseline).unwrap();
    for side in ["old", "new"] {
        assert!(
            baseline_val[side]["contract"]["entities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e.get("extensions").is_none())
        );
    }
    assert!(
        baseline_val["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c.get("extensions").is_none())
    );

    // Passthrough preserves exact ve2_ and vc2_ IDs and verdicts, including across moves.
    let selected = vec!["x-zeta".to_string(), "x-alpha".to_string()];
    let with_ext = contract::json::openapi_with_extensions(
        &old_doc,
        &new_doc,
        None,
        "00",
        "11",
        EndpointMatching::Moves,
        &selected,
    )
    .unwrap();
    assert_eq!(
        baseline
            .old
            .contract
            .entities
            .iter()
            .map(|e| &e.id)
            .collect::<Vec<_>>(),
        with_ext
            .old
            .contract
            .entities
            .iter()
            .map(|e| &e.id)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        baseline
            .changes
            .iter()
            .map(|c| (&c.id, c.kind, c.severity))
            .collect::<Vec<_>>(),
        with_ext
            .changes
            .iter()
            .filter(|c| c.kind != ChangeKind::ExtensionChanged)
            .map(|c| (&c.id, c.kind, c.severity))
            .collect::<Vec<_>>()
    );
    // The changed values are review facts of their own (#272).
    let extension_facts: Vec<_> = with_ext
        .changes
        .iter()
        .filter(|c| c.kind == ChangeKind::ExtensionChanged)
        .collect();
    assert!(!extension_facts.is_empty());
    assert!(
        extension_facts
            .iter()
            .all(|c| c.severity == Severity::Review)
    );
    for c in &with_ext.changes {
        assert_eq!(c.id, contract::change_id(c));
    }
    // Moved operation + restored removal + new addition all carry paired before/after extensions.
    for kind in [
        ChangeKind::OperationMoved,
        ChangeKind::ArgumentRemoved,
        ChangeKind::ArgumentAdded,
    ] {
        let fact = with_ext
            .changes
            .iter()
            .find(|c| c.kind == kind)
            .unwrap_or_else(|| panic!("missing {kind:?}"));
        let ext = serde_json::to_value(fact.extensions.as_ref().unwrap()).unwrap();
        assert_eq!(
            ext,
            json!({
                "before": {"x-alpha": 1, "x-zeta": "old-z"},
                "after": {"x-alpha": 2, "x-zeta": "new-z"}
            }),
            "wrong extensions on {kind:?}"
        );
    }

    // Filtering drops x-internal=true before diffing, turning flips into added/removed.
    let filter = [ExtensionFilter::parse("x-internal=true").unwrap()];
    let filtered_old = exclude_extensions(&old_doc, &filter);
    let filtered_new = exclude_extensions(&new_doc, &filter);
    let filtered_changes =
        contract::openapi::diff_with(&filtered_old, &filtered_new, EndpointMatching::Moves)
            .unwrap();
    assert!(
        !filtered_changes.iter().any(|c| matches!(
            &c.native,
            NativeLocation::Openapi { path: Some(p), .. } if p == "/secret"
        )),
        "internal removal must be excluded"
    );
    assert!(filtered_changes.iter().any(|c| {
        c.kind == ChangeKind::OperationAdded
            && c.severity == Severity::NonBreaking
            && matches!(&c.native, NativeLocation::Openapi { path: Some(p), .. } if p == "/becoming-public")
    }));
    assert!(filtered_changes.iter().any(|c| {
        c.kind == ChangeKind::OperationRemoved
            && c.severity == Severity::Breaking
            && matches!(&c.native, NativeLocation::Openapi { path: Some(p), .. } if p == "/becoming-internal")
    }));
}

#[test]
fn exclude_extensions_prunes_undeclared_services_and_recomputes_untagged_defaults() {
    use vimanam::diff::{
        EndpointMatching, ExtensionFilter, compute_deltas, exclude_extensions,
        exclude_extensions_pair,
    };

    let filter = [ExtensionFilter::parse("x-internal=true").unwrap()];

    // Scenario 1: excluded op is the sole bearer of an undeclared tag `"InternalAdmin"`.
    // Adding or removing it must not emit ServiceAdded/ServiceRemoved or leak
    // `/services/InternalAdmin` into v2 JSON surfaces. The same holds for a declared
    // tag whose only operations are excluded (#270), even on the side where the
    // operation is gone and the tag is merely unused.
    let s1_old = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Svc", "version": "1"},
        "tags": [{"name": "DeclaredEmpty", "description": "explicitly declared"}],
        "paths": {
            "/admin": {"get": {
                "tags": ["InternalAdmin"],
                "x-internal": true,
                "responses": {"200": {"description": "ok"}}
            }},
            "/declared-hidden": {"get": {
                "tags": ["DeclaredEmpty"],
                "x-internal": true,
                "responses": {"200": {"description": "ok"}}
            }},
            "/public": {"get": {
                "tags": ["Public"],
                "responses": {"200": {"description": "ok"}}
            }}
        }
    }));
    let s1_new = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Svc", "version": "2"},
        "tags": [{"name": "DeclaredEmpty", "description": "explicitly declared"}],
        "paths": {
            "/public": {"get": {
                "tags": ["Public"],
                "responses": {"200": {"description": "ok"}}
            }}
        }
    }));
    let (f1_old, f1_new) = exclude_extensions_pair(&s1_old, &s1_new, &filter);
    let doc1 =
        contract::json::openapi_with(&f1_old, &f1_new, None, "00", "11", EndpointMatching::Moves)
            .unwrap();
    assert!(
        doc1.changes.is_empty(),
        "expected no changes when sole-bearer undeclared tag op is excluded, got: {:#?}",
        doc1.changes
    );
    for side_contract in [&doc1.old.contract, &doc1.new.contract] {
        let svc_names: Vec<&str> = side_contract
            .entities
            .iter()
            .filter(|e| e.kind == EntityKind::Service)
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(svc_names, vec!["Public"]);
    }
    // A declared tag no operation ever used is not internal.
    let alone: Vec<String> = exclude_extensions(&s1_new, &filter)
        .services
        .iter()
        .map(|service| service.name.clone())
        .collect();
    assert_eq!(alone, ["DeclaredEmpty", "Public"]);

    // Scenario 2: no top-level `tags`; deleted excluded op carries `"InternalOnly"` while
    // untagged public op `GET /health` survives. Pruning must restore default `"API"` on
    // `GET /health` so no spurious ServiceRemoved/ServiceAdded/ConstraintChanged occurs.
    let s2_old = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Untagged", "version": "1"},
        "paths": {
            "/admin": {"get": {
                "tags": ["InternalOnly"],
                "x-internal": true,
                "responses": {"200": {"description": "ok"}}
            }},
            "/health": {"get": {
                "operationId": "healthCheck",
                "responses": {"200": {"description": "ok"}}
            }}
        }
    }));
    let s2_new = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Untagged", "version": "2"},
        "paths": {
            "/health": {"get": {
                "operationId": "healthCheck",
                "responses": {"200": {"description": "ok"}}
            }}
        }
    }));
    let f2_old = exclude_extensions(&s2_old, &filter);
    let f2_new = exclude_extensions(&s2_new, &filter);
    assert_eq!(f2_old.services.len(), 1);
    assert_eq!(f2_old.services[0].name, "API");
    assert_eq!(f2_old.endpoints[0].services, vec!["API"]);

    let deltas = compute_deltas(&f2_old, &f2_new).unwrap();
    assert!(
        deltas.hygiene.iter().all(|(_, old, new)| old == new),
        "hygiene deltas must stay identical when excluded op is removed: {:?}",
        deltas.hygiene
    );
    assert_eq!(deltas.tokens_old, deltas.tokens_new);

    let doc2 = contract::json::openapi_with(
        &f2_old,
        &f2_new,
        Some(&deltas),
        "00",
        "11",
        EndpointMatching::Moves,
    )
    .unwrap();
    assert!(
        doc2.changes.is_empty(),
        "untagged surviving op must not emit service/constraint drift, got: {:#?}",
        doc2.changes
    );

    // Scenario 3: no top-level `tags`; earlier excluded op shares undeclared tag
    // `"Billing"` with a later public op, while `"Users"` appears before the public
    // `"Billing"` op and untagged `GET /health` follows. Deleting the excluded op must
    // rebuild `services` in post-filter order `["Users", "Billing"]` so `GET /health`
    // gets default `"Users"` on both sides (zero changes, zero token delta).
    let s3_old = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "OrderCheck", "version": "1.0.0"},
        "paths": {
            "/admin/billing": {"get": {
                "tags": ["Billing"],
                "x-internal": true,
                "responses": {"200": {"description": "ok"}}
            }},
            "/users": {"get": {
                "tags": ["Users"],
                "responses": {"200": {"description": "ok"}}
            }},
            "/billing": {"get": {
                "tags": ["Billing"],
                "responses": {"200": {"description": "ok"}}
            }},
            "/health": {"get": {
                "operationId": "healthCheck",
                "responses": {"200": {"description": "ok"}}
            }}
        }
    }));
    let s3_new = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "OrderCheck", "version": "1.0.0"},
        "paths": {
            "/users": {"get": {
                "tags": ["Users"],
                "responses": {"200": {"description": "ok"}}
            }},
            "/billing": {"get": {
                "tags": ["Billing"],
                "responses": {"200": {"description": "ok"}}
            }},
            "/health": {"get": {
                "operationId": "healthCheck",
                "responses": {"200": {"description": "ok"}}
            }}
        }
    }));
    let f3_old = exclude_extensions(&s3_old, &filter);
    let f3_new = exclude_extensions(&s3_new, &filter);
    let old_svc_names: Vec<&str> = f3_old.services.iter().map(|s| s.name.as_str()).collect();
    let new_svc_names: Vec<&str> = f3_new.services.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(old_svc_names, vec!["Users", "Billing"]);
    assert_eq!(new_svc_names, vec!["Users", "Billing"]);
    let old_health = f3_old
        .endpoints
        .iter()
        .find(|e| e.path == "/health")
        .unwrap();
    assert_eq!(old_health.services, vec!["Users"]);

    let deltas3 = compute_deltas(&f3_old, &f3_new).unwrap();
    assert!(
        deltas3.hygiene.iter().all(|(_, old, new)| old == new),
        "hygiene deltas must stay identical after service-order rebuild: {:?}",
        deltas3.hygiene
    );
    assert_eq!(
        deltas3.tokens_old, deltas3.tokens_new,
        "token delta must be 0 after service-order rebuild"
    );

    let doc3 = contract::json::openapi_with(
        &f3_old,
        &f3_new,
        Some(&deltas3),
        "00",
        "11",
        EndpointMatching::Moves,
    )
    .unwrap();
    assert!(
        doc3.changes.is_empty(),
        "deleting excluded op sharing a later tag must not emit constraint/service drift, got: {:#?}",
        doc3.changes
    );
}

#[test]
fn openapi_v2_entities_carry_descriptions_and_summaries_without_affecting_diffs_or_results() {
    let make_oas3 = |tag_desc: Option<&str>,
                     op_summary: Option<&str>,
                     op_desc: Option<&str>,
                     param_desc: Option<&str>,
                     body_desc: Option<&str>| {
        json!({
            "openapi": "3.0.3",
            "info": {"title": "Orders API", "version": "1.0.0"},
            "tags": [{"name": "Orders", "description": tag_desc}],
            "paths": {
                "/orders": {
                    "post": {
                        "tags": ["Orders", "UndeclaredTag"],
                        "operationId": "createOrder",
                        "summary": op_summary,
                        "description": op_desc,
                        "parameters": [{
                            "name": "dry_run",
                            "in": "query",
                            "description": param_desc,
                            "schema": {"type": "boolean"}
                        }],
                        "requestBody": {
                            "description": body_desc,
                            "required": true,
                            "content": {
                                "application/json": {"schema": {"$ref": "#/components/schemas/OrderInput"}},
                                "application/xml": {"schema": {"$ref": "#/components/schemas/OrderInput"}}
                            }
                        },
                        "responses": {
                            "201": {
                                "description": "Created response boilerplate",
                                "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Order"}}}
                            },
                            "204": {
                                "description": "No content"
                            }
                        }
                    }
                }
            },
            "components": {
                "schemas": {
                    "OrderInput": {
                        "type": "object",
                        "description": "Order creation payload.",
                        "properties": {
                            "sku": {"type": "string", "description": "Item SKU."}
                        }
                    },
                    "Order": {
                        "type": "object",
                        "description": "Created order.",
                        "properties": {
                            "id": {"type": "string", "description": "Order ID."}
                        }
                    }
                }
            }
        })
    };

    let documented = parse(&make_oas3(
        Some("Order management endpoints."),
        Some("Create an order"),
        Some("Creates a new order record."),
        Some("Validate without persisting."),
        Some("Order payload to submit."),
    ));
    let undocumented = parse(&make_oas3(None, None, None, None, None));

    let doc_surface = contract::openapi::adapt(&documented);
    let undoc_surface = contract::openapi::adapt(&undocumented);

    // Identical entity IDs despite adding/removing all descriptions and summaries.
    assert_eq!(
        doc_surface
            .entities
            .iter()
            .map(|e| &e.id)
            .collect::<Vec<_>>(),
        undoc_surface
            .entities
            .iter()
            .map(|e| &e.id)
            .collect::<Vec<_>>()
    );

    // Zero diff in both `openapi::diff` AND direct `contract::compare(..., &OpenApiAdapter)`.
    assert!(openapi_diff(&documented, &undocumented).is_empty());
    assert!(
        contract::compare(
            &doc_surface,
            &undoc_surface,
            &contract::openapi::OpenApiAdapter
        )
        .unwrap()
        .is_empty()
    );

    fn find<'a>(
        surface: &'a contract::Contract,
        kind: EntityKind,
        name: &str,
    ) -> &'a contract::Entity {
        surface
            .entities
            .iter()
            .find(|e| e.kind == kind && e.name == name)
            .unwrap_or_else(|| panic!("missing {kind:?} {name}"))
    }

    assert_eq!(
        find(&doc_surface, EntityKind::Service, "Orders").attributes,
        json!({"description": "Order management endpoints."})
    );
    assert_eq!(
        find(&doc_surface, EntityKind::Service, "UndeclaredTag").attributes,
        json!({"description": null})
    );
    assert_eq!(
        find(&doc_surface, EntityKind::Operation, "createOrder").attributes,
        json!({
            "operation_id": "createOrder",
            "summary": "Create an order",
            "description": "Creates a new order record.",
            "deprecated": false
        })
    );
    assert_eq!(
        find(&undoc_surface, EntityKind::Operation, "createOrder").attributes,
        json!({
            "operation_id": "createOrder",
            "summary": null,
            "description": null,
            "deprecated": false
        })
    );
    assert_eq!(
        find(&doc_surface, EntityKind::Argument, "dry_run").attributes["description"],
        json!("Validate without persisting.")
    );
    assert_eq!(
        find(
            &doc_surface,
            EntityKind::Argument,
            "requestBody (application/json)"
        )
        .attributes["description"],
        json!("Order payload to submit.")
    );
    assert_eq!(
        find(
            &doc_surface,
            EntityKind::Argument,
            "requestBody (application/xml)"
        )
        .attributes["description"],
        json!("Order payload to submit.")
    );

    // Result.attributes stays the bare response schema (or null), never polluted by Response.description.
    assert_eq!(
        find(&doc_surface, EntityKind::Result, "204").attributes,
        Value::Null
    );
    assert_eq!(
        find(&doc_surface, EntityKind::Result, "201").attributes,
        json!({"$ref": "#/components/schemas/Order"})
    );

    // Swagger 2.0 parameter and tag descriptions also populate cleanly and diff to 0 changes.
    let make_oas2 = |desc: Option<&str>| {
        let mut param = json!({"name": "limit", "in": "query", "type": "integer"});
        let mut body = json!({"name": "payload", "in": "body", "schema": {"type": "object"}});
        let mut op = json!({
            "operationId": "listOrders",
            "responses": {"200": {"description": "ok"}}
        });
        if let Some(d) = desc {
            param["description"] = json!(d);
            body["description"] = json!(d);
            op["summary"] = json!("Summary");
            op["description"] = json!(d);
        }
        op["parameters"] = json!([param, body]);
        json!({
            "swagger": "2.0",
            "info": {"title": "OAS2", "version": "1.0"},
            "paths": {"/orders": {"post": op}}
        })
    };
    let oas2_doc = parse(&make_oas2(Some("OAS2 doc")));
    let oas2_plain = parse(&make_oas2(None));
    let oas2_surface = contract::openapi::adapt(&oas2_doc);
    assert_eq!(
        find(&oas2_surface, EntityKind::Argument, "limit").attributes["description"],
        json!("OAS2 doc")
    );
    assert_eq!(
        find(&oas2_surface, EntityKind::Argument, "payload").attributes["description"],
        json!("OAS2 doc")
    );
    assert!(openapi_diff(&oas2_doc, &oas2_plain).is_empty());
}

#[test]
fn named_type_verdict_tracks_only_exact_component_edits() {
    let mut old = spec();
    old["openapi"] = json!("3.1.0");
    old["components"]["schemas"]["Stats"] =
        json!({"type":"object","properties":{"count":{"type":"integer"}}});
    old["paths"]["/stats"] = json!({"get":{"responses":{"200":{"description":"ok","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Stats"}}}}}}});
    let mut new = old.clone();
    new["components"]["schemas"]["Stats"]["properties"]["generated_at"] =
        json!({"type":"string","deprecated":true});
    new["components"]["schemas"]["Unused"]["properties"]["generated_at"] = json!({"type":"string"});
    new["components"]["schemas"]["Stats"]["properties"]["$ref"] = json!({"type":"string"});
    new["components"]["schemas"]["Stats"]["properties"]["count"]["enum"] =
        json!([{"z":0,"a":0},{"b":0}]);
    new["components"]["schemas"]["Stats"]["properties"]["condition"] =
        json!({"if":{"type":"string","description":"annotation"}});
    new["components"]["schemas"]["Stats"]["properties"]["choice"] =
        json!({"enum":[{"z":0,"a":0},{"b":0}]});
    let before = parse(&old);
    let after = parse(&new);
    let facts = openapi_diff(&before, &after);
    let surface = contract::openapi::adapt(&after);
    let id = |name: &str| {
        surface
            .entities
            .iter()
            .find(|e| e.kind == EntityKind::Type && e.name == name)
            .unwrap()
            .id
            .clone()
    };
    let type_fact = |name: &str| {
        facts
            .iter()
            .find(|c| {
                c.subject == id(name)
                    && c.native_kind == "surface_changed"
                    && c.details["pointer"] == "/properties/generated_at"
            })
            .unwrap()
    };
    assert_eq!(type_fact("Stats").severity, Severity::NonBreaking);
    assert_eq!(
        type_fact("Stats").details["after"]["value"]["deprecated"],
        true
    );
    assert!(facts.iter().any(|c| c.subject == id("Stats")
        && c.native_kind == "surface_changed"
        && c.details["pointer"] == "/properties/$ref"
        && c.severity == Severity::NonBreaking));
    for pointer in ["/properties/condition", "/properties/choice"] {
        assert!(
            facts.iter().any(|c| c.subject == id("Stats")
                && c.native_kind == "surface_changed"
                && c.details["pointer"] == pointer
                && c.severity == Severity::NonBreaking),
            "{pointer}: {facts:#?}"
        );
    }
    let enum_facts: Vec<_> = facts
        .iter()
        .filter(|c| c.subject == id("Stats") && c.details["pointer"] == "/properties/count/enum")
        .collect();
    let enum_use = facts
        .iter()
        .find(|c| {
            c.subject == id("Stats")
                && c.native_kind == "component_schema_changed"
                && c.details["schema_change"]["pointer"] == "/properties/count/enum"
        })
        .unwrap();
    assert_eq!(enum_facts.len(), 1);
    assert_eq!(enum_facts[0].severity, enum_use.severity);
    assert_ne!(enum_facts[0].severity, Severity::Review);
    assert_eq!(type_fact("Unused").severity, Severity::Review);
    let original_id = type_fact("Stats").id.clone();
    assert!(facts.iter().any(|c| c.subject == id("Stats")
        && c.native_kind == "component_schema_changed"
        && c.severity == Severity::NonBreaking));
    // A negated occurrence is review and must participate without changing IDs.
    old["paths"]["/negated"] = json!({"get":{"responses":{"200":{"description":"ok","content":{"application/json":{"schema":{"not":{"$ref":"#/components/schemas/Stats"}}}}}}}});
    new["paths"]["/negated"] = old["paths"]["/negated"].clone();
    let mixed = openapi_diff(&parse(&old), &parse(&new));
    let changed = mixed
        .iter()
        .find(|c| {
            c.subject == id("Stats")
                && c.native_kind == "surface_changed"
                && c.details["pointer"] == "/properties/generated_at"
        })
        .unwrap();
    assert_eq!(changed.severity, Severity::Review);
    assert_eq!(changed.id, original_id);
    // The plain and `under not` component facts are both linked, sorted.
    let matched_ids: Vec<String> = mixed
        .iter()
        .filter(|c| {
            c.subject == id("Stats")
                && c.native_kind == "component_schema_changed"
                && c.details["schema_change"]["pointer"] == "/properties/generated_at"
        })
        .map(|c| c.id.clone())
        .collect();
    assert_eq!(matched_ids.len(), 2, "{mixed:#?}");
    assert!(mixed.iter().any(|c| {
        c.subject == id("Stats")
            && c.native_kind == "component_schema_changed"
            && c.details["schema_change"]["pointer"] == "/properties/generated_at"
            && c.details["under_not"] == true
    }));
    let mut expected = matched_ids.clone();
    expected.sort_unstable();
    assert_eq!(changed.same_edit_as, expected);
    assert_same_edit_as_invariant(&mixed);
}

fn assert_openapi_diff_matches_json_changes(
    label: &str,
    old: &vimanam::ApiDocumentation,
    new: &vimanam::ApiDocumentation,
    matching: vimanam::diff::EndpointMatching,
    include_extensions: &[String],
) {
    let full = contract::json::openapi_with_extensions(
        old,
        new,
        None,
        "oldsha",
        "newsha",
        matching,
        include_extensions,
    )
    .expect(label);
    let direct = contract::openapi::diff_with_extensions(old, new, matching, include_extensions)
        .expect(label);
    assert_eq!(
        direct, full.changes,
        "{label}: openapi::diff_with_extensions drifted from json::openapi_with_extensions"
    );
}

#[test]
fn openapi_diff_matches_full_json_changes_across_edge_cases() {
    use vimanam::diff::EndpointMatching;

    // 1. Recursive schemas, shared & retargeted refs, Role::Value unstable refs,
    //    moved operations with removals/additions/extensions, service changes,
    //    multi-media bodies/responses, named-type direction, and pagination with `$ref` items.
    let old_rich = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Rich", "version": "1"},
        "tags": [{"name": "Alpha"}, {"name": "Retired"}],
        "paths": {
            "/v1/items": {
                "post": {
                    "operationId": "createItem",
                    "tags": ["Alpha"],
                    "x-owner": "team-a",
                    "x-tier": 1,
                    "parameters": [
                        {"name": "removed_q", "in": "query", "schema": {"type": "string"}},
                        {"name": "cursor", "in": "query", "schema": {"type": "string"}}
                    ],
                    "requestBody": {
                        "content": {
                            "Application/JSON": {"schema": {"$ref": "#/components/schemas/Node"}},
                            "application/xml": {"schema": {"type": "object", "properties": {"x": {"type": "string", "deprecated": false}}}}
                        }
                    },
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {"schema": {"$ref": "#/components/schemas/Page"}},
                                "application/xml": {"schema": {"type": "object", "properties": {"y": {"type": "string", "deprecated": false}}}}
                            }
                        },
                        "418": {"description": "gone"}
                    }
                }
            },
            "/retarget": {
                "get": {
                    "tags": ["Retired"],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {"schema": {"$ref": "#/components/schemas/Wrap"}}
                            }
                        }
                    }
                }
            },
            "/negated": {
                "get": {
                    "tags": ["Alpha"],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {"schema": {"not": {"$ref": "#/components/schemas/Node"}}}
                            }
                        }
                    }
                }
            }
        },
        "components": {
            "schemas": {
                "Node": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string"},
                        "status": {"type": "string", "enum": ["active", "archived"]},
                        "next": {"$ref": "#/components/schemas/Node"}
                    },
                    "default": {"$ref": "#/components/schemas/Meta"}
                },
                "Meta": {"type": "object", "properties": {"flag": {"type": "string"}}},
                "Page": {
                    "type": "object",
                    "properties": {
                        "data": {"type": "array", "items": {"$ref": "#/components/schemas/Node"}},
                        "next_cursor": {"type": "string"}
                    }
                },
                "Wrap": {
                    "type": "object",
                    "properties": {"inner": {"$ref": "#/components/schemas/TargetA"}}
                },
                "TargetA": {"type": "object", "properties": {"f": {"type": "string"}}},
                "TargetB": {"type": "object", "properties": {"f": {"type": "string", "deprecated": true}}},
                "Unused": {"type": "object", "properties": {"u": {"type": "string"}}}
            }
        }
    }));
    let new_rich = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Rich", "version": "2"},
        "tags": [{"name": "Alpha"}, {"name": "Beta"}],
        "paths": {
            "/v2/items": {
                "post": {
                    "operationId": "createItem",
                    "tags": ["Beta"],
                    "x-owner": "team-b",
                    "x-tier": 2,
                    "parameters": [
                        {"name": "added_q", "in": "query", "schema": {"type": "integer"}},
                        {"name": "cursor", "in": "query", "schema": {"type": "string"}}
                    ],
                    "requestBody": {
                        "content": {
                            "application/json": {"schema": {"$ref": "#/components/schemas/Node"}},
                            "application/xml": {"schema": {"type": "object", "properties": {"x": {"type": "string", "deprecated": true}}}},
                            "text/plain": {"schema": {"type": "string"}}
                        }
                    },
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {"schema": {"$ref": "#/components/schemas/Page"}},
                                "application/xml": {"schema": {"type": "object", "properties": {"y": {"type": "string", "deprecated": true}}}}
                            }
                        },
                        "201": {"description": "created"}
                    }
                }
            },
            "/retarget": {
                "get": {
                    "tags": ["Alpha", "Beta"],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {"schema": {"$ref": "#/components/schemas/Wrap"}}
                            }
                        }
                    }
                }
            },
            "/negated": {
                "get": {
                    "tags": ["Alpha"],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {"schema": {"not": {"$ref": "#/components/schemas/Node"}}}
                            }
                        }
                    }
                }
            }
        },
        "components": {
            "schemas": {
                "Node": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string"},
                        "status": {"type": "string", "enum": ["active"]},
                        "added": {"type": "boolean"},
                        "next": {"$ref": "#/components/schemas/Node"}
                    },
                    "default": {"$ref": "#/components/schemas/Meta"}
                },
                "Meta": {"type": "object", "properties": {"flag": {"type": "integer", "deprecated": true}}},
                "Page": {
                    "type": "object",
                    "properties": {
                        "data": {"type": "array", "items": {"$ref": "#/components/schemas/Node"}},
                        "next_cursor": {"type": "string"},
                        "has_more": {"type": "boolean"}
                    }
                },
                "Wrap": {
                    "type": "object",
                    "properties": {"inner": {"$ref": "#/components/schemas/TargetB"}}
                },
                "TargetA": {"type": "object", "properties": {"f": {"type": "string"}}},
                "TargetB": {"type": "object", "properties": {"f": {"type": "string", "deprecated": true}}},
                "Unused": {"type": "object", "properties": {"u": {"type": "integer"}}},
                "BrandNew": {"type": "string"}
            }
        }
    }));

    let ext = vec!["x-owner".to_string(), "x-tier".to_string()];
    assert_openapi_diff_matches_json_changes(
        "rich exact",
        &old_rich,
        &new_rich,
        EndpointMatching::Exact,
        &[],
    );
    assert_openapi_diff_matches_json_changes(
        "rich moves",
        &old_rich,
        &new_rich,
        EndpointMatching::Moves,
        &[],
    );
    assert_openapi_diff_matches_json_changes(
        "rich moves + ext",
        &old_rich,
        &new_rich,
        EndpointMatching::Moves,
        &ext,
    );

    // 2. OAS2 schema-less parameter defaults, all 8 constraints, inline deprecation,
    //    and unparsed `definitions` warnings.
    let old_oas2 = parse(&json!({
        "swagger": "2.0",
        "info": {"title": "OAS2", "version": "1"},
        "paths": {
            "/items": {
                "get": {
                    "parameters": [
                        {
                            "name": "q",
                            "in": "query",
                            "type": "string",
                            "default": "a",
                            "minLength": 1,
                            "maxLength": 10,
                            "pattern": "^[a-z]+$",
                            "deprecated": false
                        },
                        {
                            "name": "n",
                            "in": "query",
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 100,
                            "multipleOf": 5
                        },
                        {
                            "name": "tags",
                            "in": "query",
                            "type": "array",
                            "items": {"type": "string"},
                            "minItems": 1,
                            "maxItems": 5
                        }
                    ],
                    "responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Bad"}}}
                }
            }
        },
        "definitions": {
            "Bad": 42
        }
    }));
    let new_oas2 = parse(&json!({
        "swagger": "2.0",
        "info": {"title": "OAS2", "version": "2"},
        "paths": {
            "/items": {
                "get": {
                    "parameters": [
                        {
                            "name": "q",
                            "in": "query",
                            "type": "string",
                            "default": "b",
                            "minLength": 2,
                            "maxLength": 20,
                            "pattern": "^[a-z0-9]+$",
                            "deprecated": true
                        },
                        {
                            "name": "n",
                            "in": "query",
                            "type": "integer",
                            "minimum": 2,
                            "maximum": 50,
                            "multipleOf": 10
                        },
                        {
                            "name": "tags",
                            "in": "query",
                            "type": "array",
                            "items": {"type": "string"},
                            "minItems": 2,
                            "maxItems": 10
                        }
                    ],
                    "responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Bad"}}}
                }
            }
        },
        "definitions": {
            "Bad": 99
        }
    }));
    assert_openapi_diff_matches_json_changes(
        "oas2 + unparsed",
        &old_oas2,
        &new_oas2,
        EndpointMatching::Moves,
        &[],
    );

    // 3. Empty legacy diff with non-empty v2 diff (unused type edit, inline
    //    deprecation, service membership change, pagination change).
    let old_v2_only = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "V2Only", "version": "1"},
        "tags": [{"name": "A"}, {"name": "B"}],
        "paths": {
            "/list": {
                "get": {
                    "tags": ["A"],
                    "parameters": [{"name": "cursor", "in": "query", "schema": {"type": "string"}}],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {
                                    "schema": {
                                        "type": "object",
                                        "properties": {
                                            "items": {"type": "array", "items": {"type": "string"}},
                                            "next_cursor": {"type": "string", "deprecated": false}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        "components": {
            "schemas": {
                "Unused": {"type": "object", "properties": {"k": {"type": "string"}}}
            }
        }
    }));
    let new_v2_only = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "V2Only", "version": "1"},
        "tags": [{"name": "A"}, {"name": "B"}],
        "paths": {
            "/list": {
                "get": {
                    "tags": ["B"],
                    "parameters": [{"name": "cursor", "in": "query", "schema": {"type": "string"}}],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {
                                    "schema": {
                                        "type": "object",
                                        "properties": {
                                            "items": {"type": "array", "items": {"type": "string"}},
                                            "next_cursor": {"type": "string", "deprecated": true}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        "components": {
            "schemas": {
                "Unused": {"type": "object", "properties": {"k": {"type": "integer"}}}
            }
        }
    }));
    assert!(
        vimanam::diff::diff(&old_v2_only, &new_v2_only)
            .changes
            .is_empty()
    );
    let direct_v2_only = contract::openapi::diff(&old_v2_only, &new_v2_only).unwrap();
    assert!(!direct_v2_only.is_empty());
    assert_openapi_diff_matches_json_changes(
        "empty legacy / non-empty v2",
        &old_v2_only,
        &new_v2_only,
        EndpointMatching::Moves,
        &[],
    );
}

#[test]
fn openapi_diff_rejects_duplicate_entity_ids_identically_to_json_openapi() {
    let base = parse(&spec());

    // Duplicate Service
    let mut dup_service = base.clone();
    dup_service.services.push(dup_service.services[0].clone());
    let full_err = contract::json::openapi(&base, &dup_service, None, "a", "b")
        .unwrap_err()
        .to_string();
    let direct_err = contract::openapi::diff(&base, &dup_service)
        .unwrap_err()
        .to_string();
    assert!(
        full_err.starts_with("Duplicate contract entity ID: ve2_"),
        "{full_err}"
    );
    assert_eq!(direct_err, full_err);

    // Duplicate Operation (case-folded method)
    let mut dup_op = base.clone();
    let mut second_op = dup_op.endpoints[0].clone();
    second_op.method = second_op.method.to_lowercase();
    dup_op.endpoints.push(second_op);
    let full_err = contract::json::openapi(&dup_op, &base, None, "a", "b")
        .unwrap_err()
        .to_string();
    let direct_err = contract::openapi::diff(&dup_op, &base)
        .unwrap_err()
        .to_string();
    assert!(
        full_err.starts_with("Duplicate contract entity ID: ve2_"),
        "{full_err}"
    );
    assert_eq!(direct_err, full_err);

    // Duplicate Argument within an endpoint
    let mut with_param = parse(&json!({
        "openapi": "3.0.3",
        "info": {"title": "P", "version": "1"},
        "paths": {"/x": {"get": {
            "parameters": [{"name": "id", "in": "query", "schema": {"type": "string"}}],
            "responses": {"200": {"description": "ok"}}
        }}}
    }));
    let dup_p = with_param.endpoints[0].parameters[0].clone();
    with_param.endpoints[0].parameters.push(dup_p);
    let full_err = contract::json::openapi(&base, &with_param, None, "a", "b")
        .unwrap_err()
        .to_string();
    let direct_err = contract::openapi::diff(&base, &with_param)
        .unwrap_err()
        .to_string();
    assert!(
        full_err.starts_with("Duplicate contract entity ID: ve2_"),
        "{full_err}"
    );
    assert_eq!(direct_err, full_err);
}

/// #167: every entity's citation re-resolves to the same id, and every `uses`
/// id of every change resolves in one of the two surfaces. Webhook operations,
/// a webhook body component use and a moved path operation exercise the
/// operation-rooted coordinates.
#[test]
fn every_citation_and_use_id_resolves_with_webhooks_and_moves() {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {
            "/v1/items": {"get": {"operationId": "listItems", "responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Shared"}}}}}}}
        },
        "webhooks": {"itemCreated": {"post": {
            "requestBody": {"content": {"application/json":
                {"schema": {"$ref": "#/components/schemas/Shared"}}}},
            "responses": {"200": {"description": "Acknowledged"}}
        }}},
        "components": {"schemas": {"Shared": {"type": "object",
            "properties": {"id": {"type": "string"}}}}}
    });
    let mut new = old.clone();
    new["paths"] = json!({
        "/v2/items": {"get": {"operationId": "listItems", "responses": {"200": {"description": "ok",
            "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Shared"}}}}}}}
    });
    new["components"]["schemas"]["Shared"]["properties"]["id"]["type"] = json!("integer");

    let old_api = parse(&old);
    let new_api = parse(&new);
    let old_surface = contract::openapi::adapt(&old_api);
    let new_surface = contract::openapi::adapt(&new_api);
    let changes =
        contract::openapi::diff_with(&old_api, &new_api, vimanam::diff::EndpointMatching::Moves)
            .unwrap();

    // Every entity's citation re-resolves to an entity with the same id.
    for surface in [&old_surface, &new_surface] {
        for entity in &surface.entities {
            let citation = surface.cite(entity);
            let resolved = surface
                .entities
                .iter()
                .find(|other| other.id == citation.id)
                .unwrap_or_else(|| panic!("{citation:?} does not resolve"));
            assert_eq!(resolved.id, entity.id);
        }
    }
    // A webhook's coordinate is `/webhooks/...`, never a path coordinate.
    let webhook = new_surface
        .entities
        .iter()
        .find(|e| {
            e.kind == EntityKind::Operation
                && matches!(&e.native, NativeLocation::Openapi { path: Some(path), .. }
                    if path == "webhooks/itemCreated")
        })
        .unwrap();
    assert!(
        matches!(&webhook.native, NativeLocation::Openapi { path: Some(path), .. }
            if path == "webhooks/itemCreated")
    );
    assert_eq!(
        new_surface.cite(webhook).coordinate,
        "/webhooks/itemCreated/post"
    );

    // Every `uses` id resolves in one of the two surfaces.
    let ids: std::collections::HashSet<&str> = old_surface
        .entities
        .iter()
        .chain(&new_surface.entities)
        .map(|e| e.id.as_str())
        .collect();
    for change in &changes {
        for id in &change.uses {
            assert!(
                ids.contains(id.as_str()),
                "{id} does not resolve: {change:#?}"
            );
        }
    }
    // The webhook body and the moved path response are both uses of `Shared`.
    let shared: Vec<&contract::Change> = changes
        .iter()
        .filter(|c| c.details.get("component") == Some(&json!("Shared")))
        .collect();
    assert_eq!(shared.len(), 1, "{shared:#?}");
    assert_eq!(shared[0].uses.len(), 2, "{shared:#?}");
    assert_eq!(shared[0].details["direction"], json!("response"));
}

/// #167: a declared component records a `references` edge; a local pointer
/// target does not, and `#/components/schemas/a/b` stops being the component
/// `a/b` (it is the pointer of that text).
#[test]
fn pointer_targets_have_no_reference_edges_and_escaped_names_do() {
    let document = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {"/a": {"post": {"responses": {"200": {"description": "ok",
            "content": {"application/json": {"schema": {"type": "object",
                "properties": {
                    "escaped": {"$ref": "#/components/schemas/a~1b"},
                    "unescaped": {"$ref": "#/components/schemas/a/b"},
                    "pointer": {"$ref": "#/$defs/X"}
                }}}}}}}}},
        "$defs": {"X": {"type": "string"}},
        "components": {"schemas": {"a/b": {"type": "integer"}, "a": {"b": {"type": "boolean"}}}}
    });
    let surface = contract::openapi::adapt(&parse(&document));
    let type_ids: std::collections::HashSet<&str> = surface
        .entities
        .iter()
        .filter(|e| e.kind == EntityKind::Type)
        .map(|e| e.id.as_str())
        .collect();
    let references = |pointer: &str| {
        surface
            .entities
            .iter()
            .find(
                |e| matches!(&e.native, NativeLocation::Openapi { pointer: p, .. } if p == pointer),
            )
            .map(|e| {
                e.references
                    .iter()
                    .filter(|id| type_ids.contains(id.as_str()))
                    .count()
            })
    };
    // The escaped form is the component `a/b`: one type edge.
    assert_eq!(references("/properties/escaped"), Some(1));
    // The unescaped form is a pointer: no type edge.
    assert_eq!(references("/properties/unescaped"), Some(0));
    // A `$defs` pointer target is not an entity either.
    assert_eq!(references("/properties/pointer"), Some(0));
}

/// #167 B-5: deprecation inside `prefixItems[0]` and under
/// `unevaluatedProperties` is a deprecation fact at both use sites and
/// component paths.
#[test]
fn deprecation_inside_prefix_items_and_unevaluated_properties_is_reported() {
    // Use-site operation schema.
    for (schema_before, schema_after, pointer_suffix) in [
        (
            json!({"type": "array", "prefixItems": [{"type": "string", "deprecated": false}]}),
            json!({"type": "array", "prefixItems": [{"type": "string", "deprecated": true}]}),
            "/prefixItems/0/deprecated",
        ),
        (
            json!({"type": "object", "unevaluatedProperties": {"type": "string", "deprecated": false}}),
            json!({"type": "object", "unevaluatedProperties": {"type": "string", "deprecated": true}}),
            "/unevaluatedProperties/deprecated",
        ),
    ] {
        let mut old = spec();
        *response_schema(&mut old) = schema_before;
        let mut new = old.clone();
        *response_schema(&mut new) = schema_after;
        let changes = openapi_diff(&parse(&old), &parse(&new));
        let deprecated: Vec<_> = changes
            .iter()
            .filter(|change| change.kind == ChangeKind::DeprecatedChanged)
            .collect();
        assert_eq!(deprecated.len(), 1, "{changes:#?}");
        assert!(
            deprecated[0].details["pointer"]
                .as_str()
                .unwrap()
                .ends_with(pointer_suffix),
            "{deprecated:#?}"
        );
        assert!(
            !changes
                .iter()
                .any(|change| change.kind == ChangeKind::ConstraintChanged),
            "{changes:#?}"
        );
    }

    // Component path.
    for (key, pointer_suffix) in [
        ("prefixItems", "/prefixItems/0/deprecated"),
        ("unevaluatedProperties", "/unevaluatedProperties/deprecated"),
    ] {
        let mut old = spec();
        old["components"]["schemas"]["Unused"] = match key {
            "prefixItems" => {
                json!({"type": "array", "prefixItems": [{"type": "string", "deprecated": false}]})
            }
            _ => {
                json!({"type": "object", "unevaluatedProperties": {"type": "string", "deprecated": false}})
            }
        };
        let mut new = old.clone();
        match key {
            "prefixItems" => {
                new["components"]["schemas"]["Unused"]["prefixItems"][0]["deprecated"] = json!(true)
            }
            _ => {
                new["components"]["schemas"]["Unused"]["unevaluatedProperties"]["deprecated"] =
                    json!(true)
            }
        }
        let changes = openapi_diff(&parse(&old), &parse(&new));
        let deprecated: Vec<_> = changes
            .iter()
            .filter(|change| change.kind == ChangeKind::DeprecatedChanged)
            .collect();
        assert_eq!(deprecated.len(), 1, "{key}: {changes:#?}");
        assert!(
            deprecated[0].details["pointer"]
                .as_str()
                .unwrap()
                .ends_with(pointer_suffix),
            "{key}: {deprecated:#?}"
        );
    }
}

/// #167 B-9: an annotation-only edit inside any schema-valued 3.1 keyword
/// produces no v2 fact.
#[test]
fn annotation_only_edits_inside_schema_valued_keywords_produce_no_fact() {
    for key in [
        "dependentSchemas",
        "unevaluatedProperties",
        "unevaluatedItems",
        "contains",
        "propertyNames",
        "contentSchema",
    ] {
        let make = |description: &str| {
            let child = json!({"type": "string", "description": description});
            let value = if key == "dependentSchemas" {
                json!({"x": child})
            } else {
                child
            };
            let mut document = spec();
            document["components"]["schemas"]["Unused"] = json!({"type": "object"});
            document["components"]["schemas"]["Unused"][key] = value;
            document
        };
        let changes = openapi_diff(&parse(&make("before")), &parse(&make("after")));
        assert!(changes.is_empty(), "{key}: {changes:#?}");
    }
}

// --- #241: `same_edit_as` links independent type facts to component facts ---

fn openapi_json_diff(old: &Value, new: &Value) -> contract::json::JsonDiff {
    contract::json::openapi(&parse(old), &parse(new), None, "a", "b").unwrap()
}

fn openapi_pointer(change: &contract::Change) -> &str {
    match &change.native {
        NativeLocation::Openapi { pointer, .. } => pointer,
        other => panic!("expected OpenAPI native location, got {other:?}"),
    }
}

/// The documented resolution invariant for `same_edit_as`: every listed ID
/// resolves in the same `changes` slice to a normal `component_schema_changed`
/// fact with the same subject, kind and pointer, not a retarget/fail-closed
/// fact, and no self-link. Lists are sorted and deduplicated.
fn assert_same_edit_as_invariant(changes: &[contract::Change]) {
    use std::collections::HashMap;
    let by_id: HashMap<&str, &contract::Change> =
        changes.iter().map(|c| (c.id.as_str(), c)).collect();
    for fact in changes {
        if fact.native_kind != "surface_changed" {
            assert!(
                fact.same_edit_as.is_empty(),
                "non-type fact carries a link: {fact:#?}"
            );
            assert!(
                serde_json::to_value(fact)
                    .unwrap()
                    .get("same_edit_as")
                    .is_none()
            );
        }
        if fact.same_edit_as.is_empty() {
            assert!(
                serde_json::to_value(fact)
                    .unwrap()
                    .get("same_edit_as")
                    .is_none()
            );
            continue;
        }
        let mut sorted = fact.same_edit_as.clone();
        sorted.sort_unstable();
        assert_eq!(fact.same_edit_as, sorted, "link IDs are not sorted");
        sorted.dedup();
        assert_eq!(fact.same_edit_as, sorted, "link IDs have duplicates");
        for target_id in &fact.same_edit_as {
            assert_ne!(target_id, &fact.id, "self-link");
            let target = by_id
                .get(target_id.as_str())
                .unwrap_or_else(|| panic!("link target {target_id} missing from changes"));
            assert_eq!(
                target.native_kind, "component_schema_changed",
                "{target:#?}"
            );
            assert_ne!(target.native_kind, "unparsed_definition_changed");
            assert_ne!(target.native_kind, "expansion_cut");
            assert!(target.details.get("old_component").is_none());
            assert!(target.details.get("fail_closed").is_none());
            assert_eq!(target.subject, fact.subject);
            assert_eq!(target.kind, fact.kind);
            assert_eq!(openapi_pointer(target), openapi_pointer(fact));
            assert_eq!(
                target.details["schema_change"]["pointer"],
                fact.details["pointer"]
            );
        }
    }
}

fn swagger_widget_spec() -> (Value, Value) {
    let old = json!({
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
    (old, new)
}

#[test]
fn same_edit_as_links_type_facts_to_same_edit_component_facts() {
    // 1. Simple one-direction edit (issue reproduction): one link, omitted on
    // the component fact.
    let (old, new) = swagger_widget_spec();
    let changes = openapi_diff(&parse(&old), &parse(&new));
    let component: Vec<_> = changes
        .iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    let surface: Vec<_> = changes
        .iter()
        .filter(|c| c.native_kind == "surface_changed")
        .collect();
    assert_eq!(component.len(), 1, "{changes:#?}");
    assert_eq!(surface.len(), 1, "{changes:#?}");
    assert!(component[0].same_edit_as.is_empty());
    assert!(
        serde_json::to_value(component[0])
            .unwrap()
            .get("same_edit_as")
            .is_none()
    );
    assert_eq!(surface[0].same_edit_as, vec![component[0].id.clone()]);
    assert_eq!(
        serde_json::to_value(surface[0]).unwrap()["same_edit_as"],
        json!([component[0].id])
    );
    assert_same_edit_as_invariant(&changes);

    // 2. Shared component in both directions, field type change: two
    // directional component facts emitted request then response (emission order
    // is not sorted), one type fact listing both sorted ascending, severity
    // still the strictest, summary unchanged.
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {
            "/o": {"post": {
                "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/S"}}}},
                "responses": {"201": {"description": "ok"}}
            }},
            "/g": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/S"}}}}}}}
        },
        "components": {"schemas": {"S": {"type": "object", "properties": {"x": {"type": "string"}}}}}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["S"]["properties"]["x"]["type"] = json!("integer");
    let json_diff = openapi_json_diff(&old, &new);
    let changes = &json_diff.changes;
    let directional: Vec<_> = changes
        .iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    assert_eq!(directional.len(), 2, "{changes:#?}");
    let emission_order: Vec<String> = directional.iter().map(|c| c.id.clone()).collect();
    assert_eq!(directional[0].details["direction"], "request");
    assert_eq!(directional[1].details["direction"], "response");
    let mut expected = vec![directional[0].id.clone(), directional[1].id.clone()];
    expected.sort_unstable();
    assert_ne!(
        emission_order, expected,
        "fixture must not already be sorted"
    );
    let type_fact = changes
        .iter()
        .find(|c| {
            c.native_kind == "surface_changed" && c.details["pointer"] == "/properties/x/type"
        })
        .unwrap();
    assert_eq!(type_fact.same_edit_as, expected);
    assert_eq!(type_fact.severity, Severity::Breaking);
    assert_eq!(json_diff.summary.breaking, 3);
    assert_eq!(json_diff.summary.operations_changed, 2);
    assert_same_edit_as_invariant(changes);

    // Shared both directions with different directional severities (enum
    // removal): the type aggregate stays Breaking and lists both IDs.
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {
            "/orders": {"post": {
                "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Shared"}}}},
                "responses": {"201": {"description": "ok"}}
            }},
            "/orders/{id}": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Shared"}}}}}}}
        },
        "components": {"schemas": {"Shared": {"type": "object", "properties": {"status": {"type": "string", "enum": ["open", "closed"]}}}}}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["Shared"]["properties"]["status"]["enum"] = json!(["open"]);
    let json_diff = openapi_json_diff(&old, &new);
    let changes = &json_diff.changes;
    let directional: Vec<_> = changes
        .iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    assert_eq!(directional.len(), 2, "{changes:#?}");
    assert!(directional.iter().any(|c| c.severity == Severity::Breaking));
    assert!(
        directional
            .iter()
            .any(|c| c.severity == Severity::NonBreaking)
    );
    let mut expected: Vec<String> = directional.iter().map(|c| c.id.clone()).collect();
    expected.sort_unstable();
    let type_fact = changes
        .iter()
        .find(|c| c.native_kind == "surface_changed")
        .unwrap();
    assert_eq!(type_fact.same_edit_as, expected);
    assert_eq!(type_fact.severity, Severity::Breaking);
    assert_eq!(json_diff.summary.breaking, 2);
    assert_eq!(json_diff.summary.non_breaking, 1);
    assert_eq!(json_diff.summary.operations_changed, 2);
    assert_same_edit_as_invariant(changes);

    // 3. Retarget trap: B's own type fact never links an A->B retarget
    // component fact even when kind and pointer coincide.
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Wrap"}}}}}}}},
        "components": {"schemas": {
            "Wrap": {"type": "object", "properties": {"inner": {"$ref": "#/components/schemas/A"}}},
            "A": {"type": "object", "properties": {"f": {"type": "string"}}},
            "B": {"type": "object", "properties": {"f": {"type": "string"}}}
        }}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["Wrap"]["properties"]["inner"] =
        json!({"$ref": "#/components/schemas/B"});
    new["components"]["schemas"]["B"]["properties"]["f"]["type"] = json!("integer");
    let changes = openapi_diff(&parse(&old), &parse(&new));
    let component: Vec<_> = changes
        .iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    assert!(!component.is_empty(), "{changes:#?}");
    for fact in &component {
        assert_eq!(fact.details["old_component"], "A", "{fact:#?}");
        assert!(fact.same_edit_as.is_empty());
    }
    let b_type = changes
        .iter()
        .find(|c| {
            c.native_kind == "surface_changed"
                && c.details["pointer"] == "/properties/f/type"
                && matches!(&c.native, NativeLocation::Openapi { pointer, .. } if pointer == "/types/B/properties/f/type")
        })
        .unwrap();
    assert_eq!(b_type.severity, Severity::Review);
    assert!(b_type.same_edit_as.is_empty());
    for fact in changes
        .iter()
        .filter(|c| c.native_kind == "surface_changed")
    {
        assert!(fact.same_edit_as.is_empty(), "{fact:#?}");
    }
    assert_same_edit_as_invariant(&changes);

    // 4. Nested component `$defs`: the parent type fact links only the parent
    // component fact; the pointer-target per-use component fact is never
    // linked.
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/S"}}}}}}}},
        "components": {"schemas": {
            "S": {
                "type": "object",
                "properties": {"p": {"$ref": "#/components/schemas/S/$defs/Inner"}},
                "$defs": {"Inner": {"type": "string"}}
            }
        }}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["S"]["$defs"]["Inner"]["type"] = json!("integer");
    let changes = openapi_diff(&parse(&old), &parse(&new));
    let parent = changes
        .iter()
        .find(|c| {
            c.native_kind == "component_schema_changed"
                && c.details["component"] == "S"
                && c.details["schema_change"]["pointer"] == "/$defs/Inner/type"
        })
        .unwrap();
    let pointer_target = changes
        .iter()
        .find(|c| {
            c.native_kind == "component_schema_changed"
                && c.details["component"] == "/components/schemas/S/$defs/Inner"
        })
        .unwrap();
    assert_eq!(pointer_target.details["schema_change"]["pointer"], "/type");
    let type_fact = changes
        .iter()
        .find(|c| c.native_kind == "surface_changed" && c.details["pointer"] == "/$defs/Inner/type")
        .unwrap();
    assert_eq!(type_fact.same_edit_as, vec![parent.id.clone()]);
    assert!(!type_fact.same_edit_as.contains(&pointer_target.id));
    assert_same_edit_as_invariant(&changes);

    // 5. Pointer-target only (`#/$defs/Event`): no type fact, no link field.
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "paths": {"/things": {"post": {
            "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/$defs/Event"}}}},
            "responses": {"200": {"description": "ok"}}
        }}},
        "$defs": {"Event": {"type": "object", "properties": {"id": {"type": "string"}}}}
    });
    let mut new = old.clone();
    new["$defs"]["Event"]["properties"]["id"]["type"] = json!("integer");
    let json_diff = openapi_json_diff(&old, &new);
    assert!(
        json_diff
            .changes
            .iter()
            .all(|c| c.native_kind != "surface_changed")
    );
    assert!(json_diff.changes.iter().all(|c| c.same_edit_as.is_empty()));
    assert!(
        !serde_json::to_string(&json_diff)
            .unwrap()
            .contains("\"same_edit_as\"")
    );
    assert_same_edit_as_invariant(&json_diff.changes);

    // 6. Deprecation, structural references, type added, type removed and
    // unused edits: no link, key omitted.
    let linked_specs = |old: Value, new: Value| {
        let json_diff = openapi_json_diff(&old, &new);
        assert!(
            json_diff.changes.iter().all(|c| c.same_edit_as.is_empty()),
            "{:#?}",
            json_diff.changes
        );
        assert!(
            !serde_json::to_string(&json_diff)
                .unwrap()
                .contains("\"same_edit_as\"")
        );
        assert_same_edit_as_invariant(&json_diff.changes);
        json_diff.changes
    };
    // Deprecation: type deprecated_changed only.
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/S"}}}}}}}},
        "components": {"schemas": {"S": {"type": "object", "properties": {"x": {"type": "string"}}}}}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["S"]["properties"]["x"]["deprecated"] = json!(true);
    let deprecation = linked_specs(old, new);
    assert!(
        deprecation
            .iter()
            .any(|c| c.kind == ChangeKind::DeprecatedChanged)
    );
    assert!(
        !deprecation
            .iter()
            .any(|c| c.native_kind == "component_schema_changed")
    );
    // Structural `references` fact.
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"get": {"responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Wrap"}}}}}}}},
        "components": {"schemas": {
            "Wrap": {"type": "object", "properties": {"inner": {"$ref": "#/components/schemas/A"}}},
            "A": {"type": "object", "properties": {"f": {"type": "string"}}},
            "B": {"type": "object", "properties": {"f": {"type": "string"}}}
        }}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["Wrap"]["properties"]["inner"] =
        json!({"$ref": "#/components/schemas/B"});
    let structural = linked_specs(old, new);
    assert!(
        structural
            .iter()
            .any(|c| c.native_kind == "surface_changed" && c.details["structural"] == "references")
    );
    // Type added.
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"get": {"responses": {"200": {"description": "ok"}}}}},
        "components": {"schemas": {}}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["Fresh"] = json!({"type": "object"});
    let added = linked_specs(old, new);
    assert!(added.iter().any(|c| c.kind == ChangeKind::TypeAdded));
    // Type removed (unused).
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"get": {"responses": {"200": {"description": "ok"}}}}},
        "components": {"schemas": {"Unused": {"type": "object", "properties": {"x": {"type": "string"}}}}}
    });
    let new = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"get": {"responses": {"200": {"description": "ok"}}}}},
        "components": {"schemas": {}}
    });
    let removed = linked_specs(old, new);
    assert!(removed.iter().any(|c| c.kind == ChangeKind::TypeRemoved));
    // Unused component edit: type Review fact with no component counterpart.
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"get": {"responses": {"200": {"description": "ok"}}}}},
        "components": {"schemas": {"Unused": {"type": "object", "properties": {"x": {"type": "string"}}}}}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["Unused"]["properties"]["x"]["type"] = json!("integer");
    let unused = linked_specs(old, new);
    assert!(
        unused
            .iter()
            .any(|c| { c.native_kind == "surface_changed" && c.severity == Severity::Review })
    );
    assert!(
        !unused
            .iter()
            .any(|c| c.native_kind == "component_schema_changed")
    );

    // 7. Serde round-trip; a JSON object without `same_edit_as` defaults to
    // empty.
    let (old, new) = swagger_widget_spec();
    let full = openapi_json_diff(&old, &new);
    let text = serde_json::to_string(&full).unwrap();
    let round_tripped: contract::json::JsonDiff = serde_json::from_str(&text).unwrap();
    assert_eq!(round_tripped.changes, full.changes);
    assert_eq!(round_tripped.summary.breaking, full.summary.breaking);
    assert_eq!(
        round_tripped.summary.non_breaking,
        full.summary.non_breaking
    );
    assert_eq!(round_tripped.summary.review, full.summary.review);
    assert_eq!(
        round_tripped.summary.operations_changed,
        full.summary.operations_changed
    );
    assert!(
        round_tripped
            .changes
            .iter()
            .any(|c| !c.same_edit_as.is_empty())
    );
    let mut surface_value = serde_json::to_value(
        full.changes
            .iter()
            .find(|c| c.native_kind == "surface_changed")
            .unwrap(),
    )
    .unwrap();
    let linked = surface_value["same_edit_as"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(linked.len(), 1);
    surface_value
        .as_object_mut()
        .unwrap()
        .remove("same_edit_as");
    let defaulted: contract::Change = serde_json::from_value(surface_value).unwrap();
    assert!(defaulted.same_edit_as.is_empty());
    assert_eq!(
        &defaulted.id,
        &full
            .changes
            .iter()
            .find(|c| c.native_kind == "surface_changed")
            .unwrap()
            .id
    );
    // `contract::openapi::diff` equals `json::openapi(...).changes` (including
    // the new field).
    assert_openapi_diff_matches_json_changes(
        "same_edit_as_round_trip",
        &parse(&old),
        &parse(&new),
        vimanam::diff::EndpointMatching::Exact,
        &[],
    );
}

#[test]
fn same_edit_as_excludes_boolean_child_keyword_and_ref_pointer_own_edits() {
    // 3.1 boolean child keyword: component facts at /unevaluatedProperties,
    // type fact at /unevaluatedProperties/not; no link, severity and summary
    // unchanged.
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {"/a": {"post": {
            "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/S"}}}},
            "responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/S"}}}}}
        }}},
        "components": {"schemas": {"S": {"type": "object", "unevaluatedProperties": true}}}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["S"]["unevaluatedProperties"] = json!(false);
    let json_diff = openapi_json_diff(&old, &new);
    let components: Vec<_> = json_diff
        .changes
        .iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    assert_eq!(components.len(), 2, "{:#?}", json_diff.changes);
    assert!(components.iter().all(|c| {
        openapi_pointer(c) == "/types/S/unevaluatedProperties"
            && c.severity == Severity::Review
            && c.same_edit_as.is_empty()
    }));
    let type_fact = json_diff
        .changes
        .iter()
        .find(|c| c.native_kind == "surface_changed")
        .unwrap();
    assert_eq!(
        openapi_pointer(type_fact),
        "/types/S/unevaluatedProperties/not"
    );
    assert_eq!(type_fact.details["pointer"], "/unevaluatedProperties/not");
    assert_eq!(type_fact.severity, Severity::Review);
    assert!(type_fact.same_edit_as.is_empty());
    assert!(
        serde_json::to_value(type_fact)
            .unwrap()
            .get("same_edit_as")
            .is_none()
    );
    assert_eq!(json_diff.summary.operations_changed, 1);
    assert_eq!(json_diff.summary.review, 3);
    assert_eq!(json_diff.summary.breaking, 0);
    assert_eq!(json_diff.summary.non_breaking, 0);
    assert_same_edit_as_invariant(&json_diff.changes);

    // `$ref` pointer own-edit (undeclared local `$ref` string): component and
    // type facts share the pointer, but the `$ref` pointer is excluded as not
    // normal; no link, severity and summary unchanged.
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "t", "version": "1"},
        "paths": {"/a": {"post": {
            "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/S"}}}},
            "responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/S"}}}}}
        }}},
        "components": {"schemas": {"S": {"type": "object", "properties": {"p": {"$ref": "#/components/schemas/Missing1"}}}}}
    });
    let mut new = old.clone();
    new["components"]["schemas"]["S"]["properties"]["p"] =
        json!({"$ref": "#/components/schemas/Missing2"});
    let json_diff = openapi_json_diff(&old, &new);
    let components: Vec<_> = json_diff
        .changes
        .iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    assert_eq!(components.len(), 2, "{:#?}", json_diff.changes);
    assert!(components.iter().all(|c| {
        openapi_pointer(c) == "/types/S/properties/p/$ref"
            && c.severity == Severity::Review
            && c.same_edit_as.is_empty()
    }));
    let type_fact = json_diff
        .changes
        .iter()
        .find(|c| {
            c.native_kind == "surface_changed"
                && c.details["pointer"] == "/properties/p/$ref"
                && c.details.get("structural").is_none()
        })
        .unwrap();
    assert_eq!(openapi_pointer(type_fact), "/types/S/properties/p/$ref");
    assert_eq!(type_fact.severity, Severity::Review);
    assert!(type_fact.same_edit_as.is_empty());
    assert!(
        serde_json::to_value(type_fact)
            .unwrap()
            .get("same_edit_as")
            .is_none()
    );
    assert_eq!(json_diff.summary.operations_changed, 1);
    assert_eq!(json_diff.summary.review, 4);
    assert_eq!(json_diff.summary.breaking, 0);
    assert_eq!(json_diff.summary.non_breaking, 0);
    assert_same_edit_as_invariant(&json_diff.changes);
}

#[test]
fn fail_closed_component_facts_are_never_linked() {
    let fixture = |name: &str| {
        format!(
            "{}/formal/refdiff/cases/r8-bad-def-oneside-resp.{name}.json",
            env!("CARGO_MANIFEST_DIR")
        )
    };
    let old = vimanam::parse_openapi(fixture("old")).unwrap();
    let new = vimanam::parse_openapi(fixture("new")).unwrap();
    let json_diff = contract::json::openapi(&old, &new, None, "a", "b").unwrap();
    let unparsed: Vec<_> = json_diff
        .changes
        .iter()
        .filter(|c| c.native_kind == "unparsed_definition_changed")
        .collect();
    assert_eq!(unparsed.len(), 2, "{:#?}", json_diff.changes);
    assert!(
        json_diff
            .changes
            .iter()
            .any(|c| { c.native_kind == "surface_changed" && c.kind == ChangeKind::TypeRemoved })
    );
    assert!(json_diff.changes.iter().all(|c| c.same_edit_as.is_empty()));
    assert!(
        !serde_json::to_string(&json_diff)
            .unwrap()
            .contains("\"same_edit_as\"")
    );
    assert_same_edit_as_invariant(&json_diff.changes);
    for fact in &json_diff.changes {
        for target in &fact.same_edit_as {
            let target = json_diff.changes.iter().find(|c| &c.id == target).unwrap();
            assert_ne!(target.native_kind, "unparsed_definition_changed");
            assert_ne!(target.native_kind, "expansion_cut");
        }
    }
    assert_eq!(json_diff.warnings.len(), 1);
    assert_eq!(json_diff.warnings[0].code, "unparsed_definition");
    assert_eq!(json_diff.summary.operations_changed, 1);
    assert_eq!(json_diff.summary.breaking, 2);
    assert_eq!(json_diff.summary.non_breaking, 0);
    assert_eq!(json_diff.summary.review, 1);
}

#[test]
fn same_edit_as_links_each_of_many_distinct_edits_one_to_one() {
    let properties: serde_json::Map<String, Value> = (0..94)
        .map(|i| (format!("p{i}"), json!({"type": "string"})))
        .collect();
    let old = json!({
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
    new["definitions"]["v1Widget"]["properties"] = json!({});
    let json_diff = openapi_json_diff(&old, &new);
    let components: Vec<_> = json_diff
        .changes
        .iter()
        .filter(|c| c.native_kind == "component_schema_changed")
        .collect();
    let surfaces: Vec<_> = json_diff
        .changes
        .iter()
        .filter(|c| c.native_kind == "surface_changed")
        .collect();
    assert_eq!(components.len(), 94, "{}", json_diff.changes.len());
    assert_eq!(surfaces.len(), 94, "{}", json_diff.changes.len());
    let mut targets = std::collections::BTreeSet::new();
    for surface in &surfaces {
        assert_eq!(surface.same_edit_as.len(), 1, "{surface:#?}");
        let target_id = &surface.same_edit_as[0];
        assert_ne!(target_id, &surface.id);
        assert!(targets.insert(target_id.clone()), "shared target ID");
        let target = components
            .iter()
            .find(|c| &c.id == target_id)
            .unwrap_or_else(|| panic!("link target {target_id} is not a component fact"));
        assert_eq!(target.subject, surface.subject);
        assert_eq!(target.kind, surface.kind);
        assert_eq!(openapi_pointer(target), openapi_pointer(surface));
        assert_eq!(
            target.details["schema_change"]["pointer"],
            surface.details["pointer"]
        );
    }
    assert_eq!(targets.len(), 94);
    assert_eq!(json_diff.summary.operations_changed, 1);
    assert_eq!(json_diff.summary.breaking, 188);
    assert_eq!(json_diff.summary.non_breaking, 0);
    assert_eq!(json_diff.summary.review, 0);
    assert!(json_diff.has_breaking());
    assert_same_edit_as_invariant(&json_diff.changes);
}

/// The generic comparison pairs the members of a union as `openapi::diff` does.
#[test]
fn openapi_union_members_are_paired_in_the_generic_comparison() {
    let surface = |schema: Value| {
        let spec = json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {},
            "components": {"schemas": {"A": schema}},
        });
        contract::openapi::adapt(&parse(&spec))
    };
    let old = surface(json!({"anyOf": [{"type": "string"}, {"type": "integer"}]}));
    let new = surface(json!({"anyOf": [
        {"type": "integer", "description": "a number"},
        {"type": "string", "maxLength": 3},
    ]}));
    let changes = contract::compare(&old, &new, &contract::openapi::OpenApiAdapter).unwrap();
    let pointers: Vec<&Value> = changes.iter().map(|c| &c.details["pointer"]).collect();
    assert_eq!(pointers, ["/anyOf/1/maxLength"]);
}
