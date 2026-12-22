//! The grouping views: one `generate_*` function per grouping mode, plus the
//! filtering and sorting helpers they share. Each renders the document preamble
//! (title, servers, auth) and delegates per-endpoint rendering to
//! [`write_endpoint`](super::endpoint::write_endpoint).

use std::collections::HashMap;
use std::io::Write;

use anyhow::Result;
use indexmap::IndexMap;

use crate::models::{
    ApiDocumentation, DetailLevel, DocConfig, Endpoint, GroupBy, Service, SortMethod,
};
use crate::utils::clean_for_id;

use super::ViewRender;
use super::endpoint::{get_short_title, write_endpoint};
use super::schema::{SchemaContext, prediscover_rendered_endpoints, render_schema_definitions};

/// The in-document anchor for an endpoint heading. `prefix` (a service name)
/// scopes it so the same endpoint rendered under several services—as the
/// service-grouped view does for an operation carrying multiple tags—gets a
/// distinct anchor each time, keeping the table of contents unambiguous.
///
/// `method` + `path` already uniquely identify an endpoint, so the unscoped form
/// is collision-free for the views that render each endpoint once.
fn endpoint_anchor(prefix: Option<&str>, endpoint: &Endpoint) -> String {
    match prefix {
        Some(prefix) => clean_for_id(&format!("{} {} {}", prefix, endpoint.method, endpoint.path)),
        None => clean_for_id(&format!("{} {}", endpoint.method, endpoint.path)),
    }
}

/// Sorts endpoints in place using the configured method.
///
/// Every view sorts through this single function so that, within a document,
/// the table of contents and the body sections always share one ordering
/// (otherwise TOC anchor links can point to a different sequence than the
/// sections themselves).
fn sort_endpoints(endpoints: &mut [&Endpoint], sort_method: &SortMethod) {
    match sort_method {
        SortMethod::Alphabetical => {
            endpoints.sort_by(|a, b| a.path.cmp(&b.path).then(a.method.cmp(&b.method)));
        }
        SortMethod::PathLength => {
            endpoints.sort_by_key(|a| a.path.len());
        }
        SortMethod::None => {}
    }
}

/// Case-insensitive membership test for `--service-filter` against a service
/// (tag) name. Mirrors the case-insensitivity of `--method-filter` so that a
/// case mismatch doesn't silently produce empty output.
fn service_matches_filter(name: &str, filter: &[String]) -> bool {
    filter.iter().any(|entry| entry.eq_ignore_ascii_case(name))
}

/// Whether a service (tag) name is one the `--service-filter` keeps. Always true
/// when no service filter is set.
pub(crate) fn service_is_visible(name: &str, config: &DocConfig) -> bool {
    match &config.service_filter {
        Some(filter) => service_matches_filter(name, filter),
        None => true,
    }
}

/// The endpoints the rendered body contains, in the configured sort order:
/// every endpoint that survives `--exclude-deprecated`, `--method-filter`,
/// `--path-filter` and `--service-filter`, each listed once. This is the single
/// definition of "what the document covers" shared by the flat view and the
/// spec hygiene report, so the two can never disagree about scope.
pub(crate) fn visible_endpoints<'a>(
    doc: &'a ApiDocumentation,
    config: &DocConfig,
) -> Vec<&'a Endpoint> {
    let mut endpoints: Vec<&Endpoint> = doc
        .endpoints
        .iter()
        .filter(|endpoint| {
            passes_filters(endpoint, config) && passes_service_filter(endpoint, config)
        })
        .collect();

    sort_endpoints(&mut endpoints, &config.sort_method);
    endpoints
}

/// Every endpoint the body renders, once per time it is rendered, in no
/// particular order. The service view (the default grouping) renders a
/// multi-tag endpoint under each of its visible services, so it appears once
/// per such service; the other views render each visible endpoint once. Used
/// to size an `--inline-schemas` render before writing it (#177).
pub(crate) fn rendered_endpoints<'a>(
    doc: &'a ApiDocumentation,
    config: &DocConfig,
) -> Vec<&'a Endpoint> {
    if config.detail_level == DetailLevel::Summary {
        return Vec::new();
    }
    match config.group_by {
        GroupBy::Service => {
            let (services, service_endpoints) = service_sections(doc, config);
            services
                .iter()
                .filter_map(|service| service_endpoints.get(service.name.as_str()))
                .flatten()
                .copied()
                .collect()
        }
        GroupBy::Method | GroupBy::Path | GroupBy::Flat => visible_endpoints(doc, config),
    }
}

/// The services the service-grouped views list, in spec order, and the
/// endpoints each renders, in spec order: `--service-filter` narrows the
/// services (case-insensitive), the other filters narrow the endpoints, and an
/// endpoint is listed under every service it is tagged with. An exact
/// selection is about its operations, so services it leaves empty are dropped
/// instead of padding the output with empty sections.
fn service_sections<'a>(
    doc: &'a ApiDocumentation,
    config: &DocConfig,
) -> (Vec<&'a Service>, HashMap<&'a str, Vec<&'a Endpoint>>) {
    let mut services = if let Some(filter) = &config.service_filter {
        doc.services
            .iter()
            .filter(|s| service_matches_filter(&s.name, filter))
            .collect::<Vec<_>>()
    } else {
        doc.services.iter().collect()
    };

    let mut service_endpoints: HashMap<&str, Vec<&Endpoint>> = HashMap::new();
    for endpoint in &doc.endpoints {
        if !passes_filters(endpoint, config) {
            continue;
        }

        for service_name in &endpoint.services {
            service_endpoints
                .entry(service_name)
                .or_default()
                .push(endpoint);
        }
    }

    retain_selected_services(&mut services, &service_endpoints, config);
    (services, service_endpoints)
}

/// Whether an endpoint survives the deprecated, method, path and exact
/// operation (`--operation`/`--operation-id`) filters that every view applies.
/// The service filter is handled separately ([`passes_service_filter`]): the
/// service-grouped views narrow their service list instead of filtering
/// endpoints.
fn passes_filters(endpoint: &Endpoint, config: &DocConfig) -> bool {
    if let Some(selector) = &config.operation_selector
        && !selector.matches(endpoint)
    {
        return false;
    }
    rejecting_endpoint_filters(endpoint, config).is_empty()
}

/// The deprecated, method and path filters that reject `endpoint`, as the
/// flags a user would type, in a fixed order. `--include-operation` and
/// `--include-operation-id` exempt an operation from the method filter alone.
fn rejecting_endpoint_filters(endpoint: &Endpoint, config: &DocConfig) -> Vec<&'static str> {
    let mut filters = Vec::new();
    if config.exclude_deprecated && endpoint.deprecated {
        filters.push("--exclude-deprecated");
    }
    if let Some(methods) = &config.method_filter
        && !methods.contains(&endpoint.method)
        && !config
            .method_exceptions
            .as_ref()
            .is_some_and(|kept| kept.matches(endpoint))
    {
        filters.push("--method-filter");
    }
    if let Some(path_pattern) = &config.path_filter
        && !endpoint.path.contains(path_pattern)
    {
        filters.push("--path-filter");
    }
    filters
}

/// Every flag other than the exact operation selector that removes `endpoint`
/// from the document, in a fixed order; empty when it would be rendered. Used
/// to explain why a selected operation produced no output.
pub(crate) fn removing_filters(endpoint: &Endpoint, config: &DocConfig) -> Vec<&'static str> {
    let mut filters = rejecting_endpoint_filters(endpoint, config);
    if !passes_service_filter(endpoint, config) {
        filters.push("--service-filter");
    }
    filters
}

/// Whether an endpoint belongs to one of the `--service-filter` services. Always
/// true when no service filter is set.
fn passes_service_filter(endpoint: &Endpoint, config: &DocConfig) -> bool {
    match &config.service_filter {
        Some(filter) => endpoint
            .services
            .iter()
            .any(|s| service_matches_filter(s, filter)),
        None => true,
    }
}

/// Under `--operation`/`--operation-id`, keeps only the services that contain a
/// selected, visible endpoint. Without a selector the list is untouched, so
/// existing output never changes.
fn retain_selected_services(
    services: &mut Vec<&Service>,
    service_endpoints: &HashMap<&str, Vec<&Endpoint>>,
    config: &DocConfig,
) {
    if config.operation_selector.is_some() {
        services.retain(|service| service_endpoints.contains_key(service.name.as_str()));
    }
}

/// Writes the document preamble shared by every view: title, description, API
/// version, and—when `--include-auth` is set—the server URLs and authentication
/// schemes.
pub(super) fn write_preamble<W: Write>(
    writer: &mut W,
    doc: &ApiDocumentation,
    config: &DocConfig,
) -> Result<()> {
    writeln!(writer, "# {}", doc.title)?;
    // `info.summary` sits beside the title and description (OAS 3.1.1 §4.8.2).
    let mut intro: Vec<&str> = Vec::new();
    if let Some(summary) = &doc.summary {
        intro.push(summary);
    }
    if let Some(description) = &doc.description {
        intro.push(description);
    }
    if !intro.is_empty() {
        writeln!(writer, "\n{}\n", intro.join("\n\n"))?;
    }
    writeln!(writer, "API Version: {}", doc.version)?;
    // The licence: an SPDX identifier is an expression, not a URL, so it is not
    // linkified; otherwise the name and URL are shown (OAS 3.1.1 §4.8.4).
    if let Some(license) = &doc.license {
        let text = match (&license.identifier, &license.name, &license.url) {
            (Some(identifier), _, _) => identifier.clone(),
            (None, Some(name), Some(url)) => format!("{name} ({url})"),
            (None, Some(name), None) => name.clone(),
            (None, None, Some(url)) => url.clone(),
            (None, None, None) => "-".to_string(),
        };
        writeln!(writer, "License: {text}")?;
    }
    // The dialect in effect, so a reader is not told the document uses the OAS
    // dialect when it says otherwise (OAS 3.1.1 §4.8.1).
    if let Some(dialect) = &doc.json_schema_dialect {
        writeln!(writer, "JSON Schema dialect: {dialect}")?;
    }
    writeln!(writer)?;

    // Add server URLs if available
    if !doc.servers.is_empty() && config.include_auth {
        writeln!(writer, "## Server URLs")?;
        for server in &doc.servers {
            writeln!(writer, "* {}", server)?;
        }
        writeln!(writer)?;
    }

    // Add security schemes if available
    if !doc.security_schemes.is_empty() && config.include_auth {
        writeln!(writer, "## Authentication")?;
        for (name, desc) in &doc.security_schemes {
            writeln!(writer, "* **{}**: {}", name, desc)?;
        }
        writeln!(writer)?;
    }

    Ok(())
}

/// Generates the `--detail summary` view: a compact list of services and their operations.
pub(super) fn generate_summary<W: Write>(
    writer: &mut W,
    doc: &ApiDocumentation,
    config: &DocConfig,
) -> Result<()> {
    write_preamble(writer, doc, config)?;

    let (services, service_endpoints) = service_sections(doc, config);

    // Write Services List
    writeln!(writer, "## Services")?;

    for service in &services {
        writeln!(writer, "- {}", service.name)?;

        // Add operation links under each service
        if let Some(endpoints) = service_endpoints.get(&service.name as &str) {
            let mut sorted_ops = endpoints.clone();
            sort_endpoints(&mut sorted_ops, &config.sort_method);

            for endpoint in sorted_ops {
                let op_name = if let Some(operation_id) = &endpoint.operation_id {
                    // Clean up the operation ID by removing the service name prefix if present
                    operation_id
                        .strip_prefix(&format!("{}_", service.name))
                        .unwrap_or(operation_id)
                        .to_string()
                } else {
                    // Fallback if no operation ID
                    format!("{} {}", endpoint.method, endpoint.path)
                };

                writeln!(writer, "  * {}", op_name)?;
            }
        }
    }

    Ok(())
}

/// Generates documentation grouped by service (tag), one `##` section per service.
pub(super) fn generate_by_service<W: Write>(
    writer: &mut W,
    doc: &ApiDocumentation,
    config: &DocConfig,
) -> Result<ViewRender> {
    write_preamble(writer, doc, config)?;

    let (services, service_endpoints) = service_sections(doc, config);

    // Table of Contents (if enabled)
    if config.include_toc {
        writeln!(writer, "## Services\n")?;
        for service in &services {
            let anchor = clean_for_id(&service.name);
            writeln!(writer, "- [{}](#{anchor})", service.name)?;

            // Add operation links under each service
            if let Some(endpoints) = service_endpoints.get(&service.name as &str) {
                let mut sorted_ops = endpoints.clone();
                sort_endpoints(&mut sorted_ops, &config.sort_method);

                for endpoint in sorted_ops {
                    // Extract a shorter title for the TOC entry
                    let op_title = get_short_title(endpoint);
                    let op_anchor = endpoint_anchor(Some(&service.name), endpoint);
                    writeln!(writer, "  * [{}](#{op_anchor})", op_title)?;
                }
            }
        }
        writeln!(writer)?;
    }

    // Write each service section
    let mut schema_ctx = SchemaContext::configured(doc, config, false);
    prediscover_rendered_endpoints(
        &mut schema_ctx,
        config,
        services.iter().flat_map(|service| {
            service_endpoints
                .get(service.name.as_str())
                .into_iter()
                .flatten()
                .copied()
        }),
    );
    for service in &services {
        // Create anchor but use it directly in the writeln! call
        let anchor = clean_for_id(&service.name);
        writeln!(writer, "## {} {{#{}}}", service.name, anchor)?;

        if let Some(description) = &service.description {
            writeln!(writer, "\n{}", description)?;
        }

        // Get endpoints for this service
        if let Some(endpoints) = service_endpoints.get(&service.name as &str) {
            // Sort endpoints as configured
            let mut sorted_endpoints = endpoints.clone();
            sort_endpoints(&mut sorted_endpoints, &config.sort_method);

            for endpoint in sorted_endpoints {
                let anchor = endpoint_anchor(Some(&service.name), endpoint);
                write_endpoint(writer, endpoint, config, Some(&anchor), &mut schema_ctx)?;
            }
        } else {
            writeln!(writer, "\nNo endpoints found for this service.\n")?;
        }
    }

    render_schema_definitions(writer, &mut schema_ctx)?;

    Ok(ViewRender {
        omissions: schema_ctx.take_omission_lines(),
        schema_uses: schema_ctx.schema_uses().clone(),
    })
}

/// Generates documentation grouped by HTTP method, one `##` section per method.
pub(super) fn generate_by_method<W: Write>(
    writer: &mut W,
    doc: &ApiDocumentation,
    config: &DocConfig,
) -> Result<ViewRender> {
    write_preamble(writer, doc, config)?;

    // Group endpoints by method
    let mut method_endpoints: HashMap<&str, Vec<&Endpoint>> = HashMap::new();
    for endpoint in &doc.endpoints {
        if !passes_filters(endpoint, config) || !passes_service_filter(endpoint, config) {
            continue;
        }

        method_endpoints
            .entry(&endpoint.method)
            .or_default()
            .push(endpoint);
    }

    // HTTP methods first in their conventional order, then native operation
    // labels (RPC, GraphQL roots) sorted, so non-HTTP formats are not dropped.
    let mut methods: Vec<&str> = vec![
        "GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "HEAD", "TRACE",
    ];
    let mut native: Vec<&str> = method_endpoints
        .keys()
        .copied()
        .filter(|m| !methods.contains(m))
        .collect();
    native.sort_unstable();
    methods.extend(native);

    // Table of Contents (if enabled)
    if config.include_toc {
        writeln!(writer, "## HTTP Methods\n")?;
        for method in methods.iter().copied() {
            if let Some(endpoints) = method_endpoints.get(method)
                && !endpoints.is_empty()
            {
                let anchor = clean_for_id(method);
                writeln!(writer, "- [{}](#{anchor})", method)?;
            }
        }
        writeln!(writer)?;
    }

    // Write each method section
    let mut schema_ctx = SchemaContext::configured(doc, config, false);
    prediscover_rendered_endpoints(
        &mut schema_ctx,
        config,
        methods
            .iter()
            .filter_map(|method| method_endpoints.get(method))
            .flatten()
            .copied(),
    );
    for method in methods.iter().copied() {
        if let Some(endpoints) = method_endpoints.get(method)
            && !endpoints.is_empty()
        {
            let anchor = clean_for_id(method);
            writeln!(writer, "## {} {{#{}}}", method, anchor)?;

            // Sort endpoints as configured
            let mut sorted_endpoints = endpoints.clone();
            sort_endpoints(&mut sorted_endpoints, &config.sort_method);

            for endpoint in sorted_endpoints {
                let anchor = endpoint_anchor(None, endpoint);
                write_endpoint(writer, endpoint, config, Some(&anchor), &mut schema_ctx)?;
            }
        }
    }

    render_schema_definitions(writer, &mut schema_ctx)?;

    Ok(ViewRender {
        omissions: schema_ctx.take_omission_lines(),
        schema_uses: schema_ctx.schema_uses().clone(),
    })
}

/// Generates documentation grouped by path (`--group-by path`), one `##`
/// section per path with its methods listed underneath. Paths appear in spec
/// order (first appearance), preserving the output-determinism invariant.
pub(super) fn generate_by_path<W: Write>(
    writer: &mut W,
    doc: &ApiDocumentation,
    config: &DocConfig,
) -> Result<ViewRender> {
    write_preamble(writer, doc, config)?;

    // Group endpoints by path. IndexMap keeps first-appearance (spec) order.
    let mut path_endpoints: IndexMap<&str, Vec<&Endpoint>> = IndexMap::new();
    for endpoint in &doc.endpoints {
        if !passes_filters(endpoint, config) || !passes_service_filter(endpoint, config) {
            continue;
        }

        path_endpoints
            .entry(endpoint.path.as_str())
            .or_default()
            .push(endpoint);
    }

    // Table of Contents (if enabled)
    if config.include_toc {
        writeln!(writer, "## Paths\n")?;
        for (path, endpoints) in &path_endpoints {
            let anchor = clean_for_id(path);
            writeln!(writer, "- [{}](#{anchor})", path)?;

            let mut sorted_ops = endpoints.clone();
            sort_endpoints(&mut sorted_ops, &config.sort_method);
            for endpoint in sorted_ops {
                let op_title = get_short_title(endpoint);
                let op_anchor = endpoint_anchor(None, endpoint);
                writeln!(writer, "  * [{}](#{op_anchor})", op_title)?;
            }
        }
        writeln!(writer)?;
    }

    // Write each path section
    let mut schema_ctx = SchemaContext::configured(doc, config, false);
    prediscover_rendered_endpoints(
        &mut schema_ctx,
        config,
        path_endpoints.values().flatten().copied(),
    );
    for (path, endpoints) in &path_endpoints {
        let anchor = clean_for_id(path);
        writeln!(writer, "## {} {{#{}}}", path, anchor)?;

        let mut sorted_endpoints = endpoints.clone();
        sort_endpoints(&mut sorted_endpoints, &config.sort_method);
        for endpoint in sorted_endpoints {
            let anchor = endpoint_anchor(None, endpoint);
            write_endpoint(writer, endpoint, config, Some(&anchor), &mut schema_ctx)?;
        }
    }

    render_schema_definitions(writer, &mut schema_ctx)?;

    Ok(ViewRender {
        omissions: schema_ctx.take_omission_lines(),
        schema_uses: schema_ctx.schema_uses().clone(),
    })
}

/// Generates a flat endpoint list (`--flat`) with no grouping hierarchy.
pub(super) fn generate_flat<W: Write>(
    writer: &mut W,
    doc: &ApiDocumentation,
    config: &DocConfig,
) -> Result<ViewRender> {
    write_preamble(writer, doc, config)?;

    // Collect endpoints, applying the same filters as the grouped views
    let endpoints = visible_endpoints(doc, config);

    writeln!(writer, "## Endpoints\n")?;
    let mut schema_ctx = SchemaContext::configured(doc, config, false);
    prediscover_rendered_endpoints(&mut schema_ctx, config, endpoints.iter().copied());
    for endpoint in endpoints {
        let anchor = endpoint_anchor(None, endpoint);
        write_endpoint(writer, endpoint, config, Some(&anchor), &mut schema_ctx)?;
    }

    render_schema_definitions(writer, &mut schema_ctx)?;

    Ok(ViewRender {
        omissions: schema_ctx.take_omission_lines(),
        schema_uses: schema_ctx.schema_uses().clone(),
    })
}
