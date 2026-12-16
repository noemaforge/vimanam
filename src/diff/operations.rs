//! Endpoint, parameter and body-schema comparison.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::models::{ApiDocumentation, Endpoint, OperationSurface, Parameter};
use crate::resolve::schema_json;

use super::body::diff_request_body;
use super::components::Components;
use super::render::required_member_pointer;
use super::responses::diff_responses;
use super::value::{Location, ValueChange, ValueChangeKind, diff_values, locate};
use super::{Change, ChangeKind, EndpointRef, FailClosed, MoveRule, SchemaUse, UseLocation};

/// One operation paired across a path move: indexes into the old and new
/// endpoint vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EndpointMove {
    pub(crate) old: usize,
    pub(crate) new: usize,
    pub(crate) rule: MoveRule,
}

/// Pairs operations left over by exact `(METHOD, path)` matching: first by a
/// shared `operationId`, then by version-normalised path. A key pairs only
/// when it is unique across the **whole** document on each side (not merely
/// among the leftovers), both holders are leftovers and their methods agree,
/// so ambiguity keeps removal plus addition. Sorted by old index, so the
/// result is deterministic. Linear in the endpoint count.
pub(crate) fn endpoint_moves(old: &ApiDocumentation, new: &ApiDocumentation) -> Vec<EndpointMove> {
    fn keys(doc: &ApiDocumentation) -> HashSet<(&str, &str)> {
        doc.endpoints
            .iter()
            .map(|e| (e.method.as_str(), e.path.as_str()))
            .collect()
    }
    let (old_keys, new_keys) = (keys(old), keys(new));
    let mut removed: Vec<bool> = old
        .endpoints
        .iter()
        .map(|e| !new_keys.contains(&(e.method.as_str(), e.path.as_str())))
        .collect();
    let mut added: Vec<bool> = new
        .endpoints
        .iter()
        .map(|e| !old_keys.contains(&(e.method.as_str(), e.path.as_str())))
        .collect();
    if !removed.contains(&true) || !added.contains(&true) {
        return Vec::new();
    }

    let mut moves = Vec::new();
    type MoveKey = fn(&Endpoint) -> Option<String>;
    // A webhook has no path to version-normalise, and pairing it by
    // `operationId` across surfaces would pair a webhook with a path operation
    // and compare a provider-initiated body against a consumer-supplied one. A
    // renamed webhook is therefore a removal plus an addition (#167), so both
    // rules skip webhook endpoints.
    fn path_only(e: &Endpoint) -> bool {
        e.surface == OperationSurface::Path
    }
    let rules: [(MoveRule, MoveKey); 2] = [
        (MoveRule::OperationId, |e| {
            if path_only(e) {
                e.operation_id.clone()
            } else {
                None
            }
        }),
        (MoveRule::VersionSegment, |e| {
            if path_only(e) {
                version_normalized_path(&e.path).map(|path| format!("{} {path}", e.method))
            } else {
                None
            }
        }),
    ];
    for (rule, key) in rules {
        // key -> (holders in the whole document, first holder's index)
        let index = |doc: &ApiDocumentation| {
            let mut map: HashMap<String, (usize, usize)> = HashMap::new();
            for (i, e) in doc.endpoints.iter().enumerate() {
                if let Some(k) = key(e) {
                    map.entry(k).or_insert((0, i)).0 += 1;
                }
            }
            map
        };
        let (old_index, new_index) = (index(old), index(new));
        for (o, before) in old.endpoints.iter().enumerate() {
            if !removed[o] {
                continue;
            }
            let Some(k) = key(before) else { continue };
            if old_index.get(&k).map(|&(count, _)| count) != Some(1) {
                continue;
            }
            let Some(&(1, n)) = new_index.get(&k) else {
                continue;
            };
            if !added[n] || new.endpoints[n].method != before.method {
                continue;
            }
            moves.push(EndpointMove {
                old: o,
                new: n,
                rule,
            });
            removed[o] = false;
            added[n] = false;
        }
    }
    moves.sort_by_key(|m| m.old);
    moves
}

/// The path with every whole `v<digits>` segment replaced by `v*`, or `None`
/// when it has no such segment (so unversioned paths never pair this way).
pub(crate) fn version_normalized_path(path: &str) -> Option<String> {
    let is_version = |segment: &str| {
        segment
            .strip_prefix(['v', 'V'])
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut found = false;
    let normalized: Vec<&str> = path
        .split('/')
        .map(|segment| {
            if is_version(segment) {
                found = true;
                "v*"
            } else {
                segment
            }
        })
        .collect();
    found.then(|| normalized.join("/"))
}

pub(super) fn diff_endpoint(
    old_endpoint: &Endpoint,
    new_endpoint: &Endpoint,
    components: &mut Components,
    changes: &mut Vec<Change>,
) {
    // Attributed to the new endpoint: identical to the old one for an exact
    // match, and the destination for a moved operation.
    let endpoint = EndpointRef::from(new_endpoint);

    if old_endpoint.operation_id != new_endpoint.operation_id {
        changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::OperationIdChanged {
                old: old_endpoint.operation_id.clone(),
                new: new_endpoint.operation_id.clone(),
            },
        });
    }

    if old_endpoint.deprecated != new_endpoint.deprecated {
        changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::DeprecatedChanged {
                now: new_endpoint.deprecated,
            },
        });
    }

    diff_parameters(&endpoint, old_endpoint, new_endpoint, components, changes);
    diff_request_body(&endpoint, old_endpoint, new_endpoint, components, changes);
    diff_responses(&endpoint, old_endpoint, new_endpoint, components, changes);
}

pub(super) fn is_body(parameter: &Parameter) -> bool {
    parameter.parameter_in == "body"
}

/// Compares the non-body parameters by `(name, in)`. A parameter that vanished
/// from one location and appeared under the same name in another is reported
/// as a location change rather than a removal plus an addition, provided the
/// name is unambiguous on both sides.
pub(super) fn diff_parameters(
    endpoint: &EndpointRef,
    old_endpoint: &Endpoint,
    new_endpoint: &Endpoint,
    components: &mut Components,
    changes: &mut Vec<Change>,
) {
    let old_params: Vec<&Parameter> = old_endpoint
        .parameters
        .iter()
        .filter(|parameter| !is_body(parameter))
        .collect();
    let new_params: Vec<&Parameter> = new_endpoint
        .parameters
        .iter()
        .filter(|parameter| !is_body(parameter))
        .collect();

    let new_map: Option<HashMap<(&str, &str), &Parameter>> = (new_params.len() > 16).then(|| {
        let mut map = HashMap::with_capacity(new_params.len());
        for &parameter in &new_params {
            map.entry((parameter.name.as_str(), parameter.parameter_in.as_str()))
                .or_insert(parameter);
        }
        map
    });
    let old_map: Option<HashMap<(&str, &str), &Parameter>> = (old_params.len() > 16).then(|| {
        let mut map = HashMap::with_capacity(old_params.len());
        for &parameter in &old_params {
            map.entry((parameter.name.as_str(), parameter.parameter_in.as_str()))
                .or_insert(parameter);
        }
        map
    });

    let mut removed: Vec<&Parameter> = Vec::new();
    for &old_param in &old_params {
        let found = match &new_map {
            Some(map) => map
                .get(&(old_param.name.as_str(), old_param.parameter_in.as_str()))
                .copied(),
            None => find_parameter(&new_params, old_param),
        };
        match found {
            Some(new_param) => {
                diff_parameter_pair(endpoint, old_param, new_param, components, changes)
            }
            None => removed.push(old_param),
        }
    }
    let added: Vec<&Parameter> = new_params
        .iter()
        .copied()
        .filter(|new_param| match &old_map {
            Some(map) => {
                !map.contains_key(&(new_param.name.as_str(), new_param.parameter_in.as_str()))
            }
            None => find_parameter(&old_params, new_param).is_none(),
        })
        .collect();

    let mut paired: Vec<usize> = Vec::new();
    for old_param in &removed {
        let same_name_removed = removed
            .iter()
            .filter(|candidate| candidate.name == old_param.name)
            .count();
        let candidates: Vec<usize> = added
            .iter()
            .enumerate()
            .filter(|(index, candidate)| {
                candidate.name == old_param.name && !paired.contains(index)
            })
            .map(|(index, _)| index)
            .collect();

        if same_name_removed == 1 && candidates.len() == 1 {
            let index = candidates[0];
            let new_param = added[index];
            paired.push(index);
            changes.push(Change {
                endpoint: endpoint.clone(),
                kind: ChangeKind::ParameterLocationChanged {
                    name: old_param.name.clone(),
                    old_location: old_param.parameter_in.clone(),
                    new_location: new_param.parameter_in.clone(),
                },
            });
            diff_parameter_pair(endpoint, old_param, new_param, components, changes);
        } else {
            changes.push(Change {
                endpoint: endpoint.clone(),
                kind: ChangeKind::ParameterRemoved {
                    name: old_param.name.clone(),
                    location: old_param.parameter_in.clone(),
                },
            });
        }
    }

    for (index, new_param) in added.iter().enumerate() {
        if paired.contains(&index) {
            continue;
        }
        changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::ParameterAdded {
                name: new_param.name.clone(),
                location: new_param.parameter_in.clone(),
                required: new_param.required.unwrap_or(false),
            },
        });
    }
}

/// The parameter in `haystack` with the same `(name, in)` identity as `needle`.
pub(super) fn find_parameter<'a>(
    haystack: &[&'a Parameter],
    needle: &Parameter,
) -> Option<&'a Parameter> {
    haystack.iter().copied().find(|candidate| {
        candidate.name == needle.name && candidate.parameter_in == needle.parameter_in
    })
}

/// Compares two versions of the same parameter: its `required` flag and its
/// (resolved, canonical) type schema.
pub(super) fn diff_parameter_pair(
    endpoint: &EndpointRef,
    old_param: &Parameter,
    new_param: &Parameter,
    components: &mut Components,
    changes: &mut Vec<Change>,
) {
    let old_required = old_param.required.unwrap_or(false);
    let new_required = new_param.required.unwrap_or(false);
    if old_required != new_required {
        changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::ParameterRequiredChanged {
                name: new_param.name.clone(),
                location: new_param.parameter_in.clone(),
                now_required: new_required,
            },
        });
    }

    let (old_schema, new_schema) = match (&old_param.schema, &new_param.schema) {
        (Some(old_schema), Some(new_schema)) => {
            let Some(pair) = components
                .resolver()
                .serialize_if_unequal(old_schema, new_schema)
            else {
                return;
            };
            pair
        }
        _ => (
            parameter_schema_json(old_param),
            parameter_schema_json(new_param),
        ),
    };
    let use_ = SchemaUse {
        endpoint: endpoint.clone(),
        location: UseLocation::Parameter {
            name: new_param.name.clone(),
            location: new_param.parameter_in.clone(),
        },
    };
    for (change, fail_closed) in components.compare(use_, &old_schema, &new_schema) {
        changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::ParameterSchemaChanged {
                name: new_param.name.clone(),
                location: new_param.parameter_in.clone(),
                change,
                fail_closed,
            },
        });
    }
}

/// The serialized type of a parameter: its `schema` (OpenAPI 3), or for a
/// Swagger 2 non-body parameter the inline `type`/`format`/`items`/`enum`
/// keywords, which the model keeps in `extensions`. `Null` when it has
/// neither. References are compared as edges by [`Components::compare`].
pub(super) fn parameter_schema_json(parameter: &Parameter) -> Value {
    match &parameter.schema {
        Some(schema) => schema_json(schema),
        None => {
            let mut inline = serde_json::Map::new();
            for key in ["type", "format", "items", "enum"] {
                if let Some(keyword) = parameter.extensions.get(key) {
                    inline.insert(key.to_string(), keyword.clone());
                }
            }
            if inline.is_empty() {
                Value::Null
            } else {
                Value::Object(inline)
            }
        }
    }
}

/// The local changes between two optional schemas of one use (`Null` when
/// absent); empty without comparing anything when they provably resolve to
/// the same value.
pub(super) fn schema_changes(
    use_: SchemaUse,
    old: Option<&crate::models::Schema>,
    new: Option<&crate::models::Schema>,
    components: &mut Components,
) -> Vec<(ValueChange, Option<FailClosed>)> {
    let (old, new) = match (old, new) {
        (Some(old_schema), Some(new_schema)) => {
            let Some(pair) = components
                .resolver()
                .serialize_if_unequal(old_schema, new_schema)
            else {
                return Vec::new();
            };
            pair
        }
        (Some(old_schema), None) => (schema_json(old_schema), Value::Null),
        (None, Some(new_schema)) => (Value::Null, schema_json(new_schema)),
        (None, None) => return Vec::new(),
    };
    components.compare(use_, &old, &new)
}

/// All differences between two canonical schemas, minus the redundant
/// "removed from `required`" row that accompanies every removed property: once
/// `/properties/x` is gone, `/required/x` going with it is not a second change.
pub(crate) fn value_changes(old: &Value, new: &Value) -> Vec<ValueChange> {
    value_changes_with(old, new, false)
}

/// [`value_changes`] with the root object's keywords compared one by one
/// (`diff_values_plain_root`).
pub(crate) fn value_changes_plain_root(old: &Value, new: &Value) -> Vec<ValueChange> {
    value_changes_with(old, new, true)
}

fn value_changes_with(old: &Value, new: &Value, plain_root: bool) -> Vec<ValueChange> {
    let mut out = Vec::new();
    if plain_root {
        super::diff_values_plain_root(old, new, &mut String::new(), &mut out);
    } else {
        diff_values(old, new, &mut String::new(), &mut out);
    }

    let removed_properties: HashSet<String> = out
        .iter()
        .filter(|change| {
            matches!(change.kind, ValueChangeKind::Removed(_))
                && locate(&change.pointer) == Location::Property
        })
        .map(|change| change.pointer.clone())
        .collect();
    if removed_properties.is_empty() {
        return out;
    }

    out.retain(|change| {
        !(matches!(change.kind, ValueChangeKind::Removed(_))
            && locate(&change.pointer) == Location::RequiredElement
            && removed_properties.contains(&required_member_pointer(&change.pointer)))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::{endpoint_moves, version_normalized_path};
    use crate::models::{ApiDocumentation, Endpoint, OperationSurface};
    use indexmap::{IndexMap, IndexSet};

    fn endpoint(method: &str, path: &str, surface: OperationSurface, id: Option<&str>) -> Endpoint {
        Endpoint {
            path: path.into(),
            method: method.into(),
            surface,
            servers: Vec::new(),
            services: vec!["API".into()],
            summary: None,
            description: None,
            operation_id: id.map(str::to_owned),
            parameters: Vec::new(),
            responses: IndexMap::new(),
            deprecated: false,
            untagged: false,
            extensions: IndexMap::new(),
        }
    }

    fn doc(endpoints: Vec<Endpoint>) -> ApiDocumentation {
        ApiDocumentation {
            title: "t".into(),
            version: "1".into(),
            description: None,
            summary: None,
            license: None,
            json_schema_dialect: None,
            services: Vec::new(),
            endpoints,
            servers: Vec::new(),
            security_schemes: IndexMap::new(),
            schemas: IndexMap::new(),
            unparsed_schemas: IndexMap::new(),
            pointer_targets: IndexMap::new(),
            examples: IndexMap::new(),
            declared_services: IndexSet::new(),
        }
    }

    #[test]
    fn a_webhook_identity_has_no_version_segment_to_normalise() {
        assert_eq!(version_normalized_path("webhooks/newPet"), None);
        assert_eq!(
            version_normalized_path("webhooks/v1").as_deref(),
            Some("webhooks/v*")
        );
    }

    #[test]
    fn a_renamed_webhook_is_never_a_move() {
        // `webhooks/v1` -> `webhooks/v2` would pair by version-normalised path
        // if the rule were surface-blind.
        let old = doc(vec![endpoint(
            "POST",
            "webhooks/v1",
            OperationSurface::Webhook,
            None,
        )]);
        let new = doc(vec![endpoint(
            "POST",
            "webhooks/v2",
            OperationSurface::Webhook,
            None,
        )]);
        assert!(endpoint_moves(&old, &new).is_empty());
    }

    #[test]
    fn a_renamed_webhook_keeping_its_operation_id_is_never_a_move() {
        // `operationId` is the first move rule and is surface-blind; the guard
        // is what stops it pairing a webhook with the webhook it renamed.
        let old = doc(vec![endpoint(
            "POST",
            "webhooks/v1",
            OperationSurface::Webhook,
            Some("event"),
        )]);
        let new = doc(vec![endpoint(
            "POST",
            "webhooks/v2",
            OperationSurface::Webhook,
            Some("event"),
        )]);
        assert!(endpoint_moves(&old, &new).is_empty());
    }

    #[test]
    fn path_operations_still_pair_by_operation_id_and_version_segment() {
        let old = doc(vec![
            endpoint("GET", "/v1/items", OperationSurface::Path, None),
            endpoint("POST", "/old", OperationSurface::Path, Some("create")),
        ]);
        let new = doc(vec![
            endpoint("GET", "/v2/items", OperationSurface::Path, None),
            endpoint("POST", "/new", OperationSurface::Path, Some("create")),
        ]);
        let moves = endpoint_moves(&old, &new);
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0].old, 0);
        assert_eq!(moves[0].new, 0);
        assert_eq!(moves[1].old, 1);
        assert_eq!(moves[1].new, 1);
    }
}
