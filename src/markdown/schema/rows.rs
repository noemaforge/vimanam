//! Field rows: collecting one schema's rows, and writing them as a table.

use std::collections::HashSet;
use std::fmt;
use std::io::Write;

use anyhow::Result;
use indexmap::IndexMap;

use crate::models::{AdditionalProperties, Schema};
use crate::utils::{
    resolve_schema_reference, resolve_schema_reference_merged, schema_has_overlay_siblings,
};

use super::context::SchemaContext;
use super::labels::{
    append_enum, append_keyword_details, composition_source_index, inlined_ref_description,
    prefer_ref_description, schema_type_label, short_schema_reference,
};
use super::{REQUEST_BODY_LABEL, RESPONSE_BODY_LABEL, SCHEMA_DEPTH_LIMIT};

pub(super) fn is_body_label(label: &str) -> bool {
    label == REQUEST_BODY_LABEL || label == RESPONSE_BODY_LABEL
}

/// Whether a `$ref` names a declared component (`#/components/schemas/NAME`,
/// `#/definitions/NAME`) rather than a local pointer target (#167). Only a
/// component is listed in Schema Definitions and linked; a pointer target is
/// rendered inline at its use site.
fn is_component_reference(reference: &str) -> bool {
    crate::resolve::component_name(reference).is_some()
}

/// One depth-limited row whose nested expansion was omitted.
#[derive(Debug, Clone)]
pub(crate) struct Omission {
    pub(super) depth: usize,
    pub(super) field: String,
    pub(super) command: String,
    /// `METHOD path` when the row belongs to an operation body, whose field
    /// paths are relative to that body and so only distinct per operation.
    pub(super) operation: Option<String>,
}

/// Collapses omission notices into one stderr line per retrieval command, in
/// first-seen order (#161). A single field keeps the original one-line form;
/// several fields sharing a command report their distinct count (a field is
/// identified by its operation and path), depth range, the first few field
/// paths, and how many operations contributed when more than one did.
pub(crate) fn summarize_omissions(omissions: Vec<Omission>, hints: bool) -> Vec<String> {
    const EXAMPLES: usize = 3;
    let mut groups: IndexMap<String, Vec<Omission>> = IndexMap::new();
    for omission in omissions {
        groups
            .entry(omission.command.clone())
            .or_default()
            .push(omission);
    }
    groups
        .into_iter()
        .map(|(command, group)| {
            let low = group.iter().map(|o| o.depth).min().unwrap_or(0);
            let high = group.iter().map(|o| o.depth).max().unwrap_or(0);
            let depth = if low == high {
                format!("depth {low}")
            } else {
                format!("depths {low}-{high}")
            };
            // Distinct fields (operation + path); the same row rendered on
            // several split pages or cut at two depths counts once.
            let mut seen = HashSet::new();
            let fields: Vec<&Omission> = group
                .iter()
                .filter(|o| seen.insert((o.operation.as_deref(), o.field.as_str())))
                .collect();
            let operations: HashSet<&str> =
                group.iter().filter_map(|o| o.operation.as_deref()).collect();
            let suffix = if hints {
                format!("; retrieve full detail: {command}")
            } else {
                String::new()
            };
            if let [single] = fields.as_slice() {
                return format!(
                    "vimanam: omitted nested schema expansion at {depth} for {}{suffix}",
                    single.field
                );
            }
            let mut names = HashSet::new();
            let distinct_names: Vec<&str> = fields
                .iter()
                .map(|o| o.field.as_str())
                .filter(|field| names.insert(*field))
                .collect();
            let mut examples = distinct_names
                .iter()
                .take(EXAMPLES)
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            if distinct_names.len() > EXAMPLES {
                examples.push_str(", ...");
            }
            let across = if operations.len() > 1 {
                format!(" across {} operations", operations.len())
            } else {
                String::new()
            };
            format!(
                "vimanam: omitted nested schema expansion at {depth} for {} fields{across} ({examples}){suffix}",
                fields.len()
            )
        })
        .collect()
}

#[derive(Debug)]
pub(super) struct SchemaRow {
    pub(super) field: String,
    pub(super) type_name: String,
    pub(super) required: String,
    pub(super) description: String,
}

/// Collects one root's rows. A synthetic body root ([`REQUEST_BODY_LABEL`],
/// [`RESPONSE_BODY_LABEL`]) is walked with an empty path so its descendants
/// render as bare JSON property paths, and only its own row shows the label.
pub(super) fn collect_root_rows(
    schema: &Schema,
    label: &str,
    required: Option<bool>,
    rows: &mut Vec<SchemaRow>,
    ref_stack: &mut Vec<String>,
    depth: usize,
    ctx: &mut SchemaContext,
) {
    ctx.root_depth = depth;
    if !is_body_label(label) {
        collect_schema_rows(schema, label, required, rows, ref_stack, depth, ctx);
        return;
    }
    let start = rows.len();
    let prior = ctx.body_label.replace(label.to_string());
    collect_schema_rows(schema, "", required, rows, ref_stack, depth, ctx);
    ctx.body_label = prior;
    for row in &mut rows[start..] {
        if row.field.is_empty() {
            row.field = label.to_string();
        }
    }
}

pub(super) fn write_rows<W: Write>(
    writer: &mut W,
    rows: &[SchemaRow],
    external: bool,
) -> Result<()> {
    if rows.is_empty() {
        writeln!(writer, "*No schema fields available*")?;
        return Ok(());
    }

    writeln!(writer, "| Field | Type | Required | Description |")?;
    writeln!(writer, "|------|------|---------:|-------------|")?;
    for row in rows {
        // Split navigation supports arbitrary component/property names. Use a
        // sufficiently long code delimiter and escape table pipes/newlines.
        // Preserve existing single-document bytes.
        let field = if external {
            let longest_run = row
                .field
                .split(|ch| ch != '`')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let delimiter = "`".repeat(longest_run + 1);
            format!("{delimiter} {} {delimiter}", escape_table_cell(&row.field))
        } else {
            format!("`{}`", row.field)
        };
        writeln!(
            writer,
            "| {} | {} | {} | {} |",
            field,
            escape_table_cell(&row.type_name),
            row.required,
            escape_table_cell(&row.description)
        )?;
    }

    Ok(())
}

pub(super) fn push_cutoff_row(
    schema: &Schema,
    field: &str,
    required: Option<bool>,
    rows: &mut Vec<SchemaRow>,
    depth: usize,
    ctx: &mut SchemaContext,
) {
    let metadata = schema
        .reference
        .as_deref()
        .and_then(|reference| resolve_schema_reference(reference, ctx.doc))
        .unwrap_or(schema);
    let mut description = schema
        .description
        .clone()
        .or_else(|| metadata.description.clone())
        .unwrap_or_else(|| "-".into());
    // Depth-limited rows always keep enums; this branch is only reached when
    // max_depth or selected is set, so default output is unchanged.
    append_enum(&mut description, metadata, true);
    append_keyword_details(&mut description, metadata);
    let expandable = schema.reference.is_some()
        || schema.properties.as_ref().is_some_and(|v| !v.is_empty())
        || schema.pattern_properties().is_some_and(|v| !v.is_empty())
        || schema.items.is_some()
        || schema.prefix_items().is_some_and(|v| !v.is_empty())
        || matches!(
            schema.additional_properties,
            Some(AdditionalProperties::Schema(_))
        )
        || schema.all_of.is_some()
        || schema.one_of.is_some()
        || schema.any_of.is_some();
    if expandable {
        let command = ctx.retrieval(schema.reference.as_deref(), depth);
        if ctx.hints {
            description.push_str(&format!(
                "; Omitted nested expansion at schema depth {depth}. Retrieve full detail: {command}"
            ));
        } else {
            description.push_str(&format!(
                "; Omitted nested expansion at schema depth {depth}."
            ));
        }
        let field = match (&ctx.body_label, field.is_empty()) {
            (Some(label), true) => label.clone(),
            _ => field.to_string(),
        };
        let operation = ctx.current_operation.clone();
        ctx.omissions.push(Omission {
            depth,
            field,
            command,
            operation,
        });
    }
    rows.push(SchemaRow {
        field: field.to_string(),
        type_name: ctx.cutoff_type_name(schema, depth),
        required: required_to_string(required).to_string(),
        description,
    });
}

/// Expands one resolved `$ref` in place (inline mode, a pointer target, or a
/// linked `$ref` carrying overlay siblings), applying the sibling overlay and
/// guarding the reference chain against cycles. Both rendering modes use this
/// so they produce the same effective rows (Q-1).
#[allow(clippy::too_many_arguments)]
fn collect_inlined_reference_rows(
    reference: &str,
    schema: &Schema,
    target: &Schema,
    field: &str,
    required: Option<bool>,
    rows: &mut Vec<SchemaRow>,
    ref_stack: &mut Vec<String>,
    depth: usize,
    ctx: &mut SchemaContext,
) {
    ctx.record_use(reference, depth);
    ref_stack.push(reference.to_string());
    let prior_schema = ctx
        .current_schema
        .replace(short_schema_reference(reference));
    // The inlined target's own row sits one edge below the ref.
    let prior_root = std::mem::replace(&mut ctx.root_depth, depth + 1);
    let mut merged = resolve_schema_reference_merged(reference, schema, ctx.doc)
        .unwrap_or_else(|| target.clone());
    if prefer_ref_description(schema)
        && let Some(combined) = inlined_ref_description(schema, target)
    {
        merged.description = Some(combined);
    }
    collect_schema_rows(&merged, field, required, rows, ref_stack, depth + 1, ctx);
    ctx.root_depth = prior_root;
    ctx.current_schema = prior_schema;
    ref_stack.pop();
}

pub(super) fn collect_schema_rows(
    schema: &Schema,
    field: &str,
    required: Option<bool>,
    rows: &mut Vec<SchemaRow>,
    ref_stack: &mut Vec<String>,
    depth: usize,
    ctx: &mut SchemaContext,
) {
    const MAX_DEPTH: usize = SCHEMA_DEPTH_LIMIT;

    if ctx.row_limit.is_some_and(|limit| rows.len() >= limit) {
        return;
    }
    if ctx
        .max_depth
        .is_some_and(|limit| depth >= limit.max(ctx.protected_depth))
        || (ctx.selected && depth >= MAX_DEPTH.max(ctx.protected_depth))
    {
        push_cutoff_row(schema, field, required, rows, depth, ctx);
        return;
    }

    if ctx.max_depth.is_none() && !ctx.selected && depth >= MAX_DEPTH {
        rows.push(SchemaRow {
            field: field.to_string(),
            type_name: "truncated".to_string(),
            required: required_to_string(required).to_string(),
            description: "Maximum schema depth reached; nested expansion stopped".to_string(),
        });
        return;
    }

    // A boolean schema is `any` (`true`) or `never` (`false`): one row, and no
    // properties or items to descend into (#167).
    if schema.bool_schema.is_some() {
        rows.push(SchemaRow {
            field: field.to_string(),
            type_name: schema_type_label(schema).to_string(),
            required: required_to_string(required).to_string(),
            description: schema.description.as_deref().unwrap_or("-").to_string(),
        });
        return;
    }

    match &schema.reference {
        // Inline mode + cycle detected.
        Some(reference) if ctx.inline && ref_stack.contains(reference) => {
            let description = if prefer_ref_description(schema)
                && let Some(field_desc) = &schema.description
            {
                format!("{field_desc}; Cycle detected while expanding schema reference")
            } else {
                "Cycle detected while expanding schema reference".to_string()
            };
            rows.push(SchemaRow {
                field: field.to_string(),
                type_name: format!("ref {}", short_schema_reference(reference)),
                required: required_to_string(required).to_string(),
                description,
            });
            return;
        }

        // Inline mode + resolvable: expand in place, guarding against cycles.
        Some(reference) if ctx.inline => {
            if let Some(resolved) = resolve_schema_reference(reference, ctx.doc) {
                collect_inlined_reference_rows(
                    reference, schema, resolved, field, required, rows, ref_stack, depth, ctx,
                );
            } else {
                // Inline + unresolvable.
                rows.push(SchemaRow {
                    field: field.to_string(),
                    type_name: format!("ref {}", short_schema_reference(reference)),
                    required: required_to_string(required).to_string(),
                    description: format!("Unresolved schema reference: {reference}"),
                });
            }
            return;
        }

        // A local pointer target (`#/$defs/X`, #167) is not a declared named
        // type: it is not listed in Schema Definitions and has no anchor, so it
        // is always rendered inline at the use site. The sibling overlay
        // applies here exactly as it does in `--inline-schemas`.
        Some(reference) if !is_component_reference(reference) => {
            if ref_stack.contains(reference) {
                rows.push(SchemaRow {
                    field: field.to_string(),
                    type_name: format!("ref {}", short_schema_reference(reference)),
                    required: required_to_string(required).to_string(),
                    description: "Cycle detected while expanding schema reference".to_string(),
                });
                return;
            }
            if let Some(target) = resolve_schema_reference(reference, ctx.doc) {
                collect_inlined_reference_rows(
                    reference, schema, target, field, required, rows, ref_stack, depth, ctx,
                );
            } else {
                rows.push(SchemaRow {
                    field: field.to_string(),
                    type_name: format!("ref {}", short_schema_reference(reference)),
                    required: required_to_string(required).to_string(),
                    description: format!("Unresolved schema reference: {reference}"),
                });
            }
            return;
        }

        // Linked mode + resolvable. A `$ref` with non-annotation siblings
        // overlays them on the target, so it renders the effective merged
        // schema exactly as inline mode does; a bare or annotation-only `$ref`
        // keeps the one-row link (Q-1).
        Some(reference) => {
            let Some(resolved) = resolve_schema_reference(reference, ctx.doc) else {
                rows.push(SchemaRow {
                    field: field.to_string(),
                    type_name: format!("ref {}", short_schema_reference(reference)),
                    required: required_to_string(required).to_string(),
                    description: format!("Unresolved schema reference: {reference}"),
                });
                return;
            };
            if schema_has_overlay_siblings(schema) {
                collect_inlined_reference_rows(
                    reference, schema, resolved, field, required, rows, ref_stack, depth, ctx,
                );
                return;
            }
            let merged = resolve_schema_reference_merged(reference, schema, ctx.doc)
                .unwrap_or_else(|| resolved.clone());
            let name = short_schema_reference(reference);
            let description = if ctx.selected || prefer_ref_description(schema) {
                schema
                    .description
                    .clone()
                    .or_else(|| merged.description.clone())
            } else {
                merged.description.clone()
            }
            .unwrap_or_else(|| "-".to_string());
            if ctx.max_depth.is_none() {
                ctx.depths.entry(reference.clone()).or_insert(0);
            }
            let anchor = ctx.register(reference);
            ctx.record_use(reference, depth);
            rows.push(SchemaRow {
                field: field.to_string(),
                type_name: if ctx.external {
                    format!("[{}]({anchor})", super::super::split::escape(&name))
                } else {
                    format!("[{name}](#{anchor})")
                },
                required: required_to_string(required).to_string(),
                description,
            });
            return;
        }

        // No $ref — fall through to inline field rendering below.
        None => {}
    }

    let description = schema.description.as_deref().unwrap_or("-");
    rows.push(SchemaRow {
        field: field.to_string(),
        type_name: schema_type_label(schema).to_string(),
        required: required_to_string(required).to_string(),
        description: {
            let mut description = description.to_string();
            append_enum(&mut description, schema, ctx.selected);
            if ctx.selected
                && let Some(title) = &schema.title
            {
                description.push_str(&format!("; {title}"));
            }
            append_keyword_details(&mut description, schema);
            description
        },
    });

    if let Some(properties) = &schema.properties {
        let required_fields: HashSet<&str> = schema
            .required
            .as_ref()
            .map(|items| items.iter().map(String::as_str).collect())
            .unwrap_or_default();

        for (name, child_schema) in properties {
            let child_field = format_field(field, name);
            collect_schema_rows(
                child_schema,
                &child_field,
                Some(required_fields.contains(name.as_str())),
                rows,
                ref_stack,
                depth + 1,
                ctx,
            );
        }
    }

    if let Some(patterns) = schema.pattern_properties() {
        for (pattern, child_schema) in patterns {
            let child_field = format_field(field, "*");
            let start = rows.len();
            collect_schema_rows(
                child_schema,
                &child_field,
                None,
                rows,
                ref_stack,
                depth + 1,
                ctx,
            );
            if let Some(row) = rows.get_mut(start) {
                if row.description.is_empty() || row.description == "-" {
                    row.description = format!("matches /{pattern}/");
                } else {
                    row.description.push_str(&format!("; matches /{pattern}/"));
                }
            }
        }
    }

    if let Some(prefix_items) = schema.prefix_items() {
        for (index, child_schema) in prefix_items.iter().enumerate() {
            let source_index = composition_source_index(child_schema, index, ctx.selected);
            let child_field = format!("{field}[{source_index}]");
            collect_schema_rows(
                child_schema,
                &child_field,
                None,
                rows,
                ref_stack,
                depth + 1,
                ctx,
            );
        }
    }

    if let Some(items) = &schema.items {
        let item_field = match schema.prefix_items() {
            Some(prefix_items) => format!("{field}[{}+]", prefix_items.len()),
            None => format!("{}[]", field),
        };
        collect_schema_rows(items, &item_field, None, rows, ref_stack, depth + 1, ctx);
    }

    match &schema.additional_properties {
        // A boolean `additionalProperties` is a schema position: render it as
        // `any`/`never` where the schema table renders (#167, Q-3). Documents
        // without one are unchanged (AC5).
        Some(AdditionalProperties::Bool(allowed)) => {
            rows.push(SchemaRow {
                field: format_field(field, "*"),
                type_name: if *allowed { "any" } else { "never" }.to_string(),
                required: "-".to_string(),
                description: if *allowed {
                    "Additional properties: any".to_string()
                } else {
                    "No additional properties".to_string()
                },
            });
        }
        Some(AdditionalProperties::Schema(child)) if ctx.max_depth.is_some() || ctx.selected => {
            collect_schema_rows(
                child,
                &format_field(field, "*"),
                None,
                rows,
                ref_stack,
                depth + 1,
                ctx,
            );
        }
        _ => {}
    }

    for (label, variants) in [
        ("allOf", &schema.all_of),
        ("oneOf", &schema.one_of),
        ("anyOf", &schema.any_of),
    ] {
        if let Some(variants) = variants {
            for (index, variant) in variants.iter().enumerate() {
                let source_index = composition_source_index(variant, index, ctx.selected);
                let variant_field = format_field(field, &format!("{label}[{source_index}]"));
                collect_schema_rows(
                    variant,
                    &variant_field,
                    required,
                    rows,
                    ref_stack,
                    depth + 1,
                    ctx,
                );
            }
        }
    }
}

pub(super) fn format_field(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        return child.to_string();
    }

    format!("{}.{}", parent, child)
}

pub(super) fn required_to_string(required: Option<bool>) -> &'static str {
    match required {
        Some(true) => "Yes",
        Some(false) => "No",
        None => "-",
    }
}

/// Returns a `Display` adapter that escapes Markdown table-cell special
/// characters, writing directly into the formatter without an intermediate
/// `String` allocation (#74).
///
/// Writes contiguous clean slices in bulk and only breaks out for the rare `|`
/// and `\n` characters, keeping the common (no-special-chars) path fast.
pub(super) fn escape_table_cell(value: &str) -> impl fmt::Display + '_ {
    fmt::from_fn(move |f| {
        let mut start = 0;
        for (i, c) in value.char_indices() {
            let replacement = match c {
                '|' => "\\|",
                '\n' => "<br/>",
                _ => continue,
            };
            f.write_str(&value[start..i])?;
            f.write_str(replacement)?;
            start = i + c.len_utf8();
        }
        f.write_str(&value[start..])
    })
}
