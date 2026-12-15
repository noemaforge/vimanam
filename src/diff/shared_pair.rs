
use crate::models::ApiDocumentation;
use serde_json::{Value, json};

/// Two specs with `endpoints` operations whose request body and `200`
/// response both carry, under each of `media` media types, the same
/// schema: on the old side a reference into a cycle of two components,
/// on the new side an inline object referencing a cycle of three, so
/// every use's walk expands one-sided references. Every use compares the
/// same pair.
pub(crate) fn specs(endpoints: usize, media: usize) -> (ApiDocumentation, ApiDocumentation) {
    let family = |prefix: &str, size: usize| -> Value {
        (0..size)
            .map(|i| {
                let next = format!("#/components/schemas/{prefix}{}", (i + 1) % size);
                (
                    format!("{prefix}{i}"),
                    json!({"type": "object", "properties": {
                        "p": {"type": "object", "properties": {"q": {"$ref": next}}}
                    }}),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let spec = |schemas: Value, body: Value| -> ApiDocumentation {
        let content: serde_json::Map<String, Value> =
            ["application/json", "application/xml", "text/plain"][..media]
                .iter()
                .map(|media_type| (media_type.to_string(), json!({"schema": body})))
                .collect();
        let paths: serde_json::Map<String, Value> = (0..endpoints)
            .map(|k| {
                (
                    format!("/x{k}"),
                    json!({"post": {
                        "requestBody": {"content": content},
                        "responses": {"200": {"description": "ok", "content": content}}
                    }}),
                )
            })
            .collect();
        let doc = json!({
            "openapi": "3.0.0",
            "info": {"title": "t", "version": "1"},
            "paths": paths,
            "components": {"schemas": schemas}
        });
        crate::parse_openapi_bytes(doc.to_string().as_bytes(), "json", None)
            .expect("test spec parses")
    };
    (
        spec(family("A", 2), json!({"$ref": "#/components/schemas/A0"})),
        spec(
            family("B", 3),
            json!({"type": "object", "properties": {"p": {"$ref": "#/components/schemas/B0"}}}),
        ),
    )
}
