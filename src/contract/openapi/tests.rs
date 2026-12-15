#[test]
fn compatibility_projection_preserves_presence_and_literals() {
    use super::*;
    let absent = json!({"present":false});
    let null = json!({"present":true,"value":null});
    assert_ne!(compatible_presence(&absent), compatible_presence(&null));
    let schema = json!({"present":true,"value":{"type":"object","properties":{"deprecated":{"type":"string","deprecated":true}},"default":{"description":"data"}}});
    let projected = compatible_presence(&schema);
    assert_eq!(
        projected["value"]["properties"]["deprecated"],
        json!({"type":"string"})
    );
    assert_eq!(projected["value"]["default"]["description"], "data");
    assert!(!diff::is_schema_position("/enum/0"));
    assert!(!diff::is_schema_position("/default"));
    assert!(diff::is_schema_position("/properties/deprecated"));
}

use super::{PAGINATION_LEVELS, pagination_with};
use crate::models::ApiDocumentation;
use crate::resolve::DocResolver;
use serde_json::{Value, json};

/// Pagination evidence for every endpoint, resolving 2xx responses either
/// fully or down to `levels` JSON levels.
fn evidence(api: &ApiDocumentation, levels: usize) -> Vec<Option<Value>> {
    let resolver = DocResolver::new(&api.schemas);
    api.endpoints
        .iter()
        .map(|e| pagination_with(e, &|schema| resolver.resolve_shallow(schema, levels)))
        .collect()
}

/// Continuation, end-flag and list fields reached only through `$ref`s at
/// JSON levels 2 to 6 of a 2xx response, under every pagination rule.
fn deep_ref_spec() -> ApiDocumentation {
    let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
    let responses = [
        r("Body"),
        json!({"allOf": [r("Body")]}),
        json!({"$ref": "#/components/schemas/Body", "description": "sibling"}),
        json!({"type": "object", "properties": {"items": r("List"), "meta": r("Meta")}}),
    ];
    let paths: serde_json::Map<String, Value> = responses
            .iter()
            .enumerate()
            .flat_map(|(i, response)| {
                ["page_token", "starting_after", "cursor"].map(|control| {
                    (
                        format!("/r{i}/{control}"),
                        json!({"get": {
                            "operationId": format!("r{i}_{control}"),
                            "parameters": [
                                {"name": "limit", "in": "query", "schema": {"type": "integer"}},
                                {"name": control, "in": "query", "schema": {"type": "string"}}
                            ],
                            "responses": {"200": {"description": "ok", "content": {"application/json": {"schema": response}}}}
                        }}),
                    )
                })
            })
            .collect();
    let spec = json!({
        "openapi": "3.0.3",
        "info": {"title": "Deep", "version": "1"},
        "paths": paths,
        "components": {"schemas": {
            "Tok": {"type": "string"},
            "Flag": {"type": "boolean"},
            "When": {"type": "string", "format": "date-time"},
            "Item": {"type": "object", "properties": {"id": r("Tok"), "self": r("Item")}},
            "List": {"type": "array", "items": r("Item")},
            "Meta": {"type": "object", "properties": {
                "next_cursor": r("Tok"), "has_more": r("Flag"), "deep": r("Deep")
            }},
            "Deep": {"type": "object", "properties": {"cursor": r("Tok"), "next": r("Meta")}},
            "Body": {"type": "object", "properties": {
                "data": r("List"), "page": r("Meta"), "next_page_token": r("Tok"),
                "starting_after": r("When"), "is_last": r("Flag")
            }}
        }}
    });
    crate::parse_openapi_bytes(&serde_json::to_vec(&spec).unwrap(), "json", None).unwrap()
}

#[test]
fn pagination_reads_only_the_shallow_levels() {
    let mut specs = vec![("deep_ref_spec".to_string(), deep_ref_spec())];
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for entry in std::fs::read_dir(fixtures).unwrap() {
        let path = entry.unwrap().path();
        if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("json" | "yaml")
        ) && let Ok(api) = crate::parse_openapi(&path)
        {
            specs.push((path.display().to_string(), api));
        }
    }
    assert!(specs.len() > 20, "fixtures were not found");
    for (name, api) in &specs {
        let resolver = DocResolver::for_doc(api);
        let targeted: Vec<Option<Value>> = api
            .endpoints
            .iter()
            .map(|e| pagination_with(e, &|schema| resolver.resolve_for_pagination(schema)))
            .collect();
        let shallow = evidence(api, PAGINATION_LEVELS);
        assert_eq!(
            shallow,
            evidence(api, usize::MAX),
            "{name}: pagination reads deeper than PAGINATION_LEVELS"
        );
        assert_eq!(
            targeted, shallow,
            "{name}: resolve_for_pagination disagrees with resolve_shallow"
        );
    }
    // Cyclic sibling `$ref` and unparsed definitions match `resolve_shallow`.
    let mut cyclic = deep_ref_spec();
    cyclic.schemas.insert(
        "SelfLoop".into(),
        serde_json::from_value(json!({
            "$ref": "#/components/schemas/SelfLoop",
            "type": "object",
            "properties": {
                "items": {"$ref": "#/components/schemas/List"},
                "next_cursor": {"$ref": "#/components/schemas/Tok"}
            }
        }))
        .unwrap(),
    );
    let loop_resolver = DocResolver::for_doc(&cyclic);
    let loop_schema = serde_json::from_value(json!({
        "$ref": "#/components/schemas/SelfLoop"
    }))
    .unwrap();
    let shallow_loop = loop_resolver.resolve_shallow(&loop_schema, PAGINATION_LEVELS);
    let targeted_loop = loop_resolver.resolve_for_pagination(&loop_schema);
    assert_eq!(
        targeted_loop["properties"]["items"]["type"],
        shallow_loop["properties"]["items"]["type"]
    );
    assert_eq!(
        targeted_loop["properties"]["next_cursor"]["type"],
        shallow_loop["properties"]["next_cursor"]["type"]
    );
    // The generated spec is sensitive to the cut: one level fewer loses
    // evidence, so the equality above is not vacuous.
    let deep = deep_ref_spec();
    let full = evidence(&deep, usize::MAX);
    assert!(full.iter().filter(|e| e.is_some()).count() >= 6, "{full:?}");
    assert_ne!(evidence(&deep, PAGINATION_LEVELS - 1), full);
}

/// The v2 deprecation pass, like the legacy diff, walks each schema pair
/// once however many uses compare it (#196): without
/// `deprecation_values`' memo it walks once per use.
#[test]
fn deprecation_pass_walks_each_pair_once() {
    let (old, new) = crate::diff::shared_pair::specs(4, 3);
    let resolver = crate::resolve::PairResolver::for_docs(&old, &new);
    let legacy = crate::diff::diff_with_resolver(
        &old,
        &new,
        crate::diff::EndpointMatching::Exact,
        &resolver,
    );
    let before = resolver.walks.get();
    let changes = super::diff_from(&old, &new, &legacy, &resolver).expect("diff");
    assert_eq!(resolver.walks.get() - before, 1, "24 uses of one pair");
    assert!(!changes.is_empty());
}

/// A deprecation fact is deduplicated against the facts at its place
/// only (#196): scanning every change reported so far per fact was
/// quadratic. 100 properties deprecated in two query parameters, a body
/// and a response, the last two under 3 media types: 700 facts, the
/// second parameter's 100 suppressed as duplicates of the first's, each
/// new fact compared with at most the 2 others at its place, where a
/// scan makes about 250,000 comparisons.
#[test]
fn deprecation_facts_are_deduplicated_by_place() {
    let properties = |deprecated: bool| -> Value {
        (0..100)
            .map(|i| {
                let mut field = json!({"type": "string"});
                if deprecated {
                    field["deprecated"] = json!(true);
                }
                (format!("p{i}"), field)
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let spec = |schemas: Value, body: Value| -> ApiDocumentation {
        let content: serde_json::Map<String, Value> =
            ["application/json", "application/xml", "text/plain"]
                .iter()
                .map(|media_type| (media_type.to_string(), json!({"schema": body})))
                .collect();
        let doc = json!({
            "openapi": "3.0.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/x": {"post": {
                "parameters": [
                    {"name": "a", "in": "query", "schema": body},
                    {"name": "b", "in": "query", "schema": body}
                ],
                "requestBody": {"content": content},
                "responses": {"200": {"description": "ok", "content": content}}
            }}},
            "components": {"schemas": schemas}
        });
        crate::parse_openapi_bytes(doc.to_string().as_bytes(), "json", None)
            .expect("test spec parses")
    };
    let old = spec(
        json!({"Obj": {"type": "object", "properties": properties(false)}}),
        json!({"$ref": "#/components/schemas/Obj"}),
    );
    let new = spec(
        json!({}),
        json!({"type": "object", "properties": properties(true)}),
    );
    super::DEPRECATION_COMPARISONS.with(|count| count.set(0));
    let changes = super::diff(&old, &new).expect("diff");
    let facts = changes
        .iter()
        .filter(|change| change.native_kind == "schema_deprecation")
        .count();
    // Query parameter `b`'s 100 facts share `a`'s places and are
    // suppressed; the rest are the body's and response's 600.
    assert_eq!(facts, 700);
    let query_subjects: std::collections::BTreeSet<&str> = changes
        .iter()
        .filter(|change| {
            change.native_kind == "schema_deprecation"
                && matches!(
                    &change.native,
                    super::NativeLocation::Openapi { parameter_in: Some(location), .. }
                        if location == "query"
                )
        })
        .map(|change| change.subject.as_str())
        .collect();
    assert_eq!(query_subjects.len(), 1, "only `a` reports");
    let compared = super::DEPRECATION_COMPARISONS.with(std::cell::Cell::get);
    assert!(
        compared > 0 && compared <= 2 * facts,
        "{compared} comparisons"
    );
}
