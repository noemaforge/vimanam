//! Opt-in description facts (`diff --report-descriptions`) for OpenAPI.
//!
//! The schema walker mirrors `surface.rs::schema_nodes` subject selection:
//! `Field` and `Value` subjects are only created for the surface-created tree,
//! while non-surface JSON Schema keywords stay on the current owning subject.

use super::components::component_use_id;
use super::extensions::extensions_value;
use super::facts::UseOperationMap;
use super::surface::{escape, operation_coordinate, schema_value};
use crate::contract::*;
use crate::diff::json::canonical_json;
use crate::diff::{ComponentReach, align};
use crate::resolve::PairResolver;
use crate::{ApiDocumentation, Endpoint};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubjectKind {
    Type,
    Field,
    Argument,
    Result,
}

#[derive(Debug, Clone)]
struct Subject {
    kind: SubjectKind,
    id: String,
    coordinate: String,
    method: Option<String>,
    path: Option<String>,
    parameter_in: Option<String>,
    status: Option<String>,
}

fn openapi_native(
    method: Option<&str>,
    path: Option<&str>,
    parameter_in: Option<String>,
    status: Option<String>,
    pointer: &str,
) -> NativeLocation {
    NativeLocation::Openapi {
        method: method.map(str::to_owned),
        path: path.map(str::to_owned),
        parameter_in,
        status,
        pointer: pointer.into(),
        resolved: false,
    }
}

fn presence(description: Option<&str>) -> Value {
    match description {
        Some(text) => json!({"present": true, "value": text}),
        None => json!({"present": false}),
    }
}

fn description_details(pointer: &str, before: Option<&str>, after: Option<&str>) -> Value {
    json!({
        "pointer": pointer,
        "before": presence(before),
        "after": presence(after),
    })
}

fn push_fact(
    facts: &mut Vec<Change>,
    subject: &str,
    kind: ChangeKind,
    details: Value,
    native: NativeLocation,
) {
    let mut change = Change {
        id: String::new(),
        subject: subject.to_owned(),
        kind,
        severity: Severity::Review,
        impacts: vec!["source".into()],
        native,
        native_kind: "surface_changed".into(),
        details: details.into(),
        uses: Vec::new(),
        same_edit_as: Vec::new(),
        extensions: None,
        accepted: false,
        accept_reason: None,
    };
    change.refresh_id();
    facts.push(change);
}

fn description_of(node: &Value) -> Option<&str> {
    node.as_object()?.get("description")?.as_str()
}

fn non_empty_enum(node: &Value) -> Option<&[Value]> {
    node.as_object()?
        .get("enum")?
        .as_array()
        .map(Vec::as_slice)
        .filter(|values| !values.is_empty())
}

struct EnumDescriptions {
    summary: Option<String>,
    values: BTreeMap<String, String>,
}

/// Parse the optional enum comment and the generator's ` - VALUE: text`
/// list. Any malformed entry invalidates the split for the entire enum.
fn parse_enum_value_descriptions(
    description: Option<&str>,
    enum_values: &[Value],
) -> Option<EnumDescriptions> {
    fn bullet(index: usize, line: &str) -> Option<&str> {
        // Some generators trim the leading space at the start of the description.
        if index == 0
            && let Some(rest) = line.strip_prefix("- ")
        {
            return Some(rest);
        }
        line.strip_prefix(" - ")
    }

    let mut lines = description?.lines().enumerate().peekable();
    let mut intro = Vec::new();
    // Markdown bullets can appear in the summary. A value-list entry
    // starts with a colon-delimited label, even when the label is invalid.
    while let Some((_, line)) =
        lines.next_if(|&(index, line)| bullet(index, line).is_none_or(|rest| !rest.contains(':')))
    {
        intro.push(line);
    }
    let summary = if intro.is_empty() {
        None
    } else {
        if !intro.pop()?.trim().is_empty() || intro.last()?.trim().is_empty() {
            return None;
        }
        Some(intro.join("\n"))
    };

    let mut tokens: Vec<(String, String)> = Vec::with_capacity(enum_values.len());
    let mut keys_seen: BTreeSet<String> = BTreeSet::new();
    for value in enum_values {
        let key = canonical_json(value);
        if !keys_seen.insert(key.clone()) {
            return None;
        }
        let token = match value {
            Value::String(text) => text.clone(),
            _ => key.clone(),
        };
        if token.is_empty() || tokens.iter().any(|(existing, _)| existing == &token) {
            return None;
        }
        tokens.push((token, key));
    }

    let mut parsed: BTreeMap<String, String> = BTreeMap::new();
    while let Some((index, line)) = lines.next() {
        let rest = bullet(index, line)?;
        let matches: Vec<&(String, String)> = tokens
            .iter()
            .filter(|(token, _)| {
                rest.strip_prefix(token.as_str())
                    .is_some_and(|tail| tail.starts_with(':'))
            })
            .collect();
        if matches.len() != 1 {
            return None;
        }
        let (token, key) = matches[0];
        let after_colon = &rest[token.len() + 1..];
        let text = if after_colon.is_empty() {
            ""
        } else {
            after_colon.strip_prefix(' ')?
        };
        let mut text = text.to_owned();
        while let Some((_, line)) = lines.next_if(|&(index, line)| bullet(index, line).is_none()) {
            // A paragraph break inside a comment needs more text after it.
            if line.trim().is_empty()
                && lines
                    .peek()
                    .is_none_or(|&(index, next)| bullet(index, next).is_some())
            {
                return None;
            }
            text.push('\n');
            text.push_str(line);
        }
        if parsed.insert(key.clone(), text).is_some() {
            return None;
        }
    }
    if parsed.is_empty() {
        return None;
    }
    Some(EnumDescriptions {
        summary,
        values: parsed,
    })
}

fn emit_description_changed(
    facts: &mut Vec<Change>,
    subject: &Subject,
    schema_pointer: &str,
    node_rel: &str,
    before: Option<&str>,
    after: Option<&str>,
) {
    let details_pointer = if subject.kind == SubjectKind::Argument {
        format!("/schema{node_rel}/description")
    } else {
        format!("{node_rel}/description")
    };
    let native = match subject.kind {
        SubjectKind::Argument => openapi_native(
            subject.method.as_deref(),
            subject.path.as_deref(),
            subject.parameter_in.clone(),
            None,
            &details_pointer,
        ),
        SubjectKind::Result => openapi_native(
            subject.method.as_deref(),
            subject.path.as_deref(),
            None,
            subject.status.clone(),
            &details_pointer,
        ),
        SubjectKind::Type => openapi_native(
            None,
            None,
            None,
            None,
            &format!("{}{}", subject.coordinate, details_pointer),
        ),
        SubjectKind::Field => {
            if subject.method.is_some() {
                openapi_native(
                    subject.method.as_deref(),
                    subject.path.as_deref(),
                    None,
                    None,
                    &format!("{schema_pointer}/description"),
                )
            } else {
                openapi_native(
                    None,
                    None,
                    None,
                    None,
                    &format!("{}{}", subject.coordinate, details_pointer),
                )
            }
        }
    };
    push_fact(
        facts,
        &subject.id,
        ChangeKind::DescriptionChanged,
        description_details(&details_pointer, before, after),
        native,
    );
}

fn emit_enum_value_description_changed(
    facts: &mut Vec<Change>,
    subject: &Subject,
    root_coordinate: &str,
    schema_pointer: &str,
    key: &str,
    before: Option<&str>,
    after: Option<&str>,
) {
    let value_coordinate = format!("{root_coordinate}{schema_pointer}/enum/{key}");
    let value_id = entity_id(Format::Openapi, EntityKind::Value, &value_coordinate);
    let native = if subject.method.is_some() {
        openapi_native(
            subject.method.as_deref(),
            subject.path.as_deref(),
            None,
            None,
            &format!("{schema_pointer}/enum/{key}/description"),
        )
    } else {
        openapi_native(
            None,
            None,
            None,
            None,
            &format!("{value_coordinate}/description"),
        )
    };
    push_fact(
        facts,
        &value_id,
        ChangeKind::EnumValueDescriptionChanged,
        description_details("/description", before, after),
        native,
    );
}

fn child_pointer(base: &str, suffix: &str) -> String {
    format!("{base}/{suffix}")
}

/// Whether one of two schemas is a union and the other all that is left of it.
/// They have one description each, on the schema itself or on that member.
fn is_reduced(old: &Value, new: &Value) -> bool {
    ["allOf", "oneOf", "anyOf"].iter().any(|key| {
        let lists = old.get(key).zip(new.get(key));
        let members = lists.and_then(|(old, new)| align::aligned_members(key, old, new));
        members.is_some_and(|members| {
            let mut members = members.iter();
            members.any(|(member, ..)| member.index().is_none())
        })
    })
}

/// The descriptions in two schemas of one subject, whose union members are
/// paired first, as the comparison itself pairs them.
fn compare_schemas(
    facts: &mut Vec<Change>,
    old: &Value,
    new: &Value,
    coordinate: &str,
    subject: &Subject,
    resolver: &PairResolver,
) {
    let (old, new) = align::align_schemas(old, new, (&resolver.old, &resolver.new));
    compare_schema_pair(facts, &old, &new, coordinate, "", "", subject, true);
}

#[allow(clippy::too_many_arguments)]
fn compare_schema_pair(
    facts: &mut Vec<Change>,
    old_node: &Value,
    new_node: &Value,
    root_coordinate: &str,
    schema_pointer: &str,
    node_rel: &str,
    subject: &Subject,
    surface_created: bool,
) {
    compare_described_pair(
        facts,
        (old_node, None),
        (new_node, None),
        root_coordinate,
        schema_pointer,
        node_rel,
        subject,
        surface_created,
    );
}

/// [`compare_schema_pair`], each side with the description that stands for it when
/// it was a member of a union and the schema around it has one.
#[allow(clippy::too_many_arguments)]
fn compare_described_pair(
    facts: &mut Vec<Change>,
    (old_node, old_around): (&Value, Option<&str>),
    (new_node, new_around): (&Value, Option<&str>),
    root_coordinate: &str,
    schema_pointer: &str,
    node_rel: &str,
    subject: &Subject,
    surface_created: bool,
) {
    let old_desc = old_around.or(description_of(old_node));
    let new_desc = new_around.or(description_of(new_node));
    let old_enum = if surface_created {
        non_empty_enum(old_node)
    } else {
        None
    };
    let new_enum = if surface_created {
        non_empty_enum(new_node)
    } else {
        None
    };
    let old_map = old_enum.and_then(|values| parse_enum_value_descriptions(old_desc, values));
    let new_map = new_enum.and_then(|values| parse_enum_value_descriptions(new_desc, values));

    if let (Some(old_map), Some(new_map)) = (&old_map, &new_map) {
        if old_map.summary != new_map.summary {
            emit_description_changed(
                facts,
                subject,
                schema_pointer,
                node_rel,
                old_map.summary.as_deref(),
                new_map.summary.as_deref(),
            );
        }
        let old_keys: BTreeSet<String> = old_enum
            .expect("parsed enum")
            .iter()
            .map(canonical_json)
            .collect();
        let new_keys: BTreeSet<String> = new_enum
            .expect("parsed enum")
            .iter()
            .map(canonical_json)
            .collect();
        for key in old_keys.intersection(&new_keys) {
            let before = old_map.values.get(key).map(String::as_str);
            let after = new_map.values.get(key).map(String::as_str);
            if before != after {
                emit_enum_value_description_changed(
                    facts,
                    subject,
                    root_coordinate,
                    schema_pointer,
                    key,
                    before,
                    after,
                );
            }
        }
    } else if old_desc != new_desc && !is_reduced(old_node, new_node) {
        emit_description_changed(facts, subject, schema_pointer, node_rel, old_desc, new_desc);
    }

    let (Some(old_obj), Some(new_obj)) = (old_node.as_object(), new_node.as_object()) else {
        return;
    };

    // Surface-created tree edges: properties switch to a Field subject; other
    // surface edges keep the current owning subject.
    if let (Some(old_props), Some(new_props)) = (
        old_obj.get("properties").and_then(Value::as_object),
        new_obj.get("properties").and_then(Value::as_object),
    ) {
        for (name, old_prop) in old_props {
            let Some(new_prop) = new_props.get(name) else {
                continue;
            };
            let escaped = escape(name);
            let child_schema_pointer =
                child_pointer(schema_pointer, &format!("properties/{escaped}"));
            if surface_created {
                let child_coordinate = format!("{root_coordinate}{child_schema_pointer}");
                let field_id = entity_id(Format::Openapi, EntityKind::Field, &child_coordinate);
                let field = Subject {
                    kind: SubjectKind::Field,
                    id: field_id,
                    coordinate: child_coordinate,
                    method: subject.method.clone(),
                    path: subject.path.clone(),
                    parameter_in: None,
                    status: None,
                };
                compare_schema_pair(
                    facts,
                    old_prop,
                    new_prop,
                    root_coordinate,
                    &child_schema_pointer,
                    "",
                    &field,
                    true,
                );
            } else {
                let child_rel = child_pointer(node_rel, &format!("properties/{escaped}"));
                compare_schema_pair(
                    facts,
                    old_prop,
                    new_prop,
                    root_coordinate,
                    &child_schema_pointer,
                    &child_rel,
                    subject,
                    false,
                );
            }
        }
    }

    if let (Some(old_items), Some(new_items)) = (old_obj.get("items"), new_obj.get("items")) {
        let child_schema_pointer = child_pointer(schema_pointer, "items");
        let child_rel = child_pointer(node_rel, "items");
        compare_schema_pair(
            facts,
            old_items,
            new_items,
            root_coordinate,
            &child_schema_pointer,
            &child_rel,
            subject,
            surface_created,
        );
    }

    for key in ["allOf", "oneOf", "anyOf"] {
        if let (Some(old_list), Some(new_list)) = (old_obj.get(key), new_obj.get(key))
            && let Some(members) = align::aligned_members(key, old_list, new_list)
        {
            for (member, old_item, new_item) in members {
                let (Some(old_item), Some(new_item)) = (old_item, new_item) else {
                    continue;
                };
                // The schema itself, where it was a member of a union.
                let child = |base: &str| match member.index() {
                    Some(index) => child_pointer(base, &format!("{key}/{index}")),
                    None => base.to_owned(),
                };
                let (old_around, new_around) = match member.index() {
                    None => (old_desc, new_desc),
                    Some(_) => (None, None),
                };
                compare_described_pair(
                    facts,
                    (old_item, old_around),
                    (new_item, new_around),
                    root_coordinate,
                    &child(schema_pointer),
                    &child(node_rel),
                    subject,
                    surface_created,
                );
            }
            continue;
        }
        if let (Some(old_items), Some(new_items)) = (
            old_obj.get(key).and_then(Value::as_array),
            new_obj.get(key).and_then(Value::as_array),
        ) {
            for (i, (old_item, new_item)) in old_items.iter().zip(new_items.iter()).enumerate() {
                let child_schema_pointer = child_pointer(schema_pointer, &format!("{key}/{i}"));
                let child_rel = child_pointer(node_rel, &format!("{key}/{i}"));
                compare_schema_pair(
                    facts,
                    old_item,
                    new_item,
                    root_coordinate,
                    &child_schema_pointer,
                    &child_rel,
                    subject,
                    surface_created,
                );
            }
        }
    }

    if old_obj.contains_key("additionalProperties") && new_obj.contains_key("additionalProperties")
    {
        let old_additional = &old_obj["additionalProperties"];
        let new_additional = &new_obj["additionalProperties"];
        let child_schema_pointer = child_pointer(schema_pointer, "additionalProperties");
        let child_rel = child_pointer(node_rel, "additionalProperties");
        compare_schema_pair(
            facts,
            old_additional,
            new_additional,
            root_coordinate,
            &child_schema_pointer,
            &child_rel,
            subject,
            surface_created,
        );
    }

    // Non-surface schema maps: known JSON Schema keywords (typed or stored in
    // `Schema.extensions`), always walked under the current owning subject and
    // never surface-created.
    for key in [
        "patternProperties",
        "definitions",
        "$defs",
        "dependentSchemas",
    ] {
        if let (Some(old_map), Some(new_map)) = (
            old_obj.get(key).and_then(Value::as_object),
            new_obj.get(key).and_then(Value::as_object),
        ) {
            for (name, old_child) in old_map {
                let Some(new_child) = new_map.get(name) else {
                    continue;
                };
                let escaped = escape(name);
                let child_schema_pointer =
                    child_pointer(schema_pointer, &format!("{key}/{escaped}"));
                let child_rel = child_pointer(node_rel, &format!("{key}/{escaped}"));
                compare_schema_pair(
                    facts,
                    old_child,
                    new_child,
                    root_coordinate,
                    &child_schema_pointer,
                    &child_rel,
                    subject,
                    false,
                );
            }
        }
    }

    if let (Some(old_items), Some(new_items)) = (
        old_obj.get("prefixItems").and_then(Value::as_array),
        new_obj.get("prefixItems").and_then(Value::as_array),
    ) {
        for (i, (old_item, new_item)) in old_items.iter().zip(new_items.iter()).enumerate() {
            let child_schema_pointer = child_pointer(schema_pointer, &format!("prefixItems/{i}"));
            let child_rel = child_pointer(node_rel, &format!("prefixItems/{i}"));
            compare_schema_pair(
                facts,
                old_item,
                new_item,
                root_coordinate,
                &child_schema_pointer,
                &child_rel,
                subject,
                false,
            );
        }
    }

    for key in [
        "not",
        "if",
        "then",
        "else",
        "contains",
        "propertyNames",
        "contentSchema",
        "schema",
        "unevaluatedProperties",
        "unevaluatedItems",
    ] {
        if old_obj.contains_key(key) && new_obj.contains_key(key) {
            let old_child = &old_obj[key];
            let new_child = &new_obj[key];
            let child_schema_pointer = child_pointer(schema_pointer, key);
            let child_rel = child_pointer(node_rel, key);
            compare_schema_pair(
                facts,
                old_child,
                new_child,
                root_coordinate,
                &child_schema_pointer,
                &child_rel,
                subject,
                false,
            );
        }
    }
}

fn compare_descriptions(
    facts: &mut Vec<Change>,
    subject_id: String,
    old: Option<&str>,
    new: Option<&str>,
    native: NativeLocation,
) {
    if old != new {
        push_fact(
            facts,
            &subject_id,
            ChangeKind::DescriptionChanged,
            description_details("/description", old, new),
            native,
        );
    }
}

/// Compare descriptions on surviving OpenAPI services, operations, arguments,
/// results, component types and nested schema nodes.
pub(super) fn description_facts(
    old: &ApiDocumentation,
    old_endpoints: &[Endpoint],
    new: &ApiDocumentation,
    reach: &ComponentReach,
    use_ops: &mut UseOperationMap,
    resolver: &PairResolver,
) -> Vec<Change> {
    let mut facts = Vec::new();

    let new_services: HashMap<&str, &crate::models::Service> = new
        .services
        .iter()
        .map(|service| (service.name.as_str(), service))
        .collect();
    for service in &old.services {
        let Some(next) = new_services.get(service.name.as_str()) else {
            continue;
        };
        let coordinate = format!("/services/{}", escape(&service.name));
        let subject_id = entity_id(Format::Openapi, EntityKind::Service, &coordinate);
        compare_descriptions(
            &mut facts,
            subject_id,
            service.description.as_deref(),
            next.description.as_deref(),
            openapi_native(None, None, None, None, &format!("{coordinate}/description")),
        );
    }

    let new_by_key: HashMap<(&str, &str), &Endpoint> = new
        .endpoints
        .iter()
        .map(|endpoint| ((endpoint.method.as_str(), endpoint.path.as_str()), endpoint))
        .collect();

    for old_ep in old_endpoints {
        let Some(new_ep) = new_by_key
            .get(&(old_ep.method.as_str(), old_ep.path.as_str()))
            .copied()
        else {
            continue;
        };
        let op_root = operation_coordinate(new_ep);
        let op_id = entity_id(Format::Openapi, EntityKind::Operation, &op_root);
        compare_descriptions(
            &mut facts,
            op_id,
            old_ep.description.as_deref(),
            new_ep.description.as_deref(),
            openapi_native(
                Some(&new_ep.method),
                Some(&new_ep.path),
                None,
                None,
                "/description",
            ),
        );

        let new_params: HashMap<(&str, &str), &crate::models::Parameter> = new_ep
            .parameters
            .iter()
            .map(|p| ((p.parameter_in.as_str(), p.name.as_str()), p))
            .collect();
        for old_p in &old_ep.parameters {
            let Some(new_p) = new_params
                .get(&(old_p.parameter_in.as_str(), old_p.name.as_str()))
                .copied()
            else {
                continue;
            };
            let arg_path = format!(
                "{op_root}/arguments/{}/{}",
                escape(&new_p.parameter_in),
                escape(&new_p.name)
            );
            let arg_id = entity_id(Format::Openapi, EntityKind::Argument, &arg_path);
            compare_descriptions(
                &mut facts,
                arg_id.clone(),
                old_p.description.as_deref(),
                new_p.description.as_deref(),
                openapi_native(
                    Some(&new_ep.method),
                    Some(&new_ep.path),
                    Some(new_p.parameter_in.clone()),
                    None,
                    "/description",
                ),
            );
            let old_value = old_p
                .schema
                .as_ref()
                .map(schema_value)
                .unwrap_or_else(|| extensions_value(&old_p.extensions));
            let new_value = new_p
                .schema
                .as_ref()
                .map(schema_value)
                .unwrap_or_else(|| extensions_value(&new_p.extensions));
            if old_value.is_null() || new_value.is_null() {
                continue;
            }
            let subject = Subject {
                kind: SubjectKind::Argument,
                id: arg_id,
                coordinate: arg_path.clone(),
                method: Some(new_ep.method.clone()),
                path: Some(new_ep.path.clone()),
                parameter_in: Some(new_p.parameter_in.clone()),
                status: None,
            };
            compare_schemas(
                &mut facts, &old_value, &new_value, &arg_path, &subject, resolver,
            );
        }

        for (status, old_resp) in &old_ep.responses {
            let Some(new_resp) = new_ep.responses.get(status) else {
                continue;
            };
            let old_value = crate::markdown::response_schema(old_resp)
                .map(schema_value)
                .unwrap_or(Value::Null);
            let new_value = crate::markdown::response_schema(new_resp)
                .map(schema_value)
                .unwrap_or(Value::Null);
            if old_value.is_null() || new_value.is_null() {
                continue;
            }
            let result_path = format!("{op_root}/results/{}", escape(status));
            let result_id = entity_id(Format::Openapi, EntityKind::Result, &result_path);
            let subject = Subject {
                kind: SubjectKind::Result,
                id: result_id,
                coordinate: result_path.clone(),
                method: Some(new_ep.method.clone()),
                path: Some(new_ep.path.clone()),
                parameter_in: None,
                status: Some(status.clone()),
            };
            compare_schemas(
                &mut facts,
                &old_value,
                &new_value,
                &result_path,
                &subject,
                resolver,
            );
        }
    }

    for (name, old_schema) in &old.schemas {
        let Some(new_schema) = new.schemas.get(name) else {
            continue;
        };
        let old_value = schema_value(old_schema);
        let new_value = schema_value(new_schema);
        if old_value.is_null() || new_value.is_null() {
            continue;
        }
        let coordinate = format!("/types/{}", escape(name));
        let subject = Subject {
            kind: SubjectKind::Type,
            id: entity_id(Format::Openapi, EntityKind::Type, &coordinate),
            coordinate: coordinate.clone(),
            method: None,
            path: None,
            parameter_in: None,
            status: None,
        };
        let start = facts.len();
        compare_schemas(
            &mut facts,
            &old_value,
            &new_value,
            &coordinate,
            &subject,
            resolver,
        );
        // All edits under the same top-level key see the same reaching uses.
        let mut uses_by_key = HashMap::new();
        for fact in &mut facts[start..] {
            let NativeLocation::Openapi { pointer, .. } = &fact.native else {
                unreachable!("OpenAPI description fact");
            };
            let pointer = pointer
                .strip_prefix(&coordinate)
                .expect("named type owns this description fact");
            let key = pointer.split('/').nth(1).unwrap_or_default();
            let ids = uses_by_key.entry(key.to_owned()).or_insert_with(|| {
                let mut ids: Vec<_> = reach
                    .uses_of_named(name, pointer)
                    .map(|use_| component_use_id(use_, use_ops))
                    .collect();
                ids.sort_unstable();
                ids.dedup();
                ids
            });
            fact.uses.clone_from(ids);
        }
    }

    facts.sort_by(|a, b| a.subject.cmp(&b.subject).then(a.id.cmp(&b.id)));
    facts
}
