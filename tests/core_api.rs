//! Verifies that external library consumers can construct `ApiDocumentation`
//! directly (including under `--no-default-features`, where format parsers are
//! disabled) and drive Markdown rendering and diffing without parsers.

use indexmap::{IndexMap, IndexSet};
use serde_json::json;
use std::collections::HashMap;
use vimanam::diff::{ChangeKind, ExtensionFilter, diff, exclude_extensions};
use vimanam::markdown::generate_markdown;
use vimanam::{ApiDocumentation, DocConfig, Endpoint, Response, Service};

fn ok_response() -> IndexMap<String, Response> {
    let mut responses = IndexMap::new();
    responses.insert(
        "200".to_string(),
        Response {
            reference: None,
            description: Some("Success".to_string()),
            summary: None,
            schema: None,
            content: None,
            extensions: HashMap::new(),
        },
    );
    responses
}

fn endpoint(
    method: &str,
    path: &str,
    services: Vec<&str>,
    untagged: bool,
    extensions: IndexMap<String, serde_json::Value>,
) -> Endpoint {
    Endpoint {
        path: path.to_string(),
        method: method.to_string(),
        surface: vimanam::OperationSurface::Path,
        servers: Vec::new(),
        services: services.into_iter().map(str::to_string).collect(),
        summary: Some(format!("{method} {path}")),
        description: None,
        operation_id: None,
        parameters: Vec::new(),
        responses: ok_response(),
        deprecated: false,
        security: None,
        untagged,
        extensions,
    }
}

#[test]
fn external_caller_can_construct_api_documentation_render_and_diff() {
    let old_doc = ApiDocumentation {
        title: "Core API".to_string(),
        version: "1.0.0".to_string(),
        description: Some("Constructed directly without feature-gated parsers".to_string()),
        summary: None,
        license: None,
        json_schema_dialect: None,
        services: vec![Service {
            name: "Users".to_string(),
            description: Some("User management".to_string()),
        }],
        endpoints: vec![endpoint(
            "GET",
            "/users",
            vec!["Users"],
            false,
            IndexMap::new(),
        )],
        servers: vec!["https://api.example.com".to_string()],
        security_schemes: IndexMap::new(),
        security_definitions: IndexMap::new(),
        security: None,
        schemas: IndexMap::new(),
        unparsed_schemas: IndexMap::new(),
        pointer_targets: IndexMap::new(),
        examples: IndexMap::new(),
        declared_services: IndexSet::from(["Users".to_string()]),
        source: Default::default(),
    };

    let mut new_doc = old_doc.clone();
    new_doc.version = "1.1.0".to_string();
    new_doc.endpoints.push(endpoint(
        "POST",
        "/users",
        vec!["Users"],
        false,
        IndexMap::new(),
    ));

    let mut rendered = Vec::new();
    generate_markdown(&mut rendered, &old_doc, &DocConfig::unfiltered()).unwrap();
    let markdown = String::from_utf8(rendered).unwrap();
    assert!(markdown.contains("# Core API"), "{markdown}");
    assert!(markdown.contains("## Users"), "{markdown}");
    assert!(markdown.contains("GET /users"), "{markdown}");

    let spec_diff = diff(&old_doc, &new_doc);
    assert_eq!(spec_diff.changes.len(), 1);
    assert_eq!(spec_diff.changes[0].endpoint.method, "POST");
    assert_eq!(spec_diff.changes[0].endpoint.path, "/users");
    assert_eq!(spec_diff.changes[0].kind, ChangeKind::EndpointAdded);
}

#[test]
fn exclude_extensions_preserves_descriptions_for_manual_docs_with_empty_declared_services() {
    let mut internal_ext = IndexMap::new();
    internal_ext.insert("x-internal".to_string(), json!(true));

    let doc = ApiDocumentation {
        title: "Manual API".to_string(),
        version: "1.0.0".to_string(),
        description: None,
        summary: None,
        license: None,
        json_schema_dialect: None,
        services: vec![
            Service {
                name: "Billing".to_string(),
                description: Some("Billing operations".to_string()),
            },
            Service {
                name: "Users".to_string(),
                description: Some("User operations".to_string()),
            },
        ],
        endpoints: vec![
            endpoint(
                "GET",
                "/admin/billing",
                vec!["Billing"],
                false,
                internal_ext,
            ),
            endpoint("GET", "/users", vec!["Users"], false, IndexMap::new()),
            endpoint("GET", "/billing", vec!["Billing"], false, IndexMap::new()),
            endpoint("GET", "/health", vec!["Billing"], true, IndexMap::new()),
        ],
        servers: Vec::new(),
        security_schemes: IndexMap::new(),
        security_definitions: IndexMap::new(),
        security: None,
        schemas: IndexMap::new(),
        unparsed_schemas: IndexMap::new(),
        pointer_targets: IndexMap::new(),
        examples: IndexMap::new(),
        declared_services: IndexSet::new(),
        source: Default::default(),
    };

    let filter = [ExtensionFilter::parse("x-internal=true").unwrap()];
    let filtered = exclude_extensions(&doc, &filter);
    let services: Vec<(&str, Option<&str>)> = filtered
        .services
        .iter()
        .map(|s| (s.name.as_str(), s.description.as_deref()))
        .collect();
    assert_eq!(
        services,
        vec![
            ("Users", Some("User operations")),
            ("Billing", Some("Billing operations")),
        ]
    );
    let health = filtered
        .endpoints
        .iter()
        .find(|e| e.path == "/health")
        .unwrap();
    assert_eq!(health.services, vec!["Users"]);
}

#[test]
fn json_surface_is_ungated_and_roundtrips() {
    use vimanam::contract::json::JsonSurface;
    use vimanam::contract::{Contract, Format};

    let contract = Contract {
        format: Format::Openapi,
        title: "Core".into(),
        version: "1.0.0".into(),
        entities: Vec::new(),
    };
    let surface = JsonSurface::new(contract.clone(), "abc123", Vec::new());
    let bytes = serde_json::to_vec(&surface).unwrap();
    let parsed: JsonSurface = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed.schema_version, 2);
    assert_eq!(parsed.generator.name, "vimanam");
    assert_eq!(parsed.file_sha256, "abc123");
    assert_eq!(parsed.contract, contract);
    assert!(parsed.warnings.is_empty());
}
