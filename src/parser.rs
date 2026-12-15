use anyhow::{Context, Result};
use indexmap::{IndexMap, IndexSet};
use log::{debug, warn};
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::models::{
    ApiDocumentation, Endpoint, Example, OpenApiSpec, OperationSurface, Parameter, PathItem,
    Response, Schema, Service, UnparsedSchema,
};
use crate::utils::{
    extract_security_schemes, extract_servers, resolve_parameter_ref, resolve_path_item_ref,
    resolve_request_body_ref, resolve_response_ref,
};

/// Parses an OpenAPI 2.0/3.0 file (JSON or YAML) into the spec-version-agnostic
/// [`ApiDocumentation`] intermediate representation. On deserialization
/// failure, re-parses as generic JSON/YAML to produce a targeted error message.
pub fn parse_openapi<P: AsRef<Path>>(path: P) -> Result<ApiDocumentation> {
    let path_ref = path.as_ref();
    let bytes = std::fs::read(path_ref)
        .with_context(|| format!("Failed to open OpenAPI file: {}", path_ref.display()))?;
    let extension = path_ref
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    parse_openapi_bytes(&bytes, extension, Some(path_ref))
}

/// Parses an OpenAPI spec from already-read bytes. Callers that also hash the
/// raw file (`diff --format json` derives `file_sha256` from it) parse exactly
/// the bytes they hashed, so the two can never refer to different contents.
/// `extension` selects the parser (case-insensitively; anything that is not
/// "yaml"/"yml" starts with the JSON parser). `path` is only used in warning
/// messages and may be `None` for in-memory sources.
pub fn parse_openapi_bytes(
    bytes: &[u8],
    extension: &str,
    path: Option<&Path>,
) -> Result<ApiDocumentation> {
    parse_openapi_bytes_observed(bytes, extension, path, |_| {})
}

pub(crate) fn parse_openapi_bytes_observed(
    bytes: &[u8],
    extension: &str,
    path: Option<&Path>,
    observe_source: impl FnOnce(&OpenApiSpec),
) -> Result<ApiDocumentation> {
    let content = String::from_utf8(bytes.to_vec()).context("OpenAPI file is not valid UTF-8")?;

    // Format is chosen by extension, case-insensitively.
    let file_extension = extension.to_ascii_lowercase();

    // Parse using the format the extension suggests, falling back to the other
    // parser if that fails (YAML is a superset of JSON, so either can parse a
    // misnamed or extension-less file). When the fallback also fails, surface the
    // *primary* parser's error — it's the targeted, format-appropriate one; the
    // fallback's error just restates the same structural problem in the wrong format.
    let (spec, parsed_as_json): (OpenApiSpec, bool) =
        if file_extension == "yaml" || file_extension == "yml" {
            match parse_yaml_spec(&content) {
                Ok(spec) => (spec, false),
                Err(yaml_err) => (parse_json_spec(&content).map_err(|_| yaml_err)?, true),
            }
        } else {
            match parse_json_spec(&content) {
                Ok(spec) => (spec, true),
                Err(json_err) => (parse_yaml_spec(&content).map_err(|_| json_err)?, false),
            }
        };

    // Validate the parsed spec
    validate_openapi(&spec, path)?;
    observe_source(&spec);

    // Serialize the spec to JSON once so `$ref` resolution can navigate
    // it without re-serializing the (potentially multi-MB) spec per ref.
    let spec_json = serde_json::to_value(&spec)
        .context("Failed to serialize OpenAPI spec for reference resolution")?;

    // Extract services (ref-aware: tags inside `$ref` path items count too)
    let (services, declared_services) = extract_services(&spec, &spec_json);
    debug!("Extracted {} services", services.len());

    // Extract servers information
    let servers = extract_servers(&spec);
    debug!("Extracted {} server URLs", servers.len());

    // Extract security schemes
    let security_schemes = extract_security_schemes(&spec);
    debug!("Extracted {} security schemes", security_schemes.len());

    let endpoints = extract_endpoints(&spec, &spec_json, &services);
    debug!("Extracted {} endpoints", endpoints.len());
    let (schemas, unparsed_schemas) = extract_schemas(&spec);
    debug!("Extracted {} reusable schemas", schemas.len());
    let examples = extract_examples(&spec);
    debug!("Extracted {} reusable examples", examples.len());
    let pointer_targets = if parsed_as_json && json_refs_are_all_declared_components(&content) {
        IndexMap::new()
    } else {
        collect_pointer_targets(&spec_json)
    };
    debug!("Extracted {} local pointer targets", pointer_targets.len());

    Ok(ApiDocumentation {
        title: spec.info.title,
        version: spec.info.version,
        description: spec.info.description,
        summary: spec.info.summary,
        license: spec.info.license,
        json_schema_dialect: spec
            .extensions
            .get("jsonSchemaDialect")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        services,
        endpoints,
        servers,
        security_schemes,
        schemas,
        unparsed_schemas,
        pointer_targets,
        examples,
        declared_services,
    })
}

/// Parse content as OpenAPI spec using the given deserializer, with enhanced error messages.
/// The `deserializer` function takes the content string and returns either the parsed spec
/// or an error. The `generic_deserializer` parses to `serde_json::Value` for structural
/// validation. The `format_name` is used in error messages.
fn parse_spec<F, G>(
    content: &str,
    deserializer: F,
    generic_deserializer: G,
    format_name: &str,
) -> Result<OpenApiSpec>
where
    F: FnOnce(&str) -> Result<OpenApiSpec, anyhow::Error>,
    G: FnOnce(&str) -> Result<serde_json::Value, anyhow::Error>,
{
    deserializer(content).map_err(|err| {
        // Try to parse as generic value to provide better error messages
        match generic_deserializer(content) {
            Ok(json) => {
                // Check for common structural issues
                if !json.is_object() {
                    return anyhow::anyhow!("Root element is not a {} object", format_name);
                }

                let obj = json.as_object().unwrap();

                if !obj.contains_key("swagger") && !obj.contains_key("openapi") {
                    return anyhow::anyhow!(
                        "Missing 'swagger' or 'openapi' field - not a valid OpenAPI specification"
                    );
                }

                if !obj.contains_key("info") {
                    return anyhow::anyhow!(
                        "Missing 'info' field - not a valid OpenAPI specification"
                    );
                }

                // If we got here, there's a structural issue with the spec
                anyhow::anyhow!("Invalid OpenAPI specification structure: {}", err)
            }
            Err(_) => {
                // Not even valid format
                anyhow::anyhow!("File is not valid {}: {}", format_name, err)
            }
        }
    })
}

/// Parse YAML content as OpenAPI spec with enhanced error messages.
#[cfg(feature = "yaml")]
fn parse_yaml_spec(content: &str) -> Result<OpenApiSpec> {
    parse_spec(
        content,
        |s| {
            serde_saphyr::from_str_with_options(s, crate::utils::yaml_options())
                .map_err(anyhow::Error::new)
        },
        |s| {
            serde_saphyr::from_str_with_options(s, crate::utils::yaml_options())
                .map_err(anyhow::Error::new)
        },
        "YAML",
    )
}

#[cfg(not(feature = "yaml"))]
fn parse_yaml_spec(_content: &str) -> Result<OpenApiSpec> {
    anyhow::bail!("YAML support requires the `yaml` Cargo feature")
}

/// Parse JSON content as OpenAPI spec with enhanced error messages.
fn parse_json_spec(content: &str) -> Result<OpenApiSpec> {
    parse_spec(
        content,
        |s| serde_json::from_str(s).map_err(anyhow::Error::new),
        |s| serde_json::from_str(s).map_err(anyhow::Error::new),
        "JSON",
    )
}

/// Logs warnings for missing-but-tolerated spec fields (version, title, paths).
fn validate_openapi(spec: &OpenApiSpec, path: Option<&Path>) -> Result<()> {
    // Log the OpenAPI version
    if let Some(version) = &spec.spec_version {
        debug!("OpenAPI specification version: {}", version);
    } else if let Some(path) = path {
        warn!(
            "OpenAPI specification version not found in {}, continuing anyway",
            path.display()
        );
    } else {
        warn!("OpenAPI specification version not found, continuing anyway");
    }

    // Check for required fields
    if spec.info.title.is_empty() {
        warn!("OpenAPI specification is missing a title");
    }

    if spec.info.version.is_empty() {
        warn!("OpenAPI specification is missing a version");
    }

    if spec.paths.is_empty() && spec.webhooks.is_empty() {
        warn!("OpenAPI specification has no paths or webhooks defined");
    }

    Ok(())
}

/// Derives "services" from spec-level tags, falling back to per-operation
/// tags, then to a single default `"API"` service. Also returns the set of
/// service names explicitly declared at top-level `spec.tags`.
fn extract_services(
    spec: &OpenApiSpec,
    spec_json: &serde_json::Value,
) -> (Vec<Service>, IndexSet<String>) {
    let mut services = Vec::new();
    let mut declared_services: IndexSet<String> = IndexSet::new();
    // Names already added, so declared tags and operation tags don't duplicate;
    // first-appearance order keeps output deterministic.
    let mut seen: IndexSet<String> = IndexSet::new();

    // Declared tags first, preserving their descriptions and order.
    if let Some(tags) = &spec.tags {
        for tag in tags {
            declared_services.insert(tag.name.clone());
            if seen.insert(tag.name.clone()) {
                services.push(Service {
                    name: tag.name.clone(),
                    description: tag.description.clone(),
                });
            }
        }
    }

    // Union with every tag actually used by an operation — including operations
    // inside `$ref` path items, and a webhook's (#167) — so an operation
    // tagged with an undeclared tag gets its own service instead of being
    // silently reassigned to the first one.
    let path_items = spec.paths.routes().chain(spec.webhooks.iter());
    for (_, path_item) in path_items {
        let resolved_path_item;
        let path_item = if path_item.reference.is_some() {
            match resolve_path_item_ref(spec_json, path_item) {
                Some(item) => {
                    resolved_path_item = item;
                    &resolved_path_item
                }
                None => continue,
            }
        } else {
            path_item
        };

        for op in path_item.operations().into_iter().filter_map(|(_, op)| op) {
            if let Some(tags) = &op.tags {
                for tag in tags {
                    if seen.insert(tag.clone()) {
                        services.push(Service {
                            name: tag.clone(),
                            description: None,
                        });
                    }
                }
            }
        }
    }

    // Fall back to a single default service if the spec declares no tags at all.
    if services.is_empty() {
        services.push(Service {
            name: "API".to_string(),
            description: None,
        });
    }

    (services, declared_services)
}

/// The service an endpoint is attributed to when its operation declares no tags
/// at all: the first declared service, or `"API"` if there are none.
fn default_service(services: &[Service]) -> String {
    services
        .first()
        .map(|s| s.name.clone())
        .unwrap_or_else(|| "API".to_string())
}

/// De-duplicates parameters on `(name, in)`, keeping the last occurrence so an
/// operation-level parameter overrides a path-level one of the same name and
/// location (OpenAPI's override rule). First-seen position is preserved.
fn dedup_parameters(parameters: Vec<Parameter>) -> Vec<Parameter> {
    let mut by_key: IndexMap<(String, String), Parameter> = IndexMap::new();
    for parameter in parameters {
        let key = (parameter.name.clone(), parameter.parameter_in.clone());
        by_key.insert(key, parameter);
    }
    by_key.into_values().collect()
}

/// Flattens every operation under `paths` and `webhooks` into an [`Endpoint`],
/// merging path-level and operation-level parameters, resolving `$ref`s, and
/// representing an OpenAPI 3.0 `requestBody` as a synthetic `body` parameter.
/// A webhook's identity is `webhooks/NAME` (#167).
fn extract_endpoints(
    spec: &OpenApiSpec,
    spec_json: &serde_json::Value,
    services: &[Service],
) -> Vec<Endpoint> {
    let mut endpoints = Vec::new();

    // A map of service names to ensure all endpoints are associated with valid services
    let service_map: HashSet<String> = services.iter().map(|s| s.name.clone()).collect();

    for (path, path_item) in spec.paths.routes() {
        extract_item_endpoints(
            path,
            OperationSurface::Path,
            path_item,
            spec_json,
            services,
            &service_map,
            &mut endpoints,
        );
    }
    // The Webhooks Object: every key is a webhook (OAS 3.1.1 §4.8.1), in spec
    // order after the paths.
    for (name, path_item) in spec.webhooks.iter() {
        extract_item_endpoints(
            &format!("webhooks/{name}"),
            OperationSurface::Webhook,
            path_item,
            spec_json,
            services,
            &service_map,
            &mut endpoints,
        );
    }

    endpoints
}

/// Flattens the operations of one Path Item Object (a path's or a webhook's)
/// into `endpoints`.
#[allow(clippy::too_many_arguments)]
fn extract_item_endpoints(
    path: &str,
    surface: OperationSurface,
    path_item: &PathItem,
    spec_json: &serde_json::Value,
    services: &[Service],
    service_map: &HashSet<String>,
    endpoints: &mut Vec<Endpoint>,
) {
    // A path item may itself be a `$ref`; resolve it (warn + skip when it
    // can't be resolved) so its operations aren't silently dropped.
    let resolved_path_item;
    let path_item = if path_item.reference.is_some() {
        match resolve_path_item_ref(spec_json, path_item) {
            Some(item) => {
                resolved_path_item = item;
                &resolved_path_item
            }
            None => {
                match surface {
                    OperationSurface::Path => {
                        warn!("Unresolved $ref for path '{}'; skipping", path)
                    }
                    OperationSurface::Webhook => {
                        warn!("Unresolved $ref for webhook '{}'; skipping", path)
                    }
                }
                return;
            }
        }
    } else {
        path_item
    };

    // Get parameters defined at the path level and resolve any references
    let path_parameters = path_item
        .parameters
        .as_ref()
        .map(|params| {
            params
                .iter()
                .filter_map(|p| resolve_parameter_ref(spec_json, p))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    for (method, operation_opt) in path_item.operations() {
        if let Some(operation) = operation_opt {
            // Service tags filtered to known services, falling back to the
            // default service when an operation has none (or only unknown ones).
            // `untagged` records that the fallback fired, since the default
            // service name is indistinguishable from an explicit tag.
            let known_tags = operation
                .tags
                .as_ref()
                .map(|tags| {
                    tags.iter()
                        .filter(|tag| service_map.contains(*tag))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .filter(|filtered| !filtered.is_empty());
            let untagged = known_tags.is_none();
            let service_tags = known_tags.unwrap_or_else(|| vec![default_service(services)]);

            // Combine path-level and operation-level parameters with reference resolution
            let mut parameters = path_parameters.clone();

            if let Some(op_params) = &operation.parameters {
                for param in op_params {
                    if let Some(resolved_param) = resolve_parameter_ref(spec_json, param) {
                        parameters.push(resolved_param);
                    }
                }
            }

            // De-duplicate on (name, in): an operation-level parameter
            // overrides a path-level one with the same name and location.
            let mut parameters = dedup_parameters(parameters);

            // Handle request body as a parameter (for OpenAPI 3.0).
            // Bodies are optional unless the spec says required: true.
            if let Some(req_body) = &operation.request_body {
                // A `requestBody` may be a `$ref`; resolve it before reading
                // its content, otherwise the synthetic body is dropped.
                let req_body = resolve_request_body_ref(spec_json, req_body)
                    .unwrap_or_else(|| req_body.as_ref().clone());

                // Iterate over all media types instead of just the first one
                for (content_type, media_type) in &req_body.content {
                    let param_name = if req_body.content.len() > 1 {
                        format!("requestBody ({})", content_type)
                    } else {
                        "requestBody".to_string()
                    };
                    parameters.push(Parameter {
                        reference: None,
                        name: param_name,
                        description: req_body.description.clone(),
                        summary: req_body.summary.clone(),
                        parameter_in: "body".to_string(),
                        required: Some(req_body.required.unwrap_or(false)),
                        schema: media_type.schema.clone(),
                        // Ferry the request body's examples through so the
                        // generator can render them at `--detail full`.
                        example: media_type.example.clone(),
                        examples: media_type.examples.clone(),
                        extensions: HashMap::new(),
                        media_type: Some(content_type.clone()),
                    });
                }
            }

            // Resolve references in responses
            let resolved_responses: IndexMap<String, Response> = operation
                .responses
                .iter()
                .map(|(status_code, response)| {
                    let resolved = resolve_response_ref(spec_json, response)
                        .unwrap_or_else(|| response.clone());
                    (status_code.clone(), resolved)
                })
                .collect();

            let mut sorted_ext: Vec<(&String, &serde_json::Value)> =
                operation.extensions.iter().collect();
            sorted_ext.sort_by_key(|(key, _)| *key);
            let extensions: IndexMap<String, serde_json::Value> = sorted_ext
                .into_iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();

            let servers: Vec<String> = path_item
                .servers
                .as_ref()
                .map(|servers| servers.iter().map(|s| s.url.clone()).collect())
                .unwrap_or_default();
            endpoints.push(Endpoint {
                path: path.to_owned(),
                method: method.to_uppercase(),
                surface,
                servers,
                services: service_tags,
                summary: operation.summary.clone(),
                description: operation.description.clone(),
                operation_id: operation.operation_id.clone(),
                parameters,
                responses: resolved_responses,
                deprecated: operation.deprecated.unwrap_or(false),
                untagged,
                extensions,
            });
        }
    }
}

/// Collects reusable schemas from OpenAPI 3 `components.schemas` and OpenAPI 2 `definitions`
/// into a deterministic registry.
/// The document's reusable schemas: `components.schemas`, then every
/// `definitions` entry whose name is not taken. A `definitions` entry that
/// does not deserialise as a [`Schema`] is returned separately, as written
/// (#188): rendering leaves it out, but `diff` still compares it.
fn extract_schemas(
    spec: &OpenApiSpec,
) -> (IndexMap<String, Schema>, IndexMap<String, UnparsedSchema>) {
    let mut schemas = IndexMap::new();
    let mut unparsed = IndexMap::new();

    if let Some(components) = &spec.components
        && let Some(component_schemas) = &components.schemas
    {
        for (name, schema) in component_schemas {
            schemas.insert(name.clone(), schema.clone());
        }
    }

    if let Some(definitions) = spec
        .extensions
        .get("definitions")
        .and_then(|v| v.as_object())
    {
        for (name, raw_schema) in definitions {
            if schemas.contains_key(name) {
                continue;
            }

            match serde_json::from_value::<Schema>(raw_schema.clone()) {
                Ok(schema) => {
                    schemas.insert(name.clone(), schema);
                }
                Err(err) => {
                    warn!(
                        "Skipping definition '{}': failed to parse schema: {}",
                        name, err
                    );
                    unparsed.insert(
                        name.clone(),
                        UnparsedSchema {
                            value: raw_schema.clone(),
                            error: err.to_string(),
                        },
                    );
                }
            }
        }
    }

    (schemas, unparsed)
}

/// Every local `#/…` reference target the document uses that is not a
/// declared component, decoded, as a schema (#167). Keyed by the decoded
/// pointer text including its leading `/` (`/$defs/X`), in first-reference
/// order. A pointer whose target does not resolve, or does not deserialise as
/// a [`Schema`], is not retained: its reference stays literal and is compared
/// as written. Memory is bounded by the number of distinct local references,
/// not by the document size.
fn collect_pointer_targets(spec_json: &serde_json::Value) -> IndexMap<String, Schema> {
    let mut targets = IndexMap::new();
    collect_pointer_targets_in(spec_json, spec_json, &mut targets);
    targets
}

/// The `$ref` string of `map`, if any. Small maps (nearly all schema objects)
/// are scanned directly; hashing the key on every object dominates the walk.
fn ref_string(map: &serde_json::Map<String, serde_json::Value>) -> Option<&str> {
    if map.len() <= 8 {
        for (key, value) in map {
            if key == "$ref" {
                return match value {
                    serde_json::Value::String(reference) => Some(reference),
                    _ => None,
                };
            }
        }
        None
    } else {
        match map.get("$ref") {
            Some(serde_json::Value::String(reference)) => Some(reference),
            _ => None,
        }
    }
}

/// Whether `reference` names a declared component, whose target is already in
/// `components.schemas`/`definitions` and needs no pointer-target entry.
fn is_declared_component_reference(reference: &str) -> bool {
    let Some(rest) = reference.strip_prefix("#/") else {
        return false;
    };
    if let Some(name) = rest.strip_prefix("components/schemas/") {
        !name.contains('/')
    } else if let Some(name) = rest.strip_prefix("definitions/") {
        !name.contains('/')
    } else {
        false
    }
}

/// Whether every `$ref` key in a JSON document names a declared component, so
/// no local pointer target exists. Only returns `true` when the raw text
/// proves it; escaped keys or values and anything unusual fall back to the
/// tree walk.
fn json_refs_are_all_declared_components(content: &str) -> bool {
    let bytes = content.as_bytes();
    for pos in memchr::memchr2_iter(b'$', b'\\', bytes) {
        if bytes[pos] == b'\\' {
            if bytes.get(pos + 1) == Some(&b'u') {
                return false;
            }
            continue;
        }
        if !bytes[pos..].starts_with(b"$ref\"") || pos == 0 || bytes[pos - 1] != b'"' {
            continue;
        }
        let mut i = pos + 5;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        if bytes.get(i) != Some(&b':') {
            continue;
        }
        i += 1;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        if bytes.get(i) != Some(&b'"') {
            continue;
        }
        i += 1;
        let start = i;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => return false,
                b'"' => break,
                _ => i += 1,
            }
        }
        if i >= bytes.len() {
            return false;
        }
        if !is_declared_component_reference(&content[start..i]) {
            return false;
        }
    }
    true
}

/// Walks `value` in document order, considering each `$ref` in place so the
/// common declared-component reference allocates nothing.
fn collect_pointer_targets_in(
    spec_json: &serde_json::Value,
    value: &serde_json::Value,
    targets: &mut IndexMap<String, Schema>,
) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(reference) = ref_string(map)
                && !is_declared_component_reference(reference)
                && let Some(segments) = crate::resolve::pointer_segments(reference)
            {
                let key = crate::resolve::pointer_text(&segments);
                if !targets.contains_key(&key)
                    && let Some(target) = crate::utils::resolve_ref(spec_json, reference)
                    && let Ok(schema) = serde_json::from_value::<Schema>(target)
                {
                    targets.insert(key, schema);
                }
            }
            for child in map.values() {
                collect_pointer_targets_in(spec_json, child, targets);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_pointer_targets_in(spec_json, item, targets);
            }
        }
        _ => {}
    }
}

/// Collects reusable examples from OpenAPI 3 `components.examples` into a/// deterministic registry, so media-type `examples` entries that are `$ref`s
/// (`#/components/examples/...`) can be resolved during rendering.
fn extract_examples(spec: &OpenApiSpec) -> IndexMap<String, Example> {
    let mut examples = IndexMap::new();

    if let Some(components) = &spec.components
        && let Some(component_examples) = &components.examples
    {
        for (name, example) in component_examples {
            examples.insert(name.clone(), example.clone());
        }
    }

    examples
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;

    #[test]
    fn test_parse_non_existent_file() {
        let res = parse_openapi("non_existent_file.json");
        assert_matches!(res, Err(_));
    }

    #[test]
    fn test_parse_invalid_format() {
        let temp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(temp.path(), "not json or yaml").unwrap();
        let res = parse_openapi(temp.path());
        assert_matches!(res, Err(_));
    }

    #[test]
    fn raw_ref_scanner_falls_back_on_unusual_refs() {
        // Declared component references only: the pointer-target walk can be
        // skipped.
        assert!(json_refs_are_all_declared_components(
            r##"{"components":{"schemas":{"A":{}}},"x":{"$ref":"#/components/schemas/A"}}"##
        ));
        assert!(json_refs_are_all_declared_components(
            r##"{"definitions":{"A":{}},"x":{"$ref":"#/definitions/A"}}"##
        ));
        assert!(json_refs_are_all_declared_components(
            r##"{"x":{"$ref":"#/components/schemas/a~1b"}}"##
        ));
        // A local pointer target needs the tree walk.
        assert!(!json_refs_are_all_declared_components(
            r##"{"$defs":{"A":{}},"x":{"$ref":"#/$defs/A"}}"##
        ));
        // Nested path under a component name is a pointer target, not a name.
        assert!(!json_refs_are_all_declared_components(
            r##"{"x":{"$ref":"#/components/schemas/A/properties/b"}}"##
        ));
        // Escapes in a reference value, and any `\u` escape, force the walk.
        assert!(!json_refs_are_all_declared_components(
            r##"{"x":{"$ref":"#\/$defs\/A"}}"##
        ));
        assert!(!json_refs_are_all_declared_components(
            r##"{"x":{"$ref":"#/\u0024defs/A"}}"##
        ));
        // An escaped key is not recognised by the raw scanner.
        assert!(!json_refs_are_all_declared_components(
            r##"{"x":{"\u0024ref":"#/components/schemas/A"}}"##
        ));
        // `$ref` text inside a string value does not hide a real pointer ref.
        assert!(!json_refs_are_all_declared_components(
            r##"{"description":"\"$ref\":\"#/components/schemas/A\"","$ref":"#/$defs/B"}"##
        ));
        // A non-string `$ref` is ignored, like the tree walk ignores it.
        assert!(json_refs_are_all_declared_components(
            r##"{"x":{"$ref":5},"y":{"$ref":"#/components/schemas/A"}}"##
        ));
        // Whitespace around the colon is allowed by JSON.
        assert!(json_refs_are_all_declared_components(
            "{ \"$ref\" :\n \"#/components/schemas/A\" }"
        ));
    }

    #[test]
    fn test_yaml_feature_behavior() {
        let yaml = b"openapi: 3.0.3\ninfo:\n  title: Demo\n  version: '1.0'\npaths: {}\n";
        #[cfg(feature = "yaml")]
        {
            let doc = parse_openapi_bytes(yaml, "yaml", None).unwrap();
            assert_eq!(doc.title, "Demo");
        }
        #[cfg(not(feature = "yaml"))]
        {
            let err = parse_openapi_bytes(yaml, "yaml", None).unwrap_err();
            assert!(
                err.to_string().contains("yaml"),
                "expected clear yaml feature message, got: {err}"
            );
        }
    }
}
