//! Counting what a schema render would expand, before rendering it.

use std::collections::HashSet;
#[cfg(feature = "cli")]
use std::io::Write;

#[cfg(feature = "cli")]
use crate::models::DocConfig;
use crate::models::{AdditionalProperties, ApiDocumentation, Schema};
use crate::utils::resolve_schema_reference;

#[cfg(feature = "cli")]
use super::INLINE_MEASURE_ROW_BUDGET;
use super::SCHEMA_DEPTH_LIMIT;
#[cfg(feature = "cli")]
use super::context::SchemaContext;
#[cfg(feature = "cli")]
use super::labels::short_schema_reference;
#[cfg(feature = "cli")]
use super::rows::{collect_schema_rows, write_rows};

/// Distinct component schemas transitively reachable from `roots` through
/// `$ref`s (properties, patternProperties, items, prefixItems,
/// additionalProperties and compositions), counted
/// up to `cap + 1` so a huge graph stops early. Deterministic: a set size.
pub(crate) fn reachable_component_count<'a>(
    doc: &'a ApiDocumentation,
    roots: impl IntoIterator<Item = &'a Schema>,
    cap: usize,
) -> usize {
    let mut seen: HashSet<&'a str> = HashSet::new();
    let mut stack: Vec<&'a Schema> = roots.into_iter().collect();
    while let Some(schema) = stack.pop() {
        if let Some(reference) = schema.reference.as_deref() {
            if seen.len() <= cap
                && seen.insert(reference)
                && let Some(resolved) = resolve_schema_reference(reference, doc)
            {
                stack.push(resolved);
            }
            continue;
        }
        if seen.len() > cap {
            break;
        }
        if let Some(properties) = &schema.properties {
            stack.extend(properties.values());
        }
        if let Some(patterns) = schema.pattern_properties() {
            stack.extend(patterns.values());
        }
        if let Some(items) = schema.items.as_deref() {
            stack.push(items);
        }
        if let Some(prefix_items) = schema.prefix_items() {
            stack.extend(prefix_items);
        }
        if let Some(AdditionalProperties::Schema(child)) = &schema.additional_properties {
            stack.push(child);
        }
        for variants in [&schema.all_of, &schema.one_of, &schema.any_of]
            .into_iter()
            .flatten()
        {
            stack.extend(variants);
        }
    }
    seen.len().min(cap + 1)
}

/// Rows an `--inline-schemas` table renders for `roots` without
/// `--schema-depth`, counted up to `cap + 1` so an exponential expansion stops
/// early. Mirrors [`collect_schema_rows`] exactly in that mode: a resolvable
/// `$ref` adds no row of its own and expands its target one level deeper, a
/// reference already on the chain or an unresolvable one is one row, every
/// other schema is one row plus its properties, items and composition
/// variants (and `additionalProperties` when `selected`, as a schema
/// selection renders it), and depth [`SCHEMA_DEPTH_LIMIT`] is one row.
pub(crate) fn inline_row_count<'a>(
    doc: &'a ApiDocumentation,
    roots: impl IntoIterator<Item = &'a Schema>,
    selected: bool,
    cap: usize,
) -> usize {
    let mut counter = InlineRowCounter {
        doc,
        selected,
        cap,
        rows: 0,
        chain: Vec::new(),
        resolved: std::collections::HashMap::new(),
    };
    for root in roots {
        if counter.rows > cap {
            break;
        }
        counter.walk(root, 0);
    }
    counter.rows.min(cap + 1)
}

struct InlineRowCounter<'a> {
    doc: &'a ApiDocumentation,
    selected: bool,
    cap: usize,
    rows: usize,
    /// References being expanded on the current path (`ref_stack`).
    chain: Vec<&'a str>,
    /// Resolution cache: the walk revisits the same references many times.
    resolved: std::collections::HashMap<&'a str, Option<&'a Schema>>,
}

impl<'a> InlineRowCounter<'a> {
    fn walk(&mut self, schema: &'a Schema, depth: usize) {
        if self.rows > self.cap {
            return;
        }
        if depth >= SCHEMA_DEPTH_LIMIT {
            self.rows += 1;
            return;
        }
        if let Some(reference) = schema.reference.as_deref() {
            let doc = self.doc;
            let target = *self
                .resolved
                .entry(reference)
                .or_insert_with(|| resolve_schema_reference(reference, doc));
            match target {
                Some(resolved) if !self.chain.contains(&reference) => {
                    self.chain.push(reference);
                    self.walk(resolved, depth + 1);
                    self.chain.pop();
                }
                _ => self.rows += 1,
            }
            return;
        }
        self.rows += 1;
        if let Some(properties) = &schema.properties {
            for child in properties.values() {
                self.walk(child, depth + 1);
            }
        }
        if let Some(patterns) = schema.pattern_properties() {
            for child in patterns.values() {
                self.walk(child, depth + 1);
            }
        }
        if let Some(items) = schema.items.as_deref() {
            self.walk(items, depth + 1);
        }
        for child in schema.prefix_items().into_iter().flatten() {
            self.walk(child, depth + 1);
        }
        match &schema.additional_properties {
            Some(AdditionalProperties::Bool(_)) => self.rows += 1,
            Some(AdditionalProperties::Schema(child)) if self.selected => {
                self.walk(child, depth + 1);
            }
            _ => {}
        }
        for variants in [&schema.all_of, &schema.one_of, &schema.any_of]
            .into_iter()
            .flatten()
        {
            for variant in variants {
                self.walk(variant, depth + 1);
            }
        }
    }
}

/// Estimated tokens of the "Schema Definitions" entry (heading plus field
/// table) the renderer emits for `reference`, measured by rendering that entry
/// alone with the same configuration. Used by the `--costs` analysis.
///
/// The real section may pick a differently suffixed anchor when schema names
/// collide; the size difference is a few characters.
#[cfg(feature = "cli")]
pub(crate) fn definition_section_tokens(
    doc: &ApiDocumentation,
    config: &DocConfig,
    reference: &str,
    definition_depth: usize,
) -> usize {
    let Some(resolved) = resolve_schema_reference(reference, doc) else {
        return 0;
    };
    let mut ctx = SchemaContext::configured(doc, config, false);
    // Definitions are a linked-mode construct; measuring the hypothetical
    // "read once" cost in inline mode expands links like the linked section
    // would, so force linked rendering regardless of the configured mode.
    ctx.inline = false;
    ctx.protected_depth = 0;
    let name = short_schema_reference(reference);
    ctx.current_schema = Some(name.clone());
    let anchor = ctx.register(reference);

    let mut rows = Vec::new();
    let mut ref_stack = Vec::new();
    collect_schema_rows(
        resolved,
        &name,
        None,
        &mut rows,
        &mut ref_stack,
        definition_depth,
        &mut ctx,
    );

    let mut buffer = Vec::new();
    let _ = writeln!(&mut buffer, "### {name} {{#{anchor}}}");
    let _ = write_rows(&mut buffer, &rows, false);
    // The real section separates each entry from the next with a blank line;
    // without it every DEF row undercounts by one character.
    let _ = writeln!(&mut buffer);
    super::super::estimate_tokens_with(&buffer, config.token_estimator)
}

/// Estimated tokens of one inline expansion of `reference` at a use site (the
/// field rows the expansion renders in place of a single link row), measured
/// with the schema rendered fully inline under the same configuration, cycle
/// guards included. Used by the `--costs` amplification model.
///
/// The measurement expands the schema once at the root, under the schema's own
/// name as the field label, while real expansions happen at each use site's
/// label and depth; the drift is a few characters, though a depth-bounded
/// configuration may truncate the real expansion differently.
///
/// Returns the tokens and whether the expansion was bounded: collection stops
/// one row past [`INLINE_MEASURE_ROW_BUDGET`] (#177), whatever the depth, and
/// an expansion that reached it is measured by its first
/// [`INLINE_MEASURE_ROW_BUDGET`] rows only, so the figure is a lower bound.
#[cfg(feature = "cli")]
pub(crate) fn inline_expansion_tokens(
    doc: &ApiDocumentation,
    config: &DocConfig,
    reference: &str,
) -> (usize, bool) {
    let Some(resolved) = resolve_schema_reference(reference, doc) else {
        return (0, false);
    };
    let mut ctx = SchemaContext::configured(doc, config, false);
    ctx.row_limit = Some(INLINE_MEASURE_ROW_BUDGET + 1);
    ctx.inline = true;
    ctx.protected_depth = 0;
    let name = short_schema_reference(reference);
    ctx.current_schema = Some(name.clone());

    let mut rows = Vec::new();
    let mut ref_stack = Vec::new();
    collect_schema_rows(
        resolved,
        &name,
        None,
        &mut rows,
        &mut ref_stack,
        0,
        &mut ctx,
    );

    let bounded = rows.len() > INLINE_MEASURE_ROW_BUDGET;
    rows.truncate(INLINE_MEASURE_ROW_BUDGET);
    let mut buffer = Vec::new();
    let _ = write_rows(&mut buffer, &rows, false);
    (
        super::super::estimate_tokens_with(&buffer, config.token_estimator),
        bounded,
    )
}
