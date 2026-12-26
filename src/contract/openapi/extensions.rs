//! `x-*` vendor-extension selection and attachment (`--include-extensions`).

use super::surface::{escape, native, operation_coordinate};
use crate::contract::*;
use crate::{ApiDocumentation, Endpoint};
use std::collections::HashMap;

pub(super) fn select_extensions(
    endpoint: &Endpoint,
    include_extensions: &[String],
) -> indexmap::IndexMap<String, Value> {
    if include_extensions.is_empty() || endpoint.extensions.is_empty() {
        return indexmap::IndexMap::new();
    }
    let mut keys: Vec<&str> = include_extensions.iter().map(String::as_str).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut selected = indexmap::IndexMap::new();
    for key in keys {
        if let Some(value) = endpoint.extensions.get(key) {
            selected.insert(key.to_owned(), value.clone());
        }
    }
    selected
}

/// One review fact per named extension whose value differs on an operation
/// both sides have, moved operations included (`old_endpoints` is already keyed
/// by the new path). Added and removed operations carry their extensions as
/// metadata instead.
pub(super) fn extension_facts(
    old_endpoints: &[Endpoint],
    new_endpoints: &[Endpoint],
    include_extensions: &[String],
) -> Vec<Change> {
    let new_by_key: HashMap<(&str, &str), &Endpoint> = new_endpoints
        .iter()
        .map(|e| ((e.method.as_str(), e.path.as_str()), e))
        .collect();
    let mut keys: Vec<&str> = include_extensions.iter().map(String::as_str).collect();
    keys.sort_unstable();
    keys.dedup();
    let side = |value: Option<&Value>| match value {
        Some(value) => json!({"present": true, "value": value}),
        None => json!({"present": false}),
    };

    let mut facts = Vec::new();
    for old_ep in old_endpoints {
        let Some(new_ep) = new_by_key.get(&(old_ep.method.as_str(), old_ep.path.as_str())) else {
            continue;
        };
        for key in &keys {
            let (before, after) = (old_ep.extensions.get(*key), new_ep.extensions.get(*key));
            // `1` and `1.0` are one value, as everywhere else in `diff`.
            let unchanged = match (before, after) {
                (Some(before), Some(after)) => crate::diff::values_equal(before, after),
                (before, after) => before.is_none() && after.is_none(),
            };
            if unchanged {
                continue;
            }
            let pointer = format!("/{}", escape(key));
            let mut fact = Change {
                id: String::new(),
                subject: entity_id(
                    Format::Openapi,
                    EntityKind::Operation,
                    &operation_coordinate(new_ep),
                ),
                kind: ChangeKind::ExtensionChanged,
                severity: Severity::Review,
                impacts: vec!["source".into()],
                native: native(Some(new_ep), &pointer, None, None, false),
                native_kind: "surface_changed".into(),
                details: json!({
                    "extension": key,
                    "pointer": pointer,
                    "before": side(before),
                    "after": side(after)
                })
                .into(),
                uses: Vec::new(),
                same_edit_as: Vec::new(),
                extensions: None,
                accepted: false,
                accept_reason: None,
            };
            fact.refresh_id();
            facts.push(fact);
        }
    }
    facts
}

pub(super) fn attach_change_extensions(
    changes: &mut [Change],
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    moved: &HashMap<(&str, &str), &str>,
    include_extensions: &[String],
) {
    let old_by_key: HashMap<(&str, &str), &Endpoint> = old
        .endpoints
        .iter()
        .map(|e| ((e.method.as_str(), e.path.as_str()), e))
        .collect();
    let new_by_key: HashMap<(&str, &str), &Endpoint> = new
        .endpoints
        .iter()
        .map(|e| ((e.method.as_str(), e.path.as_str()), e))
        .collect();
    let moved_from: HashMap<(&str, &str), &str> = moved
        .iter()
        .map(|(&(method, from), &to)| ((method, to), from))
        .collect();

    for change in changes {
        let NativeLocation::Openapi {
            method: Some(method),
            path: Some(path),
            ..
        } = &change.native
        else {
            continue;
        };
        let key = (method.as_str(), path.as_str());
        let (old_ep, new_ep) = match change.kind {
            ChangeKind::OperationAdded => (None, new_by_key.get(&key).copied()),
            ChangeKind::OperationRemoved => (old_by_key.get(&key).copied(), None),
            _ => {
                if let Some(&new_path) = moved.get(&key) {
                    (
                        old_by_key.get(&key).copied(),
                        new_by_key.get(&(method.as_str(), new_path)).copied(),
                    )
                } else if let Some(&old_path) = moved_from.get(&key) {
                    (
                        old_by_key.get(&(method.as_str(), old_path)).copied(),
                        new_by_key.get(&key).copied(),
                    )
                } else {
                    (old_by_key.get(&key).copied(), new_by_key.get(&key).copied())
                }
            }
        };
        let before = old_ep
            .map(|e| select_extensions(e, include_extensions))
            .unwrap_or_default();
        let after = new_ep
            .map(|e| select_extensions(e, include_extensions))
            .unwrap_or_default();
        if !before.is_empty() || !after.is_empty() {
            change.extensions = Some(super::ChangeExtensions { before, after });
        }
    }
}

/// A schema-less (Swagger 2 non-body) parameter's keywords as a JSON object
/// with sorted keys. `extensions` is a `HashMap`, and `preserve_order` would
/// otherwise serialize its random iteration order, making v2 JSON bytes vary
/// between runs (IDs hash canonical JSON and were already stable).
pub(super) fn extensions_value(extensions: &HashMap<String, Value>) -> Value {
    let mut entries: Vec<(&String, &Value)> = extensions.iter().collect();
    entries.sort_by_key(|(key, _)| *key);
    Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}
