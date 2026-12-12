//! `$ref` handling for `diff` (#152, #181).
//!
//! `diff` compares schemas with references as edges:
//! [`PairResolver::localize`] rewrites an old/new pair so that positions where
//! both sides reference a component become edges (compared once per pair by
//! `diff::components`) and a reference met by an inline object is expanded in
//! place, one hop at a time. Fully inlining every reference (the semantics
//! before #181, still available to tests as [`DocResolver::resolve`]) reported
//! a change under a cross-linked cycle once per reference path, which on
//! Stripe meant millions of rows.
//!
//! - each component `Schema` is converted to a `Value` once per document;
//! - [`PairResolver::values_equal`] proves, without resolving anything, that
//!   two schemas resolve to identical values, so unchanged operations skip
//!   comparison entirely, and [`PairResolver::is_stable`] does the same for a
//!   component paired with itself;
//! - [`DocResolver::resolve_shallow`] resolves only the top few JSON levels for
//!   readers (pagination inference) that never look deeper.
//!
//! Expansions inside a walk are deliberately not memoized: the result is an
//! owned tree, so a cache hit still clones the whole subtree, and on OpenAI's
//! spec that made the diff slower and ~40% larger in memory. Whole walks are
//! (#196): `diff::components::Components` and the v2 deprecation pass keep
//! one result per (old, new) schema pair, so the many uses that compare the
//! same pair (a request and its response, each media type, each endpoint
//! sharing a body) share one walk and one [`EXPANSION_BUDGET`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::diff::{FailClosed, ValueChange, diff_set_member, pointer_of, set_member_rewritten};
use crate::models::{AdditionalProperties, ApiDocumentation, Schema, UnparsedSchema};
use crate::utils::decode_json_pointer_token;

/// Maximum number of `$ref` expansions on one chain in
/// [`DocResolver::resolve`]. Termination is already guaranteed by the cycle
/// guard (the expansion stack), so this is purely a size guard against a spec
/// whose acyclic reference chains are absurdly long; plain object and array
/// nesting does not count towards it. Deliberately far above the renderer's
/// nesting cap: the diff must see a change however deep it sits.
pub(crate) const MAX_RESOLVE_DEPTH: usize = 64;

/// One-sided expansions one [`PairResolver::localize`] walk may make (#187
/// review). Cutting where an expanded pair recurs bounds each chain, but not
/// the tree of chains: two reference cycles of lengths `a` and `b` facing
/// each other branch until the pair recurs, about `a·b` levels down, so the
/// walk is exponential in that. Past the budget a one-sided reference is
/// compared as written, which reports its `$ref` added or removed there, and
/// every change at and beneath it fails closed ([`FailClosed::ExpansionCut`]:
/// Review becomes Breaking), so a cut is never silent and never hides a
/// Breaking change from `--fail-on-breaking`. The largest walk on the real
/// specs measured needs far fewer (see `formal/README.md`); RefDiff.lean's
/// `expansionBudget` is the same number.
pub(crate) const EXPANSION_BUDGET: usize = 4096;

/// The component name a schema `$ref` points at, for the two forms the parser
/// collects into `ApiDocumentation::schemas`: `#/components/schemas/Name` and
/// `#/definitions/Name`. `None` for any other reference shape, which never
/// resolves.
fn reference_name(reference: &str) -> Option<String> {
    reference_name_cow(reference).map(std::borrow::Cow::into_owned)
}

/// Borrowed variant of [`reference_name`]: avoids allocating when the pointer
/// token contains no `~` escape (the common case).
fn reference_name_cow(reference: &str) -> Option<std::borrow::Cow<'_, str>> {
    reference
        .strip_prefix("#/components/schemas/")
        .or_else(|| reference.strip_prefix("#/definitions/"))
        .map(decode_json_pointer_token)
}

/// `schema` as JSON, the form every resolution and comparison starts from.
pub(crate) fn schema_json(schema: &Schema) -> Value {
    serde_json::to_value(schema).unwrap_or(Value::Null)
}

/// Whether two [`Schema`] structs have identical field values. Sound
/// sufficient condition for `schema_json(a) == schema_json(b)` without
/// allocating JSON trees; when `false`, callers fall back to serializing so
/// synthetic structs with known keys in `extensions` still match.
pub(crate) fn schemas_identical(a: &Schema, b: &Schema) -> bool {
    let Schema {
        title: a_title,
        description: a_desc,
        schema_type: a_type,
        format: a_format,
        reference: a_ref,
        properties: a_props,
        items: a_items,
        required: a_req,
        all_of: a_all,
        one_of: a_one,
        any_of: a_any,
        enum_values: a_enum,
        nullable: a_null,
        additional_properties: a_add,
        extensions: a_ext,
    } = a;
    let Schema {
        title: b_title,
        description: b_desc,
        schema_type: b_type,
        format: b_format,
        reference: b_ref,
        properties: b_props,
        items: b_items,
        required: b_req,
        all_of: b_all,
        one_of: b_one,
        any_of: b_any,
        enum_values: b_enum,
        nullable: b_null,
        additional_properties: b_add,
        extensions: b_ext,
    } = b;

    a_ref == b_ref
        && a_type == b_type
        && a_format == b_format
        && a_null == b_null
        && a_title == b_title
        && a_desc == b_desc
        && a_req == b_req
        && a_enum == b_enum
        && a_ext == b_ext
        && match (a_items, b_items) {
            (None, None) => true,
            (Some(x), Some(y)) => schemas_identical(x, y),
            _ => false,
        }
        && match (a_add, b_add) {
            (None, None) => true,
            (Some(AdditionalProperties::Bool(x)), Some(AdditionalProperties::Bool(y))) => x == y,
            (Some(AdditionalProperties::Schema(x)), Some(AdditionalProperties::Schema(y))) => {
                schemas_identical(x, y)
            }
            _ => false,
        }
        && schema_slices_identical(a_all.as_deref(), b_all.as_deref())
        && schema_slices_identical(a_one.as_deref(), b_one.as_deref())
        && schema_slices_identical(a_any.as_deref(), b_any.as_deref())
        && schema_maps_identical(a_props.as_ref(), b_props.as_ref())
}

fn schema_slices_identical(a: Option<&[Schema]>, b: Option<&[Schema]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|(xs, ys)| schemas_identical(xs, ys))
        }
        _ => false,
    }
}

fn schema_maps_identical(
    a: Option<&IndexMap<String, Schema>>,
    b: Option<&IndexMap<String, Schema>>,
) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            if x.len() != y.len() {
                return false;
            }
            for (index, ((xk, xv), (yk, yv))) in x.iter().zip(y.iter()).enumerate() {
                if xk == yk {
                    if !schemas_identical(xv, yv) {
                        return false;
                    }
                } else {
                    // Keys reordered: finish with order-independent lookups,
                    // matching `serde_json::Map::eq`.
                    return x
                        .iter()
                        .skip(index)
                        .all(|(k, v)| y.get(k).is_some_and(|yv| schemas_identical(v, yv)));
                }
            }
            true
        }
        _ => false,
    }
}

/// Whether a `$ref` key appears anywhere in `schema` (equivalent to
/// `contains_ref(&schema_json(schema))`, without allocating).
pub(crate) fn schema_contains_ref(schema: &Schema) -> bool {
    let Schema {
        title: _,
        description: _,
        schema_type: _,
        format: _,
        reference,
        properties,
        items,
        required: _,
        all_of,
        one_of,
        any_of,
        enum_values,
        nullable: _,
        additional_properties,
        extensions,
    } = schema;

    reference.is_some()
        || items.as_deref().is_some_and(schema_contains_ref)
        || properties
            .as_ref()
            .is_some_and(|map| map.values().any(schema_contains_ref))
        || all_of
            .as_deref()
            .is_some_and(|items| items.iter().any(schema_contains_ref))
        || one_of
            .as_deref()
            .is_some_and(|items| items.iter().any(schema_contains_ref))
        || any_of
            .as_deref()
            .is_some_and(|items| items.iter().any(schema_contains_ref))
        || matches!(
            additional_properties,
            Some(AdditionalProperties::Schema(s)) if schema_contains_ref(s)
        )
        || enum_values
            .as_deref()
            .is_some_and(|items| items.iter().any(contains_ref))
        || extensions
            .iter()
            .any(|(key, value)| key == "$ref" || contains_ref(value))
}

/// Every `$ref` string anywhere in `schema`.
fn collect_schema_refs<'s>(schema: &'s Schema, out: &mut Vec<&'s str>) {
    let Schema {
        title: _,
        description: _,
        schema_type: _,
        format: _,
        reference,
        properties,
        items,
        required: _,
        all_of,
        one_of,
        any_of,
        enum_values,
        nullable: _,
        additional_properties,
        extensions,
    } = schema;

    if let Some(reference) = reference {
        out.push(reference.as_str());
    }
    if let Some(properties) = properties {
        for child in properties.values() {
            collect_schema_refs(child, out);
        }
    }
    if let Some(items) = items {
        collect_schema_refs(items, out);
    }
    for list in [all_of, one_of, any_of].into_iter().flatten() {
        for item in list {
            collect_schema_refs(item, out);
        }
    }
    if let Some(AdditionalProperties::Schema(extra)) = additional_properties {
        collect_schema_refs(extra, out);
    }
    if let Some(values) = enum_values {
        for value in values {
            collect_refs(value, out);
        }
    }
    for (key, value) in extensions {
        if key == "$ref"
            && let Value::String(reference) = value
        {
            out.push(reference.as_str());
        }
        collect_refs(value, out);
    }
}

/// Whether every component `$ref` inside `schema` resolves to a component not in
/// `unstable`, without heap allocations.
fn schema_refs_all_stable(schema: &Schema, unstable: &HashSet<String>) -> bool {
    let Schema {
        title: _,
        description: _,
        schema_type: _,
        format: _,
        reference,
        properties,
        items,
        required: _,
        all_of,
        one_of,
        any_of,
        enum_values,
        nullable: _,
        additional_properties,
        extensions,
    } = schema;

    if let Some(reference) = reference
        && let Some(name) = reference_name_cow(reference)
        && unstable.contains(&*name)
    {
        return false;
    }
    if let Some(items) = items
        && !schema_refs_all_stable(items, unstable)
    {
        return false;
    }
    if let Some(properties) = properties
        && !properties
            .values()
            .all(|child| schema_refs_all_stable(child, unstable))
    {
        return false;
    }
    for list in [all_of, one_of, any_of].into_iter().flatten() {
        if !list
            .iter()
            .all(|item| schema_refs_all_stable(item, unstable))
        {
            return false;
        }
    }
    if let Some(AdditionalProperties::Schema(extra)) = additional_properties
        && !schema_refs_all_stable(extra, unstable)
    {
        return false;
    }
    if let Some(values) = enum_values
        && !values
            .iter()
            .all(|value| value_refs_all_stable(value, unstable))
    {
        return false;
    }
    for (key, value) in extensions {
        if key == "$ref"
            && let Value::String(reference) = value
            && let Some(name) = reference_name_cow(reference)
            && unstable.contains(&*name)
        {
            return false;
        }
        if !value_refs_all_stable(value, unstable) {
            return false;
        }
    }
    true
}

/// Whether every component `$ref` inside `value` resolves to a component not in
/// `unstable`, without heap allocations.
fn value_refs_all_stable(value: &Value, unstable: &HashSet<String>) -> bool {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.get("$ref")
                && let Some(name) = reference_name_cow(reference)
                && unstable.contains(&*name)
            {
                return false;
            }
            map.values()
                .all(|child| value_refs_all_stable(child, unstable))
        }
        Value::Array(items) => items
            .iter()
            .all(|item| value_refs_all_stable(item, unstable)),
        _ => true,
    }
}

/// Whether a `$ref` object appears anywhere in `value`.
pub(crate) fn contains_ref(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.contains_key("$ref") || map.values().any(contains_ref),
        Value::Array(items) => items.iter().any(contains_ref),
        _ => false,
    }
}

/// `value` as compact JSON with every object's keys sorted: an order of
/// values that does not depend on how they were written.
fn sorted_text(value: &Value) -> String {
    fn sort(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut entries: Vec<(&String, &Value)> = map.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                Value::Object(
                    entries
                        .into_iter()
                        .map(|(key, child)| (key.clone(), sort(child)))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.iter().map(sort).collect()),
            other => other.clone(),
        }
    }
    sort(value).to_string()
}

/// Every `$ref` string anywhere in `value`, in document order.
fn collect_refs<'v>(value: &'v Value, out: &mut Vec<&'v str>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.get("$ref") {
                out.push(reference);
            }
            for child in map.values() {
                collect_refs(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_refs(item, out);
            }
        }
        _ => {}
    }
}

/// Resolves schemas against one document's components, converting each
/// component to a `Value` at most once. Single-threaded (interior mutability
/// via `RefCell`).
pub(crate) struct DocResolver<'a> {
    pub(crate) schemas: &'a IndexMap<String, Schema>,
    /// `definitions` entries that do not deserialise as a `Schema` (#188):
    /// components all the same, as written.
    unparsed: Option<&'a IndexMap<String, UnparsedSchema>>,
    /// Component name -> serialized `Schema` (`None`: not a component).
    components: RefCell<HashMap<String, Option<Rc<Value>>>>,
}

/// The mutable state of one resolution walk.
#[cfg(test)]
struct Walk {
    /// The references being expanded, outermost first.
    stack: Vec<String>,
    /// Objects at this many JSON levels below the root are left as written
    /// (`usize::MAX` for a full resolution).
    max_levels: usize,
}

#[derive(Clone, Copy)]
enum PagNode<'a> {
    Schema(&'a Schema),
    Value(&'a Value),
}

enum PagProps<'a> {
    SchemaMap(&'a IndexMap<String, Schema>),
    Value(&'a Value),
}

impl<'a> PagNode<'a> {
    fn ref_str(self) -> Option<&'a str> {
        match self {
            PagNode::Schema(s) => match s.extensions.get("$ref") {
                Some(Value::String(r)) => Some(r.as_str()),
                Some(_) => None,
                None => s.reference.as_deref(),
            },
            PagNode::Value(v) => v.as_object()?.get("$ref").and_then(Value::as_str),
        }
    }

    fn type_value(self) -> Option<Value> {
        match self {
            PagNode::Schema(s) => s.extensions.get("type").cloned().or_else(|| {
                s.schema_type
                    .as_deref()
                    .map(|t| Value::String(t.to_owned()))
            }),
            PagNode::Value(v) => v.as_object()?.get("type").cloned(),
        }
    }

    fn format_value(self) -> Option<Value> {
        match self {
            PagNode::Schema(s) => s
                .extensions
                .get("format")
                .cloned()
                .or_else(|| s.format.as_deref().map(|f| Value::String(f.to_owned()))),
            PagNode::Value(v) => v.as_object()?.get("format").cloned(),
        }
    }

    fn properties_node(self) -> Option<PagProps<'a>> {
        match self {
            PagNode::Schema(s) => {
                if let Some(v) = s.extensions.get("properties") {
                    Some(PagProps::Value(v))
                } else {
                    s.properties.as_ref().map(PagProps::SchemaMap)
                }
            }
            PagNode::Value(v) => v.as_object()?.get("properties").map(PagProps::Value),
        }
    }
}

enum PagChain<'a> {
    Single(PagNode<'a>),
    Followed(Vec<PagNode<'a>>),
}

impl<'a> PagChain<'a> {
    fn as_slice(&self) -> &[PagNode<'a>] {
        match self {
            PagChain::Single(node) => std::slice::from_ref(node),
            PagChain::Followed(nodes) => nodes.as_slice(),
        }
    }

    fn first_type(&self) -> Option<Value> {
        self.as_slice().iter().find_map(|node| node.type_value())
    }

    fn first_format(&self) -> Option<Value> {
        self.as_slice().iter().find_map(|node| node.format_value())
    }

    fn first_properties(&self) -> Option<PagProps<'a>> {
        self.as_slice()
            .iter()
            .find_map(|node| node.properties_node())
    }
}

impl<'a> DocResolver<'a> {
    pub(crate) fn new(schemas: &'a IndexMap<String, Schema>) -> Self {
        DocResolver {
            schemas,
            unparsed: None,
            components: RefCell::new(HashMap::new()),
        }
    }

    /// The resolver of a whole document: its schemas, plus the `definitions`
    /// entries that do not deserialise as one, kept as written (#188).
    pub(crate) fn for_doc(doc: &'a ApiDocumentation) -> Self {
        DocResolver {
            unparsed: Some(&doc.unparsed_schemas),
            ..DocResolver::new(&doc.schemas)
        }
    }

    /// Component `name` as JSON: the serialized `Schema`, or the entry as
    /// written when it does not deserialise as one.
    fn serialize(&self, name: &str) -> Option<Value> {
        match self.schemas.get(name) {
            Some(schema) => Some(serde_json::to_value(schema).unwrap_or(Value::Null)),
            None => self
                .unparsed
                .and_then(|unparsed| unparsed.get(name))
                .map(|entry| entry.value.clone()),
        }
    }

    /// Pre-populates the component cache with an already-serialized value so
    /// changed components discovered in `PairResolver::with` are serialized once.
    fn cache_component(&self, name: &str, value: Option<Rc<Value>>) {
        self.components.borrow_mut().insert(name.to_string(), value);
    }

    /// Every component name, in document order: the schemas, then the
    /// entries that do not deserialise as one.
    pub(crate) fn names(&self) -> impl Iterator<Item = &'a String> {
        let unparsed = self
            .unparsed
            .into_iter()
            .flat_map(|unparsed| unparsed.keys());
        self.schemas.keys().chain(unparsed)
    }

    /// The position of component `name` in [`Self::names`] (`usize::MAX`
    /// when it is not one).
    pub(crate) fn position(&self, name: &str) -> usize {
        match self.schemas.get_index_of(name) {
            Some(index) => index,
            None => self
                .unparsed
                .and_then(|unparsed| unparsed.get_index_of(name))
                .map_or(usize::MAX, |index| self.schemas.len() + index),
        }
    }

    /// The serialized component `name`, converted once per document.
    pub(crate) fn component_rc(&self, name: &str) -> Option<Rc<Value>> {
        if let Some(cached) = self.components.borrow().get(name) {
            return cached.clone();
        }
        let value = self.serialize(name).map(Rc::new);
        self.components
            .borrow_mut()
            .insert(name.to_string(), value.clone());
        value
    }

    fn target(&self, reference: &str) -> Option<Rc<Value>> {
        self.component_rc(&reference_name(reference)?)
    }

    fn pag_target(&'a self, reference: &str) -> Option<PagNode<'a>> {
        let name = reference_name_cow(reference)?;
        if let Some(schema) = self.schemas.get(&*name) {
            return Some(PagNode::Schema(schema));
        }
        self.unparsed
            .and_then(|unparsed| unparsed.get(&*name))
            .map(|entry| PagNode::Value(&entry.value))
    }

    /// Follows `$ref` hops from `start` under `depth` and cycle `stack`,
    /// returning `(chain, pushed, stopped_early)`. `stopped_early` is true when
    /// the last node still carries an unexpanded `$ref` (cycle, dangling target,
    /// or `MAX_RESOLVE_DEPTH`), matching `DocResolver::expand_ref` leaving
    /// siblings unexpanded there.
    fn follow_pag_refs(
        &'a self,
        start: PagNode<'a>,
        depth: usize,
        stack: &mut Vec<&'a str>,
    ) -> (PagChain<'a>, usize, bool) {
        let Some(first_ref) = start.ref_str() else {
            return (PagChain::Single(start), 0, false);
        };
        if depth >= MAX_RESOLVE_DEPTH || stack.contains(&first_ref) {
            return (PagChain::Single(start), 0, true);
        }
        let Some(first_target) = self.pag_target(first_ref) else {
            return (PagChain::Single(start), 0, true);
        };
        stack.push(first_ref);
        let mut nodes = vec![start, first_target];
        let mut current = first_target;
        let mut pushed = 1;
        let stopped_early = loop {
            let Some(reference) = current.ref_str() else {
                break false;
            };
            if depth + pushed >= MAX_RESOLVE_DEPTH || stack.contains(&reference) {
                break true;
            }
            let Some(target) = self.pag_target(reference) else {
                break true;
            };
            stack.push(reference);
            pushed += 1;
            nodes.push(target);
            current = target;
        };
        (PagChain::Followed(nodes), pushed, stopped_early)
    }

    /// Resolves only the paths pagination inference inspects (root `properties`,
    /// each direct property's `type`/`format`/`properties`, and each grandchild
    /// property's `type`/`format`), avoiding `items`/`allOf` expansion and
    /// full-schema serialization.
    pub(crate) fn resolve_for_pagination(&'a self, schema: &'a Schema) -> Value {
        let mut stack: Vec<&'a str> = Vec::new();
        let (root_chain, root_pushed, root_stopped) =
            self.follow_pag_refs(PagNode::Schema(schema), 0, &mut stack);
        let Some(root_props) = root_chain.first_properties() else {
            stack.truncate(stack.len() - root_pushed);
            return Value::Object(Map::new());
        };
        let depth = root_pushed;
        let resolved_props =
            self.resolve_pag_properties(root_props, depth, !root_stopped, true, &mut stack);
        stack.truncate(stack.len() - root_pushed);
        let mut root = Map::new();
        if let Some(props_map) = resolved_props {
            root.insert("properties".to_string(), Value::Object(props_map));
        }
        Value::Object(root)
    }

    /// Resolves a `properties` map at level 1 (`include_grandchildren = true`)
    /// or level 3 (`include_grandchildren = false`).
    fn resolve_pag_properties(
        &'a self,
        props: PagProps<'a>,
        depth: usize,
        expand_children: bool,
        include_grandchildren: bool,
        stack: &mut Vec<&'a str>,
    ) -> Option<Map<String, Value>> {
        match props {
            PagProps::SchemaMap(map) => {
                let mut out = Map::with_capacity(map.len());
                for (name, child) in map {
                    out.insert(
                        name.clone(),
                        self.resolve_pag_property(
                            PagNode::Schema(child),
                            depth,
                            expand_children,
                            include_grandchildren,
                            stack,
                        ),
                    );
                }
                Some(out)
            }
            PagProps::Value(value) => {
                let (chain, pushed, stopped) = if expand_children {
                    self.follow_pag_refs(PagNode::Value(value), depth, stack)
                } else {
                    (PagChain::Single(PagNode::Value(value)), 0, true)
                };
                let next_expand = expand_children && !stopped;
                let next_depth = depth + pushed;
                let mut out = Map::new();
                let mut any_object = false;
                for &node in chain.as_slice() {
                    match node {
                        PagNode::Schema(s) => {
                            any_object = true;
                            // Rare: a `properties` value `$ref`ed a component `Schema`.
                            let serialized = schema_json(s);
                            if let Value::Object(map) = serialized {
                                for (k, v) in map {
                                    if (next_expand && k == "$ref") || out.contains_key(&k) {
                                        continue;
                                    }
                                    out.insert(
                                        k,
                                        self.resolve_pag_owned_property(
                                            &v,
                                            next_depth,
                                            next_expand,
                                            include_grandchildren,
                                            stack,
                                        ),
                                    );
                                }
                            }
                        }
                        PagNode::Value(Value::Object(map)) => {
                            any_object = true;
                            for (k, v) in map {
                                if (next_expand && k == "$ref") || out.contains_key(k) {
                                    continue;
                                }
                                out.insert(
                                    k.clone(),
                                    self.resolve_pag_property(
                                        PagNode::Value(v),
                                        next_depth,
                                        next_expand,
                                        include_grandchildren,
                                        stack,
                                    ),
                                );
                            }
                        }
                        PagNode::Value(_) => {}
                    }
                }
                stack.truncate(stack.len() - pushed);
                any_object.then_some(out)
            }
        }
    }

    fn resolve_pag_property(
        &'a self,
        node: PagNode<'a>,
        depth: usize,
        expand: bool,
        include_grandchildren: bool,
        stack: &mut Vec<&'a str>,
    ) -> Value {
        let (chain, pushed, stopped) = if expand {
            self.follow_pag_refs(node, depth, stack)
        } else {
            (PagChain::Single(node), 0, true)
        };
        let next_expand = expand && !stopped;
        let next_depth = depth + pushed;
        let mut obj = Map::new();
        if let Some(ty) = chain.first_type() {
            let ty = if include_grandchildren && next_expand && ty.is_object() {
                self.resolve_pag_scalar_value(&ty, next_depth, stack)
            } else {
                ty
            };
            obj.insert("type".to_string(), ty);
        }
        if let Some(fmt) = chain.first_format() {
            let fmt = if include_grandchildren && next_expand && fmt.is_object() {
                self.resolve_pag_scalar_value(&fmt, next_depth, stack)
            } else {
                fmt
            };
            obj.insert("format".to_string(), fmt);
        }
        if include_grandchildren
            && let Some(inner_props) = chain.first_properties()
            && let Some(inner_map) =
                self.resolve_pag_properties(inner_props, next_depth, next_expand, false, stack)
        {
            obj.insert("properties".to_string(), Value::Object(inner_map));
        }
        stack.truncate(stack.len() - pushed);
        Value::Object(obj)
    }

    fn resolve_pag_owned_property(
        &'a self,
        value: &Value,
        depth: usize,
        expand: bool,
        include_grandchildren: bool,
        stack: &mut Vec<&'a str>,
    ) -> Value {
        let Value::Object(map) = value else {
            return Value::Object(Map::new());
        };
        if expand
            && let Some(Value::String(reference)) = map.get("$ref")
            && depth < MAX_RESOLVE_DEPTH
            && !stack.iter().any(|on| *on == reference)
            && let Some(target) = self.pag_target(reference)
        {
            // Keep reference alive for the target chain via borrowed schema/unparsed target.
            let mut obj = Map::new();
            let resolved_target =
                self.resolve_pag_property(target, depth + 1, true, include_grandchildren, stack);
            if let Value::Object(tmap) = resolved_target {
                obj = tmap;
            }
            if let Some(ty) = map.get("type") {
                obj.insert("type".to_string(), ty.clone());
            }
            if let Some(fmt) = map.get("format") {
                obj.insert("format".to_string(), fmt.clone());
            }
            if include_grandchildren && let Some(Value::Object(inner)) = map.get("properties") {
                let mut inner_out = Map::new();
                for (k, v) in inner {
                    inner_out.insert(
                        k.clone(),
                        self.resolve_pag_owned_property(v, depth + 1, true, false, stack),
                    );
                }
                obj.insert("properties".to_string(), Value::Object(inner_out));
            }
            return Value::Object(obj);
        }
        let mut obj = Map::new();
        if let Some(ty) = map.get("type") {
            obj.insert("type".to_string(), ty.clone());
        }
        if let Some(fmt) = map.get("format") {
            obj.insert("format".to_string(), fmt.clone());
        }
        if include_grandchildren && let Some(Value::Object(inner)) = map.get("properties") {
            let mut inner_out = Map::new();
            for (k, v) in inner {
                inner_out.insert(
                    k.clone(),
                    self.resolve_pag_owned_property(v, depth, expand, false, stack),
                );
            }
            obj.insert("properties".to_string(), Value::Object(inner_out));
        }
        Value::Object(obj)
    }

    fn resolve_pag_scalar_value(
        &'a self,
        value: &Value,
        depth: usize,
        stack: &mut Vec<&'a str>,
    ) -> Value {
        let Some(reference) = value
            .as_object()
            .and_then(|m| m.get("$ref"))
            .and_then(Value::as_str)
        else {
            return value.clone();
        };
        if depth >= MAX_RESOLVE_DEPTH || stack.contains(&reference) {
            return value.clone();
        }
        let Some(target) = self.pag_target(reference) else {
            return value.clone();
        };
        let (chain, pushed, _) = self.follow_pag_refs(target, depth + 1, stack);
        let out = match chain.as_slice().last().copied() {
            Some(PagNode::Value(v)) => v.clone(),
            Some(PagNode::Schema(s)) => schema_json(s),
            None => value.clone(),
        };
        stack.truncate(stack.len() - pushed);
        out
    }

    /// Materialises `schema` as a self-contained JSON value with every
    /// component `$ref` replaced by its target, recursively.
    ///
    /// This is the resolved-shape view that `diff` compares: two operations
    /// whose objects are byte-identical still differ here when a shared schema
    /// they reference changed. Resolution rules:
    ///
    /// - An object of the form `{"$ref": r, ...siblings}` is replaced by the
    ///   target of `r`, with any sibling keys merged over it (siblings win).
    /// - A reference already being expanded on the current chain is left as
    ///   the literal `{"$ref": r}` object, so self-referential schemas
    ///   terminate.
    /// - A reference that cannot be resolved is likewise left literal, so two
    ///   specs that are equally unresolved compare equal instead of diverging.
    /// - Expansion stops after [`MAX_RESOLVE_DEPTH`] `$ref` hops on one chain;
    ///   anything beyond is kept as written. Descending plain objects and
    ///   arrays does not consume the budget.
    #[cfg(test)]
    pub(crate) fn resolve(&self, schema: &Schema) -> Value {
        self.resolve_value(&schema_json(schema))
    }

    /// [`Self::resolve`] over an already serialized schema.
    #[cfg(test)]
    pub(crate) fn resolve_value(&self, value: &Value) -> Value {
        let mut walk = Walk {
            stack: Vec::new(),
            max_levels: usize::MAX,
        };
        self.expand(value, 0, 0, &mut walk)
    }

    /// [`Self::resolve`], except that objects `levels` or more JSON levels
    /// below the root are left exactly as written (unresolved). Every object
    /// above that is identical to the full resolution, so a reader that only
    /// inspects keys of objects at depth `< levels` sees the same data.
    #[cfg(test)]
    pub(crate) fn resolve_shallow(&self, schema: &Schema, levels: usize) -> Value {
        let value = schema_json(schema);
        let mut walk = Walk {
            stack: Vec::new(),
            max_levels: levels,
        };
        self.expand(&value, 0, 0, &mut walk)
    }

    /// `depth` counts `$ref` expansions on the current chain; `level` counts
    /// JSON nesting (only consulted by shallow resolution).
    #[cfg(test)]
    fn expand(&self, value: &Value, depth: usize, level: usize, walk: &mut Walk) -> Value {
        match value {
            Value::Object(map) => {
                if level >= walk.max_levels {
                    return value.clone();
                }
                if let Some(Value::String(reference)) = map.get("$ref") {
                    return self.expand_ref(reference, map, depth, level, walk);
                }
                map.iter()
                    .map(|(key, child)| (key.clone(), self.expand(child, depth, level + 1, walk)))
                    .collect::<Map<String, Value>>()
                    .into()
            }
            Value::Array(items) => items
                .iter()
                .map(|item| self.expand(item, depth, level + 1, walk))
                .collect::<Vec<Value>>()
                .into(),
            other => other.clone(),
        }
    }

    #[cfg(test)]
    fn expand_ref(
        &self,
        reference: &str,
        map: &Map<String, Value>,
        depth: usize,
        level: usize,
        walk: &mut Walk,
    ) -> Value {
        if depth >= MAX_RESOLVE_DEPTH || walk.stack.iter().any(|on| on == reference) {
            // Cycle (or an implausibly long chain): keep the pointer as a
            // marker and stop here.
            return Value::Object(map.clone());
        }
        let Some(target) = self.target(reference) else {
            return Value::Object(map.clone());
        };

        walk.stack.push(reference.to_string());
        let resolved = match target.as_ref() {
            // A bare `{"$ref": r}` to an object resolves to the target itself,
            // expanded in place without copying it first.
            target @ Value::Object(_) if map.len() == 1 => {
                self.expand(target, depth + 1, level, walk)
            }
            target => {
                // Start from the target and lay any sibling keys over it.
                let mut merged = match target {
                    Value::Object(target_map) => target_map.clone(),
                    _ => Map::new(),
                };
                for (key, sibling) in map {
                    if key != "$ref" {
                        merged.insert(key.clone(), sibling.clone());
                    }
                }
                self.expand(&Value::Object(merged), depth + 1, level, walk)
            }
        };
        walk.stack.pop();
        resolved
    }
}

/// The resolvers of an old and a new document, plus which component names may
/// resolve differently between them.
pub(crate) struct PairResolver<'a> {
    pub(crate) old: DocResolver<'a>,
    pub(crate) new: DocResolver<'a>,
    /// Component names whose own serialized value differs between the two
    /// documents, or that exist on only one side.
    modified: HashSet<String>,
    /// Component names whose resolved value can differ between the two
    /// documents: present on one side only, serialized differently, or
    /// referencing (transitively) such a name.
    unstable: HashSet<String>,
    /// Walks started ([`Self::localize_with_members`]), so tests can pin how
    /// many walks a diff makes (#196).
    #[cfg(test)]
    pub(crate) walks: std::cell::Cell<usize>,
}

impl<'a> PairResolver<'a> {
    /// The resolvers of two documents' schemas.
    #[cfg(test)]
    pub(crate) fn new(
        old: &'a IndexMap<String, Schema>,
        new: &'a IndexMap<String, Schema>,
    ) -> Self {
        Self::with(DocResolver::new(old), DocResolver::new(new))
    }

    /// The resolvers of two whole documents, including their `definitions`
    /// entries that do not deserialise as a schema (#188).
    pub(crate) fn for_docs(old: &'a ApiDocumentation, new: &'a ApiDocumentation) -> Self {
        Self::with(DocResolver::for_doc(old), DocResolver::for_doc(new))
    }

    fn with(old_resolver: DocResolver<'a>, new_resolver: DocResolver<'a>) -> Self {
        let mut modified = HashSet::new();
        let mut unstable = HashSet::new();
        // Referenced name -> names whose (identical) value references it.
        let mut referrers: HashMap<String, Vec<&str>> = HashMap::new();
        let old_names: HashSet<&String> = old_resolver.names().collect();
        let names = old_resolver
            .names()
            .chain(new_resolver.names().filter(|n| !old_names.contains(n)));
        let mut refs_buf: Vec<&str> = Vec::new();
        for name in names {
            if !old_resolver.declares(name) || !new_resolver.declares(name) {
                modified.insert(name.clone());
                unstable.insert(name.clone());
                continue;
            }
            if let (Some(old_schema), Some(new_schema)) = (
                old_resolver.schemas.get(name),
                new_resolver.schemas.get(name),
            ) && schemas_identical(old_schema, new_schema)
            {
                refs_buf.clear();
                collect_schema_refs(old_schema, &mut refs_buf);
                for &reference in &refs_buf {
                    if let Some(target) = reference_name(reference) {
                        referrers.entry(target).or_default().push(name);
                    }
                }
                continue;
            }
            if let (Some(old_u), Some(new_u)) = (
                old_resolver.unparsed.and_then(|u| u.get(name)),
                new_resolver.unparsed.and_then(|u| u.get(name)),
            ) && !old_resolver.schemas.contains_key(name)
                && !new_resolver.schemas.contains_key(name)
                && old_u.value == new_u.value
            {
                refs_buf.clear();
                collect_refs(&old_u.value, &mut refs_buf);
                for &reference in &refs_buf {
                    if let Some(target) = reference_name(reference) {
                        referrers.entry(target).or_default().push(name);
                    }
                }
                continue;
            }
            match (old_resolver.serialize(name), new_resolver.serialize(name)) {
                (Some(before), Some(after)) if before == after => {
                    let mut refs = Vec::new();
                    collect_refs(&before, &mut refs);
                    for reference in refs {
                        if let Some(target) = reference_name(reference) {
                            referrers.entry(target).or_default().push(name);
                        }
                    }
                }
                (before, after) => {
                    // Cache the already-serialized changed component so later
                    // lookups (localize, Type diff) avoid re-serializing it.
                    if let Some(v) = before {
                        old_resolver.cache_component(name, Some(Rc::new(v)));
                    }
                    if let Some(v) = after {
                        new_resolver.cache_component(name, Some(Rc::new(v)));
                    }
                    modified.insert(name.clone());
                    unstable.insert(name.clone());
                }
            }
        }
        let mut queue: Vec<String> = unstable.iter().cloned().collect();
        while let Some(name) = queue.pop() {
            for &referrer in referrers.get(&name).into_iter().flatten() {
                if unstable.insert(referrer.to_string()) {
                    queue.push(referrer.to_string());
                }
            }
        }

        PairResolver {
            old: old_resolver,
            new: new_resolver,
            modified,
            unstable,
            #[cfg(test)]
            walks: std::cell::Cell::new(0),
        }
    }

    /// Whether component `name`'s own serialized value differs between the two
    /// documents (or exists on one side only).
    pub(crate) fn is_component_modified(&self, name: &str) -> bool {
        self.modified.contains(name)
    }

    /// Whether the serialized schemas `before` (resolved against the old
    /// document) and `after` (against the new one) are guaranteed to resolve to identical values: they
    /// serialize identically and every reference they contain resolves to a
    /// component that is identical on both sides, transitively. Resolution is
    /// a function of the value and the referenced components alone, so the
    /// resolved values are then equal and any comparison of them is empty.
    /// `false` means only "not proven".
    pub(crate) fn values_equal(&self, before: &Value, after: &Value) -> bool {
        before == after && value_refs_all_stable(before, &self.unstable)
    }

    /// Zero-allocation fast-path variant of [`Self::values_equal`] directly over
    /// `&Schema`, falling back to serialization only when `schemas_identical` is
    /// false.
    pub(crate) fn schemas_equal(&self, old: &Schema, new: &Schema) -> bool {
        if schemas_identical(old, new) {
            return schema_refs_all_stable(old, &self.unstable);
        }
        self.values_equal(&schema_json(old), &schema_json(new))
    }

    /// Returns `None` without serializing when `old` and `new` provably resolve
    /// identically; otherwise serializes each schema once and returns them.
    pub(crate) fn serialize_if_unequal(
        &self,
        old: &Schema,
        new: &Schema,
    ) -> Option<(Value, Value)> {
        if schemas_identical(old, new) && schema_refs_all_stable(old, &self.unstable) {
            return None;
        }
        let (before, after) = (schema_json(old), schema_json(new));
        if self.values_equal(&before, &after) {
            return None;
        }
        Some((before, after))
    }

    /// `old` resolved against the old document and `new` against the new
    /// one, or `None` when [`Self::values_equal`] proves they resolve
    /// identically. Each root is serialized once for both steps.
    #[cfg(test)]
    pub(crate) fn resolve_pair(&self, old: &Schema, new: &Schema) -> Option<(Value, Value)> {
        let (before, after) = (schema_json(old), schema_json(new));
        if self.values_equal(&before, &after) {
            return None;
        }
        Some((
            self.old.resolve_value(&before),
            self.new.resolve_value(&after),
        ))
    }
}

// ── refs as edges (#181) ────────────────────────────────────────────────────

/// A `$ref` on the old side and one on the new side at the same position,
/// each to a component its own document declares: `diff` compares each pair
/// of target names once, instead of inlining both targets at every position
/// that reaches them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RefEdge {
    /// Old and new component names: the pair's identity.
    pub(crate) names: (String, String),
    /// The top-level key of the walked schema under which the reference
    /// sits, or `None` when the walked schema itself is the reference (an
    /// alias). A mask on the way into that schema hides edges under a masked
    /// key.
    pub(crate) at: Option<String>,
    /// The overlay: keys other than annotations that sit beside `$ref` on
    /// either side, sorted. Resolution lays them over the target, so they are
    /// compared at the reference with their effective values, and a change
    /// in the target under one of them is invisible through this edge.
    /// Empty almost always.
    pub(crate) mask: Vec<String>,
    /// Whether the reference sits at or beneath a `not` keyword of the
    /// walked schema. `not` reverses every compatibility direction, so a
    /// change reached through it is Review, as one written under it is.
    pub(crate) negated: bool,
}

/// Keys whose values canonicalisation drops from a schema object; refs under
/// them are left as written.
const ANNOTATIONS: [&str; 5] = ["description", "title", "example", "examples", "deprecated"];

/// The schema-grammar role of a node while [`PairResolver::localize`] walks
/// it: the grammar `diff_values` and the severity table read (`value::Node`),
/// plus annotations.
///
/// Only a schema position treats a `$ref` object as a reference (an edge, or
/// a one-sided expansion). Outside the grammar (`default`, `const`, `enum`
/// and `required` members, `if`/`then`/`else`, `prefixItems`, tuple `items`,
/// `$defs`, `dependentSchemas`, unknown keywords, ...) a reference is not a
/// schema use the table can rate (#186): each side is inlined there as
/// [`DocResolver::resolve`] would, and compared as plain JSON at the use (or
/// the component) that holds it, where every change is Review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A schema object (`Node::Schema`).
    Schema,
    /// A `properties`-like map or an `allOf`-like list: children are schemas
    /// (`Node::PropertyMap`, `Node::SchemaList`); the container itself is
    /// never a reference.
    Container,
    /// Outside the grammar (`Node::Opaque`): inlined.
    Value,
    /// A `required`/`enum` set (`Node::Set`): its members are values, kept
    /// as written; a member written the same on both sides that holds a
    /// reference is inlined per side and compared inside the member.
    Set,
    /// An annotation of a schema object: left as written (canonicalisation
    /// drops it).
    Annotation,
}

impl Role {
    fn child(self, key: &str) -> Role {
        match self {
            Role::Schema => match key {
                "properties" | "patternProperties" | "allOf" | "oneOf" | "anyOf" => Role::Container,
                "items" | "additionalProperties" | "not" => Role::Schema,
                "required" | "enum" => Role::Set,
                _ if key.starts_with("x-") || ANNOTATIONS.contains(&key) => Role::Annotation,
                _ => Role::Value,
            },
            Role::Container => Role::Schema,
            Role::Set => Role::Value,
            Role::Value | Role::Annotation => self,
        }
    }
}

/// The component a `{"$ref": ...}` object names, when the reference has one of
/// the two component forms.
fn component_ref(map: &Map<String, Value>) -> Option<String> {
    match map.get("$ref") {
        Some(Value::String(reference)) => reference_name(reference),
        _ => None,
    }
}

/// The keys beside `$ref` that change the merged schema (anything but
/// annotations): [`DocResolver::resolve`] lays them over the target.
fn overlay_keys(map: &Map<String, Value>) -> impl Iterator<Item = &String> {
    map.keys().filter(|key| {
        *key != "$ref" && !key.starts_with("x-") && !ANNOTATIONS.contains(&key.as_str())
    })
}

impl LocalWalk<'_> {
    /// Whether a one-sided expansion may be made here, counting it if so:
    /// refused once [`MAX_RESOLVE_DEPTH`] expansions are on the chain or the
    /// walk has made [`EXPANSION_BUDGET`] of them. The walk visits objects key
    /// by key in key order, arrays by index, depth first, so where the budget
    /// runs out does not depend on how a spec orders its keys.
    fn spend(&mut self) -> bool {
        if self.chain.len() >= MAX_RESOLVE_DEPTH || self.expansions >= EXPANSION_BUDGET {
            return false;
        }
        self.expansions += 1;
        true
    }

    /// Changes at and beneath the current position fail closed, for
    /// `reason` (RefDiff.lean's `closeAt`).
    fn close(&mut self, reason: FailClosed) {
        self.closed.push((pointer_of(&self.path), reason));
    }
}

/// The regions one walk closed, indexed by pointer, so that finding the
/// region over a change looks up only the change pointer's ancestors.
///
/// Each ancestor is looked up by a hash of its bytes carried along the
/// pointer, so one lookup is linear in the pointer's length rather than
/// hashing every prefix afresh, which on the deep pointers of a cut walk was
/// quadratic (#196). A hash hit is confirmed by comparing the region's
/// pointer, so a collision never attributes a region to a change.
pub(crate) struct ClosedRegions {
    /// Prefix hash of a region pointer -> the regions with that hash:
    /// (pointer, the order it was first closed in, its reason).
    by_hash: HashMap<u64, Vec<(String, usize, FailClosed)>>,
}

/// FNV-1a over bytes, resumable: `prefix_hash(state, b)` continues the hash
/// of the bytes before `b`.
const PREFIX_HASH_SEED: u64 = 0xcbf2_9ce4_8422_2325;

#[cfg(test)]
thread_local! {
    /// Puts every region in one bucket ([`bucket_of`]), so tests reach the
    /// pointer comparison that confirms a hash hit.
    static ONE_BUCKET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The bucket a region whose pointer hashes to `state` is kept in.
fn bucket_of(state: u64) -> u64 {
    #[cfg(test)]
    if ONE_BUCKET.with(std::cell::Cell::get) {
        return 0;
    }
    state
}

fn prefix_hash(mut state: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        state ^= u64::from(*byte);
        state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
    state
}

impl ClosedRegions {
    /// The regions a walk recorded, in the order it closed them.
    pub(crate) fn new(closed: Vec<(String, FailClosed)>) -> Self {
        let mut by_hash: HashMap<u64, Vec<(String, usize, FailClosed)>> = HashMap::new();
        for (order, (pointer, reason)) in closed.into_iter().enumerate() {
            let bucket = by_hash
                .entry(bucket_of(prefix_hash(PREFIX_HASH_SEED, pointer.as_bytes())))
                .or_default();
            // The first close of a pointer is the one that counts.
            if !bucket.iter().any(|(known, ..)| *known == pointer) {
                bucket.push((pointer, order, reason));
            }
        }
        ClosedRegions { by_hash }
    }

    /// The reason a change at `pointer` fails closed: of the regions at or
    /// above it (whole tokens: `/a` covers `/a/b`, not `/ab`), the one
    /// closed first.
    pub(crate) fn at(&self, pointer: &str) -> Option<FailClosed> {
        if self.by_hash.is_empty() {
            return None;
        }
        // The root, then each prefix ending before a `/`, then the pointer.
        let ends = std::iter::once(0)
            .chain(
                pointer
                    .match_indices('/')
                    .map(|(index, _)| index)
                    .filter(|&i| i > 0),
            )
            .chain(std::iter::once(pointer.len()));
        let (mut state, mut hashed) = (PREFIX_HASH_SEED, 0);
        let mut first: Option<(usize, FailClosed)> = None;
        for end in ends {
            state = prefix_hash(state, &pointer.as_bytes()[hashed..end]);
            hashed = end;
            let Some(bucket) = self.by_hash.get(&bucket_of(state)) else {
                continue;
            };
            let prefix = &pointer[..end];
            if let Some((_, order, reason)) = bucket.iter().find(|(known, ..)| known == prefix)
                && first.is_none_or(|(best, _)| *order < best)
            {
                first = Some((*order, *reason));
            }
        }
        first.map(|(_, reason)| reason)
    }
}

/// One entry of [`LocalWalk::chain`].
struct Expansion {
    path: Vec<String>,
    old: Rc<Value>,
    new: Rc<Value>,
}

/// The mutable state of one [`PairResolver::localize`] walk.
struct LocalWalk<'w> {
    /// The value pairs one-sided expansions produced on the current chain,
    /// each with the path it was produced at (#187). The walk is a function
    /// of the pair it compares, so meeting one again means the rest repeats.
    chain: Vec<Expansion>,
    /// One-sided expansions made so far ([`EXPANSION_BUDGET`]).
    expansions: usize,
    /// Where changes fail closed at and beneath, as JSON pointers from the
    /// walked schema, and why (RefDiff.lean's `Out.closed`).
    closed: &'w mut Vec<(String, FailClosed)>,
    /// JSON depth below the walked schema, and the top-level key the walk is
    /// under (see [`RefEdge::at`]).
    depth: usize,
    top: Option<String>,
    /// Whether the walk is at or beneath a schema `not` keyword.
    negated: bool,
    edges: &'w mut Vec<RefEdge>,
    /// The decoded tokens from the walked schema to the current node.
    path: Vec<String>,
    /// Changes inside `required`/`enum` members that hold references (see
    /// [`Role::Set`]), at pointers from the walked schema.
    members: &'w mut Vec<ValueChange>,
}

impl DocResolver<'_> {
    /// The serialized component `name` (declared: edges only ever name
    /// declared components), or `Null`, shared without cloning.
    pub(crate) fn component_value_rc(&self, name: &str) -> Rc<Value> {
        self.component_rc(name)
            .unwrap_or_else(|| Rc::new(Value::Null))
    }

    /// The value resolution gives `key` at the top of component `name`: its
    /// own key, else, while the component is a `$ref` to another declared
    /// component (whose siblings win, as in [`Self::resolve`]), that
    /// component's, hop by hop. `None` when no hop has it, or at a cycle,
    /// an undeclared target or [`MAX_RESOLVE_DEPTH`] hops, where resolution
    /// leaves the reference literal.
    fn resolved_key(&self, name: &str, key: &str) -> Option<Value> {
        let mut seen = vec![name.to_string()];
        let mut current = self.component_rc(name)?;
        loop {
            if let Some(value) = current.get(key) {
                return Some(value.clone());
            }
            let next = component_ref(current.as_object()?)?;
            if !self.declares(&next) || seen.contains(&next) || seen.len() > MAX_RESOLVE_DEPTH {
                return None;
            }
            seen.push(next.clone());
            current = self.component_rc(&next)?;
        }
    }

    /// Whether component `name` is a `definitions` entry that does not
    /// deserialise as a schema (#188).
    pub(crate) fn is_unparsed(&self, name: &str) -> bool {
        !self.schemas.contains_key(name)
            && self
                .unparsed
                .is_some_and(|unparsed| unparsed.contains_key(name))
    }

    /// Whether this document declares component `name`.
    fn declares(&self, name: &str) -> bool {
        self.schemas.contains_key(name)
            || self
                .unparsed
                .is_some_and(|unparsed| unparsed.contains_key(name))
    }

    /// The `$ref` object `map` with its target laid under it, exactly as
    /// [`Self::resolve`] expands one hop (siblings win), or `None` when it is
    /// unresolvable, its component already on `stack`, or past
    /// [`MAX_RESOLVE_DEPTH`]. On `Some`, the component name is pushed onto
    /// `stack` for the caller to pop.
    fn expand_once(&self, map: &Map<String, Value>, stack: &mut Vec<String>) -> Option<Value> {
        let name = component_ref(map)?;
        if stack.len() >= MAX_RESOLVE_DEPTH || stack.contains(&name) {
            return None;
        }
        let expanded = self.merge_target(map)?;
        stack.push(name);
        Some(expanded)
    }

    /// The `$ref` object `map` with its target laid under it, exactly as
    /// [`Self::resolve`] expands one hop (siblings win), or `None` when it is
    /// unresolvable.
    fn merge_target(&self, map: &Map<String, Value>) -> Option<Value> {
        let Some(Value::String(reference)) = map.get("$ref") else {
            return None;
        };
        let target = self.target(reference)?;
        Some(match target.as_ref() {
            // A bare reference is its target, whatever its JSON type (a
            // `definitions` entry kept as written can be `5`, #188), as
            // RefDiff.lean's `merge t []` is.
            target if map.len() == 1 => target.clone(),
            target => {
                let mut merged = match target {
                    Value::Object(target_map) => target_map.clone(),
                    _ => Map::new(),
                };
                for (key, sibling) in map {
                    if key != "$ref" {
                        merged.insert(key.clone(), sibling.clone());
                    }
                }
                Value::Object(merged)
            }
        })
    }
}

impl DocResolver<'_> {
    /// `value` with every component reference replaced by its target (siblings
    /// merged over it), recursively, as [`Self::resolve`] expands them; a
    /// component already on `stack` (by name), or past [`MAX_RESOLVE_DEPTH`]
    /// of them, stays the object as written. What [`PairResolver::localize`]
    /// compares outside the schema grammar (#186).
    fn inline(&self, value: &Value, stack: &mut Vec<String>) -> Value {
        match value {
            Value::Object(map) => {
                if component_ref(map).is_some_and(|name| self.declares(&name)) {
                    match self.expand_once(map, stack) {
                        Some(expanded) => {
                            let out = self.inline(&expanded, stack);
                            stack.pop();
                            out
                        }
                        None => value.clone(),
                    }
                } else {
                    map.iter()
                        .map(|(key, child)| (key.clone(), self.inline(child, stack)))
                        .collect::<Map<String, Value>>()
                        .into()
                }
            }
            Value::Array(items) => items
                .iter()
                .map(|item| self.inline(item, stack))
                .collect::<Vec<Value>>()
                .into(),
            other => other.clone(),
        }
    }
}

impl PairResolver<'_> {
    /// Whether component `name` provably resolves identically in both
    /// documents (it is declared, unchanged, and reaches only such
    /// components). A `(name, name)` edge to it can produce no change.
    pub(crate) fn is_stable(&self, name: &str) -> bool {
        !self.unstable.contains(name)
    }

    /// For an unmodified component paired with itself (`old == new`), extracts
    /// every relevant `(target, target)` edge `localize(value, value)` would
    /// record in identical walk order and returns `true` when
    /// `localize(value, value)` is guaranteed to return equal `(left, right)`.
    /// Returns `false` if any `Role::Value` or `Role::Set` node holds an
    /// unstable `$ref` or any `$ref` is declared on only one side, signaling
    /// the caller to fall back to full `localize`.
    pub(crate) fn direct_self_edges(&self, value: &Value, out: &mut Vec<String>) -> bool {
        self.direct_self_edges_node(value, Role::Schema, out)
    }

    fn direct_self_edges_node(&self, value: &Value, role: Role, out: &mut Vec<String>) -> bool {
        match role {
            Role::Annotation => true,
            Role::Value | Role::Set => value_refs_all_stable(value, &self.unstable),
            Role::Container => match value {
                Value::Object(map) => {
                    let mut keys: Vec<&String> = map.keys().collect();
                    keys.sort_unstable();
                    keys.into_iter()
                        .all(|key| self.direct_self_edges_node(&map[key], Role::Schema, out))
                }
                Value::Array(items) => items
                    .iter()
                    .all(|item| self.direct_self_edges_node(item, Role::Schema, out)),
                _ => true,
            },
            Role::Schema => match value {
                Value::Object(map) => {
                    let mut skip_ref = false;
                    if let Some(name) = component_ref(map) {
                        let old_has = self.old.declares(&name);
                        let new_has = self.new.declares(&name);
                        if old_has != new_has {
                            return false;
                        }
                        if old_has {
                            if !self.is_stable(&name) {
                                out.push(name);
                            }
                            skip_ref = true;
                        }
                    }
                    let mut keys: Vec<&String> = map
                        .keys()
                        .filter(|key| !(skip_ref && *key == "$ref"))
                        .collect();
                    keys.sort_unstable();
                    keys.into_iter()
                        .all(|key| self.direct_self_edges_node(&map[key], role.child(key), out))
                }
                Value::Array(items) => {
                    let child = role.child("");
                    items
                        .iter()
                        .all(|item| self.direct_self_edges_node(item, child, out))
                }
                _ => true,
            },
        }
    }

    /// Rewrites two serialized schemas (`old` from the old document, `new`
    /// from the new one) for a comparison that treats references as edges.
    ///
    /// Walking both in parallel, wherever both sides hold a component `$ref`
    /// whose target its own document declares, the pair of target names is
    /// appended to `edges` and `$ref` is dropped from both sides; the caller
    /// compares the targets once per pair. Siblings other than annotations
    /// override the target in resolution, so they form an overlay: each such
    /// key (from either side) is compared here with its effective value (the
    /// sibling, else the target's own) and recorded as the edge's mask (see
    /// [`RefEdge`]); annotation siblings are compared as written. Where only
    /// one side holds a component `$ref` and the other is a plain object,
    /// that reference is expanded in place (as [`DocResolver::resolve`]
    /// would) and the walk continues into it, so a schema moving between
    /// inline and referenced form is compared field by field; the inline side
    /// shrinks at every step, so this terminates. Only schema positions of the
    /// grammar the severity table reads hold references; outside it (see
    /// [`Role`]) both sides are inlined in full and no edge is recorded (#186).
    /// Everything else, including subtrees present on one side only and
    /// references under annotation keywords, is kept as written. Key order is
    /// preserved, and a value without component refs is returned unchanged.
    ///
    /// A `required`/`enum` member is a value: the sets are kept as written,
    /// and for each member written the same on both sides that holds a
    /// reference, the two sides' inlined forms are compared inside the member
    /// and the changes appended to `members` (#186); comparing the returned
    /// values reports nothing there.
    pub(crate) fn localize_with_members(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
        members: &mut Vec<ValueChange>,
        closed: &mut Vec<(String, FailClosed)>,
    ) -> (Value, Value) {
        #[cfg(test)]
        self.walks.set(self.walks.get() + 1);
        let mut walk = LocalWalk {
            chain: Vec::new(),
            expansions: 0,
            closed,
            depth: 0,
            top: None,
            negated: false,
            edges,
            path: Vec::new(),
            members,
        };
        self.local(old, new, Role::Schema, &mut walk)
    }

    /// [`Self::localize_with_members`], for callers that only need the
    /// localized values.
    pub(crate) fn localize(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
    ) -> (Value, Value) {
        self.localize_with_members(old, new, edges, &mut Vec::new(), &mut Vec::new())
    }

    /// Two `required`/`enum` sets whose members are values (#186), returning
    /// the new set to compare. A member written the same on both sides that
    /// holds a reference is compared inside the member. A member only the old
    /// side writes is paired with the first unpaired member only the new side
    /// writes (both in the order of their key-sorted JSON text) when either
    /// holds a reference and both inline to equal JSON values (nothing dropped
    /// or sorted: a member is a value): the member was rewritten (retargeted to an
    /// identical component, inlined or extracted), which is one change of the
    /// member, and the new member is replaced by the old one in the returned
    /// set so that the set comparison does not report it added and removed.
    /// Every other member is left to the set comparison.
    fn set_members(&self, before: &[Value], after: &[Value], walk: &mut LocalWalk) -> Vec<Value> {
        // Sets without references (almost all) need none of this.
        if !(before.iter().any(contains_ref) || after.iter().any(contains_ref)) {
            return after.to_vec();
        }
        let pointer = pointer_of(&walk.path);
        let mut seen: Vec<&Value> = Vec::new();
        for member in before.iter().filter(|member| contains_ref(member)) {
            if seen.contains(&member) || !after.contains(member) {
                continue;
            }
            seen.push(member);
            if self.values_equal(member, member) {
                continue;
            }
            let old = self.old.inline(member, &mut Vec::new());
            let new = self.new.inline(member, &mut Vec::new());
            diff_set_member(&pointer, member, &old, &new, walk.members);
        }

        fn only<'v>(these: &'v [Value], those: &[Value]) -> Vec<&'v Value> {
            let mut out: Vec<&Value> = Vec::new();
            for member in these {
                if !those.contains(member) && !out.contains(&member) {
                    out.push(member);
                }
            }
            out
        }
        // Paired in the order of their JSON text with sorted keys, so the
        // pairing does not depend on how either side orders its set.
        fn by_text(mut members: Vec<&Value>) -> Vec<&Value> {
            members.sort_by_cached_key(|member| sorted_text(member));
            members
        }
        let (old_only, new_only) = (by_text(only(before, after)), by_text(only(after, before)));
        // Members are values: compared as inlined JSON, with nothing dropped
        // or sorted (schema canonicalisation would drop `description` and
        // sort nested sets, which are part of a value).
        let new_inlined: Vec<Value> = new_only
            .iter()
            .map(|member| self.new.inline(member, &mut Vec::new()))
            .collect();
        let mut used = vec![false; new_only.len()];
        let mut rewritten: Vec<(&Value, &Value)> = Vec::new();
        for old in old_only {
            let old_inlined = self.old.inline(old, &mut Vec::new());
            let found = (0..new_only.len()).find(|&index| {
                !used[index]
                    && (contains_ref(old) || contains_ref(new_only[index]))
                    && new_inlined[index] == old_inlined
            });
            if let Some(index) = found {
                used[index] = true;
                walk.members
                    .push(set_member_rewritten(&pointer, old, new_only[index]));
                rewritten.push((new_only[index], old));
            }
        }
        after
            .iter()
            .map(|member| {
                rewritten
                    .iter()
                    .find(|(new, _)| *new == member)
                    .map_or_else(|| member.clone(), |(_, old)| (*old).clone())
            })
            .collect()
    }

    fn local(&self, old: &Value, new: &Value, role: Role, walk: &mut LocalWalk) -> (Value, Value) {
        match role {
            Role::Annotation => return (old.clone(), new.clone()),
            Role::Set if old.is_array() && new.is_array() => {
                if self.values_equal(old, new) {
                    return (old.clone(), new.clone());
                }
                if let (Value::Array(before), Value::Array(after)) = (old, new) {
                    let after = self.set_members(before, after, walk);
                    return (old.clone(), Value::Array(after));
                }
                return (old.clone(), new.clone());
            }
            Role::Value | Role::Set => {
                // Equal values over unchanged components inline identically.
                if self.values_equal(old, new) {
                    return (old.clone(), new.clone());
                }
                return (
                    self.old.inline(old, &mut Vec::new()),
                    self.new.inline(new, &mut Vec::new()),
                );
            }
            Role::Schema | Role::Container => {}
        }
        match (old, new) {
            (Value::Object(before), Value::Object(after)) if role == Role::Container => {
                self.local_maps(before, after, role, walk)
            }
            (Value::Object(before), Value::Object(after)) => {
                // Only a reference whose own document declares its target is
                // a component reference; an undeclared one stays as written,
                // exactly as resolution leaves it.
                let old_ref = component_ref(before).filter(|name| self.old.declares(name));
                let new_ref = component_ref(after).filter(|name| self.new.declares(name));
                match (old_ref, new_ref) {
                    (Some(a), Some(b)) => {
                        // The overlay: keys beside `$ref` that override the
                        // target are compared here with their effective
                        // values (the sibling's, else the target's), and the
                        // edge masks them; annotation siblings stay as they
                        // are; `$ref` itself is the edge.
                        let mut mask: Vec<String> = overlay_keys(before)
                            .chain(overlay_keys(after))
                            .cloned()
                            .collect();
                        mask.sort();
                        mask.dedup();
                        let effective =
                            |map: &Map<String, Value>, doc: &DocResolver, target: &str| {
                                let mut out: Map<String, Value> = map
                                    .iter()
                                    .filter(|(key, _)| *key != "$ref")
                                    .map(|(key, value)| (key.clone(), value.clone()))
                                    .collect();
                                for key in &mask {
                                    if !out.contains_key(key)
                                        && let Some(value) = doc.resolved_key(target, key)
                                    {
                                        out.insert(key.clone(), value);
                                    }
                                }
                                out
                            };
                        let old_effective = effective(before, &self.old, &a);
                        let new_effective = effective(after, &self.new, &b);
                        let at = (walk.depth > 0).then(|| walk.top.clone()).flatten();
                        walk.edges.push(RefEdge {
                            names: (a, b),
                            at,
                            mask,
                            negated: walk.negated,
                        });
                        self.local_maps(&old_effective, &new_effective, role, walk)
                    }
                    // Refused past the cap or the budget (`spend`): compared
                    // as written, and changes there fail closed. Expanding a
                    // `definitions` entry kept as written (#188) fails closed
                    // beneath it too.
                    (Some(name), None) => {
                        if !walk.spend() {
                            walk.close(FailClosed::ExpansionCut);
                            return self.local_maps(before, after, role, walk);
                        }
                        if self.old.is_unparsed(&name) {
                            walk.close(FailClosed::UnparsedDefinition);
                        }
                        match self.old.merge_target(before) {
                            Some(expanded) => self.expanded(expanded, new.clone(), role, walk),
                            None => self.local_maps(before, after, role, walk),
                        }
                    }
                    (None, Some(name)) => {
                        if !walk.spend() {
                            walk.close(FailClosed::ExpansionCut);
                            return self.local_maps(before, after, role, walk);
                        }
                        if self.new.is_unparsed(&name) {
                            walk.close(FailClosed::UnparsedDefinition);
                        }
                        match self.new.merge_target(after) {
                            Some(expanded) => self.expanded(old.clone(), expanded, role, walk),
                            None => self.local_maps(before, after, role, walk),
                        }
                    }
                    (None, None) => self.local_maps(before, after, role, walk),
                }
            }
            (Value::Array(before), Value::Array(after)) => {
                let common = before.len().min(after.len());
                let child = role.child("");
                let (mut left, mut right) = (Vec::new(), Vec::new());
                walk.depth += 1;
                for index in 0..common {
                    walk.path.push(index.to_string());
                    let (a, b) = self.local(&before[index], &after[index], child, walk);
                    walk.path.pop();
                    left.push(a);
                    right.push(b);
                }
                walk.depth -= 1;
                left.extend(before[common..].iter().cloned());
                right.extend(after[common..].iter().cloned());
                (Value::Array(left), Value::Array(right))
            }
            _ => (old.clone(), new.clone()),
        }
    }

    /// Continues after a one-sided expansion produced `(old, new)` (#187).
    /// The walk is a function of the pair it compares, so a pair already on
    /// the chain repeats: deeper down, the rest repeats periodically and
    /// nothing more is reported (both sides come back equal); at the same
    /// path it is an alias loop (`X = {"$ref": X, ...}`) that expansion
    /// makes no progress on, whose value is the fixpoint, the merged
    /// siblings without `$ref`. Cutting on a component *name* instead
    /// compared a literal `$ref` with the other side's expansion, hiding
    /// changes beneath it and inventing some for a recursive component
    /// unrolled inline.
    fn expanded(&self, old: Value, new: Value, role: Role, walk: &mut LocalWalk) -> (Value, Value) {
        let seen = walk
            .chain
            .iter()
            .rposition(|entry| *entry.old == old && *entry.new == new);
        match seen {
            None => {
                let (old, new) = (Rc::new(old), Rc::new(new));
                walk.chain.push(Expansion {
                    path: walk.path.clone(),
                    old: Rc::clone(&old),
                    new: Rc::clone(&new),
                });
                let out = self.local(&old, &new, role, walk);
                walk.chain.pop();
                out
            }
            Some(index) if walk.chain[index].path == walk.path => {
                let fixpoint = |map: &Value, doc: &DocResolver| -> Map<String, Value> {
                    let Value::Object(map) = map else {
                        return Map::new();
                    };
                    let declared = component_ref(map).is_some_and(|name| doc.declares(&name));
                    map.iter()
                        .filter(|(key, _)| !declared || *key != "$ref")
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                };
                let (before, after) = (fixpoint(&old, &self.old), fixpoint(&new, &self.new));
                self.local_maps(&before, &after, role, walk)
            }
            Some(_) => (Value::Null, Value::Null),
        }
    }

    fn local_maps(
        &self,
        before: &Map<String, Value>,
        after: &Map<String, Value>,
        role: Role,
        walk: &mut LocalWalk,
    ) -> (Value, Value) {
        // Shared keys are walked in key order, whatever order either side
        // writes them in: the expansion budget is spent in walk order, and
        // the reference model walks the same way. The results keep each
        // side's own key order.
        let mut keys: Vec<&String> = before
            .keys()
            .filter(|key| after.contains_key(*key))
            .collect();
        keys.sort_unstable();
        let mut walked: HashMap<&str, (Value, Value)> = HashMap::with_capacity(keys.len());
        let outer_top = walk.top.clone();
        for key in keys {
            let (old_child, new_child) = (&before[key.as_str()], &after[key.as_str()]);
            if walk.depth == 0 {
                walk.top = Some(key.clone());
            }
            // The same grammar `under_not` walks: a `not` keyword of a schema
            // object (never a property named `not`).
            let outer_negated = walk.negated;
            walk.negated |= role == Role::Schema && key == "not";
            walk.depth += 1;
            walk.path.push(key.clone());
            let pair = self.local(old_child, new_child, role.child(key), walk);
            walk.path.pop();
            walk.depth -= 1;
            walk.negated = outer_negated;
            walked.insert(key.as_str(), pair);
        }
        walk.top = outer_top;
        let mut shared: HashMap<&str, Value> = HashMap::with_capacity(walked.len());
        let mut left = Map::new();
        for (key, old_child) in before {
            match walked.remove(key.as_str()) {
                Some((a, b)) => {
                    left.insert(key.clone(), a);
                    shared.insert(key.as_str(), b);
                }
                None => {
                    left.insert(key.clone(), old_child.clone());
                }
            }
        }
        let right = after
            .iter()
            .map(|(key, new_child)| {
                let value = shared
                    .remove(key.as_str())
                    .unwrap_or_else(|| new_child.clone());
                (key.clone(), value)
            })
            .collect();
        (Value::Object(left), Value::Object(right))
    }
}

#[cfg(test)]
mod tests {
    use super::{DocResolver, MAX_RESOLVE_DEPTH, PairResolver};

    /// The proof as callers use it: `resolve_pair` declines to resolve.
    fn proven_equal(pair: &PairResolver, old: &Schema, new: &Schema) -> bool {
        pair.resolve_pair(old, new).is_none()
    }
    use crate::models::Schema;
    use indexmap::IndexMap;
    use serde_json::{Value, json};

    fn schemas(entries: &[(&str, Value)]) -> IndexMap<String, Schema> {
        entries
            .iter()
            .map(|(name, value)| {
                let schema = serde_json::from_value(value.clone()).expect("valid schema");
                ((*name).to_string(), schema)
            })
            .collect()
    }

    fn schema(value: Value) -> Schema {
        serde_json::from_value(value).expect("valid schema")
    }

    fn reference(name: &str) -> Value {
        json!({"$ref": format!("#/components/schemas/{name}")})
    }

    /// A -> B -> C, plus a self-referential Node and an unrelated Other.
    fn graph(c_type: &str) -> IndexMap<String, Schema> {
        schemas(&[
            (
                "A",
                json!({"type": "object", "properties": {"b": reference("B")}}),
            ),
            ("B", json!({"type": "array", "items": reference("C")})),
            ("C", json!({"type": c_type})),
            (
                "Node",
                json!({"type": "object", "properties": {"next": reference("Node")}}),
            ),
            ("Other", json!({"type": "string"})),
        ])
    }

    #[test]
    fn proof_proves_unchanged_closures_equal() {
        let (old, new) = (graph("string"), graph("string"));
        let pair = PairResolver::new(&old, &new);
        for root in [
            reference("A"),
            reference("Node"),
            json!({"type": "integer"}),
        ] {
            assert!(proven_equal(&pair, &schema(root.clone()), &schema(root)));
        }
        // A reference that resolves on neither side stays literal on both.
        let dangling = schema(reference("Missing"));
        assert!(proven_equal(&pair, &dangling, &dangling));
    }

    #[test]
    fn proof_rejects_a_transitively_changed_reference() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        assert!(!proven_equal(
            &pair,
            &schema(reference("A")),
            &schema(reference("A"))
        ));
        assert!(!proven_equal(
            &pair,
            &schema(reference("B")),
            &schema(reference("B"))
        ));
        // Components that cannot reach C are still provably equal.
        assert!(proven_equal(
            &pair,
            &schema(reference("Node")),
            &schema(reference("Node"))
        ));
        assert!(proven_equal(
            &pair,
            &schema(reference("Other")),
            &schema(reference("Other"))
        ));
        // And the proof only ever claims equality the resolver confirms.
        let resolved = |resolver: &DocResolver| resolver.resolve(&schema(reference("A")));
        assert_ne!(resolved(&pair.old), resolved(&pair.new));
    }

    #[test]
    fn proof_rejects_differing_roots_and_one_sided_components() {
        let old = graph("string");
        let mut new = graph("string");
        new.shift_remove("Other");
        let pair = PairResolver::new(&old, &new);
        assert!(!proven_equal(
            &pair,
            &schema(reference("Other")),
            &schema(reference("Other"))
        ));
        assert!(!proven_equal(
            &pair,
            &schema(json!({"type": "string"})),
            &schema(json!({"type": "integer"}))
        ));
    }

    #[test]
    fn proof_propagates_changes_around_cycles() {
        let cycle = |leaf: &str| {
            schemas(&[
                (
                    "P",
                    json!({"type": "object", "properties": {"q": reference("Q")}}),
                ),
                (
                    "Q",
                    json!({"type": "object", "properties": {"p": reference("P"), "leaf": reference("Leaf")}}),
                ),
                ("Leaf", json!({"type": leaf})),
            ])
        };
        let (old, new) = (cycle("string"), cycle("boolean"));
        let pair = PairResolver::new(&old, &new);
        assert!(!proven_equal(
            &pair,
            &schema(reference("P")),
            &schema(reference("P"))
        ));
        let unchanged = cycle("string");
        let pair = PairResolver::new(&old, &unchanged);
        assert!(proven_equal(
            &pair,
            &schema(reference("P")),
            &schema(reference("P"))
        ));
    }

    #[test]
    fn shallow_resolution_matches_full_resolution_above_the_cut() {
        let docs = graph("string");
        let resolver = DocResolver::new(&docs);
        let root = schema(json!({"type": "object", "properties": {"a": reference("A")}}));
        let full = resolver.resolve(&root);
        // Level 0 root, 1 `properties`, 2 the resolved A, 3 A's `properties`,
        // 4 the `b` property: objects from level 4 down stay as written.
        let shallow = resolver.resolve_shallow(&root, 4);
        assert_eq!(
            shallow["properties"]["a"]["type"],
            full["properties"]["a"]["type"]
        );
        assert_eq!(
            shallow["properties"]["a"]["properties"]["b"],
            reference("B")
        );
        assert_eq!(
            full["properties"]["a"]["properties"]["b"]["items"]["type"],
            "string"
        );
        assert_eq!(resolver.resolve_shallow(&root, usize::MAX), full);
    }

    #[test]
    fn bare_and_sibling_refs_resolve_as_merges() {
        let docs = graph("string");
        let resolver = DocResolver::new(&docs);
        let bare = resolver.resolve(&schema(reference("C")));
        assert_eq!(bare, json!({"type": "string"}));
        let mut with_sibling = reference("C");
        with_sibling["nullable"] = json!(true);
        let merged = resolver.resolve(&schema(with_sibling));
        assert_eq!(merged["type"], "string");
        assert_eq!(merged["nullable"], true);
    }

    // ── localize (#181) ──────────────────────────────────────────────────

    fn localized(
        pair: &PairResolver,
        old: Value,
        new: Value,
    ) -> (Value, Value, Vec<(String, String)>) {
        let mut edges = Vec::new();
        let (old, new) = pair.localize(&old, &new, &mut edges);
        (old, new, edges.into_iter().map(|edge| edge.names).collect())
    }

    #[test]
    fn localize_leaves_ref_free_values_untouched() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let before = json!({"type": "object", "properties": {"z": {"type": "string"}, "a": {"enum": [2, 1]}}});
        let after = json!({"properties": {"a": {"enum": [1]}, "y": {}}, "type": "array"});
        let (left, right, edges) = localized(&pair, before.clone(), after.clone());
        assert!(edges.is_empty());
        // Byte for byte, key order included.
        assert_eq!(left.to_string(), before.to_string());
        assert_eq!(right.to_string(), after.to_string());
    }

    #[test]
    fn localize_turns_ref_pairs_into_edges_and_keeps_siblings() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let mut sibling = reference("B");
        sibling["description"] = json!("annotations do not override the target");
        let (left, right, edges) = localized(
            &pair,
            json!({"properties": {"a": reference("A"), "b": sibling, "o": reference("Other")}}),
            json!({"properties": {"a": reference("A"), "b": reference("B"), "o": reference("Node")}}),
        );
        assert_eq!(
            edges,
            vec![
                ("A".to_string(), "A".to_string()),
                ("B".to_string(), "B".to_string()),
                ("Other".to_string(), "Node".to_string()),
            ]
        );
        assert_eq!(
            left,
            json!({"properties": {"a": {}, "b": {"description": "annotations do not override the target"}, "o": {}}})
        );
        assert_eq!(right, json!({"properties": {"a": {}, "b": {}, "o": {}}}));
        // A changed component is never expanded at the use site.
        assert!(!pair.is_stable("A") && !pair.is_stable("C") && pair.is_stable("Other"));
    }

    #[test]
    fn localize_expands_one_sided_refs_against_inline_schemas() {
        let (old, new) = (graph("string"), graph("string"));
        let pair = PairResolver::new(&old, &new);
        // Old references A; new inlines A's shape with a changed `b`: A is
        // expanded in place, and its own `b` reference meets the inline
        // object, so B is expanded too, down to the C edge.
        let (left, right, edges) = localized(
            &pair,
            reference("A"),
            json!({"type": "object", "properties": {"b": {"type": "array", "items": reference("C"), "minItems": 1}}}),
        );
        assert_eq!(edges, vec![("C".to_string(), "C".to_string())]);
        assert_eq!(
            left,
            json!({"type": "object", "properties": {"b": {"type": "array", "items": {}}}})
        );
        assert_eq!(
            right,
            json!({"type": "object", "properties": {"b": {"type": "array", "items": {}, "minItems": 1}}})
        );
        // A reference with nothing to compare against stays as written.
        let (left, right, edges) = localized(&pair, reference("A"), json!(true));
        assert!(edges.is_empty());
        assert_eq!((left, right), (reference("A"), json!(true)));
    }

    #[test]
    fn localize_overlays_siblings_that_override_the_target() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        // `C` changed type, but this use pins `type` itself: the overlay
        // compares the effective `type` here (equal) and masks it on the edge.
        let mut pinned = reference("C");
        pinned["type"] = json!("string");
        let mut edges = Vec::new();
        let (left, right) = pair.localize(&pinned, &pinned, &mut edges);
        assert_eq!(
            (left, right),
            (json!({"type": "string"}), json!({"type": "string"}))
        );
        assert_eq!(
            edges,
            vec![super::RefEdge {
                names: ("C".into(), "C".into()),
                at: None,
                mask: vec!["type".into()],
                negated: false,
            }]
        );
        // A sibling on one side only compares against the other side's
        // target value of that key (here: absent).
        let mut nullable = reference("A");
        nullable["nullable"] = json!(true);
        let wrapped = |value: Value| json!({"properties": {"a": value}});
        let mut edges = Vec::new();
        let (left, right) = pair.localize(&wrapped(reference("A")), &wrapped(nullable), &mut edges);
        assert_eq!(left, json!({"properties": {"a": {}}}));
        assert_eq!(right, json!({"properties": {"a": {"nullable": true}}}));
        assert_eq!(edges[0].at.as_deref(), Some("properties"));
        assert_eq!(edges[0].mask, vec!["nullable".to_string()]);
    }

    #[test]
    fn localize_stops_on_cycles_and_keeps_dangling_refs_literal() {
        let docs = schemas(&[("Loop", reference("Loop"))]);
        let pair = PairResolver::new(&docs, &docs);
        // Expanding Loop yields Loop again at the same path, an alias loop
        // expansion makes no progress on: its value is the fixpoint, the
        // siblings without `$ref` (none here).
        let (left, right, edges) = localized(&pair, reference("Loop"), json!({"type": "object"}));
        assert!(edges.is_empty());
        assert_eq!(left, json!({}));
        assert_eq!(right, json!({"type": "object"}));
        // Neither target exists: compared as written, so a retarget shows.
        let (left, right, edges) = localized(&pair, reference("Gone"), reference("Missing"));
        assert!(edges.is_empty());
        assert_eq!((left, right), (reference("Gone"), reference("Missing")));
    }

    #[test]
    fn closed_regions_cover_whole_tokens_and_keep_the_first_closed() {
        check_closed_regions();
    }

    /// The same lookups with every region in one hash bucket, as if every
    /// pointer collided: a hit counts only when the region's pointer is the
    /// prefix looked up.
    #[test]
    fn closed_regions_confirm_hash_hits_by_pointer() {
        super::ONE_BUCKET.with(|one| one.set(true));
        let result = std::panic::catch_unwind(check_closed_regions);
        super::ONE_BUCKET.with(|one| one.set(false));
        result.expect("lookups with every region in one bucket");
    }

    fn check_closed_regions() {
        use super::ClosedRegions;
        use crate::diff::FailClosed::{ExpansionCut, UnparsedDefinition};

        let none = ClosedRegions::new(Vec::new());
        assert_eq!(none.at("/a"), None);

        let regions = ClosedRegions::new(vec![
            ("/a/b".into(), UnparsedDefinition),
            ("/a".into(), ExpansionCut),
            // Closing a pointer again keeps its first reason.
            ("/a/b".into(), ExpansionCut),
            ("/x~1y".into(), ExpansionCut),
        ]);
        // At and beneath a region, by whole tokens only.
        assert_eq!(regions.at("/a"), Some(ExpansionCut));
        assert_eq!(regions.at("/ab"), None);
        assert_eq!(regions.at("/a/c"), Some(ExpansionCut));
        // `/a/b` and `/a` both cover it; `/a/b` was closed first.
        assert_eq!(regions.at("/a/b"), Some(UnparsedDefinition));
        assert_eq!(regions.at("/a/b/c/d"), Some(UnparsedDefinition));
        assert_eq!(regions.at("/a/bc"), Some(ExpansionCut));
        assert_eq!(regions.at("/x~1y/z"), Some(ExpansionCut));
        assert_eq!(regions.at("/x"), None);
        assert_eq!(regions.at(""), None);
        // The root region covers everything.
        let root = ClosedRegions::new(vec![
            ("/q".into(), UnparsedDefinition),
            (String::new(), ExpansionCut),
        ]);
        assert_eq!(root.at(""), Some(ExpansionCut));
        assert_eq!(root.at("/q/r"), Some(UnparsedDefinition));
        assert_eq!(root.at("/r"), Some(ExpansionCut));
    }

    /// A lookup is linear in the pointer (#196): hashing every ancestor
    /// prefix afresh made it quadratic, which on a cut walk's thousands of
    /// pointers 64 references deep dominated the diff. 200 lookups of a
    /// 20,000-segment (130 KB) pointer hash 26 MB linearly; quadratically
    /// each lookup hashes 1.3 GB, so the quadratic lookup trips the bound
    /// within a few lookups.
    #[test]
    fn closed_regions_lookup_is_linear_in_the_pointer() {
        use super::ClosedRegions;
        use crate::diff::FailClosed::ExpansionCut;

        let deep: String = "/properties/p".repeat(10_000);
        let regions = ClosedRegions::new(vec![(format!("{deep}/x"), ExpansionCut)]);
        let started = std::time::Instant::now();
        for _ in 0..200 {
            assert_eq!(regions.at(&deep), None);
            assert!(
                started.elapsed() < std::time::Duration::from_secs(20),
                "{:?}",
                started.elapsed()
            );
        }
        assert_eq!(regions.at(&format!("{deep}/x/y")), Some(ExpansionCut));
    }

    #[test]
    fn localize_cuts_one_sided_expansion_on_a_recurring_pair_not_a_name() {
        // #187: `B` is recursive through `data`; the new side unrolls it
        // once. Expansion continues past the second `B` (a name already
        // expanded) because the compared pair is new, and both sides meet as
        // references below, which is an edge, not a literal `$ref`.
        let b = json!({"type": "object", "properties": {"data": reference("B")}});
        let docs = schemas(&[("B", b)]);
        let pair = PairResolver::new(&docs, &docs);
        let unrolled = json!({"type": "object", "properties": {"data":
            {"type": "object", "properties": {"data": reference("B")}}}});
        let (left, right, edges) = localized(&pair, reference("B"), unrolled.clone());
        assert_eq!(left, right);
        assert_eq!(edges.len(), 1);
    }

    #[test]
    fn closed_regions_cover_their_subtree_only() {
        use super::ClosedRegions;
        use crate::diff::FailClosed;
        let first = ClosedRegions::new(vec![(
            "/properties/a".to_string(),
            FailClosed::ExpansionCut,
        )]);
        assert_eq!(first.at("/properties/a"), Some(FailClosed::ExpansionCut));
        assert_eq!(
            first.at("/properties/a/type"),
            Some(FailClosed::ExpansionCut)
        );
        assert_eq!(first.at("/properties/ab"), None);
        assert_eq!(first.at("/properties"), None);
        assert_eq!(first.at(""), None);
        // The root covers everything; of several regions over a change, the
        // one closed first wins, wherever it sits.
        let both = ClosedRegions::new(vec![
            ("/properties/a".to_string(), FailClosed::ExpansionCut),
            ("".to_string(), FailClosed::UnparsedDefinition),
        ]);
        assert_eq!(
            both.at("/properties/ab"),
            Some(FailClosed::UnparsedDefinition)
        );
        assert_eq!(both.at("/properties/a/x"), Some(FailClosed::ExpansionCut));
        let root_first = ClosedRegions::new(vec![
            ("".to_string(), FailClosed::UnparsedDefinition),
            ("/properties/a".to_string(), FailClosed::ExpansionCut),
        ]);
        assert_eq!(
            root_first.at("/properties/a/x"),
            Some(FailClosed::UnparsedDefinition)
        );
        assert_eq!(ClosedRegions::new(Vec::new()).at("/x"), None);
    }

    #[test]
    fn localize_bounds_one_sided_expansion_chains() {
        // A chain longer than the cap, met by an inline schema at the bottom:
        // past MAX_RESOLVE_DEPTH expansions the reference is compared as
        // written, so the work stays bounded.
        let entries: Vec<(String, Value)> = (0..=MAX_RESOLVE_DEPTH + 1)
            .map(|i| (format!("L{i}"), reference(&format!("L{}", i + 1))))
            .collect();
        let entries: Vec<(&str, Value)> = entries
            .iter()
            .map(|(n, v)| (n.as_str(), v.clone()))
            .collect();
        let docs = schemas(&entries);
        let pair = PairResolver::new(&docs, &docs);
        let (left, _, edges) = localized(&pair, reference("L0"), json!({"type": "string"}));
        assert!(edges.is_empty());
        assert_eq!(left, reference(&format!("L{MAX_RESOLVE_DEPTH}")));
    }

    #[test]
    fn localize_leaves_refs_under_annotations_alone() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let value =
            json!({"type": "object", "example": reference("A"), "x-sample": reference("A")});
        let (left, right, edges) = localized(&pair, value.clone(), value.clone());
        assert!(edges.is_empty());
        assert_eq!((left, right), (value.clone(), value));
    }

    /// #186: outside the schema grammar a reference is not an edge; each side
    /// is inlined in full (cycles cut by name), as resolution would.
    #[test]
    fn localize_inlines_refs_outside_the_schema_grammar() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let value = json!({
            "type": "object",
            "properties": {"a": reference("A")},
            "default": reference("C"),
            "if": reference("B"),
            "prefixItems": [reference("C")],
            "$defs": {"d": {"not": reference("C")}},
            "enum": [reference("C")],
            "const": reference("Node"),
        });
        let mut members = Vec::new();
        let mut raw_edges = Vec::new();
        pair.localize_with_members(
            &value,
            &value,
            &mut raw_edges,
            &mut members,
            &mut Vec::new(),
        );
        assert_eq!(
            members
                .iter()
                .map(|change| change.pointer.as_str())
                .collect::<Vec<_>>(),
            [r##"/enum/{"$ref":"#~1components~1schemas~1C"}/type"##]
        );
        let (left, right, edges) = localized(&pair, value.clone(), value);
        // Only the `properties` use is an edge.
        assert_eq!(edges, [("A".to_string(), "A".to_string())]);
        for (side, ty) in [(&left, "string"), (&right, "integer")] {
            assert_eq!(side["properties"]["a"], json!({}));
            assert_eq!(side["default"], json!({"type": ty}));
            assert_eq!(side["if"], json!({"type": "array", "items": {"type": ty}}));
            assert_eq!(side["prefixItems"], json!([{"type": ty}]));
            assert_eq!(side["$defs"]["d"]["not"], json!({"type": ty}));
            // Set members stay as written; their change is reported inside.
            assert_eq!(side["enum"], json!([reference("C")]));
            // `Node` is unchanged on both sides: equal, so left as written.
            assert_eq!(side["const"], reference("Node"));
        }
        // Equal values over unchanged components are left as written.
        let same = json!({"default": reference("Other")});
        let (left, right, edges) = localized(&pair, same.clone(), same.clone());
        assert!(edges.is_empty());
        assert_eq!((left, right), (same.clone(), same));
    }

    #[test]
    fn depth_cap_still_applies_through_the_cache() {
        let entries: Vec<(String, Value)> = (0..=MAX_RESOLVE_DEPTH)
            .map(|index| (format!("L{index}"), reference(&format!("L{}", index + 1))))
            .collect();
        let borrowed: Vec<(&str, Value)> = entries
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect();
        let docs = schemas(&borrowed);
        let resolver = DocResolver::new(&docs);
        let resolved = resolver.resolve(&schema(reference("L0")));
        assert_eq!(resolved, reference(&format!("L{MAX_RESOLVE_DEPTH}")));
    }

    #[test]
    fn schemas_identical_and_contains_ref_cover_reordered_properties_and_extensions() {
        use super::{schema_contains_ref, schemas_identical};
        let a = schema(json!({
            "type": "object",
            "properties": {"a": {"type": "string"}, "b": {"type": "integer"}},
            "additionalProperties": {"type": "boolean"},
            "allOf": [{"type": "object"}]
        }));
        let b = schema(json!({
            "type": "object",
            "properties": {"b": {"type": "integer"}, "a": {"type": "string"}},
            "additionalProperties": {"type": "boolean"},
            "allOf": [{"type": "object"}]
        }));
        assert!(schemas_identical(&a, &b));
        assert!(!schema_contains_ref(&a));

        // Synthetic struct with a known key stuffed into `extensions`:
        // `schemas_identical` returns false so callers fall back to serialized equality.
        let mut synthetic = Schema::default();
        synthetic.extensions.insert("type".into(), json!("string"));
        let typed = schema(json!({"type": "string"}));
        assert!(!schemas_identical(&synthetic, &typed));
        let empty = IndexMap::new();
        let pair = PairResolver::new(&empty, &empty);
        assert!(pair.schemas_equal(&synthetic, &typed));
        assert!(pair.serialize_if_unequal(&synthetic, &typed).is_none());

        // `$ref` inside extensions or enum values is detected without allocation.
        let ext_ref = schema(json!({"if": reference("A")}));
        let enum_ref = schema(json!({"enum": [reference("A")]}));
        assert!(schema_contains_ref(&ext_ref));
        assert!(schema_contains_ref(&enum_ref));
    }

    #[test]
    fn direct_self_edges_matches_localize_and_falls_back_on_value_refs() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let a_val = pair.old.component_value_rc("A");
        let mut fast_edges = Vec::new();
        assert!(pair.direct_self_edges(&a_val, &mut fast_edges));
        let mut local_edges = Vec::new();
        let (left, right) = pair.localize(&a_val, &a_val, &mut local_edges);
        assert_eq!(left, right);
        let expected: Vec<String> = local_edges
            .into_iter()
            .filter(|e| e.names.0 != e.names.1 || !pair.is_stable(&e.names.0))
            .map(|e| e.names.0)
            .collect();
        assert_eq!(fast_edges, expected);

        // An unstable `$ref` inside `Role::Value` (`default`) or `Role::Set` (`enum`) forces fallback.
        let with_value_ref = json!({"type": "object", "default": reference("C")});
        let mut edges = Vec::new();
        assert!(!pair.direct_self_edges(&with_value_ref, &mut edges));
        let with_set_ref = json!({"type": "object", "enum": [reference("C")]});
        assert!(!pair.direct_self_edges(&with_set_ref, &mut edges));
    }
}
