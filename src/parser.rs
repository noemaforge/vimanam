use anyhow::{Context, Result};
use indexmap::{IndexMap, IndexSet};
use log::{debug, warn};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use crate::models::{
    ApiDocumentation, Endpoint, Example, OpenApiSpec, OperationSurface, Parameter, PathItem,
    RequestBody, Response, Schema, SecurityRequirement, Service, SourceSyntax, SourceText,
    UnparsedSchema,
};
use crate::security_schemes::{add_schemes_elsewhere, extract_security_schemes};
use crate::utils::{
    extract_servers, resolve_parameter_ref, resolve_path_item_ref, resolve_request_body_ref,
    resolve_response_ref,
};

/// Parses an OpenAPI 2.0/3.0 file (JSON or YAML) into the spec-version-agnostic
/// [`ApiDocumentation`] intermediate representation. On deserialization
/// failure, re-parses as generic JSON/YAML to produce a targeted error message.
pub fn parse_openapi<P: AsRef<Path>>(path: P) -> Result<ApiDocumentation> {
    parse_openapi_file(path.as_ref(), true)
}

/// [`parse_openapi`], keeping the source text only when `keep_source` is set
/// (see [`parse_openapi_bytes_observed`]).
pub(crate) fn parse_openapi_file(path: &Path, keep_source: bool) -> Result<ApiDocumentation> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("Failed to open OpenAPI file: {}", path.display()))?;
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    parse_openapi_bytes_observed(&bytes, extension, Some(path), keep_source, |_| {})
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
    parse_openapi_bytes_observed(bytes, extension, path, true, |_| {})
}

/// [`parse_openapi_bytes`], calling `observe_source` with the typed spec
/// before it is flattened. The document keeps a copy of its text only when
/// `keep_source` is set: it is as large as the input, and only an extension
/// filter reads it.
pub(crate) fn parse_openapi_bytes_observed(
    bytes: &[u8],
    extension: &str,
    path: Option<&Path>,
    keep_source: bool,
    observe_source: impl FnOnce(&OpenApiSpec),
) -> Result<ApiDocumentation> {
    let content = std::str::from_utf8(bytes).context("OpenAPI file is not valid UTF-8")?;

    // Format is chosen by extension, case-insensitively.
    let file_extension = extension.to_ascii_lowercase();

    // Parse using the format the extension suggests, falling back to the other
    // parser if that fails (YAML is a superset of JSON, so either can parse a
    // misnamed or extension-less file). When the fallback also fails, surface the
    // *primary* parser's error — it's the targeted, format-appropriate one; the
    // fallback's error just restates the same structural problem in the wrong format.
    let (mut spec, parsed_as_json): (OpenApiSpec, bool) =
        if file_extension == "yaml" || file_extension == "yml" {
            match parse_yaml_spec(content) {
                Ok(spec) => (spec, false),
                Err(yaml_err) => (parse_json_spec(content).map_err(|_| yaml_err)?, true),
            }
        } else {
            match parse_json_spec(content) {
                Ok(spec) => (spec, true),
                Err(json_err) => (parse_yaml_spec(content).map_err(|_| json_err)?, false),
            }
        };

    let syntax = if parsed_as_json {
        SourceSyntax::Json
    } else {
        SourceSyntax::Yaml
    };

    // Validate the parsed spec
    validate_openapi(&spec, path)?;
    observe_source(&spec);

    // `$ref` resolution outside schemas (parameters, responses, request bodies
    // and path items) and the local pointer-target walk navigate the spec as
    // JSON. Serialize it once, and only when one of them will read it: for a
    // document whose references all name declared schemas, serializing (and
    // dropping) the multi-MB tree was a large share of the whole parse.
    let scan_pointer_targets = !(parsed_as_json && json_refs_are_all_declared_components(content));
    let spec_json = if scan_pointer_targets || has_component_references(&spec) {
        Some(
            serde_json::to_value(&spec)
                .context("Failed to serialize OpenAPI spec for reference resolution")?,
        )
    } else {
        None
    };
    let spec_json = spec_json.as_ref();

    // Extract services (ref-aware: tags inside `$ref` path items count too)
    let (services, declared_services) = extract_services(&spec, spec_json);
    debug!("Extracted {} services", services.len());

    // Extract servers information
    let servers = extract_servers(&spec);
    debug!("Extracted {} server URLs", servers.len());

    // Extract security schemes
    let (mut security_definitions, security_schemes) =
        extract_security_schemes(&spec, (content, syntax));
    debug!("Extracted {} security schemes", security_schemes.len());

    // Extraction consumes the parsed spec from here on: its path items,
    // schemas and examples move into the IR instead of being cloned and then
    // dropped. Everything that still resolves a reference reads `spec_json`.
    let endpoints = extract_endpoints(&mut spec, spec_json, &services);
    debug!("Extracted {} endpoints", endpoints.len());
    let requirements = endpoints.iter().map(|endpoint| &endpoint.security);
    let security: Option<Arc<[SecurityRequirement]>> = spec.security.take().map(Into::into);
    let requirements = requirements.chain([&security]).flatten();
    let requirements = requirements.flat_map(|alternatives| alternatives.iter());
    add_schemes_elsewhere(&mut security_definitions, &spec, requirements);
    let (schemas, unparsed_schemas) = extract_schemas(&mut spec);
    debug!("Extracted {} reusable schemas", schemas.len());
    let examples = extract_examples(&mut spec);
    debug!("Extracted {} reusable examples", examples.len());
    let pointer_targets = match spec_json {
        Some(spec_json) if scan_pointer_targets => collect_pointer_targets(spec_json),
        _ => IndexMap::new(),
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
        security_definitions,
        security,
        schemas,
        unparsed_schemas,
        pointer_targets,
        examples,
        declared_services,
        source: SourceText::new(
            content,
            syntax,
            keep_source,
            spec.spec_version.as_deref().unwrap_or_default(),
        ),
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
    spec_json: Option<&serde_json::Value>,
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
            match spec_json.and_then(|json| resolve_path_item_ref(json, path_item)) {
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

/// Whether an operation, path item, parameter, request body or response is a
/// `$ref`, which extraction resolves by navigating the spec as JSON. Path
/// items that are not references hold every operation inline, so this sees
/// each reference extraction can meet.
fn has_component_references(spec: &OpenApiSpec) -> bool {
    fn any_parameter(parameters: &Option<Vec<Parameter>>) -> bool {
        parameters
            .iter()
            .flatten()
            .any(|parameter| parameter.reference.is_some())
    }
    spec.paths
        .routes()
        .chain(spec.webhooks.iter())
        .any(|(_, path_item)| {
            path_item.reference.is_some()
                || any_parameter(&path_item.parameters)
                || path_item
                    .operations()
                    .into_iter()
                    .filter_map(|(_, operation)| operation)
                    .any(|operation| {
                        any_parameter(&operation.parameters)
                            || operation
                                .request_body
                                .as_ref()
                                .is_some_and(|body| body.reference.is_some())
                            || operation
                                .responses
                                .values()
                                .any(|response| response.reference.is_some())
                    })
        })
}

/// An inline parameter as it is, or the target of its `$ref` (`None` when the
/// reference does not resolve).
fn resolve_parameter(
    spec_json: Option<&serde_json::Value>,
    parameter: Parameter,
) -> Option<Parameter> {
    if parameter.reference.is_none() {
        return Some(parameter);
    }
    resolve_parameter_ref(spec_json?, &parameter)
}

/// An inline request body as it is, or the target of its `$ref`; an
/// unresolvable reference keeps the body as written.
fn resolve_request_body(
    spec_json: Option<&serde_json::Value>,
    request_body: RequestBody,
) -> RequestBody {
    if request_body.reference.is_none() {
        return request_body;
    }
    spec_json
        .and_then(|json| resolve_request_body_ref(json, &request_body))
        .unwrap_or(request_body)
}

/// An inline response as it is, or the target of its `$ref`; an unresolvable
/// reference keeps the response as written.
fn resolve_response(spec_json: Option<&serde_json::Value>, response: Response) -> Response {
    if response.reference.is_none() {
        return response;
    }
    spec_json
        .and_then(|json| resolve_response_ref(json, &response))
        .unwrap_or(response)
}

/// Flattens every operation under `paths` and `webhooks` into an [`Endpoint`],
/// merging path-level and operation-level parameters, resolving `$ref`s, and
/// representing an OpenAPI 3.0 `requestBody` as a synthetic `body` parameter.
/// A webhook's identity is `webhooks/NAME` (#167). Takes the path items out of
/// `spec`, so their contents move into the endpoints.
fn extract_endpoints(
    spec: &mut OpenApiSpec,
    spec_json: Option<&serde_json::Value>,
    services: &[Service],
) -> Vec<Endpoint> {
    let mut endpoints = Vec::new();
    let mut requirements = HashSet::new();

    // A map of service names to ensure all endpoints are associated with valid services
    let service_map: HashSet<String> = services.iter().map(|s| s.name.clone()).collect();

    for (path, path_item) in std::mem::take(&mut spec.paths).into_routes() {
        extract_item_endpoints(
            &path,
            OperationSurface::Path,
            path_item,
            spec_json,
            services,
            &service_map,
            &mut requirements,
            &mut endpoints,
        );
    }
    // The Webhooks Object: every key is a webhook (OAS 3.1.1 §4.8.1), in spec
    // order after the paths.
    for (name, path_item) in std::mem::take(&mut spec.webhooks).into_entries() {
        extract_item_endpoints(
            &format!("webhooks/{name}"),
            OperationSurface::Webhook,
            path_item,
            spec_json,
            services,
            &service_map,
            &mut requirements,
            &mut endpoints,
        );
    }

    endpoints
}

/// Flattens the operations of one Path Item Object (a path's or a webhook's)
/// into `endpoints`. Operations with the same `security` share one list of
/// `requirements`: thousands of paths can be a `$ref` to one path item.
#[allow(clippy::too_many_arguments)]
fn extract_item_endpoints(
    path: &str,
    surface: OperationSurface,
    mut path_item: PathItem,
    spec_json: Option<&serde_json::Value>,
    services: &[Service],
    service_map: &HashSet<String>,
    requirements: &mut HashSet<Arc<[SecurityRequirement]>>,
    endpoints: &mut Vec<Endpoint>,
) {
    // A path item may itself be a `$ref`; resolve it (warn + skip when it
    // can't be resolved) so its operations aren't silently dropped.
    if path_item.reference.is_some() {
        let kind = match surface {
            OperationSurface::Path => "path",
            OperationSurface::Webhook => "webhook",
        };
        match spec_json.and_then(|json| resolve_path_item_ref(json, &path_item)) {
            Some(item) => {
                if item.reference.is_some() {
                    warn!("Unresolved $ref for {kind} '{path}'; using what is declared beside it");
                }
                path_item = item;
            }
            None => {
                warn!("Unresolved $ref for {kind} '{path}'; skipping");
                return;
            }
        }
    }

    // Get parameters defined at the path level and resolve any references
    let path_parameters = path_item
        .parameters
        .take()
        .map(|params| {
            params
                .into_iter()
                .filter_map(|p| resolve_parameter(spec_json, p))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let servers: Vec<String> = path_item
        .servers
        .as_ref()
        .map(|servers| servers.iter().map(|s| s.url.clone()).collect())
        .unwrap_or_default();

    for (method, operation_opt) in path_item.take_operations() {
        if let Some(operation) = operation_opt {
            let operation = *operation;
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

            if let Some(op_params) = operation.parameters {
                for param in op_params {
                    if let Some(resolved_param) = resolve_parameter(spec_json, param) {
                        parameters.push(resolved_param);
                    }
                }
            }

            // De-duplicate on (name, in): an operation-level parameter
            // overrides a path-level one with the same name and location.
            let mut parameters = dedup_parameters(parameters);

            // Handle request body as a parameter (for OpenAPI 3.0).
            // Bodies are optional unless the spec says required: true.
            if let Some(req_body) = operation.request_body {
                // A `requestBody` may be a `$ref`; resolve it before reading
                // its content, otherwise the synthetic body is dropped.
                let req_body = resolve_request_body(spec_json, *req_body);
                let multiple = req_body.content.len() > 1;

                // Iterate over all media types instead of just the first one
                for (content_type, media_type) in req_body.content {
                    let param_name = if multiple {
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
                        schema: media_type.schema,
                        // Ferry the request body's examples through so the
                        // generator can render them at `--detail full`.
                        example: media_type.example,
                        examples: media_type.examples,
                        extensions: HashMap::new(),
                        media_type: Some(content_type),
                    });
                }
            }

            // Resolve references in responses
            let resolved_responses: IndexMap<String, Response> = operation
                .responses
                .into_iter()
                .map(|(status_code, response)| (status_code, resolve_response(spec_json, response)))
                .collect();

            let mut sorted_ext: Vec<(String, serde_json::Value)> =
                operation.extensions.into_iter().collect();
            sorted_ext.sort_by(|(left, _), (right, _)| left.cmp(right));
            let extensions: IndexMap<String, serde_json::Value> = sorted_ext.into_iter().collect();

            let security = operation.security.map(|own| {
                let known = requirements.get(own.as_slice()).cloned();
                known.unwrap_or_else(|| {
                    let own: Arc<[SecurityRequirement]> = own.into();
                    requirements.insert(own.clone());
                    own
                })
            });

            endpoints.push(Endpoint {
                path: path.to_owned(),
                method: method.to_uppercase(),
                surface,
                servers: servers.clone(),
                services: service_tags,
                summary: operation.summary,
                description: operation.description,
                operation_id: operation.operation_id,
                parameters,
                responses: resolved_responses,
                deprecated: operation.deprecated.unwrap_or(false),
                security,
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
    spec: &mut OpenApiSpec,
) -> (IndexMap<String, Schema>, IndexMap<String, UnparsedSchema>) {
    let mut schemas = spec
        .components
        .as_mut()
        .and_then(|components| components.schemas.take())
        .unwrap_or_default();
    let mut unparsed = IndexMap::new();

    if let Some(serde_json::Value::Object(definitions)) = spec.extensions.remove("definitions") {
        for (name, raw_schema) in definitions {
            if schemas.contains_key(&name) {
                continue;
            }

            // Deserialize from the borrowed value: the raw entry is only kept
            // (moved, not cloned) when it does not parse.
            match Schema::deserialize(&raw_schema) {
                Ok(schema) => {
                    schemas.insert(name, schema);
                }
                Err(err) => {
                    warn!(
                        "Skipping definition '{}': failed to parse schema: {}",
                        name, err
                    );
                    unparsed.insert(
                        name,
                        UnparsedSchema {
                            value: raw_schema,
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
    // A `\u` escape matters only where it spells the `$ref` key itself (a
    // `$ref` value holding any backslash is rejected below). Go-generated
    // documents escape `<`, `>` and `&` throughout, so bailing on every `\u`
    // would send most of them down the tree walk.
    if memchr::memmem::find_iter(bytes, b"\\u").any(|at| is_escaped_ref_key(bytes, at)) {
        return false;
    }
    for found in memchr::memmem::find_iter(bytes, b"\"$ref\"") {
        let mut i = found + 6;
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

/// Whether the `\u` escape at `at` sits in a JSON string that spells `$ref`
/// with one or more of its characters escaped (`"\u0024ref"`). The opening
/// quote of such a key is at most three literal characters before its first
/// escape. A longer string that merely contains such a run can match too; that
/// only costs the fallback walk.
fn is_escaped_ref_key(bytes: &[u8], at: usize) -> bool {
    let window = at.saturating_sub(4);
    let Some(quote) = bytes[window..at].iter().rposition(|byte| *byte == b'"') else {
        return false;
    };
    let mut i = window + quote + 1;
    for expected in *b"$ref" {
        if bytes.get(i) == Some(&expected) {
            i += 1;
            continue;
        }
        let escaped = bytes
            .get(i..i + 6)
            .filter(|escape| escape.starts_with(b"\\u"))
            .and_then(|escape| std::str::from_utf8(&escape[2..]).ok())
            .and_then(|hex| u32::from_str_radix(hex, 16).ok());
        if escaped != Some(u32::from(expected)) {
            return false;
        }
        i += 6;
    }
    bytes.get(i) == Some(&b'"')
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
fn extract_examples(spec: &mut OpenApiSpec) -> IndexMap<String, Example> {
    spec.components
        .as_mut()
        .and_then(|components| components.examples.take())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;

    /// The copy is as large as the input, so it is made only on request;
    /// library callers always get it, since they may filter later.
    #[test]
    fn the_source_text_is_kept_only_when_asked_for() {
        let spec = br#"{"openapi": "3.0.3", "info": {"title": "T", "version": "1"}, "paths": {}}"#;
        let parse = |keep| parse_openapi_bytes_observed(spec, "json", None, keep, |_| {}).unwrap();
        assert!(parse(true).source.read().is_some());
        assert!(parse(false).source.read().is_none());
        let library = parse_openapi_bytes(spec, "json", None).unwrap();
        assert!(library.source.read().is_some());
    }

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
        // Escapes in a reference value force the walk.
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
        // However the key's characters are escaped.
        for key in [
            r"$\u0072ef",
            r"$re\u0066",
            r"\u0024\u0072\u0065\u0066",
            r"$r\u0065f",
        ] {
            let document = format!(r##"{{"x":{{"{key}":"#/$defs/A"}}}}"##);
            assert!(!json_refs_are_all_declared_components(&document), "{key}");
        }
        // A `\u` escape anywhere else says nothing about references.
        assert!(json_refs_are_all_declared_components(
            r##"{"description":"a \u003c b \u0024ref","x":{"$ref":"#/components/schemas/A"}}"##
        ));
        assert!(json_refs_are_all_declared_components(
            r##"{"a\u0024ref":1,"x":{"$ref":"#/definitions/A"}}"##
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

    #[cfg(feature = "yaml")]
    #[test]
    fn yaml_preserves_openapi_numbers_outside_u64_range() {
        let yaml = br#"
openapi: 3.0.3
info:
  title: Large numbers
  version: "1"
paths: {}
components:
  schemas:
    LargeNumber:
      type: integer
      minimum: -9223372036854776000
      maximum: 9223372036854776000
"#;
        let doc = parse_openapi_bytes(yaml, "yaml", None).unwrap();
        let schema = serde_json::to_value(&doc.schemas["LargeNumber"]).unwrap();
        assert_eq!(schema["minimum"].to_string(), "-9223372036854776000");
        assert_eq!(schema["maximum"].to_string(), "9223372036854776000");
    }
}
