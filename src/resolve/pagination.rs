//! Shallow resolution for pagination inference: only the levels a reader
//! inspects are resolved, through `$ref` chains followed by name.

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::models::Schema;

use super::MAX_RESOLVE_DEPTH;
use super::doc::DocResolver;
use super::inspect::schema_json;
use super::refname::reference_name_cow;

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
    fn pag_target(&'a self, reference: &str) -> Option<PagNode<'a>> {
        let name = reference_name_cow(reference)?;
        if let Some(schema) = self.schemas.get(&*name) {
            return Some(PagNode::Schema(schema));
        }
        // A local pointer target is a component for resolution too (#167).
        if let Some(schema) = self.pointer_targets.and_then(|targets| targets.get(&*name)) {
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
}
