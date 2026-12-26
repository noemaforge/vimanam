//! Golden `ve2_` entity ID and `vc2_` change ID regression suite (#205).
//!
//! These hashes are part of Vimanam's public contract for external suppression
//! lists, audit logs, and agent-memory citations. An unintended ID change must
//! fail CI here; an intentional minor/major fact-construction change must
//! update these golden vectors alongside a `CHANGELOG.md` "Change ID impact"
//! entry and migration note.

use serde_json::json;
use vimanam::contract::{
    self, Change, ChangeExtensions, ChangeKind, Citation, Entity, EntityKind, Format,
    NativeLocation, Severity,
};

#[test]
fn core_citation_and_patients_worked_example_ids_are_pinned() {
    let op_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Operation,
        "/paths/~1patients/get",
    );
    assert_eq!(
        op_id,
        "ve2_c81e37b7c42c484a1859c09e95bf8cec89a360db6743a691afab818f177c7bc6"
    );

    let entity = Entity {
        id: op_id.clone(),
        kind: EntityKind::Operation,
        name: "listPatients".into(),
        parent: None,
        services: vec![],
        native: NativeLocation::Openapi {
            method: Some("GET".into()),
            path: Some("/patients".into()),
            parameter_in: None,
            status: None,
            pointer: String::new(),
            resolved: false,
        },
        attributes: json!({"operation_id": "listPatients", "deprecated": false}),
        references: vec![],
        extensions: [("x-internal".to_string(), json!(false))]
            .into_iter()
            .collect(),
    };
    let cited = contract::cite(&entity);
    assert_eq!(
        cited,
        Citation {
            id: "ve2_c81e37b7c42c484a1859c09e95bf8cec89a360db6743a691afab818f177c7bc6".into(),
            format: Format::Openapi,
            coordinate: "/paths/~1patients/get".into(),
        }
    );
    assert_eq!(
        contract::entity_id(cited.format, entity.kind, &cited.coordinate),
        entity.id
    );

    let arg_id = contract::entity_id(
        Format::Openapi,
        EntityKind::Argument,
        "/paths/~1patients/get/arguments/query/clinic_id",
    );
    assert_eq!(
        arg_id,
        "ve2_c77b81a155635b3fa44b243fe6a2ed8046d612cfb6ab4f1ed5a5c55f6ed202ba"
    );

    let mut change = Change {
        id: String::new(),
        subject: arg_id,
        kind: ChangeKind::ArgumentAdded,
        severity: Severity::Breaking,
        impacts: vec!["source".into()],
        native: NativeLocation::Openapi {
            method: Some("GET".into()),
            path: Some("/patients".into()),
            parameter_in: Some("query".into()),
            status: None,
            pointer: String::new(),
            resolved: false,
        },
        native_kind: "parameter_added".into(),
        details: json!({"location": "query", "name": "clinic_id", "required": true}).into(),
        uses: vec![],
        same_edit_as: Vec::new(),
        extensions: None,
        accepted: false,
        accept_reason: None,
    };
    change.refresh_id();
    assert_eq!(
        change.id,
        "vc2_3f63798a29b7560de43d27b6ba74645fd80b61d83e795db8076082b6285958f0"
    );

    // Non-identity fields (severity, impacts, uses, same_edit_as, extensions) never alter vc2_ IDs.
    let mut reclassified = change.clone();
    reclassified.severity = Severity::Review;
    reclassified.impacts = vec!["wire".into(), "source".into()];
    reclassified.uses = vec![op_id];
    reclassified.same_edit_as = vec!["vc2_link_target".into()];
    reclassified.extensions = Some(ChangeExtensions {
        before: Default::default(),
        after: [("x-internal".to_string(), json!(true))]
            .into_iter()
            .collect(),
    });
    reclassified.refresh_id();
    assert_eq!(reclassified.id, change.id);
}

#[cfg(feature = "openapi")]
#[test]
fn openapi_golden_ids_with_shared_component_and_multiple_media_types() {
    let old_spec = json!({
        "openapi": "3.0.3",
        "info": {"title": "Patients API", "version": "1.0.0"},
        "paths": {
            "/patients": {
                "get": {
                    "operationId": "listPatients",
                    "parameters": [],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "content": {
                                "application/json": {"schema": {"$ref": "#/components/schemas/Patient"}},
                                "application/xml": {"schema": {"$ref": "#/components/schemas/Patient"}}
                            }
                        }
                    }
                }
            }
        },
        "components": {
            "schemas": {
                "Patient": {
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": {"type": "string"},
                        "mrn": {"type": "string"}
                    }
                }
            }
        }
    });
    let mut new_spec = old_spec.clone();
    new_spec["info"]["version"] = json!("1.1.0");
    new_spec["paths"]["/patients"]["get"]["parameters"] = json!([{"name": "clinic_id", "in": "query", "required": true, "schema": {"type": "string"}}]);
    new_spec["paths"]["/patients"]["get"]["responses"]["200"]["content"]
        .as_object_mut()
        .unwrap()
        .remove("application/xml");
    new_spec["components"]["schemas"]["Patient"]["required"] = json!(["id", "mrn"]);

    let old_doc =
        vimanam::parse_openapi_bytes(&serde_json::to_vec(&old_spec).unwrap(), "json", None)
            .unwrap();
    let new_doc =
        vimanam::parse_openapi_bytes(&serde_json::to_vec(&new_spec).unwrap(), "json", None)
            .unwrap();

    let surface = contract::openapi::adapt(&new_doc);
    assert_eq!(
        surface.citations(),
        surface
            .entities
            .iter()
            .map(|e| surface.cite(e))
            .collect::<Vec<_>>()
    );
    for entity in &surface.entities {
        let cited = surface.cite(entity);
        assert_eq!(
            contract::entity_id(cited.format, entity.kind, &cited.coordinate),
            entity.id,
            "citation round-trip failed for {entity:?}"
        );
        if matches!(
            entity.kind,
            EntityKind::Service
                | EntityKind::Operation
                | EntityKind::Argument
                | EntityKind::Result
                | EntityKind::Type
        ) {
            assert_eq!(contract::cite(entity), cited);
        }
    }

    let entity_ids: Vec<(&str, &str)> = surface
        .entities
        .iter()
        .map(|e| (e.name.as_str(), e.id.as_str()))
        .collect();
    assert_eq!(
        entity_ids,
        vec![
            (
                "API",
                "ve2_82627720cb1a73314e1e9428a6fa42079087f62821268b5010999a8afd226536"
            ),
            (
                "listPatients",
                "ve2_c81e37b7c42c484a1859c09e95bf8cec89a360db6743a691afab818f177c7bc6"
            ),
            (
                "clinic_id",
                "ve2_c77b81a155635b3fa44b243fe6a2ed8046d612cfb6ab4f1ed5a5c55f6ed202ba"
            ),
            (
                "200",
                "ve2_86d3cdb7ce3a7f0b1a2fefa696f0acbbcf2d5406c717bb1f1f1cb5f4f62667ba"
            ),
            (
                "Patient",
                "ve2_ca77e31b900362a36a579ba59cdebfd8302cbfad2ec4b2d544857c0fcd30167a"
            ),
            (
                "id",
                "ve2_ed07c0eb1b09b8b598532183e7b0978cda07ca6d020bf75174773136eed5dde3"
            ),
            (
                "mrn",
                "ve2_32a804bccaa118d173b74811e1e3c36d98d2202440cd951d46162417f247cf66"
            ),
        ]
    );

    let changes = contract::openapi::diff(&old_doc, &new_doc).unwrap();
    let change_ids: Vec<(&str, &str)> = changes
        .iter()
        .map(|c| (c.native_kind.as_str(), c.id.as_str()))
        .collect();
    assert_eq!(
        change_ids,
        vec![
            (
                "parameter_added",
                "vc2_3f63798a29b7560de43d27b6ba74645fd80b61d83e795db8076082b6285958f0"
            ),
            (
                "response_media_type_removed",
                "vc2_3192b2b7b84cbbc605763b4db3d96c75fad4deb87716bbfaa43ae1c494003a64"
            ),
            (
                "component_schema_changed",
                "vc2_8584efa7ce3d6446cf728c3a148840beb2c25e02b29ef04416e37c0343789c53"
            ),
            (
                "surface_changed",
                "vc2_38027796830095742d53183d602fff07c5fb57da45c9c87e035d51672cc656f7"
            ),
        ]
    );
    // The surface fact links to the component fact for the same Patient required edit; the
    // component fact never carries a back-link.
    let component = changes
        .iter()
        .find(|c| c.native_kind == "component_schema_changed")
        .unwrap();
    let surface = changes
        .iter()
        .find(|c| c.native_kind == "surface_changed")
        .unwrap();
    assert_eq!(
        component.id,
        "vc2_8584efa7ce3d6446cf728c3a148840beb2c25e02b29ef04416e37c0343789c53"
    );
    assert_eq!(
        surface.id,
        "vc2_38027796830095742d53183d602fff07c5fb57da45c9c87e035d51672cc656f7"
    );
    assert_eq!(surface.same_edit_as, vec![component.id.clone()]);
    assert!(component.same_edit_as.is_empty());
}

#[cfg(feature = "openapi")]
#[test]
fn citations_matches_cite_for_nested_openapi_fields_and_enum_values() {
    let spec = json!({
        "openapi": "3.0.3",
        "info": {"title": "Nested", "version": "1.0.0"},
        "paths": {
            "/orders": {
                "post": {
                    "operationId": "createOrder",
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {
                                        "meta": {
                                            "type": "object",
                                            "properties": {
                                                "priority": {
                                                    "type": "string",
                                                    "enum": ["low", "high"]
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    });
    let doc =
        vimanam::parse_openapi_bytes(&serde_json::to_vec(&spec).unwrap(), "json", None).unwrap();
    let surface = contract::openapi::adapt(&doc);
    assert!(surface.entities.iter().any(|e| e.kind == EntityKind::Field));
    assert!(surface.entities.iter().any(|e| e.kind == EntityKind::Value));

    let bulk = surface.citations();
    let per_entity: Vec<Citation> = surface.entities.iter().map(|e| surface.cite(e)).collect();
    assert_eq!(bulk, per_entity);
    for (entity, cited) in surface.entities.iter().zip(&bulk) {
        assert_eq!(
            contract::entity_id(cited.format, entity.kind, &cited.coordinate),
            entity.id,
            "citation round-trip failed for {entity:?}"
        );
    }
}

#[cfg(feature = "graphql")]
#[test]
fn graphql_golden_ids_and_citation_roundtrip() {
    use vimanam::contract::graphql::{self, Document};

    let old = Document::from_sdl(&[(
        "schema.graphql".into(),
        "type Query { patient(id: ID!): Patient }\ntype Patient { id: ID! name: String! }\n".into(),
    )])
    .unwrap();
    let new = Document::from_sdl(&[(
        "schema.graphql".into(),
        "type Query { patient(id: ID!): Patient }\ntype Patient { id: ID! name: String }\n".into(),
    )])
    .unwrap();

    let surface = graphql::adapt(&new);
    assert_eq!(
        surface.citations(),
        surface
            .entities
            .iter()
            .map(|e| surface.cite(e))
            .collect::<Vec<_>>()
    );
    for entity in &surface.entities {
        let cited = contract::cite(entity);
        assert_eq!(cited, surface.cite(entity));
        assert_eq!(
            contract::entity_id(cited.format, entity.kind, &cited.coordinate),
            entity.id
        );
    }

    let entity_ids: Vec<(&str, &str)> = surface
        .entities
        .iter()
        .map(|e| (e.name.as_str(), e.id.as_str()))
        .collect();
    assert_eq!(
        entity_ids,
        vec![
            (
                "Query",
                "ve2_533a9e48eae25de9e045121562b7c83a140e6e58a5f0bec887e0a74dc09a729e"
            ),
            (
                "Patient",
                "ve2_e1b90bdc81bb70d0b46fc21f8ff644b44d4cead1333460d85c4be7d7d511646f"
            ),
            (
                "Patient.id",
                "ve2_12214132058901065b9bf61aeb992ef0d52223dc59fd4d570f9b9f7c1a3f019e"
            ),
            (
                "Patient.name",
                "ve2_efe3f79bb027316a0ab320aa0b1e3af33ed4aaabb45464e31f7c8e0c4c06a997"
            ),
            (
                "Query",
                "ve2_c62a0a2bea4053a072932021fe4629eca8af7d74006a2c7587a6fc4abaa6d175"
            ),
            (
                "Query.patient",
                "ve2_2f3452f762273efe0ed6e2d2b1c2d9e105bd7742df7175fb74f3e65de4c4475e"
            ),
            (
                "Query.patient(id:)",
                "ve2_c692d0efd5a9758ba8f95fcdd65b72d757f1f469cb9ac1fdfdeaad5b5181f0a2"
            ),
        ]
    );

    let changes = graphql::diff(&old, &new).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].id,
        "vc2_e7f73a12d676cc4b5dbae603d1b60f3be58f800e1ab37337d8962205b67077d4"
    );
    assert_eq!(
        changes[0].subject,
        "ve2_efe3f79bb027316a0ab320aa0b1e3af33ed4aaabb45464e31f7c8e0c4c06a997"
    );
}

#[cfg(feature = "graphql")]
#[test]
fn graphql_directive_golden_ids_and_citation_roundtrip() {
    use vimanam::contract::graphql::{self, Document};

    let old = Document::from_sdl(&[(
        "schema.graphql".into(),
        "directive @defer(label: String) on FRAGMENT_SPREAD | INLINE_FRAGMENT\ndirective @tag(name: String!) repeatable on FIELD_DEFINITION | OBJECT\ntype Query { a: String }\n".into(),
    )])
    .unwrap();
    let new = Document::from_sdl(&[(
        "schema.graphql".into(),
        "directive @tag(name: String!, extra: Int!) on FIELD_DEFINITION\ntype Query { a: String }\n"
            .into(),
    )])
    .unwrap();

    let surface = graphql::adapt(&new);
    assert_eq!(
        surface.citations(),
        surface
            .entities
            .iter()
            .map(|e| surface.cite(e))
            .collect::<Vec<_>>()
    );
    for entity in &surface.entities {
        let cited = contract::cite(entity);
        assert_eq!(cited, surface.cite(entity));
        assert_eq!(
            contract::entity_id(cited.format, entity.kind, &cited.coordinate),
            entity.id
        );
    }

    let tag = surface.entities.iter().find(|e| e.name == "@tag").unwrap();
    assert_eq!(
        tag.id,
        "ve2_e949a015ec1a093bf8be53ae115079aec7694e298f9d49aae90f544407242203"
    );
    let tag_extra = surface
        .entities
        .iter()
        .find(|e| e.name == "@tag(extra:)")
        .unwrap();
    assert_eq!(
        tag_extra.id,
        "ve2_54a98f2148ccfbdd4e08a3cf3d2b908b5386b9da66c655b1316fefb9fea5386d"
    );

    let changes = graphql::diff(&old, &new).unwrap();
    let by_native: std::collections::BTreeMap<&str, &str> = changes
        .iter()
        .map(|c| (c.native_kind.as_str(), c.id.as_str()))
        .collect();
    assert_eq!(by_native.len(), 4, "{changes:?}");
    assert_eq!(
        by_native["DIRECTIVE_REMOVED"],
        "vc2_42498b298fc3fed6420eb39100bf921b82896426666a9a7614287cf946fb9116"
    );
    assert_eq!(
        by_native["DIRECTIVE_LOCATION_REMOVED"],
        "vc2_7d5f08d642ee2da6e908d8eaffbd536213f9a0208d741080bc5e5dfc27124405"
    );
    assert_eq!(
        by_native["DIRECTIVE_REPEATABLE_REMOVED"],
        "vc2_c55f025ac9d681e42171905eedc8b2dc4b789c5a4a3fafd12adbd78a369d7d52"
    );
    assert_eq!(
        by_native["ARG_ADDED_REQUIRED"],
        "vc2_94a5739d86f9b351726683676bd33597c70e8ec66d02b944161e2038e88557a3"
    );
}

#[cfg(feature = "protobuf")]
#[test]
fn protobuf_golden_ids_and_citation_roundtrip() {
    use std::path::Path;
    use vimanam::contract::protobuf::{self, Document};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/protobuf");
    let old = Document::read(&root.join("health-v1.0.0.pb"), &[]).unwrap();
    let new = Document::read(&root.join("health-v1.20.0.pb"), &[]).unwrap();

    let surface = protobuf::adapt(&new);
    assert_eq!(
        surface.citations(),
        surface
            .entities
            .iter()
            .map(|e| surface.cite(e))
            .collect::<Vec<_>>()
    );
    for entity in &surface.entities {
        let cited = surface.cite(entity);
        assert_eq!(
            contract::entity_id(cited.format, entity.kind, &cited.coordinate),
            entity.id,
            "citation round-trip failed for {entity:?}"
        );
    }

    let health_entities: Vec<(&str, &str)> = surface
        .entities
        .iter()
        .filter(|e| e.name.starts_with("grpc.health"))
        .map(|e| (e.name.as_str(), e.id.as_str()))
        .collect();
    assert_eq!(
        health_entities,
        vec![
            (
                "grpc.health.v1",
                "ve2_259c5e936ac360aab9f4c9d31dadbd660ce060dcad285ce9976a75a6fb04ff67"
            ),
            (
                "grpc.health.v1.Health",
                "ve2_821f8f469b441e8024a8bb0a8dd059bbf149b8ebfa59abcbcbe54edb1f8e12b2"
            ),
            (
                "grpc.health.v1.Health.Check",
                "ve2_c9a5e8f9d889e287e9b56c4a80150b9ef53d138ede36d2908c76ddf740626da4"
            ),
            (
                "grpc.health.v1.Health.Watch",
                "ve2_9426a1e3ea17a353946692f93b5bc7afaa9f5350e6bf1734d1c41f01d2baf111"
            ),
            (
                "grpc.health.v1.HealthCheckRequest",
                "ve2_fa2355df0ccd56f506540ea2a8282d247469b5e6d7a40d42db9ac9ce7ae0c8bc"
            ),
            (
                "grpc.health.v1.HealthCheckRequest.service",
                "ve2_d09f0c1d0cf6cb6b79b47fd1b33c173f4cbd297db3f4e9058de03eca7b099ec5"
            ),
            (
                "grpc.health.v1.HealthCheckResponse",
                "ve2_22c05f8adce0f43f7a6953b2570402d643494fc9021df9613c454622f95dc41f"
            ),
            (
                "grpc.health.v1.HealthCheckResponse.NOT_SERVING",
                "ve2_2053c78bdce80cf5cab619bbd57af9624e8efa3d71ec4e516cca4ad6a496cf8b"
            ),
            (
                "grpc.health.v1.HealthCheckResponse.SERVICE_UNKNOWN",
                "ve2_e365268afb2e4bde64756fc75867a6608a325be19a5e1286a5a9ba28ef5a7342"
            ),
            (
                "grpc.health.v1.HealthCheckResponse.SERVING",
                "ve2_ec32e5af6a49cd8cefe1d2884c0bda22a8714f72dfd959712aa1b794a3917fc9"
            ),
            (
                "grpc.health.v1.HealthCheckResponse.ServingStatus",
                "ve2_e9228bcefbf6505024b33e96fcbcbab31d56fe19d86bcd00c43b0b8d2726618f"
            ),
            (
                "grpc.health.v1.HealthCheckResponse.UNKNOWN",
                "ve2_e0f8401abfd1e4c9d3e3557a7a37e6d050e000b46a3cc313ba8f4db3bbe5b12c"
            ),
            (
                "grpc.health.v1.HealthCheckResponse.status",
                "ve2_25b2bba56958df45e224db492a5d5a86f62122877df43d2aea693d878f5c3ea1"
            ),
        ]
    );

    let changes = protobuf::diff(&old, &new).unwrap();
    let change_ids: Vec<(&str, &str)> = changes
        .iter()
        .map(|c| (c.native_kind.as_str(), c.id.as_str()))
        .collect();
    assert_eq!(
        change_ids,
        vec![
            (
                "PROTOBUF_SURFACE_CHANGED",
                "vc2_7ba33def104897a2683d5929dd474ad8e6d1e500664afbdcfd034ba2017cda3a"
            ),
            (
                "FILE_OPTIONS_CHANGED",
                "vc2_50b836cf32d030c6416df7294736508a5c5aabd10fa694d0d6a402f64f622961"
            ),
            (
                "FILE_OPTIONS_CHANGED",
                "vc2_b5ace06541ed2a571ca83995a826f8293a970d62a5788cde35fa1bf07567259c"
            ),
            (
                "FILE_OPTIONS_CHANGED",
                "vc2_d1252adeda0f63abb74af85661d1020b6d2bd664d25a0e5d12a160b1c4219ff1"
            ),
            (
                "FILE_OPTIONS_CHANGED",
                "vc2_d5dfa0c829348e0a2bd74705f99f853fef4647b76923a58df63659b6daa1f7bf"
            ),
            (
                "PROTOBUF_SURFACE_CHANGED",
                "vc2_6324fc84415294a87eb5fe561f133078946663f69f40b09ea9fa898dfc62adb1"
            ),
        ]
    );
}

/// #167: new golden pins for a webhook entity and the `const`, `prefixItems`
/// element and `$defs` pointer-target facts (existing pins unchanged).
#[cfg(feature = "openapi")]
#[test]
fn openapi31_golden_ids_for_webhook_const_prefix_items_and_defs() {
    let old = json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {"/things": {"post": {"operationId": "createThing",
            "requestBody": {"content": {"application/json": {
                "schema": {"$ref": "#/components/schemas/Thing"}
            }}},
            "responses": {"200": {"description": "ok", "content": {"application/json": {
                "schema": {"$ref": "#/components/schemas/Thing"}
            }}}}}}},
        "webhooks": {"thingCreated": {"post": {
            "requestBody": {"content": {"application/json": {
                "schema": {"$ref": "#/$defs/Event"}
            }}},
            "responses": {"200": {"description": "Acknowledged"}}
        }}},
        "components": {"schemas": {"Thing": {
            "type": "object",
            "properties": {
                "kind": {"const": "widget"},
                "point": {"type": "array", "prefixItems": [{"type": "string"}]},
                "samples": {"type": "string", "examples": ["a"]}
            }
        }}},
        "$defs": {"Event": {"type": "object", "properties": {"id": {"type": "string"}}}}
    });
    let parse = |value: &serde_json::Value| {
        vimanam::parse_openapi_bytes(&serde_json::to_vec(value).unwrap(), "json", None).unwrap()
    };
    let old_api = parse(&old);
    let surface = contract::openapi::adapt(&old_api);
    let webhook = surface
        .entities
        .iter()
        .find(|entity| {
            entity.kind == EntityKind::Operation
                && matches!(&entity.native, NativeLocation::Openapi { path: Some(path), .. }
                    if path == "webhooks/thingCreated")
        })
        .expect("webhook entity");
    assert_eq!(
        webhook.id,
        "ve2_c4a593da952f98b2c099c7cede33d616e4626f11c228410bca29d48204f142e5"
    );

    let mut new = old.clone();
    new["components"]["schemas"]["Thing"]["properties"]["kind"]["const"] = json!("gadget");
    let changes = contract::openapi::diff(&old_api, &parse(&new)).unwrap();
    let const_fact = changes
        .iter()
        .find(|change| {
            change.details.get("component") == Some(&json!("Thing"))
                && change.details["schema_change"]["pointer"] == json!("/properties/kind/const")
                && change.details["direction"] == json!("request")
        })
        .expect("const fact");
    assert_eq!(
        const_fact.id,
        "vc2_55ce412e49ef4a8f2c0e6e12a6f8c31d44409e58ddbe75fdf78f3092e9121f46"
    );

    let mut new = old.clone();
    new["components"]["schemas"]["Thing"]["properties"]["point"]["prefixItems"][0]["type"] =
        json!("integer");
    let changes = contract::openapi::diff(&old_api, &parse(&new)).unwrap();
    let prefix_fact = changes
        .iter()
        .find(|change| {
            change.details["schema_change"]["pointer"]
                == json!("/properties/point/prefixItems/0/type")
                && change.details["direction"] == json!("request")
        })
        .expect("prefixItems element fact");
    assert_eq!(
        prefix_fact.id,
        "vc2_63808a529c72aa6d006e5913e6be33e3c1361d0dd02ab0886dbcafda2ed11f4c"
    );

    let mut new = old.clone();
    new["$defs"]["Event"]["properties"]["id"]["type"] = json!("integer");
    let changes = contract::openapi::diff(&old_api, &parse(&new)).unwrap();
    let defs_fact = changes
        .iter()
        .find(|change| change.details.get("component") == Some(&json!("/$defs/Event")))
        .expect("$defs fact");
    assert_eq!(
        defs_fact.id,
        "vc2_5debc4b9293905a3f17a9614e19eb7357437abb3979b69f9bed1b0b8d960e3b1"
    );
}
