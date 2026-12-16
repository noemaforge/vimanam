//! Renders request/response schemas as nested field tables at `--detail full
//! --include-schemas`.
//!
//! By default each component schema reached through a `$ref` is expanded once
//! into a trailing "Schema Definitions" section and linked from every use site,
//! so a schema shared across many endpoints (or referenced many times within
//! one) is not re-inlined at each occurrence (issue #58). `--inline-schemas`
//! restores the fully self-contained behaviour, expanding every `$ref` inline at
//! each use site (with per-chain cycle detection).

mod context;
mod count;
mod labels;
mod rows;
#[cfg(test)]
mod tests;

pub(crate) use context::SchemaContext;
pub(crate) use context::SchemaUse;
#[cfg(feature = "cli")]
pub(crate) use count::{definition_section_tokens, inline_expansion_tokens};
pub(crate) use count::{inline_row_count, reachable_component_count};

#[cfg(feature = "protobuf")]
pub(crate) use labels::PREFER_REF_DESCRIPTION_EXT;
pub(crate) use labels::short_schema_reference;
pub(crate) use rows::{Omission, summarize_omissions};

use std::io::Write;

use anyhow::Result;

use crate::models::{DetailLevel, DocConfig, Endpoint, Response, Schema};
use crate::utils::resolve_schema_reference;

use labels::names_schema_type;
use rows::{SchemaRow, collect_root_rows, collect_schema_rows, write_rows};

/// Root-row label of an operation's request body table. Body roots are
/// synthetic: their child rows carry bare JSON property paths (`name`,
/// `category.id`) rather than a `request.` prefix an agent could mistake for a
/// real body field (#156). The parenthesised label cannot collide with a
/// property, argument or component name.
pub(super) const REQUEST_BODY_LABEL: &str = "(request body)";
/// Root-row label of an operation's success response table (see
/// [`REQUEST_BODY_LABEL`]).
pub(super) const RESPONSE_BODY_LABEL: &str = "(response body)";

/// `--schema-depth` applied to a selected slice (standalone `--schema` /
/// `--schema-field`, or `--operation`/`--operation-id` with `--detail full
/// --include-schemas`) when none is given and its component graph is large
/// (#160). Measured on pinned Stripe/GitHub specs, depth 2 keeps a slice in the
/// low tens of KB where unbounded expansion reached 1.2-1.4 MB.
pub(crate) const AUTO_SCHEMA_DEPTH: usize = 2;
/// A selection whose roots reach more distinct component schemas than this
/// (transitively, through `$ref`) is bounded at [`AUTO_SCHEMA_DEPTH`] unless
/// `--schema-depth` is passed. Graphs split sharply in practice: the Stripe
/// and GitHub GraphQL slices behind #160 reach 830-920 components (1.2-1.4 MB
/// unbounded), while the largest operations of a 3 MB protobuf-generated spec
/// reach at most ~150 (under 120 KB). Graphs at or below the threshold render
/// exactly as before.
pub(crate) const AUTO_SCHEMA_DEPTH_THRESHOLD: usize = 200;

/// Schema rows a render may expand under `--inline-schemas` before schema
/// expansion is bounded at [`AUTO_SCHEMA_DEPTH`] (#177). Inline expansion
/// re-expands every acyclic path through the component graph at each use
/// site, so a densely cross-linked graph (Stripe's) grows without practical
/// bound even with cycle detection. Real specs that finish stay far below this
/// (the largest local one renders about 74 thousand table lines, 11 MB; a
/// 10 MB GitHub REST spec about 68 thousand, 5.6 MB). The budget counts rows,
/// not bytes: with short descriptions two million rows is a few hundred MB of
/// Markdown, and long descriptions scale that up (2,000-character ones make
/// about a million rows over 600 MB). Renders at or below the budget are
/// unchanged.
pub(crate) const INLINE_ROW_BUDGET: usize = 2_000_000;

/// Rows of one schema's inline expansion the `--costs` amplification model
/// measures (#177), at any `--schema-depth`. The model measures every used
/// schema separately, so its total work is this budget times the schema count;
/// [`INLINE_ROW_BUDGET`] per schema would take minutes on a Stripe-sized dense
/// graph. A longer expansion is measured by exactly its first this-many rows,
/// so a bounded figure covers at least as many rows as any unbounded one
/// (with longer rows, an unbounded figure can still be larger). Real
/// specs stay far below it (the largest single expansion in the local corpus
/// is under 3 thousand rows), so their reports are unchanged.
#[cfg(feature = "cli")]
pub(crate) const INLINE_MEASURE_ROW_BUDGET: usize = 10_000;

/// Returns the schema of a response, preferring the OpenAPI 2.0 `schema` field
/// and falling back to the first media type's schema (OpenAPI 3.0 `content`).
///
/// Crate-visible (re-exported from `markdown`) so `diff` compares the same
/// schema the renderer documents. Only the first media type is considered.
pub(crate) fn response_schema(response: &Response) -> Option<&Schema> {
    if let Some(schema) = &response.schema {
        return Some(schema);
    }

    response
        .content
        .as_ref()
        .and_then(|content| content.values().find_map(|media| media.schema.as_ref()))
}

/// Request-body schema an endpoint's full-detail schema section expands, if any.
///
/// The parser emits one synthetic `in: body` parameter per requestBody media
/// type (and Swagger 2 may carry multiple body parameters). Prefer the first
/// that has a schema — same rule as [`response_schema`] for content media types
/// — so a schema-less `application/octet-stream` ahead of `application/json`
/// does not suppress the JSON table.
pub(super) fn request_body_schema(endpoint: &Endpoint) -> Option<&Schema> {
    endpoint
        .parameters
        .iter()
        .filter(|parameter| parameter.parameter_in == "body")
        .find_map(|parameter| parameter.schema.as_ref())
}

/// First 2xx response in spec order — the only success body the renderer expands.
pub(super) fn first_success_response(endpoint: &Endpoint) -> Option<(&str, &Response)> {
    endpoint
        .responses
        .iter()
        .find(|(code, _)| {
            code.starts_with('2')
                || ((endpoint.method == "RPC"
                    || crate::models::GRAPHQL_OPERATION_METHODS
                        .contains(&endpoint.method.as_str()))
                    && code.as_str() == "result")
        })
        .map(|(code, response)| (code.as_str(), response))
}

/// Labelled request roots [`super::endpoint::write_endpoint`] expands under
/// `--detail full --include-schemas`.
///
/// For a GraphQL root field these are its arguments whose type names a schema
/// type (input object, enum or custom scalar, possibly inside lists), each a
/// depth-0 root labelled by the argument name, so `--schema-depth` counts from
/// the argument type exactly as it counts from an OpenAPI request body (#170).
/// Built-in scalar arguments are already fully described by the Arguments
/// table. Every other endpoint has at most the request body, labelled
/// [`REQUEST_BODY_LABEL`]. The third element is the root row's Required cell: the
/// argument's non-null flag, or `None` (`-`) for a request body.
pub(super) fn request_schema_roots(endpoint: &Endpoint) -> Vec<(&str, &Schema, Option<bool>)> {
    if crate::models::GRAPHQL_OPERATION_METHODS.contains(&endpoint.method.as_str()) {
        return endpoint
            .parameters
            .iter()
            .filter(|parameter| parameter.parameter_in == "argument")
            .filter_map(|parameter| {
                parameter
                    .schema
                    .as_ref()
                    .filter(|schema| names_schema_type(schema))
                    .map(|schema| (parameter.name.as_str(), schema, parameter.required))
            })
            .collect();
    }
    request_body_schema(endpoint)
        .map(|schema| (REQUEST_BODY_LABEL, schema, None))
        .into_iter()
        .collect()
}

/// Schemas [`super::endpoint::write_endpoint`] actually expands under
/// `--detail full --include-schemas`: request roots (see
/// [`request_schema_roots`]) and the first 2xx response schema (if any).
/// Shared by single-file and split/Skill pre-discovery so cutoff linking never
/// invents pages for schemas the tree does not render.
pub(super) fn rendered_endpoint_schemas(endpoint: &Endpoint) -> Vec<&Schema> {
    let mut schemas: Vec<&Schema> = request_schema_roots(endpoint)
        .into_iter()
        .map(|(_, schema, _)| schema)
        .collect();
    if let Some((_, response)) = first_success_response(endpoint)
        && let Some(schema) = response_schema(response)
    {
        schemas.push(schema);
    }
    schemas
}

/// Pre-discover every schema this document will expand so cutoff rows can link
/// to definitions regardless of endpoint write order. No-op without
/// `--schema-depth`, no-op in `--inline-schemas` mode (no Schema Definitions
/// section to link to), and no-op unless the renderer will expand schemas
/// (`--detail full --include-schemas`), so lower-detail budget trials and
/// default output stay unchanged.
pub(super) fn prediscover_rendered_endpoints<'a>(
    ctx: &mut SchemaContext<'_>,
    config: &DocConfig,
    endpoints: impl IntoIterator<Item = &'a Endpoint>,
) {
    if ctx.inline
        || ctx.max_depth.is_none()
        || config.detail_level != DetailLevel::Full
        || !config.include_schemas
    {
        return;
    }
    for endpoint in endpoints {
        for schema in rendered_endpoint_schemas(endpoint) {
            ctx.discover_root(schema, 0);
        }
    }
}

/// Writes a Markdown field table for `schema`. `root_label` names the top-level
/// row (e.g. `request`). Component `$ref`s are linked through `ctx` (or inlined
/// under `--inline-schemas`).
pub(super) fn write_schema_table<W: Write>(
    writer: &mut W,
    schema: &Schema,
    root_label: &str,
    ctx: &mut SchemaContext,
) -> Result<()> {
    write_schema_table_at(writer, schema, root_label, 0, ctx)
}

/// Writes one Markdown field table holding several depth-0 roots, each
/// labelled by its own name (GraphQL arguments). Each root is discovered and
/// expanded exactly as [`write_schema_table`] would expand it alone.
pub(super) fn write_schema_roots_table<W: Write>(
    writer: &mut W,
    roots: &[(&str, &Schema, Option<bool>)],
    ctx: &mut SchemaContext,
) -> Result<()> {
    let mut rows = Vec::new();
    for (label, schema, required) in roots {
        let mut ref_stack = Vec::new();
        if ctx.max_depth.is_some() && !ctx.inline {
            ctx.discover(schema, 0);
        }
        collect_root_rows(schema, label, *required, &mut rows, &mut ref_stack, 0, ctx);
    }
    write_rows(writer, &rows, ctx.external)
}

pub(super) fn write_schema_table_at<W: Write>(
    writer: &mut W,
    schema: &Schema,
    root_label: &str,
    depth: usize,
    ctx: &mut SchemaContext,
) -> Result<()> {
    let mut rows = Vec::new();
    let mut ref_stack = Vec::new();
    if ctx.max_depth.is_some() && !ctx.inline {
        ctx.discover(schema, depth);
    }
    collect_root_rows(
        schema,
        root_label,
        None,
        &mut rows,
        &mut ref_stack,
        depth,
        ctx,
    );
    write_rows(writer, &rows, ctx.external)
}

/// Renders the trailing "Schema Definitions" section: every component schema
/// linked during the document body, each expanded once. Expanding a definition
/// may link further components, which are appended and rendered in turn. Writes
/// nothing in `--inline-schemas` mode or when no schema was linked.
pub(super) fn render_schema_definitions<W: Write>(
    writer: &mut W,
    ctx: &mut SchemaContext,
) -> Result<()> {
    if ctx.inline || ctx.anchors.is_empty() {
        return Ok(());
    }

    let doc = ctx.doc;
    writeln!(writer, "## Schema Definitions\n")?;

    // The map grows while we render (a definition can link new components), so
    // walk it by index until the tail stops moving. Insertion order keeps the
    // section deterministic.
    let mut index = 0;
    while index < ctx.anchors.len() {
        let (reference, anchor) = {
            let (reference, anchor) = ctx.anchors.get_index(index).expect("index in range");
            (reference.clone(), anchor.clone())
        };
        index += 1;

        let name = short_schema_reference(&reference);
        ctx.current_schema = Some(name.clone());
        ctx.protected_depth = 0;
        let definition_depth = ctx.depths.get(&reference).copied().unwrap_or(0);
        ctx.root_depth = definition_depth;
        writeln!(writer, "### {} {{#{}}}", name, anchor)?;

        let mut rows = Vec::new();
        let mut ref_stack = Vec::new();
        match resolve_schema_reference(&reference, doc) {
            Some(resolved) => collect_schema_rows(
                resolved,
                &name,
                None,
                &mut rows,
                &mut ref_stack,
                definition_depth,
                ctx,
            ),
            None => rows.push(SchemaRow {
                field: name.clone(),
                type_name: "unknown".to_string(),
                required: "-".to_string(),
                description: format!("Unresolved schema reference: {reference}"),
            }),
        }

        write_rows(writer, &rows, false)?;
        writeln!(writer)?;
    }

    Ok(())
}

/// Recursion safety limit, and the largest accepted `--schema-depth`.
const SCHEMA_DEPTH_LIMIT: usize = 24;
