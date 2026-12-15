//! Cheap proofs over schemas and values: identical field values, references
//! that cannot move, and a canonical text form. Nothing here resolves.

use std::collections::HashSet;

use indexmap::IndexMap;

use serde_json::Value;

use crate::models::{AdditionalProperties, Schema};

use super::refname::reference_name_cow;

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
        bool_schema: a_bool,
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
        bool_schema: b_bool,
    } = b;

    a_bool == b_bool
        && a_ref == b_ref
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
        bool_schema: _,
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
pub(super) fn collect_schema_refs<'s>(schema: &'s Schema, out: &mut Vec<&'s str>) {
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
        bool_schema: _,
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
pub(super) fn schema_refs_all_stable(schema: &Schema, unstable: &HashSet<String>) -> bool {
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
        bool_schema: _,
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
pub(super) fn value_refs_all_stable(value: &Value, unstable: &HashSet<String>) -> bool {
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
pub(super) fn contains_ref(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.contains_key("$ref") || map.values().any(contains_ref),
        Value::Array(items) => items.iter().any(contains_ref),
        _ => false,
    }
}

/// `value` as compact JSON with every object's keys sorted: an order of
/// values that does not depend on how they were written.
pub(super) fn sorted_text(value: &Value) -> String {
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
pub(super) fn collect_refs<'v>(value: &'v Value, out: &mut Vec<&'v str>) {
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
