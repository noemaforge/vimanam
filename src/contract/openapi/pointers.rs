//! Pointer-shaped questions: what a change's presence is, and which keywords a
//! pointer addresses.

use crate::Schema;
use crate::contract::*;
use crate::diff::{self, ValueChangeKind};
use crate::models::AdditionalProperties;
use serde_json::json;

/// Project a present schema, of a document that `declares` some references, for
/// compatibility comparison and preserve its presence envelope.
pub(super) fn compatible_presence(presence: &Value, declares: &dyn Fn(&str) -> bool) -> Value {
    let mut result = presence.clone();
    if result["present"] == true
        && let Some(value) = result.get_mut("value")
    {
        crate::utils::canonicalize_schema_value(value);
        *value = semantic_attributes(value, declares);
    }
    result
}

/// The value a component fact shows at `pointer`, as a type fact shows it: without
/// what says nothing beside a reference ([`semantic_attributes`]).
pub(super) fn as_read_presence(
    presence: &Value,
    pointer: &str,
    declares: &dyn Fn(&str) -> bool,
) -> Value {
    fn as_read(value: &Value, node: Node, declares: &dyn Fn(&str) -> bool) -> Value {
        match value {
            Value::Object(map) => {
                let idle = |key: &str| {
                    node == Node::Schema
                        && crate::resolve::is_idle(map, key)
                        && crate::resolve::component_ref(map).is_some_and(|name| declares(&name))
                };
                map.iter()
                    .filter(|(key, _)| !idle(key))
                    .map(|(key, child)| {
                        let node = advance_node(node, key);
                        (key.clone(), as_read(child, node, declares))
                    })
                    .collect()
            }
            Value::Array(items) => {
                let node = advance_node(node, "");
                items
                    .iter()
                    .map(|item| as_read(item, node, declares))
                    .collect()
            }
            value => value.clone(),
        }
    }
    let node = pointer
        .split('/')
        .skip(1)
        .map(crate::utils::decode_json_pointer_token)
        .fold(Node::Schema, |node, token| advance_node(node, &token));
    let mut result = presence.clone();
    if let Some(value) = result.get_mut("value") {
        *value = as_read(value, node, declares);
    }
    result
}

/// Sort a whole enum keyword by canonical literal representation. Objects
/// remain opaque enum values, including keys named like schema annotations.
pub(super) fn compatible_enum_presence(presence: &Value) -> Value {
    let mut result = presence.clone();
    if result["present"] == true
        && let Some(Value::Array(values)) = result.get_mut("value")
    {
        values.sort_by_key(diff::json::canonical_json);
    }
    result
}

pub(super) fn value_change_presence(kind: &ValueChangeKind) -> (Value, Value) {
    match kind {
        ValueChangeKind::Added(v) => (
            json!({"present": false}),
            json!({"present": true, "value": v}),
        ),
        ValueChangeKind::Removed(v) => (
            json!({"present": true, "value": v}),
            json!({"present": false}),
        ),
        ValueChangeKind::Changed { old, new } => (
            json!({"present": true, "value": old}),
            json!({"present": true, "value": new}),
        ),
    }
}

pub(super) fn value_has_key(value: &Value, target: &str) -> bool {
    match value {
        Value::Object(map) => {
            map.contains_key(target) || map.values().any(|child| value_has_key(child, target))
        }
        Value::Array(items) => items.iter().any(|item| value_has_key(item, target)),
        _ => false,
    }
}

/// Zero-allocation check for whether a `deprecated` keyword can appear anywhere
/// inside `schema` at a schema position.
pub(super) fn schema_has_deprecated_key(schema: &Schema) -> bool {
    let Schema {
        title: _,
        description: _,
        schema_type: _,
        format: _,
        reference: _,
        properties,
        items,
        required: _,
        all_of,
        one_of,
        any_of,
        enum_values: _,
        nullable: _,
        additional_properties,
        k31,
        extensions,
        bool_schema: _,
    } = schema;
    let k31 = k31.as_ref();

    extensions
        .iter()
        .any(|(key, value)| key == "deprecated" || value_has_key(value, "deprecated"))
        || items.as_deref().is_some_and(schema_has_deprecated_key)
        || properties
            .as_ref()
            .is_some_and(|map| map.values().any(schema_has_deprecated_key))
        || all_of
            .as_deref()
            .is_some_and(|list| list.iter().any(schema_has_deprecated_key))
        || one_of
            .as_deref()
            .is_some_and(|list| list.iter().any(schema_has_deprecated_key))
        || any_of
            .as_deref()
            .is_some_and(|list| list.iter().any(schema_has_deprecated_key))
        || matches!(
            additional_properties,
            Some(AdditionalProperties::Schema(extra)) if schema_has_deprecated_key(extra)
        )
        // The typed schema-valued keywords (#167) used to ride `extensions`,
        // where the generic walk above found a `deprecated` inside them.
        || k31.is_some_and(|k31| {
            k31.not.as_deref().is_some_and(schema_has_deprecated_key)
                || k31
                    .if_schema
                    .as_deref()
                    .is_some_and(schema_has_deprecated_key)
                || k31
                    .then_schema
                    .as_deref()
                    .is_some_and(schema_has_deprecated_key)
                || k31
                    .else_schema
                    .as_deref()
                    .is_some_and(schema_has_deprecated_key)
                || k31
                    .prefix_items
                    .as_ref()
                    .is_some_and(|list| list.iter().any(schema_has_deprecated_key))
                || k31
                    .pattern_properties
                    .as_ref()
                    .is_some_and(|map| map.values().any(schema_has_deprecated_key))
                || [&k31.unevaluated_properties, &k31.unevaluated_items]
                    .into_iter()
                    .any(|extra| {
                        matches!(
                            extra,
                            Some(AdditionalProperties::Schema(child))
                                if schema_has_deprecated_key(child)
                        )
                    })
        })
}

pub(super) fn collect_ref_target_names(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            // A declared component name, never a local pointer target: a
            // pointer is not an entity, so it names no type (#167).
            if let Some(reference) = map.get("$ref").and_then(Value::as_str)
                && let Some(name) = crate::resolve::component_name(reference)
            {
                let decoded = name.into_owned();
                if !out.contains(&decoded) {
                    out.push(decoded);
                }
            }
            for child in map.values() {
                collect_ref_target_names(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_ref_target_names(item, out);
            }
        }
        _ => {}
    }
}

#[derive(PartialEq, Eq, Hash)]
pub(super) enum PointerKey {
    None,
    Str(String),
    Other(String),
}

pub(super) fn pointer_key(details: &Value) -> PointerKey {
    match details.get("pointer") {
        None => PointerKey::None,
        Some(Value::String(s)) => PointerKey::Str(s.clone()),
        Some(v) => PointerKey::Other(canonical_json(v)),
    }
}

/// True when `pointer` addresses a schema `deprecated` keyword.
///
/// Name maps (`properties`, `patternProperties`, `definitions`, `$defs`,
/// `dependentSchemas`) and composition/tuple lists (`allOf`, `oneOf`, `anyOf`,
/// `prefixItems`) consume the next token. Single-schema keywords (`items`,
/// `not`, `additionalProperties`, `if`, `then`, `else`,
/// `unevaluatedProperties`, `unevaluatedItems`, `contains`, `propertyNames`,
/// `contentSchema`) are already inside the child schema, so that token is
/// tested. `schema` is the argument-attribute wrapper around a body schema.
pub(super) fn is_schema_deprecation_pointer(pointer: &str) -> bool {
    is_schema_keyword_pointer(pointer, "deprecated")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Node {
    Schema,
    Name,
    Index,
    Opaque,
}

fn advance_node(node: Node, token: &str) -> Node {
    match node {
        Node::Schema => match token {
            "properties" | "patternProperties" | "definitions" | "$defs" | "dependentSchemas" => {
                Node::Name
            }
            "allOf" | "oneOf" | "anyOf" | "prefixItems" => Node::Index,
            "items"
            | "not"
            | "additionalProperties"
            | "if"
            | "then"
            | "else"
            | "unevaluatedProperties"
            | "unevaluatedItems"
            | "contains"
            | "propertyNames"
            | "contentSchema"
            | "schema" => Node::Schema,
            _ => Node::Opaque,
        },
        Node::Name | Node::Index => Node::Schema,
        Node::Opaque => Node::Opaque,
    }
}

pub(super) fn is_schema_keyword_pointer(pointer: &str, keyword: &str) -> bool {
    let Some(path) = pointer.strip_prefix('/') else {
        return false;
    };
    if path.is_empty() {
        return false;
    }
    let mut node = Node::Schema;
    for token in path.split('/').map(crate::utils::decode_json_pointer_token) {
        if node == Node::Schema && token == keyword {
            return true;
        }
        node = advance_node(node, &token);
    }
    false
}

/// The role this consumer gives the value of `key` in a schema, for the
/// grammar-agreement test (`value::schema_grammar_consumers_agree`).
#[cfg(all(test, feature = "openapi"))]
pub(crate) fn schema_key_role(key: &str) -> &'static str {
    match advance_node(Node::Schema, key) {
        Node::Schema => "schema",
        Node::Name => "map",
        Node::Index => "list",
        Node::Opaque => "opaque",
    }
}
