//! Operation-level vendor-extension filtering (`--exclude-extension`).
//!
//! Excluding an operation also leaves out the named schemas and services that
//! only excluded operations use (#270), so a public document or changelog never
//! names an internal type. A schema or service no operation used in the first
//! place is not "internal": it stays.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use indexmap::IndexSet;
use serde_json::Value;

use crate::models::{ApiDocumentation, Endpoint, OperationSurface, Service};
use crate::resolve::{DocResolver, pointer_segments, reference_name};
use crate::utils::{lookup_component, percent_decoded};

/// An operation-level vendor-extension filter (`KEY=VALUE`), used to exclude
/// matching OpenAPI operations before rendering or comparing specs
/// (`--exclude-extension`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionFilter {
    /// Extension key (for example `"x-internal"`).
    pub key: String,
    /// Extension value to match.
    pub value: Value,
}

impl ExtensionFilter {
    /// Creates an extension filter matching `key` equal to `value`.
    pub fn new(key: impl Into<String>, value: Value) -> Self {
        Self {
            key: key.into(),
            value,
        }
    }

    /// Parses a `KEY=VALUE` argument. Rejects a missing `=` or invalid `x-*`
    /// vendor-extension key; parses `VALUE` as a JSON scalar (`true`, `false`,
    /// `null`, number, or quoted string), falling back to a plain JSON string
    /// when `VALUE` is not valid scalar JSON.
    pub fn parse(raw: &str) -> Result<Self> {
        let Some((key, raw_value)) = raw.split_once('=') else {
            anyhow::bail!(
                "Invalid --exclude-extension '{raw}': expected KEY=VALUE (for example x-internal=true)"
            );
        };
        crate::contract::validate_extension_name(key)
            .with_context(|| format!("Invalid --exclude-extension '{raw}'"))?;
        let value = match serde_json::from_str::<Value>(raw_value) {
            Ok(v @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_))) => v,
            _ => Value::String(raw_value.to_owned()),
        };
        Ok(Self {
            key: key.to_owned(),
            value,
        })
    }

    /// Whether `endpoint` declares [`Self::key`] with a value equal to [`Self::value`].
    pub fn matches(&self, endpoint: &Endpoint) -> bool {
        endpoint.extensions.get(&self.key) == Some(&self.value)
    }
}

impl std::fmt::Display for ExtensionFilter {
    /// The `KEY=VALUE` spelling, which [`Self::parse`] reads back as an equal
    /// filter.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.value {
            // A plain string is written bare unless that would read back as
            // another JSON scalar (`"true"`, `"1"`).
            Value::String(text)
                if !matches!(
                    serde_json::from_str::<Value>(text),
                    Ok(Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_))
                ) =>
            {
                write!(f, "{}={text}", self.key)
            }
            value => write!(f, "{}={value}", self.key),
        }
    }
}

impl std::str::FromStr for ExtensionFilter {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

/// Returns `doc` without the operations matching `exclude`, and without the
/// named schemas and services that only those operations use.
///
/// `services` is rebuilt in declaration and first-appearance order (matching
/// `parser::extract_services` without the excluded operations), services used
/// only by excluded operations are dropped, and surviving untagged operations
/// get the default service of what is left. Schemas and services that no
/// operation used before the exclusion are kept. Borrows `doc` without cloning
/// when `exclude` is empty.
///
/// To compare two documents use [`exclude_extensions_pair`]: filtering each
/// side alone reports a type as added or removed when it is internal on one
/// side and unused on the other.
pub fn exclude_extensions<'a>(
    doc: &'a ApiDocumentation,
    exclude: &[ExtensionFilter],
) -> Cow<'a, ApiDocumentation> {
    if exclude.is_empty() {
        return Cow::Borrowed(doc);
    }
    exclude_extensions_cached(doc, exclude, &UsageCache::default())
}

/// The usage of one document under one set of filters. Finding it reads the
/// whole source text, so `history`, which filters each document alone and then
/// with both of its neighbours, keeps it.
#[derive(Default)]
pub(crate) struct UsageCache(OnceCell<Box<Usage>>);

/// [`exclude_extensions`], reusing `cache` for every call on the same document
/// and filters.
pub(crate) fn exclude_extensions_cached<'a>(
    doc: &'a ApiDocumentation,
    exclude: &[ExtensionFilter],
    cache: &UsageCache,
) -> Cow<'a, ApiDocumentation> {
    if exclude.is_empty() {
        return Cow::Borrowed(doc);
    }
    let mut filtered = doc.clone();
    exclude_in_place(&mut filtered, exclude, cache);
    Cow::Owned(filtered)
}

/// [`exclude_extensions`] for the two sides of a comparison. A schema or
/// service used only by excluded operations on one side is left out of the
/// other side too, unless an operation that survives there uses it: otherwise
/// deleting an internal operation but not its type would report the type as
/// added.
pub fn exclude_extensions_pair<'a>(
    old: &'a ApiDocumentation,
    new: &'a ApiDocumentation,
    exclude: &[ExtensionFilter],
) -> (Cow<'a, ApiDocumentation>, Cow<'a, ApiDocumentation>) {
    let (old_cache, new_cache) = Default::default();
    exclude_extensions_pair_cached((old, &old_cache), (new, &new_cache), exclude)
}

/// [`exclude_extensions_pair`] with the cache of each document.
pub(crate) fn exclude_extensions_pair_cached<'a>(
    (old, old_cache): (&'a ApiDocumentation, &UsageCache),
    (new, new_cache): (&'a ApiDocumentation, &UsageCache),
    exclude: &[ExtensionFilter],
) -> (Cow<'a, ApiDocumentation>, Cow<'a, ApiDocumentation>) {
    if exclude.is_empty() {
        return (Cow::Borrowed(old), Cow::Borrowed(new));
    }
    let (mut old, mut new) = (old.clone(), new.clone());
    let old_excluded = remove_operations(&mut old, exclude);
    let new_excluded = remove_operations(&mut new, exclude);
    if !old_excluded.is_empty() || !new_excluded.is_empty() {
        let old_usage = old_cache
            .0
            .get_or_init(|| Usage::of(&old, &old_excluded, exclude).into());
        let new_usage = new_cache
            .0
            .get_or_init(|| Usage::of(&new, &new_excluded, exclude).into());
        old_usage.prune(&mut old, Some(new_usage));
        new_usage.prune(&mut new, Some(old_usage));
    }
    attribute_untagged(&mut old);
    attribute_untagged(&mut new);
    (Cow::Owned(old), Cow::Owned(new))
}

/// [`exclude_extensions`] without cloning.
#[cfg(feature = "cli")]
pub(crate) fn exclude_extensions_in_place(doc: &mut ApiDocumentation, exclude: &[ExtensionFilter]) {
    if !exclude.is_empty() {
        exclude_in_place(doc, exclude, &UsageCache::default());
    }
}

fn exclude_in_place(doc: &mut ApiDocumentation, exclude: &[ExtensionFilter], cache: &UsageCache) {
    let excluded = remove_operations(doc, exclude);
    if !excluded.is_empty() {
        let usage = cache
            .0
            .get_or_init(|| Usage::of(doc, &excluded, exclude).into());
        usage.prune(doc, None);
    }
    attribute_untagged(doc);
}

/// Removes and returns the matching operations and rebuilds `services` without
/// them. [`attribute_untagged`] has to follow once `services` is final.
fn remove_operations(doc: &mut ApiDocumentation, exclude: &[ExtensionFilter]) -> Vec<Endpoint> {
    let (excluded, kept) = std::mem::take(&mut doc.endpoints)
        .into_iter()
        .partition(|endpoint| exclude.iter().any(|filter| filter.matches(endpoint)));
    doc.endpoints = kept;

    let mut descriptions: HashMap<&str, &Option<String>> = HashMap::new();
    for service in &doc.services {
        descriptions
            .entry(service.name.as_str())
            .or_insert(&service.description);
    }

    let mut new_services = Vec::new();
    let mut seen: IndexSet<String> = IndexSet::new();

    for service in &doc.services {
        if doc.declared_services.contains(&service.name) && seen.insert(service.name.clone()) {
            new_services.push(service.clone());
        }
    }

    for endpoint in &doc.endpoints {
        if endpoint.untagged {
            continue;
        }
        for tag in &endpoint.services {
            if seen.insert(tag.clone()) {
                new_services.push(Service {
                    name: tag.clone(),
                    description: descriptions
                        .get(tag.as_str())
                        .and_then(|desc| (*desc).clone()),
                });
            }
        }
    }

    doc.services = new_services;
    excluded
}

/// Files untagged operations under the default service, as the parser does: the
/// first service, or `API` in a document that names none.
fn attribute_untagged(doc: &mut ApiDocumentation) {
    if doc.services.is_empty() {
        doc.services.push(Service {
            name: "API".to_string(),
            description: None,
        });
    }
    let default_service = doc.services[0].name.clone();
    for endpoint in &mut doc.endpoints {
        if endpoint.untagged {
            endpoint.services = vec![default_service.clone()];
        }
    }
}

/// Which named schemas and services the operations of one document use, split
/// by whether the operation was excluded.
struct Usage {
    /// Reachable from a surviving operation.
    public_schemas: HashSet<String>,
    /// Reachable from an excluded operation and from nothing else.
    internal_schemas: HashSet<String>,
    /// Services a surviving operation is tagged with.
    public_services: HashSet<String>,
    /// Services only excluded operations are tagged with.
    internal_services: HashSet<String>,
}

impl Usage {
    /// The usage of `doc`, whose operations no longer include `excluded`, the
    /// ones `exclude` matches.
    fn of(doc: &ApiDocumentation, excluded: &[Endpoint], exclude: &[ExtensionFilter]) -> Self {
        let graph = SchemaGraph::new(doc);
        let mut public = graph.endpoint_references(&doc.endpoints);
        let mut internal = graph.endpoint_references(excluded);
        graph.unlisted_references(exclude, &mut public, &mut internal);
        let public_schemas = graph.reachable(public);
        let mut internal_schemas = graph.reachable(internal);
        internal_schemas.retain(|name| !public_schemas.contains(name));
        // A schema no operation reaches is kept, so whatever it references has
        // to stay with it. Only named schemas count: the parser inlines a
        // referenced response, parameter or body into its operation, so no
        // operation reaches that pointer target even when one uses it.
        let unused = doc
            .schemas
            .keys()
            .chain(doc.unparsed_schemas.keys())
            .filter(|name| !public_schemas.contains(*name) && !internal_schemas.contains(*name))
            .cloned()
            .collect();
        let kept_by_unused = graph.reachable(unused);
        internal_schemas.retain(|name| !kept_by_unused.contains(name));

        // An untagged operation did not name the service it was attributed to.
        let tags = |endpoints: &[Endpoint]| -> HashSet<String> {
            endpoints
                .iter()
                .filter(|endpoint| !endpoint.untagged)
                .flat_map(|endpoint| endpoint.services.iter().cloned())
                .collect()
        };
        let public_services = tags(&doc.endpoints);
        let mut internal_services = tags(excluded);
        internal_services.retain(|name| !public_services.contains(name));
        Usage {
            public_schemas,
            internal_schemas,
            public_services,
            internal_services,
        }
    }

    /// Drops what is internal in `doc`, the document this usage describes, or
    /// internal on the `other` side of a comparison and not public here.
    fn prune(&self, doc: &mut ApiDocumentation, other: Option<&Usage>) {
        let keep_schema = |name: &String| {
            !self.internal_schemas.contains(name)
                && (self.public_schemas.contains(name)
                    || !other.is_some_and(|other| other.internal_schemas.contains(name)))
        };
        doc.schemas.retain(|name, _| keep_schema(name));
        doc.unparsed_schemas.retain(|name, _| keep_schema(name));

        let keep_service = |name: &String| {
            !self.internal_services.contains(name)
                && (self.public_services.contains(name)
                    || !other.is_some_and(|other| other.internal_services.contains(name)))
        };
        doc.services.retain(|service| keep_service(&service.name));
        doc.declared_services.retain(keep_service);
    }
}

/// The references between one document's named schemas.
///
/// A reference counts as a use in every spelling a document may use, including
/// those the comparison itself does not resolve: a missed use would drop a
/// public schema, and with it the changes made to it. For the same reason it
/// reads the source text besides the typed document, which has no field for
/// every place a reference can sit.
struct SchemaGraph<'a> {
    resolver: DocResolver<'a>,
    /// The document as written, when it was parsed from text.
    source: Option<Value>,
    /// Schema -> the schemas that extend it, through `allOf` or a `$ref` of
    /// their own.
    children: HashMap<String, Vec<String>>,
    /// Schemas with a `discriminator`, their own or inherited. Without a
    /// `mapping`, it selects any descendant by schema name, so nothing else
    /// links the base to them.
    polymorphic: HashSet<String>,
    /// `$anchor` or `$dynamicAnchor` -> the schemas declaring it.
    anchors: HashMap<String, Vec<String>>,
    /// The last segment of an `$id` -> each `$id` ending in it and the schema
    /// declaring it.
    ids: HashMap<String, Vec<(String, String)>>,
}

impl<'a> SchemaGraph<'a> {
    fn new(doc: &'a ApiDocumentation) -> Self {
        let mut graph = SchemaGraph {
            resolver: DocResolver::for_doc(doc),
            source: doc.source.read(),
            children: HashMap::new(),
            polymorphic: HashSet::new(),
            anchors: HashMap::new(),
            ids: HashMap::new(),
        };
        let (mut anchors, mut ids) = (HashMap::new(), HashMap::new());
        for name in graph.resolver.names() {
            if let Some(value) = graph.resolver.component_rc(name) {
                collect_anchors(&value, name, &mut anchors, &mut ids);
            }
        }
        if let Some(source) = &graph.source {
            source_anchors(source, &mut Vec::new(), &mut anchors, &mut ids);
        }
        graph.anchors = anchors;
        graph.ids = ids;

        for name in graph.resolver.names() {
            let Some(value) = graph.resolver.component_rc(name) else {
                continue;
            };
            let mut parents = Vec::new();
            if graph.inherits(&value, &mut parents) {
                graph.polymorphic.insert(name.clone());
            }
            for parent in parents {
                graph.children.entry(parent).or_default().push(name.clone());
            }
        }
        let mut inheriting: Vec<String> = graph.polymorphic.iter().cloned().collect();
        while let Some(name) = inheriting.pop() {
            for child in graph.children.get(&name).into_iter().flatten() {
                if graph.polymorphic.insert(child.clone()) {
                    inheriting.push(child.clone());
                }
            }
        }
        graph
    }

    /// Collects the schemas `value` extends through its own `$ref` or its
    /// `allOf`, looking through inline members; returns whether it declares a
    /// `discriminator`.
    fn inherits(&self, value: &Value, parents: &mut Vec<String>) -> bool {
        let mut discriminated = value.get("discriminator").is_some();
        if let Some(reference) = value.get("$ref").and_then(Value::as_str) {
            self.name_reference(reference, parents);
        }
        let members = value.get("allOf").and_then(Value::as_array);
        for member in members.into_iter().flatten() {
            discriminated |= self.inherits(member, parents);
        }
        discriminated
    }

    /// Every name reachable from `names`, themselves included.
    ///
    /// A value of a discriminated schema may be any of its descendants. That
    /// holds for a base reached from one of them, too: `PetWithOwner`, which
    /// extends `Pet`, is any kind of `Pet` with an owner. `Cat` extends it the
    /// same way and is one kind, but nothing in a document tells the two apart
    /// for certain, so a hierarchy stays whole.
    fn reachable(&self, mut names: Vec<String>) -> HashSet<String> {
        let mut reached = HashSet::new();
        while let Some(name) = names.pop() {
            if !reached.insert(name.clone()) {
                continue;
            }
            if self.polymorphic.contains(&name) {
                names.extend(self.children.get(&name).into_iter().flatten().cloned());
            }
            if let Some(value) = self.resolver.component_rc(&name) {
                self.collect_references(&value, &mut names);
            }
            // A target outside the named schemas (a response, a header, an
            // inline schema) as written: the typed copy lacks some fields.
            if let Some(value) = self.source_target(&name) {
                self.collect_references(value, &mut names);
            }
        }
        reached
    }

    /// The schema names `endpoints` reference directly, wherever the reference
    /// sits: parameters, bodies, response headers, callbacks or other fields
    /// kept as extensions.
    fn endpoint_references(&self, endpoints: &[Endpoint]) -> Vec<String> {
        let mut names = Vec::new();
        for endpoint in endpoints {
            let parts = [
                serde_json::to_value(&endpoint.parameters),
                serde_json::to_value(&endpoint.responses),
                serde_json::to_value(&endpoint.extensions),
            ];
            for part in parts.iter().flatten() {
                self.collect_references(part, &mut names);
            }
            if let Some(operation) = self.source_operation(endpoint) {
                self.collect_references(operation, &mut names);
            }
        }
        names
    }

    /// `endpoint`'s operation as written: of the path items a `$ref` chain
    /// joins, the first to declare it, as [`crate::utils::resolve_path_item_ref`]
    /// has it. The parameters a path item shares are not part of it: the
    /// endpoint has them, without those it overrides.
    fn source_operation(&self, endpoint: &Endpoint) -> Option<&Value> {
        let (section, key) = match endpoint.surface {
            OperationSurface::Path => ("paths", endpoint.path.as_str()),
            OperationSurface::Webhook => (
                "webhooks",
                endpoint
                    .path
                    .strip_prefix("webhooks/")
                    .unwrap_or(&endpoint.path),
            ),
        };
        let method = endpoint.method.to_ascii_lowercase();
        let source = self.source.as_ref()?;
        let mut item = source.get(section)?.get(key)?;
        let mut seen = HashSet::new();
        loop {
            if let Some(operation) = item.get(&method).filter(|operation| operation.is_object()) {
                return Some(operation);
            }
            let reference = item.get("$ref")?.as_str()?;
            if !seen.insert(reference) {
                return None;
            }
            item = lookup_component(source, reference)?;
        }
    }

    /// Collects what the operations the parsed document does not list use:
    /// OpenAPI 3.2 adds `query` and `additionalOperations` to a path item. The
    /// comparison leaves them out, but not the types they share with others.
    fn unlisted_references(
        &self,
        exclude: &[ExtensionFilter],
        public: &mut Vec<String>,
        internal: &mut Vec<String>,
    ) {
        let Some(source) = &self.source else {
            return;
        };
        let sections = ["paths", "webhooks"].into_iter();
        let items = sections
            .filter_map(|section| source.get(section)?.as_object())
            .flat_map(|items| items.values());
        for item in items {
            // A path item and those its `$ref` chain joins.
            let mut joined = vec![item];
            let mut seen = HashSet::new();
            while let Some(reference) = joined[joined.len() - 1].get("$ref").and_then(Value::as_str)
                && seen.insert(reference)
                && let Some(next) = lookup_component(source, reference)
            {
                joined.push(next);
            }
            let additional = joined
                .iter()
                .filter_map(|item| item.get("additionalOperations")?.as_object())
                .flat_map(|operations| operations.values());
            let operations = joined.iter().filter_map(|item| item.get("query"));
            for operation in operations.chain(additional) {
                let is_excluded = exclude
                    .iter()
                    .any(|filter| operation.get(&filter.key) == Some(&filter.value));
                let names = if is_excluded {
                    &mut *internal
                } else {
                    &mut *public
                };
                self.collect_references(operation, names);
                for parameters in joined.iter().filter_map(|item| item.get("parameters")) {
                    self.collect_references(parameters, names);
                }
            }
        }
    }

    /// What the local pointer `name` (as [`reference_name`] spells it) points
    /// at in the source; `None` for a named schema.
    fn source_target(&self, name: &str) -> Option<&Value> {
        name.starts_with('/')
            .then(|| self.source.as_ref()?.pointer(name))
            .flatten()
    }

    /// Collects what `value` references through `$ref`, `$dynamicRef`, or a
    /// discriminator's `mapping` and `defaultMapping`, whose values are
    /// references or bare schema names.
    fn collect_references(&self, value: &Value, names: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for keyword in ["$ref", "$dynamicRef"] {
                    if let Some(Value::String(reference)) = map.get(keyword) {
                        self.name_reference(reference, names);
                    }
                }
                if let Some(discriminator) = map.get("discriminator") {
                    let mapping = discriminator.get("mapping").and_then(Value::as_object);
                    let targets = mapping.into_iter().flat_map(|mapping| mapping.values());
                    for target in targets
                        .chain(discriminator.get("defaultMapping"))
                        .filter_map(Value::as_str)
                    {
                        self.name_reference(target, names);
                        if !target.starts_with('#') {
                            names.push(target.to_owned());
                        }
                    }
                }
                for child in map.values() {
                    self.collect_references(child, names);
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.collect_references(item, names);
                }
            }
            _ => {}
        }
    }

    /// Adds the schemas `reference` uses. A name written literally wins over
    /// its percent-decoded reading (RFC 6901, section 6), which generators use
    /// for names such as `Page[Item]`.
    fn name_reference(&self, reference: &str, names: &mut Vec<String>) {
        let found = self.referenced_names(reference);
        let declared = |name: &String| {
            self.resolver.component_rc(name).is_some() || self.source_target(name).is_some()
        };
        if !found.iter().any(declared)
            && let Some(decoded) = percent_decoded(reference)
        {
            names.extend(self.referenced_names(&decoded));
        }
        names.extend(found);
    }

    fn referenced_names(&self, reference: &str) -> Vec<String> {
        if let Some(anchor) = reference.strip_prefix('#')
            && !anchor.starts_with('/')
        {
            return self.anchors.get(anchor).cloned().unwrap_or_default();
        }
        // A URI: the `$id` of a schema, with or without a fragment into it.
        if !reference.starts_with('#') {
            let id = reference.split('#').next().unwrap_or_default();
            let segment = last_segment(id);
            // A relative reference is resolved against an enclosing `$id`, and
            // a URI can be spelled in several ways. Matching the last segment
            // finds a superset of what that gives; without one, any may match.
            let declared: Vec<&(String, String)> = if matches!(segment, "" | "." | "..") {
                self.ids.values().flatten().collect()
            } else {
                self.ids.get(segment).into_iter().flatten().collect()
            };
            let exact = !is_relative(id) && declared.iter().any(|(declared, _)| declared == id);
            return declared
                .into_iter()
                .filter(|(declared, _)| !exact || declared == id)
                .map(|(_, name)| name.clone())
                .collect();
        }
        let mut names: Vec<String> = reference_name(reference).into_iter().collect();
        // A pointer into a named schema uses that schema.
        if let Some(segments) = pointer_segments(reference) {
            match segments.as_slice() {
                [root, section, name, _, ..] if root == "components" && section == "schemas" => {
                    names.push(name.clone().into_owned());
                }
                [root, name, _, ..] if root == "definitions" => {
                    names.push(name.clone().into_owned());
                }
                _ => {}
            }
        }
        names
    }
}

fn last_segment(uri: &str) -> &str {
    let path = uri.split('?').next().unwrap_or_default();
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or_default()
}

/// Whether `uri` has no scheme.
fn is_relative(uri: &str) -> bool {
    uri.split(['/', '?', '#'])
        .next()
        .is_none_or(|start| !start.contains(':'))
}

/// Records every anchor and `$id` declared inside schema `name`.
fn collect_anchors(
    value: &Value,
    name: &str,
    anchors: &mut HashMap<String, Vec<String>>,
    ids: &mut HashMap<String, Vec<(String, String)>>,
) {
    record_anchors(value, name, anchors, ids);
    match value {
        Value::Object(map) => {
            for child in map.values() {
                collect_anchors(child, name, anchors, ids);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_anchors(item, name, anchors, ids);
            }
        }
        _ => {}
    }
}

/// Records every anchor and `$id` declared outside the named schemas, under
/// the pointer to the inline schema declaring it. `at` is where `value` is.
fn source_anchors<'v>(
    value: &'v Value,
    at: &mut Vec<Cow<'v, str>>,
    anchors: &mut HashMap<String, Vec<String>>,
    ids: &mut HashMap<String, Vec<(String, String)>>,
) {
    match value {
        Value::Object(map) => {
            if ANCHOR_KEYWORDS
                .iter()
                .any(|keyword| map.contains_key(*keyword))
            {
                let pointer: String = at
                    .iter()
                    .flat_map(|key| ["/".to_owned(), key.replace('~', "~0").replace('/', "~1")])
                    .collect();
                record_anchors(value, &pointer, anchors, ids);
            }
            for (key, child) in map {
                let is_named = match at.as_slice() {
                    [] => key == "definitions",
                    [root] => root == "components" && key == "schemas",
                    _ => false,
                };
                if !is_named {
                    at.push(Cow::Borrowed(key));
                    source_anchors(child, at, anchors, ids);
                    at.pop();
                }
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                at.push(Cow::Owned(index.to_string()));
                source_anchors(item, at, anchors, ids);
                at.pop();
            }
        }
        _ => {}
    }
}

const ANCHOR_KEYWORDS: [&str; 3] = ["$anchor", "$dynamicAnchor", "$id"];

/// Records the anchors and `$id` that `value` itself declares, under `name`.
fn record_anchors(
    value: &Value,
    name: &str,
    anchors: &mut HashMap<String, Vec<String>>,
    ids: &mut HashMap<String, Vec<(String, String)>>,
) {
    let [anchor, dynamic_anchor, id] =
        ANCHOR_KEYWORDS.map(|keyword| value.get(keyword).and_then(Value::as_str));
    for anchor in [anchor, dynamic_anchor].into_iter().flatten() {
        let names = anchors.entry(anchor.to_owned()).or_default();
        names.push(name.to_owned());
    }
    if let Some(id) = id {
        let id = id.trim_end_matches('#');
        let declared = ids.entry(last_segment(id).to_owned()).or_default();
        declared.push((id.to_owned(), name.to_owned()));
    }
}
