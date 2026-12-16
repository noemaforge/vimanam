//! v2 summary totals counted directly over the IR, without full surfaces.

use super::method_lower;
use crate::ApiDocumentation;
use crate::contract::*;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Counts v2 summary totals directly over `original_old`, `new`, `changes`, and
/// the `use_id -> (path, method_lower)` map recorded while emitting component
/// facts, without constructing full `Contract` surfaces.
pub(super) fn summarize_openapi(
    original_old: &ApiDocumentation,
    new: &ApiDocumentation,
    changes: &[Change],
    use_ops: &HashMap<String, (String, String)>,
) -> super::json::Summary {
    if changes.is_empty() {
        return super::json::Summary {
            operations_added: 0,
            operations_removed: 0,
            operations_changed: 0,
            breaking: 0,
            non_breaking: 0,
            review: 0,
            accepted: Default::default(),
        };
    }
    let old_ops: HashSet<(&str, Cow<'_, str>)> = original_old
        .endpoints
        .iter()
        .map(|e| (e.path.as_str(), method_lower(&e.method)))
        .collect();
    let mut surviving: HashSet<(&str, Cow<'_, str>)> = new
        .endpoints
        .iter()
        .map(|e| (e.path.as_str(), method_lower(&e.method)))
        .filter(|key| old_ops.contains(key))
        .collect();
    for change in changes {
        if change.kind == ChangeKind::OperationMoved
            && let NativeLocation::Openapi {
                method: Some(method),
                path: Some(path),
                ..
            } = &change.native
        {
            surviving.insert((path.as_str(), method_lower(method)));
        }
    }
    let mut changed_ops: HashSet<(&str, Cow<'_, str>)> = HashSet::new();
    let mut operations_added = 0;
    let mut operations_removed = 0;
    let mut breaking = 0;
    let mut non_breaking = 0;
    let mut review = 0;
    for change in changes {
        match change.kind {
            ChangeKind::OperationAdded => operations_added += 1,
            ChangeKind::OperationRemoved => operations_removed += 1,
            _ => {
                if let NativeLocation::Openapi {
                    method: Some(method),
                    path: Some(path),
                    ..
                } = &change.native
                {
                    let key = (path.as_str(), method_lower(method));
                    if surviving.contains(&key) {
                        changed_ops.insert(key);
                    }
                }
                for use_id in &change.uses {
                    if let Some((path, method_l)) = use_ops.get(use_id) {
                        let key = (path.as_str(), Cow::Borrowed(method_l.as_str()));
                        if surviving.contains(&key) {
                            changed_ops.insert(key);
                        }
                    }
                }
            }
        }
        match change.severity {
            Severity::Breaking => breaking += 1,
            Severity::NonBreaking => non_breaking += 1,
            Severity::Review => review += 1,
        }
    }
    super::json::Summary {
        operations_added,
        operations_removed,
        operations_changed: changed_ops.len(),
        breaking,
        non_breaking,
        review,
        accepted: Default::default(),
    }
}
