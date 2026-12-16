//! Removal facts of moved operations, re-keyed to the real old subject.

use super::surface::{escape, operation_coordinate, operation_root};
use crate::contract::*;
use crate::{ApiDocumentation, Endpoint};
use std::collections::{HashMap, HashSet};

/// Re-keys removal facts on moved operations from the aligned old copy (old
/// operation at the new path) back to the real old subject and native
/// location, so they resolve in the old surface exactly as in exact mode.
/// OpenAPI v2 facts only ever carry `Operation`, `Argument`, or `Result`
/// operation-scoped subjects, so only moved endpoints' IDs are mapped.
pub(super) fn restore_removal_sides_direct(
    changes: &mut [Change],
    original_old: &ApiDocumentation,
    new: &ApiDocumentation,
    moved: &HashMap<(&str, &str), &str>,
) {
    let mut subjects: HashMap<String, String> = HashMap::new();
    for ep in &original_old.endpoints {
        let Some(&new_path) = moved.get(&(ep.method.as_str(), ep.path.as_str())) else {
            continue;
        };
        let orig_root = operation_coordinate(ep);
        // Moves are path-only (#167), so this is a path coordinate; it still
        // goes through the one constructor.
        let aligned_root = operation_root(new_path, &ep.method);
        let orig_op = entity_id(Format::Openapi, EntityKind::Operation, &orig_root);
        let aligned_op = entity_id(Format::Openapi, EntityKind::Operation, &aligned_root);
        if aligned_op != orig_op {
            subjects.insert(aligned_op, orig_op);
        }
        for p in &ep.parameters {
            let suffix = format!("/arguments/{}/{}", escape(&p.parameter_in), escape(&p.name));
            let orig_arg = entity_id(
                Format::Openapi,
                EntityKind::Argument,
                &format!("{orig_root}{suffix}"),
            );
            let aligned_arg = entity_id(
                Format::Openapi,
                EntityKind::Argument,
                &format!("{aligned_root}{suffix}"),
            );
            if aligned_arg != orig_arg {
                subjects.insert(aligned_arg, orig_arg);
            }
        }
        for status in ep.responses.keys() {
            let suffix = format!("/results/{}", escape(status));
            let orig_res = entity_id(
                Format::Openapi,
                EntityKind::Result,
                &format!("{orig_root}{suffix}"),
            );
            let aligned_res = entity_id(
                Format::Openapi,
                EntityKind::Result,
                &format!("{aligned_root}{suffix}"),
            );
            if aligned_res != orig_res {
                subjects.insert(aligned_res, orig_res);
            }
        }
    }
    // (method, new path) -> old path
    let old_paths: HashMap<(&str, &str), &str> = moved
        .iter()
        .map(|(&(method, from), &to)| ((method, to), from))
        .collect();
    let mut new_ids: HashSet<String> = HashSet::new();
    for ep in &new.endpoints {
        if !old_paths.contains_key(&(ep.method.as_str(), ep.path.as_str())) {
            continue;
        }
        let root = operation_coordinate(ep);
        new_ids.insert(entity_id(Format::Openapi, EntityKind::Operation, &root));
        for p in &ep.parameters {
            new_ids.insert(entity_id(
                Format::Openapi,
                EntityKind::Argument,
                &format!(
                    "{root}/arguments/{}/{}",
                    escape(&p.parameter_in),
                    escape(&p.name)
                ),
            ));
        }
        for status in ep.responses.keys() {
            new_ids.insert(entity_id(
                Format::Openapi,
                EntityKind::Result,
                &format!("{root}/results/{}", escape(status)),
            ));
        }
    }
    for change in changes {
        let removal = matches!(
            change.kind,
            ChangeKind::ArgumentRemoved
                | ChangeKind::ResultRemoved
                | ChangeKind::FieldRemoved
                | ChangeKind::EnumValueRemoved
        );
        let Some(subject) = subjects.get(change.subject.as_str()) else {
            continue;
        };
        if !removal && new_ids.contains(change.subject.as_str()) {
            continue;
        }
        change.subject = subject.clone();
        if let NativeLocation::Openapi {
            method: Some(method),
            path: Some(path),
            ..
        } = &mut change.native
            && let Some(&from) = old_paths.get(&(method.as_str(), path.as_str()))
        {
            *path = from.to_string();
        }
        change.refresh_id();
    }
}

pub(super) fn first_body_name(endpoint: &Endpoint) -> Option<&str> {
    endpoint
        .parameters
        .iter()
        .find(|parameter| parameter.parameter_in == "body")
        .map(|parameter| parameter.name.as_str())
}

/// The name of the body parameter the parser made for `media_type`.
pub(super) fn media_body_name<'a>(endpoint: &'a Endpoint, media_type: &str) -> Option<&'a str> {
    endpoint
        .parameters
        .iter()
        .find(|parameter| {
            parameter.parameter_in == "body" && parameter.media_type.as_deref() == Some(media_type)
        })
        .map(|parameter| parameter.name.as_str())
}

pub(super) fn body_argument_id(endpoint: &Endpoint, name: &str) -> String {
    entity_id(
        Format::Openapi,
        EntityKind::Argument,
        &format!(
            "{}/arguments/{}/{}",
            operation_coordinate(endpoint),
            escape("body"),
            escape(name)
        ),
    )
}
