//! `SchemaContext`: document-level state for schema rendering.

use std::collections::HashSet;

use indexmap::IndexMap;

use crate::models::{
    AdditionalProperties, ApiDocumentation, DocConfig, OperationSelector, Schema, is_proto_source,
};
use crate::utils::{clean_for_id, resolve_schema_reference};

use super::SCHEMA_DEPTH_LIMIT;
use super::labels::{schema_type_label, short_schema_reference};
use super::rows::{Omission, summarize_omissions};

/// The text a schema anchor is derived from: a declared component's bare name,
/// or the whole decoded pointer of a pointer target.
fn anchor_source(reference: &str) -> String {
    match crate::resolve::component_name(reference) {
        Some(name) => name.into_owned(),
        None => match crate::resolve::pointer_segments(reference) {
            Some(segments) => crate::resolve::pointer_text(&segments),
            None => short_schema_reference(reference),
        },
    }
}

/// Observation of one component reference's use sites in a rendered document.
/// Pure observation: recording never changes output bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SchemaUse {
    /// Rendered rows that link (or, in `--inline-schemas` mode, expand) the
    /// referenced schema.
    pub count: usize,
    /// Smallest depth such a row occurred at. Without `--schema-depth` the
    /// Schema Definitions entry always renders at depth 0; with it, entries
    /// render one edge below the shallowest discovered use (see
    /// [`SchemaContext::discover`]).
    pub min_depth: usize,
}

/// Document-level state for schema rendering.
///
/// In the default (linked) mode, each component schema reached through a `$ref`
/// is rendered once in the trailing "Schema Definitions" section and linked from
/// every use site. The context records which references have been seen and the
/// stable anchor assigned to each, in first-encounter order.
pub(crate) struct SchemaContext<'a> {
    pub(super) doc: &'a ApiDocumentation,
    /// When true, expand every `$ref` inline instead of linking (the fully
    /// self-contained mode).
    pub(super) inline: bool,
    /// Reference (e.g. `#/components/schemas/Pet`) -> anchor, in first-seen order.
    pub(super) anchors: IndexMap<String, String>,
    /// Anchors already handed out, so colliding name slugs get a unique suffix.
    pub(super) used_anchors: HashSet<String>,
    /// Split pages link definitions to separate files, never local anchors.
    pub(super) external: bool,
    pub(super) max_depth: Option<usize>,
    pub(super) depths: IndexMap<String, usize>,
    /// Refs that will be emitted in this build (pre-discovered for split/Skill).
    /// Cutoff rows may link only to these or to refs already in `anchors`.
    pub(super) emitted_depths: IndexMap<String, usize>,
    pub(super) source_path: String,
    pub(super) proto_paths: Vec<String>,
    /// Whether `vimanam ...` retrieval commands are emitted.
    pub(super) hints: bool,
    /// Whether retrieval commands include `-I` import-root flags.
    pub(super) proto_enabled: bool,
    pub(super) current_schema: Option<String>,
    /// Active `--schema-field` selector for the subtree being rendered, if any.
    pub(super) active_selector: Option<String>,
    /// Endpoint identity (`METHOD path`) while rendering an operation body.
    pub(super) current_operation: Option<String>,
    pub(super) schema_names: Vec<String>,
    pub(super) schema_fields: Vec<String>,
    pub(super) operation_selector: Option<OperationSelector>,
    pub(super) service_filter: Option<Vec<String>>,
    pub(super) path_filter: Option<String>,
    pub(super) method_filter: Option<Vec<String>>,
    pub(super) method_exceptions: Option<OperationSelector>,
    pub(super) extension_exclusions: Vec<String>,
    pub(super) exclude_deprecated: bool,
    pub(super) selected: bool,
    pub(super) protected_depth: usize,
    /// Omission notices for the render that owns this context; callers print
    /// them only when that render's buffer is actually written.
    pub(super) omissions: Vec<Omission>,
    /// Display label of the synthetic body root being rendered, if any, used
    /// for its own (empty-path) row in omission notices.
    pub(super) body_label: Option<String>,
    /// Depth at which the root currently being rendered (an operation body,
    /// selection, definition, split page or inlined `$ref` target) starts, so
    /// retrieval hints can size `--schema-depth` relative to that root.
    pub(super) root_depth: usize,
    /// Use-site observations per reference, in first-encounter order. Fed to
    /// the `--costs` analysis through the render result.
    pub(super) uses: IndexMap<String, SchemaUse>,
    /// Stop collecting once this many rows exist (`--costs` measurement only;
    /// never set for real output). What was collected is then a subset of the
    /// full expansion, so its size is a lower bound.
    pub(super) row_limit: Option<usize>,
}

impl<'a> SchemaContext<'a> {
    pub(crate) fn new(doc: &'a ApiDocumentation, inline: bool) -> Self {
        Self {
            doc,
            inline,
            anchors: IndexMap::new(),
            used_anchors: HashSet::new(),
            external: false,
            max_depth: None,
            depths: IndexMap::new(),
            emitted_depths: IndexMap::new(),
            source_path: "spec.json".to_string(),
            proto_paths: Vec::new(),
            hints: true,
            proto_enabled: false,
            current_schema: None,
            active_selector: None,
            current_operation: None,
            schema_names: Vec::new(),
            schema_fields: Vec::new(),
            operation_selector: None,
            service_filter: None,
            path_filter: None,
            method_filter: None,
            method_exceptions: None,
            extension_exclusions: Vec::new(),
            exclude_deprecated: false,
            selected: false,
            protected_depth: 0,
            omissions: Vec::new(),
            body_label: None,
            root_depth: 0,
            uses: IndexMap::new(),
            row_limit: None,
        }
    }

    pub(crate) fn configured(
        doc: &'a ApiDocumentation,
        config: &DocConfig,
        external: bool,
    ) -> Self {
        let mut ctx = Self::new(doc, config.inline_schemas);
        ctx.external = external;
        ctx.max_depth = config.schema_depth;
        ctx.source_path = config
            .source_path
            .clone()
            .unwrap_or_else(|| "spec.json".into());
        ctx.proto_paths = config.proto_paths.clone();
        ctx.hints = config.retrieval_hints;
        ctx.proto_enabled = config
            .source_is_proto
            .unwrap_or_else(|| is_proto_source(&ctx.source_path));
        ctx.schema_names = config.schema_names.clone();
        ctx.schema_fields = config.schema_fields.clone();
        ctx.operation_selector = config.operation_selector.clone();
        ctx.service_filter = config.service_filter.clone();
        ctx.path_filter = config.path_filter.clone();
        ctx.method_filter = config.method_filter.clone();
        ctx.method_exceptions = config.method_exceptions.clone();
        ctx.extension_exclusions = config.applied_extension_exclusions.clone();
        ctx.exclude_deprecated = config.exclude_deprecated;
        ctx.selected = !config.schema_names.is_empty() || !config.schema_fields.is_empty();
        ctx
    }

    pub(crate) fn protect_selection_path(&mut self, depth: usize) {
        self.protected_depth = depth;
    }

    pub(crate) fn set_current_schema(&mut self, name: &str) {
        self.current_schema = Some(name.into());
    }

    pub(crate) fn set_active_selector(&mut self, selector: Option<String>) {
        self.active_selector = selector;
    }

    pub(crate) fn set_current_operation(&mut self, operation: Option<String>) {
        self.current_operation = operation;
    }

    /// Pre-discover references from a root so split/Skill pages know which
    /// schemas will actually be emitted before cutoff rows are written.
    pub(crate) fn discover_root(&mut self, schema: &Schema, depth: usize) {
        self.discover(schema, depth);
    }

    /// Seed the set of schemas that will be written elsewhere in this build.
    pub(crate) fn set_emitted_depths(&mut self, depths: IndexMap<String, usize>) {
        self.emitted_depths = depths;
    }

    pub(crate) fn discovered_depths(&self) -> IndexMap<String, usize> {
        self.depths.clone()
    }

    /// Raw omissions, for callers that merge several contexts before
    /// summarizing them with [`summarize_omissions`].
    pub(crate) fn take_omissions(&mut self) -> Vec<Omission> {
        std::mem::take(&mut self.omissions)
    }

    /// This context's omissions as summarized stderr lines.
    pub(crate) fn take_omission_lines(&mut self) -> Vec<String> {
        summarize_omissions(self.take_omissions(), self.hints)
    }

    /// Records one rendered use of `reference`: a linked row (default mode), an
    /// inline expansion (`--inline-schemas`), or a cutoff row that still links.
    /// Observation only; never affects output bytes.
    pub(crate) fn record_use(&mut self, reference: &str, depth: usize) {
        match self.uses.get_mut(reference) {
            Some(entry) => {
                entry.count += 1;
                entry.min_depth = entry.min_depth.min(depth);
            }
            None => {
                self.uses.insert(
                    reference.to_string(),
                    SchemaUse {
                        count: 1,
                        min_depth: depth,
                    },
                );
            }
        }
    }

    /// Use-site observations collected while rendering, in first-encounter order.
    pub(crate) fn schema_uses(&self) -> &IndexMap<String, SchemaUse> {
        &self.uses
    }

    pub(crate) fn references(&self) -> impl Iterator<Item = (&String, usize)> {
        self.anchors
            .keys()
            .map(|reference| (reference, self.depths.get(reference).copied().unwrap_or(0)))
    }

    // Relax the complete reachable reference graph before rendering definitions.
    // A shared schema may first occur through a deeper route; its smallest depth
    // is propagated transitively so rendering order cannot change the result.
    pub(crate) fn discover(&mut self, schema: &Schema, depth: usize) {
        if self
            .max_depth
            .is_some_and(|limit| depth >= limit.max(self.protected_depth))
        {
            return;
        }
        if let Some(reference) = &schema.reference {
            if let Some(resolved) = resolve_schema_reference(reference, self.doc) {
                let next = depth + 1;
                // A pointer target is rendered inline and is not a definition
                // (#167): it is descended into but never registered, so it
                // never reaches the Schema Definitions section. Its depth is
                // still recorded, which bounds the recursion on a cycle.
                let component = crate::resolve::component_name(reference).is_some();
                if self.depths.get(reference).is_none_or(|old| next < *old) {
                    self.depths.insert(reference.clone(), next);
                    if component {
                        self.register(reference);
                    }
                    self.discover(resolved, next);
                }
            }
            return;
        }
        if let Some(properties) = &schema.properties {
            for child in properties.values() {
                self.discover(child, depth + 1);
            }
        }
        if let Some(patterns) = schema.pattern_properties() {
            for child in patterns.values() {
                self.discover(child, depth + 1);
            }
        }
        if let Some(items) = &schema.items {
            self.discover(items, depth + 1);
        }
        for child in schema.prefix_items().into_iter().flatten() {
            self.discover(child, depth + 1);
        }
        if let Some(AdditionalProperties::Schema(child)) = &schema.additional_properties {
            self.discover(child, depth + 1);
        }
        for variants in [&schema.all_of, &schema.one_of, &schema.any_of]
            .into_iter()
            .flatten()
        {
            for child in variants {
                self.discover(child, depth + 1);
            }
        }
    }

    /// Recovery command for a row cut off at `depth`. Under a depth limit the
    /// command carries a bounded `--schema-depth` too, so following it can
    /// never re-trigger an unbounded expansion (#160): a `$ref` re-rooted with
    /// `--schema NAME` shows the next `limit` levels of that schema; a command
    /// that re-renders the same root goes `limit` levels past the cutoff.
    pub(crate) fn retrieval(&self, reference: Option<&str>, depth: usize) -> String {
        let mut command = format!(
            "vimanam {}",
            super::super::split::quote_shell(&self.source_path)
        );
        command.push_str(&super::super::split::proto_path_flags(
            self.proto_enabled,
            &self.proto_paths,
        ));
        let step = self.max_depth.map(|limit| limit.max(1));
        let relative = depth.saturating_sub(self.root_depth);
        let deeper = step
            .map(|step| {
                format!(
                    " --schema-depth {}",
                    (relative + step).min(SCHEMA_DEPTH_LIMIT)
                )
            })
            .unwrap_or_default();

        if let Some(selector) = &self.active_selector {
            command.push_str(&format!(
                " --schema-field {}{deeper}",
                super::super::split::quote_shell(selector)
            ));
            command.push_str(" --no-report");
            return command;
        }

        if let Some(name) = reference.map(short_schema_reference) {
            let rerooted = step
                .map(|step| format!(" --schema-depth {step}"))
                .unwrap_or_default();
            command.push_str(&format!(
                " --schema {}{rerooted}",
                super::super::split::quote_shell(&name)
            ));
            command.push_str(" --no-report");
            return command;
        }

        if let Some(name) = &self.current_schema {
            command.push_str(&format!(
                " --schema {}{deeper}",
                super::super::split::quote_shell(name)
            ));
            command.push_str(" --no-report");
            return command;
        }

        // Inline operation body: reconstruct from the active endpoint and filters.
        self.append_scope_flags(&mut command);
        command.push_str(&format!(
            " --detail full --include-schemas{deeper} --no-report"
        ));
        command
    }

    pub(crate) fn append_scope_flags(&self, command: &mut String) {
        if let Some(selector) = &self.operation_selector {
            for operation in &selector.operations {
                command.push_str(&format!(
                    " --operation {}",
                    super::super::split::quote_shell(&operation.to_string())
                ));
            }
            for id in &selector.operation_ids {
                command.push_str(&format!(
                    " --operation-id {}",
                    super::super::split::quote_shell(id)
                ));
            }
        } else if let Some(operation) = &self.current_operation {
            command.push_str(&format!(
                " --operation {}",
                super::super::split::quote_shell(operation)
            ));
        }
        if let Some(services) = &self.service_filter {
            command.push_str(&format!(
                " --service-filter {}",
                super::super::split::quote_shell(&services.join(","))
            ));
        }
        // A command for the one operation being rendered already names it
        // exactly: with method exceptions in play, dropping the method filter
        // selects the same operation without listing every exception.
        let one_operation = self.operation_selector.is_none() && self.current_operation.is_some();
        if let Some(methods) = &self.method_filter
            && !(one_operation && self.method_exceptions.is_some())
        {
            command.push_str(&format!(
                " --method-filter {}",
                super::super::split::quote_shell(&methods.join(","))
            ));
            for operation in self.method_exceptions.iter().flat_map(|e| &e.operations) {
                command.push_str(&format!(
                    " --include-operation {}",
                    super::super::split::quote_shell(&operation.to_string())
                ));
            }
            for id in self.method_exceptions.iter().flat_map(|e| &e.operation_ids) {
                command.push_str(&format!(
                    " --include-operation-id {}",
                    super::super::split::quote_shell(id)
                ));
            }
        }
        if let Some(path) = &self.path_filter {
            command.push_str(&format!(
                " --path-filter {}",
                super::super::split::quote_shell(path)
            ));
        }
        if self.exclude_deprecated {
            command.push_str(" --exclude-deprecated");
        }
        command.push_str(&super::super::split::exclusion_flags(
            &self.extension_exclusions,
        ));
    }

    /// Link target for a cutoff `$ref` when a fuller artifact will be (or was)
    /// written. Does not invent links to schemas that are not emitted.
    pub(crate) fn cutoff_type_name(&mut self, schema: &Schema, depth: usize) -> String {
        let Some(reference) = schema.reference.as_deref() else {
            return schema_type_label(schema).to_string();
        };
        let linkable =
            self.anchors.contains_key(reference) || self.emitted_depths.contains_key(reference);
        if !linkable {
            return format!("ref {}", short_schema_reference(reference));
        }
        if let Some(&depth) = self.emitted_depths.get(reference) {
            self.depths
                .entry(reference.to_string())
                .and_modify(|old| *old = (*old).min(depth))
                .or_insert(depth);
        }
        let name = short_schema_reference(reference);
        let anchor = self.register(reference);
        self.record_use(reference, depth);
        if self.external {
            format!("[{}]({anchor})", super::super::split::escape(&name))
        } else {
            format!("[{name}](#{anchor})")
        }
    }

    /// The documentation being rendered, for callers that need it alongside the
    /// context (e.g. example resolution).
    pub(crate) fn doc(&self) -> &'a ApiDocumentation {
        self.doc
    }

    /// Registers a component reference for deferred rendering (if not already
    /// seen) and returns its stable, collision-free anchor.
    pub(crate) fn register(&mut self, reference: &str) -> String {
        if let Some(anchor) = self.anchors.get(reference) {
            return anchor.clone();
        }

        if self.external {
            let target = format!(
                "../schemas/{}",
                super::super::split::schema_filename(reference)
            );
            self.anchors.insert(reference.to_string(), target.clone());
            return target;
        }

        // A component keeps its bare-name anchor (byte-identical output for
        // every 2.0/3.0 document); a pointer target derives its anchor from
        // the whole decoded pointer, so `#/$defs/Pet` and
        // `#/components/schemas/Pet` cannot shadow each other's heading (#167).
        let base = format!("schema-{}", clean_for_id(&anchor_source(reference)));
        let mut anchor = base.clone();
        let mut suffix = 2;
        while self.used_anchors.contains(&anchor) {
            anchor = format!("{base}-{suffix}");
            suffix += 1;
        }

        self.used_anchors.insert(anchor.clone());
        self.anchors.insert(reference.to_string(), anchor.clone());
        anchor
    }
}
