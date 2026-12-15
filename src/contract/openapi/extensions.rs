//! `x-*` vendor-extension selection and attachment (`--include-extensions`).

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
